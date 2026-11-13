//! The band's Brontosound: this computer announces its Live page there, and Brontosound passes
//! messages between it and the remotes that open `/backline` (`docs/reference/share.md`).
//!
//! Plain HTTPS requests, so it works wherever a web page loads: one request waits for messages
//! (`GET`, answered when there is one), others bring ours (`POST`). Every request has a time
//! limit, so a dead network is noticed and retried, however long it stays dead.

use super::hub::{In, Path, Peer, Via};
use super::{LinkState, PAGE, net};
use backline_model::{Link as Server, brand};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Who gets in through Brontosound.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Entry {
    /// Anyone with the PIN; else band members only.
    pub public: bool,
    pub pin: String,
}

pub(super) struct Link {
    tx: Sender<Value>,
    shared: Arc<Shared>,
}

struct Shared {
    server: Server,
    /// Cleared when the link is dropped: its threads stop at their next step.
    alive: AtomicBool,
    /// Brontosound has us as the band's live Backline.
    online: AtomicBool,
    /// Brontosound must be told (again) who gets in.
    announce: AtomicBool,
    entry: Mutex<Entry>,
    hub: Sender<In>,
}

/// Brontosound keeps a GET waiting 25 s; past this the connection is taken for dead.
const PULL: Duration = Duration::from_secs(35);
const PUSH: Duration = Duration::from_secs(8);

/// Names this run of the app, so Brontosound tells it from another Backline taking over.
fn instance() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| net::random_hex(8))
}

fn agent() -> ureq::Agent {
    let crypto = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(crypto)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .timeout_connect(Some(PUSH))
        .user_agent(brand::ID)
        .build()
        .into()
}

/// Asks Brontosound every two seconds, for ten minutes, whether the musician confirmed the link;
/// tells the hub the outcome. Stops when `alive` clears.
pub(super) fn wait_for_link(linking: super::Linking, alive: Arc<AtomicBool>, hub: Sender<In>) {
    let run = move || {
        let agent = agent();
        let url = format!("{}/backline/host/link", linking.url);
        let mut found = None;
        for _ in 0..300 {
            std::thread::sleep(Duration::from_secs(2));
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            let request = agent.post(&url).header("Content-Type", "application/json");
            let body = json!({"request": linking.request}).to_string();
            let answer = read(request.config().timeout_global(Some(PUSH)).build().send(body));
            if let Ok((200, body)) = answer
                && let Some(token) = body.get("token").and_then(Value::as_str)
            {
                found = Some(Server { url: linking.url.clone(), token: token.to_string() });
                break;
            }
        }
        if alive.load(Ordering::Relaxed) {
            let _ = hub.send(In::Linked(found));
        }
    };
    if let Err(e) = std::thread::Builder::new().name("share-linking".into()).spawn(run) {
        log::warn!("sharing: {e}");
    }
}

impl Link {
    pub fn start(server: Server, entry: Entry, hub: Sender<In>) -> Link {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            server,
            alive: AtomicBool::new(true),
            online: AtomicBool::new(false),
            announce: AtomicBool::new(true),
            entry: Mutex::new(entry),
            hub,
        });
        let spawn = |name: &str, run: Box<dyn FnOnce() + Send>| {
            if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(run) {
                log::warn!("sharing: {e}");
            }
        };
        let agent = agent();
        let (pull, pull_agent) = (Arc::clone(&shared), agent.clone());
        spawn("share-link-pull", Box::new(move || pull.pull(&pull_agent)));
        let push = Arc::clone(&shared);
        spawn("share-link-push", Box::new(move || push.push(&agent, &rx)));
        Link { tx, shared }
    }

    /// A message for a remote.
    pub fn send(&self, id: &str, text: &str) {
        let _ = self.tx.send(json!({"c": id, "m": text}));
    }

    /// Who gets in changed.
    pub fn announce(&self, entry: Entry) {
        let mut current = self.shared.entry.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if *current != entry {
            *current = entry;
            self.shared.announce.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.shared.alive.store(false, Ordering::Relaxed);
    }
}

/// Status and JSON body of an answer; `Err` when the server was not reached.
type Answer = Result<(u16, Value), String>;

