//! Sharing the Live page: remotes (browsers on phones and tablets) show it and drive the
//! transport. How they reach this computer, and the messages: `docs/reference/share.md`.
//!
//! Nothing here may hold up the show: every network call runs on its own thread, and the app is
//! locked only to read the state and to run a command.

#[cfg(not(target_arch = "wasm32"))]
mod hub;
#[cfg(not(target_arch = "wasm32"))]
mod lan;
#[cfg(not(target_arch = "wasm32"))]
mod link;
#[cfg(not(target_arch = "wasm32"))]
mod net;
pub mod protocol;
#[cfg(not(target_arch = "wasm32"))]
mod rtc;

#[cfg(not(target_arch = "wasm32"))]
pub use hub::start;
#[cfg(not(target_arch = "wasm32"))]
pub use net::new_pin;

/// How sharing is going, for the UI. The share thread writes it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    /// Where the page is on this network: `http://192.168.1.20:7707`, one per network.
    pub lan: Vec<String>,
    /// Why the page is not on this network (the port is taken).
    pub lan_error: Option<String>,
    pub link: LinkState,
    pub remotes: Vec<Remote>,
    /// Set by the UI: be the band's Backline again after another one took over.
    pub take: bool,
    /// Linking to a Brontosound is waiting to be confirmed there. The UI sets and clears it.
    pub linking: Option<Linking>,
}

/// A link to a Brontosound being made: Backline opens `page()` in the browser, the musician
/// confirms there, signed in, and Backline fetches its token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linking {
    /// `https://band.example`
    pub url: String,
    /// Names this request; whoever has it gets the token, once.
    pub request: String,
}

impl Linking {
    /// For the server at `address`: `band.example`, or a whole URL.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(address: &str) -> Option<Linking> {
        let address = address.trim().trim_end_matches('/');
        let url = if address.contains("://") { address.to_string() } else { format!("https://{address}") };
        let host = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
        (!host.is_empty() && !host.contains(char::is_whitespace)).then(|| Linking { url, request: net::random_hex(16) })
    }

    /// The page where the musician confirms.
    pub fn page(&self) -> String {
        format!("{}/backline/link?request={}", self.url, self.request)
    }

    /// Shown here and on that page: the same on both means it is this Backline being linked.
    pub fn code(&self) -> String {
        let c = self.request.get(..6).unwrap_or_default().to_uppercase();
        format!("{}-{}", c.get(..3).unwrap_or_default(), c.get(3..).unwrap_or_default())
    }
}

/// The connection to the band's Brontosound.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LinkState {
    /// Not linked, or sharing is off.
    #[default]
    Off,
    Connecting,
    On,
    /// Unreachable; trying again. Remotes on this network are not affected.
    Retrying,
    /// Another Backline is the band's live one now.
    Taken,
    /// Brontosound does not know the token (any more).
    Refused,
}

/// A connected phone or tablet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    /// The band member's name, or "Guest".
    pub name: String,
    /// It talks to this computer directly; else through Brontosound.
    pub direct: bool,
    /// It opened the page on this network; else it came in through Brontosound.
    pub here: bool,
}

/// The remote: one page, served on this network and handed to Brontosound.
pub const PAGE: &str = include_str!("remote.html");

#[cfg(test)]
mod tests;
