//! The direct path: a WebRTC data channel between a remote that came in through Brontosound and
//! this computer, so its taps skip the internet when the two devices can reach each other.
//!
//! One thread owns everything: a UDP socket per network this computer is on, and a `str0m`
//! connection per remote. The offer and answer travel through Brontosound; nothing else does.
//! This computer offers its address on each network and, when a STUN server told it, the public
//! address its router gives it, for remotes on another network.

use super::hub::{In, Path, Peer};
use super::net;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use str0m::change::SdpOffer;
use str0m::channel::ChannelId;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, RtcConfig};

pub(super) struct Rtc {
    tx: Sender<Cmd>,
}

enum Cmd {
    Offer {
        peer: Peer,
        sdp: String,
    },
    Candidate {
        peer: Peer,
        text: String,
    },
    Send {
        peer: Peer,
        text: String,
    },
    Close {
        peer: Peer,
    },
    Stun(Vec<SocketAddr>),
    Stop,
    /// A datagram that came in on the socket bound to `local`.
    Packet {
        local: SocketAddr,
        from: SocketAddr,
        data: Vec<u8>,
    },
}

impl Rtc {
    /// `port`: the UDP port to use on every network when it is free.
    pub fn start(port: u16, hub: Sender<In>) -> Rtc {
        static CRYPTO: std::sync::Once = std::sync::Once::new();
        CRYPTO.call_once(|| str0m::crypto::from_feature_flags().install_process_default());
        let (tx, rx) = channel();
        let mut run = Run {
            port,
            hub,
            tx: tx.clone(),
            sockets: HashMap::new(),
            public: HashMap::new(),
            stun: Vec::new(),
            remotes: Vec::new(),
            looked: None,
            asked: None,
        };
        if let Err(e) = std::thread::Builder::new().name("share-rtc".into()).spawn(move || run.run(&rx)) {
            log::warn!("sharing: {e}");
        }
        Rtc { tx }
    }

    pub fn offer(&self, peer: &Peer, sdp: &str) {
        let _ = self.tx.send(Cmd::Offer { peer: peer.clone(), sdp: sdp.to_string() });
    }

    /// An address the remote can be reached at, as its browser words it.
    pub fn candidate(&self, peer: &Peer, text: &str) {
        let _ = self.tx.send(Cmd::Candidate { peer: peer.clone(), text: text.to_string() });
    }

    pub fn send(&self, peer: &Peer, text: &str) {
        let _ = self.tx.send(Cmd::Send { peer: peer.clone(), text: text.to_string() });
    }

    pub fn close(&self, peer: &Peer) {
        let _ = self.tx.send(Cmd::Close { peer: peer.clone() });
    }

    /// STUN servers as `stun:host:port`. Names are looked up here, off the share thread.
    pub fn stun(&self, servers: &[String]) {
        let tx = self.tx.clone();
        let servers = servers.to_vec();
        let lookup = move || {
            let found = servers
                .iter()
                .filter_map(|s| s.strip_prefix("stun:"))
                .filter_map(|host| host.to_socket_addrs().ok())
                .flatten()
                .filter(SocketAddr::is_ipv4)
                .collect();
            let _ = tx.send(Cmd::Stun(found));
        };
        if let Err(e) = std::thread::Builder::new().name("share-stun".into()).spawn(lookup) {
            log::warn!("sharing: {e}");
        }
    }
}

impl Drop for Rtc {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
    }
}

/// A socket on one network, read by its own thread until `open` clears.
struct Socket {
    socket: Arc<UdpSocket>,
    local: SocketAddr,
    open: Arc<AtomicBool>,
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.open.store(false, Ordering::Relaxed);
    }
}

struct Remote {
    peer: Peer,
    rtc: str0m::Rtc,
    channel: Option<ChannelId>,
}

struct Run {
    port: u16,
    hub: Sender<In>,
    /// For the socket threads.
    tx: Sender<Cmd>,
    sockets: HashMap<Ipv4Addr, Socket>,
    /// Local address → the public one the router maps it to.
    public: HashMap<SocketAddr, SocketAddr>,
    stun: Vec<SocketAddr>,
    remotes: Vec<Remote>,
    /// When the networks were last looked at, and STUN last asked.
    looked: Option<Instant>,
    asked: Option<Instant>,
}