fn read(response: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Answer {
    let mut response = response.map_err(|e| e.to_string())?;
    let text = response.body_mut().with_config().limit(4 << 20).read_to_string().map_err(|e| e.to_string())?;
    Ok((response.status().as_u16(), serde_json::from_str(&text).unwrap_or(Value::Null)))
}

impl Shared {
    fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    fn url(&self, query: &str) -> String {
        format!("{}/backline/host?instance={}{query}", self.server.url, instance())
    }

    fn bearer(&self) -> String {
        format!("Bearer {}", self.server.token)
    }

    /// A request with a JSON body, answered within `PUSH`.
    fn send(&self, request: ureq::RequestBuilder<ureq::typestate::WithBody>, body: &Value) -> Answer {
        let request = request.header("Authorization", self.bearer()).header("Content-Type", "application/json");
        read(request.config().timeout_global(Some(PUSH)).build().send(body.to_string()))
    }

    /// Tells the hub, unless this link was replaced meanwhile.
    fn tell(&self, m: In) {
        if self.alive() {
            let _ = self.hub.send(m);
        }
    }

    fn state(&self, state: LinkState) {
        self.online.store(state == LinkState::On, Ordering::Relaxed);
        self.tell(In::Link(state));
    }

    fn nap(&self, time: Duration) {
        let until = std::time::Instant::now() + time;
        while self.alive() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Becomes the band's live Backline (taking over from another one) and says who gets in.
    fn put(&self, agent: &ureq::Agent) -> Answer {
        let entry = self.entry.lock().map_err(|e| e.to_string())?.clone();
        let body = json!({"public": entry.public, "pin": entry.pin, "page": PAGE});
        self.send(agent.put(self.url("")), &body)
    }

    fn pull(&self, agent: &ureq::Agent) {
        let mut state = LinkState::Connecting;
        let mut set = |shared: &Shared, new: LinkState| {
            if state != new {
                state = new.clone();
                shared.state(new);
            }
        };
        let mut after = 0u64;
        let mut forgot = false;
        let mut wait = Duration::from_millis(500);
        while self.alive() {
            let answer = if self.announce.swap(false, Ordering::Relaxed) {
                let answer = self.put(agent);
                if let Ok((200, body)) = &answer {
                    after = body.get("next").and_then(Value::as_u64).unwrap_or(0);
                    let ice = body.get("ice").and_then(Value::as_array).cloned().unwrap_or_default();
                    self.tell(In::Ice(ice.iter().filter_map(Value::as_str).map(String::from).collect()));
                    if std::mem::take(&mut forgot) {
                        self.tell(In::Forgot);
                    }
                } else {
                    self.announce.store(true, Ordering::Relaxed);
                }
                answer
            } else {
                let request = agent.get(self.url(&format!("&after={after}"))).header("Authorization", self.bearer());
                let answer = read(request.config().timeout_global(Some(PULL)).build().call());
                if let Ok((200, body)) = &answer {
                    after = body.get("next").and_then(Value::as_u64).unwrap_or(after);
                    for item in body.get("items").and_then(Value::as_array).into_iter().flatten() {
                        self.item(item);
                    }
                }
                answer
            };
            match answer {
                Ok((200, _)) => {
                    wait = Duration::from_millis(500);
                    set(self, LinkState::On);
                }
                // Brontosound forgot us (it restarted, or we were away too long): announce again.
                Ok((404, _)) => {
                    forgot = true;
                    self.announce.store(true, Ordering::Relaxed);
                }
                Ok((409, _)) => return set(self, LinkState::Taken),
                Ok((401 | 403, _)) => return set(self, LinkState::Refused),
                other => {
                    log::debug!("sharing: Brontosound: {other:?}");
                    set(self, LinkState::Retrying);
                    self.nap(wait);
                    wait = (wait * 2).min(Duration::from_secs(5));
                }
            }
        }
    }

    /// What Brontosound passes on: a remote arrived, left, or said something.
    fn item(&self, item: &Value) {
        let Some(id) = item.get("c").and_then(Value::as_str) else { return };
        let peer = Peer { via: Via::Link, id: id.to_string() };
        if let Some(name) = item.get("join").and_then(Value::as_str) {
            self.tell(In::Join { peer, name: name.to_string() });
        } else if item.get("leave").is_some() {
            self.tell(In::Leave { peer });
        } else if let Some(text) = item.get("m").and_then(Value::as_str) {
            self.tell(In::Msg { peer, path: Path::Mailbox, text: text.to_string() });
        }
    }

    /// Sends what the hub queued, as it comes. What cannot be sent now is dropped, not sent late:
    /// the state is sent afresh once Brontosound is back.
    fn push(&self, agent: &ureq::Agent, rx: &Receiver<Value>) {
        let mut lost = false;
        while let Ok(first) = rx.recv() {
            if !self.alive() {
                return;
            }
            let items: Vec<Value> = std::iter::once(first).chain(rx.try_iter()).collect();
            if !self.online.load(Ordering::Relaxed) {
                lost = true;
                continue;
            }
            let sent = self.send(agent.post(self.url("")), &json!({"items": items}));
            if !matches!(sent, Ok((200..=299, _))) {
                lost = true;
                self.nap(Duration::from_millis(300));
            } else if std::mem::take(&mut lost) {
                self.tell(In::Resync);
            }
        }
    }
}
