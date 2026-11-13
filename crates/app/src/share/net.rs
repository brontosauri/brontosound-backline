//! Small things the share threads need: random ids, this computer's addresses.

use std::net::Ipv4Addr;

fn random(bytes: &mut [u8]) {
    if getrandom::fill(bytes).is_err() {
        // No system randomness: the hasher's per-process seed and the clock, better than nothing.
        use std::hash::{BuildHasher, Hasher};
        let seed = std::collections::hash_map::RandomState::new();
        for (i, b) in bytes.iter_mut().enumerate() {
            let mut h = seed.build_hasher();
            h.write_usize(i);
            h.write_u128(std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos()));
            *b = h.finish() as u8;
        }
    }
}

/// `bytes` random bytes as hex.
pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    random(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// Six digits, easy to say across a stage.
pub fn new_pin() -> String {
    loop {
        let mut b = [0u8; 4];
        random(&mut b);
        let n = u32::from_le_bytes(b);
        // Without the top sliver, every PIN is as likely as any other.
        if n < 4_294_000_000 {
            return format!("{:06}", n % 1_000_000);
        }
    }
}

/// This computer's addresses on the networks it is on.
pub fn addresses() -> Vec<Ipv4Addr> {
    let mut out: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_link_local() => Some(ip),
            _ => None,
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Whether two secrets are the same, in time that does not tell where they differ.
pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}