impl Run {
    fn run(&mut self, rx: &Receiver<Cmd>) {
        loop {
            self.networks();
            self.ask_stun();
            let wake = self.drive().unwrap_or_else(|| Instant::now() + Duration::from_secs(1));
            match rx.recv_timeout(wake.saturating_duration_since(Instant::now())) {
                Ok(Cmd::Stop) => return,
                Ok(cmd) => self.handle(cmd),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Opens a socket on each network this computer is on and closes those of networks it left.
    fn networks(&mut self) {
        if self.looked.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        self.looked = Some(Instant::now());
        let now = net::addresses();
        self.sockets.retain(|ip, _| now.contains(ip));
        self.public.retain(|local, _| matches!(local.ip(), IpAddr::V4(ip) if now.contains(&ip)));
        for ip in now {
            if self.sockets.contains_key(&ip) {
                continue;
            }
            let Ok(socket) = UdpSocket::bind((ip, self.port)).or_else(|_| UdpSocket::bind((ip, 0))) else { continue };
            let Ok(local) = socket.local_addr() else { continue };
            // The reader wakes once a second to see whether it should stop.
            if socket.set_read_timeout(Some(Duration::from_secs(1))).is_err() {
                continue;
            }
            let socket = Arc::new(socket);
            let open = Arc::new(AtomicBool::new(true));
            let (reader, tx, on) = (Arc::clone(&socket), self.tx.clone(), Arc::clone(&open));
            let read = move || {
                let mut buf = vec![0u8; 2000];
                while on.load(Ordering::Relaxed) {
                    if let Ok((n, from)) = reader.recv_from(&mut buf) {
                        let data = buf.get(..n).unwrap_or_default().to_vec();
                        if tx.send(Cmd::Packet { local, from, data }).is_err() {
                            return;
                        }
                    }
                }
            };
            if std::thread::Builder::new().name("share-udp".into()).spawn(read).is_ok() {
                self.sockets.insert(ip, Socket { socket, local, open });
                self.asked = None;
            }
        }
    }

    /// Asks the STUN servers which public address each socket has. Asking again also keeps the
    /// router's mapping alive.
    fn ask_stun(&mut self) {
        if self.stun.is_empty() || self.asked.is_some_and(|t| t.elapsed() < Duration::from_secs(15)) {
            return;
        }
        self.asked = Some(Instant::now());
        // A STUN binding request: type 1, no attributes, the magic cookie, a random id.
        let mut request = vec![0, 1, 0, 0, 0x21, 0x12, 0xA4, 0x42];
        request.extend(net::random_hex(6).bytes());
        for s in self.sockets.values() {
            for server in self.stun.iter().take(2) {
                let _ = s.socket.send_to(&request, server);
            }
        }
    }

    /// Reads the public address out of a STUN answer (XOR-MAPPED-ADDRESS, IPv4).
    fn stun_answer(data: &[u8]) -> Option<SocketAddr> {
        if data.get(..2)? != [1, 1] || data.get(4..8)? != [0x21, 0x12, 0xA4, 0x42] {
            return None;
        }
        let mut rest = data.get(20..)?;
        while let (Some(kind), Some(len)) = (rest.get(..2), rest.get(2..4)) {
            let len = usize::from(u16::from_be_bytes([len[0], len[1]]));
            let value = rest.get(4..4 + len)?;
            if kind == [0, 0x20] && value.get(1) == Some(&1) {
                let port = u16::from_be_bytes([*value.get(2)? ^ 0x21, *value.get(3)? ^ 0x12]);
                let ip = Ipv4Addr::new(
                    *value.get(4)? ^ 0x21,
                    *value.get(5)? ^ 0x12,
                    *value.get(6)? ^ 0xA4,
                    *value.get(7)? ^ 0x42,
                );
                return Some(SocketAddr::from((ip, port)));
            }
            rest = rest.get(4 + len.div_ceil(4) * 4..)?;
        }
        None
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Offer { peer, sdp } => self.offer(peer, &sdp),
            Cmd::Candidate { peer, text } => {
                // Browsers hide their local address behind a `.local` name, which does not parse:
                // those remotes are found when their first packet arrives.
                if let (Some(r), Ok(c)) = (self.remote(&peer), Candidate::from_sdp_string(&text)) {
                    r.rtc.add_remote_candidate(c);
                }
            }
            Cmd::Send { peer, text } => {
                if let Some(r) = self.remote(&peer)
                    && let Some(mut channel) = r.channel.and_then(|id| r.rtc.channel(id))
                {
                    // Not accepted means its buffer is full: the remote is not reading. It falls
                    // back to Brontosound by itself.
                    let _ = channel.write(false, text.as_bytes());
                }
            }
            Cmd::Close { peer } => self.remotes.retain(|r| r.peer != peer),
            Cmd::Stun(servers) => (self.stun, self.asked) = (servers, None),
            Cmd::Stop => {}
            Cmd::Packet { local, from, data } => {
                if self.stun.contains(&from) {
                    if let Some(public) = Self::stun_answer(&data) {
                        self.public.insert(local, public);
                    }
                    return;
                }
                let Ok(receive) = Receive::new(Protocol::Udp, from, local, &data) else { return };
                let input = Input::Receive(Instant::now(), receive);
                if let Some(r) = self.remotes.iter_mut().find(|r| r.rtc.accepts(&input)) {
                    let _ = r.rtc.handle_input(input);
                }
            }
        }
    }

    fn remote(&mut self, peer: &Peer) -> Option<&mut Remote> {
        self.remotes.iter_mut().find(|r| r.peer == *peer)
    }

    /// Answers a remote's offer, naming every address it could reach this computer at.
    fn offer(&mut self, peer: Peer, sdp: &str) {
        self.remotes.retain(|r| r.peer != peer);
        let Ok(offer) = SdpOffer::from_sdp_string(sdp) else { return };
        let mut rtc = RtcConfig::new().build(Instant::now());
        for s in self.sockets.values() {
            if let Ok(c) = Candidate::host(s.local, "udp") {
                rtc.add_local_candidate(c);
            }
            if let Some(public) = self.public.get(&s.local).filter(|p| p.ip() != s.local.ip())
                && let Ok(c) = Candidate::server_reflexive(*public, s.local, "udp")
            {
                rtc.add_local_candidate(c);
            }
        }
        let Ok(answer) = rtc.sdp_api().accept_offer(offer) else { return };
        let _ = self.hub.send(In::Answer { peer: peer.clone(), sdp: answer.to_sdp_string() });
        self.remotes.push(Remote { peer, rtc, channel: None });
    }

    /// Lets every connection send what it has to and report what happened. Returns when the
    /// first of them wants to be woken.
    fn drive(&mut self) -> Option<Instant> {
        let mut wake: Option<Instant> = None;
        let now = Instant::now();
        for r in &mut self.remotes {
            let _ = r.rtc.handle_input(Input::Timeout(now));
            loop {
                match r.rtc.poll_output() {
                    Ok(Output::Timeout(t)) => {
                        wake = Some(wake.map_or(t, |w| w.min(t)));
                        break;
                    }
                    Ok(Output::Transmit(t)) => {
                        if let IpAddr::V4(ip) = t.source.ip()
                            && let Some(s) = self.sockets.get(&ip)
                        {
                            let _ = s.socket.send_to(&t.contents, t.destination);
                        }
                    }
                    Ok(Output::Event(Event::ChannelOpen(id, _))) => {
                        r.channel = Some(id);
                        let _ = self.hub.send(In::Direct { peer: r.peer.clone(), open: true });
                    }
                    Ok(Output::Event(Event::ChannelData(data))) => {
                        if let Ok(text) = String::from_utf8(data.data) {
                            let _ = self.hub.send(In::Msg { peer: r.peer.clone(), path: Path::Direct, text });
                        }
                    }
                    Ok(Output::Event(
                        Event::ChannelClose(_) | Event::IceConnectionStateChange(IceConnectionState::Disconnected),
                    )) => r.rtc.disconnect(),
                    Ok(Output::Event(_)) => {}
                    Err(_) => {
                        r.rtc.disconnect();
                        break;
                    }
                }
            }
        }
        let hub = &self.hub;
        self.remotes.retain(|r| {
            if !r.rtc.is_alive() {
                let _ = hub.send(In::Direct { peer: r.peer.clone(), open: false });
            }
            r.rtc.is_alive()
        });
        wake
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_stun_answer_gives_the_public_address() {
        // Binding success, XOR-MAPPED-ADDRESS 192.0.2.1:32853 (RFC 5769, 2.2).
        let mut answer = vec![1, 1, 0, 12, 0x21, 0x12, 0xA4, 0x42];
        answer.extend([0u8; 12]);
        answer.extend([0, 0x20, 0, 8, 0, 1, 0xA1, 0x47, 0xE1, 0x12, 0xA6, 0x43]);
        assert_eq!(super::Run::stun_answer(&answer), "192.0.2.1:32853".parse().ok());
        assert_eq!(super::Run::stun_answer(&answer[..20]), None);
        assert_eq!(super::Run::stun_answer(b"not stun"), None);
    }
}
