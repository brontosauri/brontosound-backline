//! The share thread: knows who is connected and by which path, sends them the show and the
//! transport, and runs what they ask. The only share thread that locks the app.

use super::protocol::{self, Now};
use super::{LinkState, Remote, Status, lan, link, net, rtc};
use crate::App;
use backline_model::{Share, brand};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Where a remote came in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Via {
    /// The page on this network.
    Lan,
    /// The band's Brontosound.
    Link,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Peer {
    pub via: Via,
    pub id: String,
}

/// A way to a remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Path {
    /// The mailbox it came in by: this computer's web server, or Brontosound relaying.
    Mailbox,
    /// The WebRTC channel, straight between the two devices.
    Direct,
}

/// What the other share threads tell this one.
pub(super) enum In {
    Join {
        peer: Peer,
        name: String,
    },
    Leave {
        peer: Peer,
    },
    Msg {
        peer: Peer,
        path: Path,
        text: String,
    },
    /// The direct channel opened or closed.
    Direct {
        peer: Peer,
        open: bool,
    },
    /// WebRTC's answer, for the remote.
    Answer {
        peer: Peer,
        sdp: String,
    },
    Link(LinkState),
    /// STUN servers Brontosound names (`stun:host:port`), for this computer and the remotes.
    Ice(Vec<String>),
    /// Messages to Brontosound were lost: its remotes need the state again.
    Resync,
    /// Brontosound forgot everyone (it restarted, or was out of reach for long): its remotes will
    /// come in again under new ids.
    Forgot,
    /// Linking ended: with the link, or (after ten minutes) without.
    Linked(Option<backline_model::Link>),
}

struct Seat {
    name: String,
    /// What the remote calls itself, the same under every id it comes in with.
    device: String,
    /// Brontosound no longer knows this id: the seat lasts as long as its direct channel, so a
    /// remote that kept working through an outage is not cut off when the outage ends.
    orphan: bool,
    /// The direct channel is open.
    direct: bool,
    /// The remote wants the state over the direct channel.
    prefers_direct: bool,
    /// When it last said anything. Remotes ping every second: one silent for a few is closed or
    /// out of reach, and not listed, though its seat stays until its mailbox gives up on it.
    heard: Instant,
    /// Ids of the last commands run: a command sent by both paths runs once.
    done: VecDeque<u64>,
}

/// With remotes connected, how often the transport is checked for something to tell them.
const TICK: Duration = Duration::from_millis(40);
const IDLE: Duration = Duration::from_millis(250);

struct Hub {
    app: Arc<Mutex<App>>,
    changed: Box<dyn Fn() + Send>,
    tx: Sender<In>,
    /// The settings in effect.
    applied: Share,
    lan: Option<lan::Server>,
    link: Option<link::Link>,
    rtc: Option<rtc::Rtc>,
    seats: HashMap<Peer, Seat>,
    /// The show as last sent, and when it was last compared.
    show: String,
    show_at: Instant,
    now: Option<(Now, Instant)>,
    /// Numbers the show and transport messages, so a remote drops one that arrives after a newer
    /// one took the other path. Starts at the clock: it keeps growing across restarts.
    seq: u64,
    show_seq: u64,
    ice: Vec<String>,
    status: Status,
    addresses_at: Option<Instant>,
    /// Cleared to stop the thread waiting for a link to be confirmed.
    linking: Option<Arc<std::sync::atomic::AtomicBool>>,
}

/// Starts sharing as the settings say, and follows them as they change. `changed` runs after a
/// remote did something (to repaint the UI).
pub fn start(app: Arc<Mutex<App>>, changed: impl Fn() + Send + 'static) {
    let (tx, rx) = channel();
    let mut hub = Hub {
        app,
        changed: Box::new(changed),
        tx,
        applied: Share::default(),
        lan: None,
        link: None,
        rtc: None,
        seats: HashMap::new(),
        show: String::new(),
        show_at: Instant::now(),
        now: None,
        seq: std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as u64),
        show_seq: 0,
        ice: Vec::new(),
        status: Status::default(),
        addresses_at: None,
        linking: None,
    };
    let spawned = std::thread::Builder::new().name("share".into()).spawn(move || hub.run(&rx));
    if let Err(e) = spawned {
        log::warn!("sharing: {e}");
    }
}

