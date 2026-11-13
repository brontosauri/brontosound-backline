//! The page on this network: a plain web server that needs no internet. `GET /` is the remote;
//! `/client` is its mailbox, the same one Brontosound offers at `/backline/client`
//! (`docs/reference/share.md`): a GET waits for messages, a POST brings some.

use super::hub::{In, Path, Peer, Via};
use super::{PAGE, net};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response};

/// How long a GET waits for a message before answering with none.
const HOLD: Duration = Duration::from_secs(25);
/// A remote that has not asked for this long is gone.
const GONE: Duration = Duration::from_secs(45);
/// Messages kept for a remote that is not fetching them; past that it starts over.
const QUEUE: usize = 256;
/// Wrong PINs one address may try per minute.
const TRIES: u32 = 10;

pub(super) struct Server {
    tx: Sender<Cmd>,
    http: Arc<tiny_http::Server>,
}

enum Cmd {
    Request(Request),
    Send { id: String, text: String },
    Pin(String),
}

impl Server {
    pub fn start(port: u16, pin: String, hub: Sender<In>) -> Result<Server, String> {
        let http = tiny_http::Server::http(("0.0.0.0", port)).map_err(|e| format!("Port {port}: {e}"))?;
        let http = Arc::new(http);
        let (tx, rx) = channel();
        let (accept, requests) = (Arc::clone(&http), tx.clone());
        let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| {
            std::thread::Builder::new().name(name.into()).spawn(f).map(|_| ()).map_err(|e| e.to_string())
        };
        // Ends when the server is dropped: `unblock` makes `incoming_requests` stop.
        spawn(
            "share-lan-accept",
            Box::new(move || {
                for request in accept.incoming_requests() {
                    if requests.send(Cmd::Request(request)).is_err() {
                        break;
                    }
                }
            }),
        )?;
        let mut boxes = Boxes { pin, clients: HashMap::new(), hub, wrong: HashMap::new() };
        spawn("share-lan", Box::new(move || boxes.run(&rx)))?;
        Ok(Server { tx, http })
    }

    pub fn send(&self, id: &str, text: &str) {
        let _ = self.tx.send(Cmd::Send { id: id.to_string(), text: text.to_string() });
    }

    pub fn pin(&self, pin: &str) {
        let _ = self.tx.send(Cmd::Pin(pin.to_string()));
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.http.unblock();
    }
}

struct Client {
    /// Messages not yet confirmed received, numbered.
    queue: VecDeque<(u64, String)>,
    last: u64,
    /// The GET waiting for a message, and since when.
    hold: Option<(Request, Instant)>,
    seen: Instant,
}

struct Boxes {
    pin: String,
    clients: HashMap<String, Client>,
    hub: Sender<In>,
    /// Wrong PINs by address: how many, since when.
    wrong: HashMap<IpAddr, (u32, Instant)>,
}

fn reply(request: Request, code: u16, kind: &str, body: String) {
    let mut response = Response::from_string(body).with_status_code(code);
    for (name, value) in [("Content-Type", kind), ("Cache-Control", "no-store")] {
        if let Ok(h) = Header::from_bytes(name, value) {
            response.add_header(h);
        }
    }
    // A remote that went away mid-answer asks again or times out.
    let _ = request.respond(response);
}

fn reply_json(request: Request, code: u16, body: &Value) {
    reply(request, code, "application/json", body.to_string());
}

fn peer(id: &str) -> Peer {
    Peer { via: Via::Lan, id: id.to_string() }
}

impl Boxes {
    fn run(&mut self, rx: &Receiver<Cmd>) {
        loop {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(Cmd::Request(request)) => self.request(request),
                Ok(Cmd::Send { id, text }) => self.send(&id, text),
                Ok(Cmd::Pin(pin)) => self.pin = pin,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.expire();
        }
    }

