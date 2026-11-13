use super::protocol::{self, Now};
use crate::tests::demo_app;
use backline_model::Share;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[test]
fn the_show_names_the_setlist_and_times_every_bar() {
    let (mut app, dir) = demo_app("share-show");
    app.cue(Some("Night Drive"), None);
    let show = protocol::show(&app);
    assert_eq!(show["setlist"], "Tonight");
    assert_eq!(show["song"], "Night Drive");
    let names: Vec<&str> = show["songs"].as_array().unwrap().iter().filter_map(|s| s["name"].as_str()).collect();
    assert_eq!(names, ["Opening", "Night Drive", "Ballad"]);
    assert_eq!(show["scenes"][1], json!(["CHORUS", 16.0, 16.0]));
    // One time per bar and one for the end: 96 bpm in 4/4 is 2.5 s a bar.
    let bars: u64 = show["bars"].as_array().unwrap().iter().filter_map(|run| run[3].as_u64()).sum();
    let times = show["times"].as_array().unwrap();
    assert_eq!(times.len() as u64, bars + 1);
    assert_eq!(times[1], 2.5);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_remote_may_drive_the_transport_and_nothing_else() {
    let (mut app, dir) = demo_app("share-run");
    assert!(protocol::run(&mut app, &json!({"cmd": "cue", "song": "Night Drive"})));
    assert_eq!(app.ui.song.as_deref(), Some("Night Drive"));
    assert!(!protocol::run(&mut app, &json!({"cmd": "cue", "song": "No such song"})));
    assert!(!protocol::run(&mut app, &json!({"cmd": "jump", "beat": f64::NAN})));
    assert!(!protocol::run(&mut app, &json!({"cmd": "write_file"})));
    // Stopped, a jump lands at once, on the scene the tap was in.
    assert!(protocol::run(&mut app, &json!({"cmd": "jump", "beat": 20.0, "snap": "scene"})));
    let until = Instant::now() + Duration::from_secs(2);
    while Now::read(&app).beat != 16.0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(Now::read(&app).beat, 16.0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_transport_is_sent_again_only_when_a_remote_would_be_wrong() {
    let now = Now { playing: true, beat: 8.0, bpm: 120.0, sig: [4, 4], secs: 4.0, jump: None, live: Vec::new() };
    let later = |beat: f64| Now { beat, ..now.clone() };
    // Half a second at 120 bpm is one beat: the remote worked that out itself.
    assert!(!now.stale(&later(9.0), Duration::from_millis(500)));
    assert!(now.stale(&later(12.0), Duration::from_millis(500)));
    assert!(now.stale(&Now { playing: false, ..later(9.0) }, Duration::from_millis(500)));
    assert!(now.stale(&Now { jump: Some((0.0, 12.0)), ..later(9.0) }, Duration::from_millis(500)));
}

/// One request to the page on this network: (status, JSON body).
fn http(method: &str, url: &str, body: Option<Value>) -> (u16, Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut response = match body {
        Some(b) => agent.post(url).send(b.to_string()),
        None if method == "GET" => agent.get(url).call(),
        None => agent.post(url).send_empty(),
    }
    .unwrap();
    let text = response.body_mut().read_to_string().unwrap();
    (response.status().as_u16(), serde_json::from_str(&text).unwrap_or(Value::Null))
}

#[test]
fn a_remote_on_this_network_sees_the_show_and_drives_it() {
    let (mut app, dir) = demo_app("share-lan");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    app.settings.share = Share { on: true, port, pin: "123456".into(), ..Share::default() };
    let app = Arc::new(Mutex::new(app));
    super::start(Arc::clone(&app), || {});
    let base = format!("http://127.0.0.1:{port}");
    let until = Instant::now() + Duration::from_secs(5);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(http("GET", &format!("{base}/client?pin=000000"), None).0, 403);
    let (status, joined) = http("GET", &format!("{base}/client?pin=123456"), None);
    assert_eq!(status, 200);
    let id = joined["id"].as_str().unwrap().to_string();
    let mailbox = format!("{base}/client?pin=123456&id={id}");
    let say = |msg: Value| assert_eq!(http("POST", &mailbox, Some(json!({"items": [msg.to_string()]}))).0, 204);
    // Fetches messages until one of type `t` comes; returns it.
    let mut after = 0;
    let mut wait_for = |t: &str, song: Option<&str>| -> Value {
        for _ in 0..20 {
            let (_, body) = http("GET", &format!("{mailbox}&after={after}"), None);
            after = body["next"].as_u64().unwrap();
            for item in body["items"].as_array().unwrap() {
                let msg: Value = serde_json::from_str(item.as_str().unwrap()).unwrap();
                if msg["t"] == t && song.is_none_or(|s| msg["song"] == s) {
                    return msg;
                }
            }
        }
        panic!("no `{t}` message");
    };
    say(json!({"t": "hello", "me": "test"}));
    assert_eq!(wait_for("show", None)["song"], "Opening");
    assert_eq!(app.lock().unwrap().share.remotes.len(), 1);

    say(json!({"t": "do", "id": 1, "cmd": "cue", "song": "Night Drive"}));
    assert_eq!(wait_for("show", Some("Night Drive"))["len"], 68.0);
    // The same command again (it came by the other path too) is not run twice.
    app.lock().unwrap().cue(Some("Ballad"), None);
    say(json!({"t": "do", "id": 1, "cmd": "cue", "song": "Night Drive"}));
    say(json!({"t": "ping", "n": 7}));
    assert_eq!(wait_for("pong", None)["n"], 7);
    assert_eq!(app.lock().unwrap().ui.song.as_deref(), Some("Ballad"));

    app.lock().unwrap().settings.share.on = false;
    std::fs::remove_dir_all(dir).unwrap();
}