impl Hub {
    fn run(&mut self, rx: &Receiver<In>) {
        loop {
            let wait = if self.seats.is_empty() { IDLE } else { TICK };
            let first = match rx.recv_timeout(wait) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let inbox: Vec<In> = first.into_iter().chain(rx.try_iter()).collect();
            let shared = Arc::clone(&self.app);
            let mut app = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            self.follow_linking(&app);
            self.follow_settings(&mut app);
            let mut acted = false;
            for m in inbox {
                acted |= self.handle(&mut app, m);
            }
            self.publish(&app, acted);
            self.report(&mut app);
            drop(app);
            if acted {
                (self.changed)();
            }
        }
    }

    /// Starts or stops waiting for a link, as the UI asked.
    fn follow_linking(&mut self, app: &App) {
        if app.share.linking == self.status.linking {
            return;
        }
        self.status.linking = app.share.linking.clone();
        if let Some(old) = self.linking.take() {
            old.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(linking) = self.status.linking.clone() {
            let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
            self.linking = Some(Arc::clone(&alive));
            link::wait_for_link(linking, alive, self.tx.clone());
        }
    }

    /// Starts and stops the servers as the settings ask.
    fn follow_settings(&mut self, app: &mut App) {
        let take = std::mem::take(&mut app.share.take);
        if app.settings.share.on && app.settings.share.pin.is_empty() {
            app.settings.share.pin = net::new_pin();
            app.save_settings();
        }
        let want = app.settings.share.clone();
        if want == self.applied && !take {
            return;
        }
        let old = std::mem::replace(&mut self.applied, want.clone());
        if !want.on {
            (self.lan, self.link, self.rtc) = (None, None, None);
            self.seats.clear();
            self.status = Status { linking: self.status.linking.take(), ..Status::default() };
            return;
        }
        if self.lan.is_none() || old.port != want.port {
            // The old server first: it may hold the port.
            self.lan = None;
            self.seats.retain(|p, _| p.via != Via::Lan);
            match lan::Server::start(want.port, want.pin.clone(), self.tx.clone()) {
                Ok(s) => (self.lan, self.status.lan_error) = (Some(s), None),
                Err(e) => self.status.lan_error = Some(e),
            }
            self.addresses_at = None;
        } else if let Some(lan) = &self.lan {
            lan.pin(&want.pin);
        }
        let entry = link::Entry { public: want.public, pin: want.pin.clone() };
        if self.link.is_none() || old.link != want.link || take {
            (self.link, self.rtc) = (None, None);
            self.drop_link_seats();
            self.status.link = LinkState::Off;
            if let Some(l) = want.link {
                self.link = Some(link::Link::start(l, entry, self.tx.clone()));
                self.rtc = Some(rtc::Rtc::start(want.port, self.tx.clone()));
                self.status.link = LinkState::Connecting;
            }
        } else if let Some(link) = &self.link {
            link.announce(entry);
        }
    }

    /// Forgets the remotes that came in through Brontosound, and closes their direct channels.
    fn drop_link_seats(&mut self) {
        let rtc = self.rtc.as_ref();
        self.seats.retain(|peer, _| {
            if peer.via == Via::Link
                && let Some(rtc) = rtc
            {
                rtc.close(peer);
            }
            peer.via != Via::Link
        });
    }

    /// `true` when a remote changed something in the app.
    fn handle(&mut self, app: &mut App, m: In) -> bool {
        match m {
            In::Join { peer, name } => {
                let seat = Seat {
                    name,
                    device: String::new(),
                    orphan: false,
                    direct: false,
                    prefers_direct: false,
                    heard: Instant::now(),
                    done: VecDeque::new(),
                };
                self.seats.insert(peer, seat);
            }
            In::Leave { peer } => {
                self.seats.remove(&peer);
                if let Some(rtc) = &self.rtc {
                    rtc.close(&peer);
                }
            }
            In::Msg { peer, path, text } => return self.message(app, &peer, path, &text),
            In::Direct { peer, open } => {
                if let Some(seat) = self.seats.get_mut(&peer) {
                    seat.direct = open;
                    seat.prefers_direct &= open;
                    if seat.orphan && !open {
                        self.seats.remove(&peer);
                    }
                }
            }
            In::Linked(link) => {
                (self.status.linking, self.linking) = (None, None);
                if let Some(link) = link {
                    app.settings.share.link = Some(link);
                    app.save_settings();
                }
            }
            In::Forgot => {
                self.seats.retain(|peer, seat| {
                    seat.orphan = peer.via == Via::Link;
                    peer.via != Via::Link || seat.direct
                });
            }
            In::Answer { peer, sdp } => self.send(&peer, Path::Mailbox, &json!({"t": "rtc", "sdp": sdp})),
            In::Link(state) => {
                if !matches!(state, LinkState::On | LinkState::Retrying) {
                    self.drop_link_seats();
                }
                if self.status.link != state {
                    log::info!("sharing: Brontosound {state:?}");
                }
                self.status.link = state;
            }
            In::Ice(servers) => {
                if let Some(rtc) = &self.rtc {
                    rtc.stun(&servers);
                }
                self.ice = servers;
            }
            In::Resync => {
                let peers: Vec<Peer> = self.seats.keys().filter(|p| p.via == Via::Link).cloned().collect();
                for p in peers {
                    self.send_state(app, &p, Path::Mailbox);
                }
            }
        }
        false
    }

    fn message(&mut self, app: &mut App, peer: &Peer, path: Path, text: &str) -> bool {
        let Ok(msg) = serde_json::from_str::<Value>(text) else { return false };
        let Some(seat) = self.seats.get_mut(peer) else { return false };
        seat.heard = Instant::now();
        match msg.get("t").and_then(Value::as_str).unwrap_or_default() {
            "hello" => {
                seat.device = msg.get("me").and_then(Value::as_str).unwrap_or_default().chars().take(32).collect();
                let hi = json!({"t": "hi", "v": protocol::VERSION, "app": brand::NAME, "ice": self.ice});
                self.send(peer, path, &hi);
                self.send_state(app, peer, path);
            }
            "ping" => {
                // `state`: the remote wants the show and the transport by this path from now on.
                if msg.get("state").and_then(Value::as_bool) == Some(true) {
                    seat.prefers_direct = path == Path::Direct;
                }
                self.send(peer, path, &json!({"t": "pong", "n": msg.get("n")}));
            }
            "do" => {
                let Some(id) = msg.get("id").and_then(Value::as_u64) else { return false };
                if seat.done.contains(&id) {
                    return false;
                }
                seat.done.push_back(id);
                if seat.done.len() > 64 {
                    seat.done.pop_front();
                }
                return protocol::run(app, &msg);
            }
            "rtc" if peer.via == Via::Link => {
                if let (Some(rtc), Some(sdp)) = (&self.rtc, msg.get("sdp").and_then(Value::as_str)) {
                    rtc.offer(peer, sdp);
                }
            }
            "ice" if peer.via == Via::Link => {
                if let (Some(rtc), Some(c)) = (&self.rtc, msg.get("candidate").and_then(Value::as_str)) {
                    rtc.candidate(peer, c);
                }
            }
            _ => {}
        }
        false
    }

    fn send(&self, peer: &Peer, path: Path, msg: &Value) {
        self.send_text(peer, path, &msg.to_string());
    }

    fn send_text(&self, peer: &Peer, path: Path, text: &str) {
        match (path, peer.via) {
            (Path::Direct, _) => {
                if let Some(rtc) = &self.rtc {
                    rtc.send(peer, text);
                }
            }
            (Path::Mailbox, Via::Lan) => {
                if let Some(lan) = &self.lan {
                    lan.send(&peer.id, text);
                }
            }
            (Path::Mailbox, Via::Link) => {
                if let Some(link) = &self.link {
                    link.send(&peer.id, text);
                }
            }
        }
    }

    /// A message with its number `n` in front: `{"n":7,"t":"now",...}`.
    fn numbered(n: u64, json: &str) -> String {
        format!("{{\"n\":{n},{}", json.get(1..).unwrap_or("}"))
    }

    /// The show and the transport, to one remote.
    fn send_state(&mut self, app: &App, peer: &Peer, path: Path) {
        if self.show.is_empty() {
            self.show = protocol::show(app).to_string();
            self.seq += 1;
            self.show_seq = self.seq;
        }
        self.send_text(peer, path, &Self::numbered(self.show_seq, &self.show));
        self.send_text(peer, path, &Self::numbered(self.seq, &Now::read(app).json().to_string()));
    }

    /// The path a remote gets the state by.
    fn state_path(seat: &Seat) -> Path {
        if seat.direct && seat.prefers_direct { Path::Direct } else { Path::Mailbox }
    }

    fn broadcast(&self, text: &str) {
        for (peer, seat) in &self.seats {
            self.send_text(peer, Self::state_path(seat), text);
        }
    }

    /// Tells the remotes what changed: the show when it differs, the transport when a remote's
    /// own guess of the playhead would be off, and once a second anyway.
    fn publish(&mut self, app: &App, acted: bool) {
        if self.seats.is_empty() {
            self.show.clear();
            self.now = None;
            return;
        }
        if acted || self.show.is_empty() || self.show_at.elapsed() > Duration::from_millis(250) {
            self.show_at = Instant::now();
            let show = protocol::show(app).to_string();
            if show != self.show {
                self.seq += 1;
                self.show_seq = self.seq;
                self.broadcast(&Self::numbered(self.seq, &show));
                self.show = show;
            }
        }
        let now = Now::read(app);
        let due = match &self.now {
            Some((last, at)) => last.stale(&now, at.elapsed()) || at.elapsed() > Duration::from_secs(1),
            None => true,
        };
        if acted || due {
            self.seq += 1;
            self.broadcast(&Self::numbered(self.seq, &now.json().to_string()));
            self.now = Some((now, Instant::now()));
        }
    }

    /// Writes how sharing is going where the UI reads it.
    fn report(&mut self, app: &mut App) {
        if self.applied.on && self.addresses_at.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            self.addresses_at = Some(Instant::now());
            let port = self.applied.port;
            self.status.lan = match &self.lan {
                Some(_) => net::addresses().iter().map(|ip| format!("http://{ip}:{port}")).collect(),
                None => Vec::new(),
            };
        }
        // One line per device: a remote can hold two seats for a moment (see `Seat::orphan`).
        let mut remotes: Vec<Remote> = Vec::new();
        let mut devices: Vec<&str> = Vec::new();
        let mut seats: Vec<(&Peer, &Seat)> = self.seats.iter().collect();
        seats.sort_by_key(|(p, s)| !(p.via == Via::Lan || s.direct));
        for (peer, seat) in seats {
            if seat.heard.elapsed() > Duration::from_secs(5) {
                continue;
            }
            if seat.device.is_empty() || !devices.contains(&seat.device.as_str()) {
                devices.push(&seat.device);
                let here = peer.via == Via::Lan;
                remotes.push(Remote { name: seat.name.clone(), direct: here || seat.direct, here });
            }
        }
        remotes.sort_by(|a, b| (!a.here, &a.name).cmp(&(!b.here, &b.name)));
        if remotes != self.status.remotes {
            let list: Vec<String> = remotes
                .iter()
                .map(|r| format!("{} ({})", r.name, if r.direct { "direct" } else { "relayed" }))
                .collect();
            log::info!("sharing with {}", if list.is_empty() { "nobody".to_string() } else { list.join(", ") });
        }
        self.status.remotes = remotes;
        if app.share != self.status {
            app.share = self.status.clone();
            (self.changed)();
        }
    }
}