    fn request(&mut self, mut request: Request) {
        let url = request.url().to_string();
        let (path, query) = url.split_once('?').unwrap_or((&url, ""));
        let arg =
            |key: &str| query.split('&').filter_map(|kv| kv.split_once('=')).find(|kv| kv.0 == key).map(|kv| kv.1);
        match (request.method(), path) {
            (Method::Get, "/") => return reply(request, 200, "text/html; charset=utf-8", PAGE.to_string()),
            (Method::Get | Method::Post, "/client") => {}
            _ => return reply(request, 404, "text/plain", String::new()),
        }
        let from = request.remote_addr().map(std::net::SocketAddr::ip);
        if let Err(code) = self.check_pin(from, arg("pin").unwrap_or_default()) {
            return reply(request, code, "text/plain", String::new());
        }
        let Some(id) = arg("id") else {
            let id = net::random_hex(8);
            let client = Client { queue: VecDeque::new(), last: 0, hold: None, seen: Instant::now() };
            self.clients.insert(id.clone(), client);
            let name = from.map_or_else(|| "Guest".to_string(), |ip| ip.to_string());
            let _ = self.hub.send(In::Join { peer: peer(&id), name });
            return reply_json(request, 200, &json!({"id": id, "next": 0, "items": []}));
        };
        let Some(client) = self.clients.get_mut(id) else {
            // Forgotten (it slept, or this app restarted): the remote starts over.
            return reply(request, 410, "text/plain", String::new());
        };
        client.seen = Instant::now();
        if *request.method() == Method::Post {
            let mut body = String::new();
            let read = std::io::Read::read_to_string(&mut std::io::Read::take(request.as_reader(), 1 << 16), &mut body);
            let items = serde_json::from_str::<Value>(&body).ok().and_then(|v| v.get("items").cloned());
            let (Ok(_), Some(Value::Array(items))) = (read, items) else {
                return reply(request, 400, "text/plain", String::new());
            };
            for text in items.iter().take(64).filter_map(Value::as_str) {
                let _ = self.hub.send(In::Msg { peer: peer(id), path: Path::Mailbox, text: text.to_string() });
            }
            return reply(request, 204, "text/plain", String::new());
        }
        let after = arg("after").and_then(|a| a.parse::<u64>().ok()).unwrap_or(0);
        client.queue.retain(|(n, _)| *n > after);
        // One GET waits at a time: a second one releases the first.
        if let Some((old, _)) = client.hold.replace((request, Instant::now())) {
            reply_json(old, 200, &json!({"next": after, "items": []}));
        }
        Self::deliver(client);
    }

    /// Answers the waiting GET with what is queued.
    fn deliver(client: &mut Client) {
        if client.queue.is_empty() {
            return;
        }
        if let Some((request, _)) = client.hold.take() {
            let items: Vec<&str> = client.queue.iter().map(|(_, text)| text.as_str()).collect();
            reply_json(request, 200, &json!({"next": client.last, "items": items}));
        }
    }

    fn send(&mut self, id: &str, text: String) {
        let Some(client) = self.clients.get_mut(id) else { return };
        if client.queue.len() >= QUEUE {
            self.drop_client(id);
            return;
        }
        client.last += 1;
        client.queue.push_back((client.last, text));
        Self::deliver(client);
    }

    fn drop_client(&mut self, id: &str) {
        if self.clients.remove(id).is_some() {
            let _ = self.hub.send(In::Leave { peer: peer(id) });
        }
    }

    fn expire(&mut self) {
        for client in self.clients.values_mut() {
            if client.hold.as_ref().is_some_and(|(_, since)| since.elapsed() > HOLD)
                && let Some((request, _)) = client.hold.take()
            {
                client.seen = Instant::now();
                reply_json(request, 200, &json!({"next": client.last, "items": []}));
            }
        }
        let gone: Vec<String> = self
            .clients
            .iter()
            .filter(|(_, c)| c.hold.is_none() && c.seen.elapsed() > GONE)
            .map(|(id, _)| id.clone())
            .collect();
        for id in gone {
            self.drop_client(&id);
        }
        self.wrong.retain(|_, (_, since)| since.elapsed() < Duration::from_secs(60));
    }

    /// `Err` is the status to answer: 403 wrong PIN, 429 too many tries.
    fn check_pin(&mut self, from: Option<IpAddr>, pin: &str) -> Result<(), u16> {
        let tries = from.and_then(|ip| self.wrong.get(&ip)).map_or(0, |w| w.0);
        if tries >= TRIES {
            return Err(429);
        }
        if net::same(pin, &self.pin) {
            return Ok(());
        }
        if let Some(ip) = from {
            self.wrong.entry(ip).or_insert((0, Instant::now())).0 += 1;
        }
        Err(403)
    }
}
