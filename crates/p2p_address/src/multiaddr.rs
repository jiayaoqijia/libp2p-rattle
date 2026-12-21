// Multiaddresses: the parts of an address one after the other, each after the number of
// its protocol, such as `/ip4/10.0.0.1/tcp/9000/p2p/16Uiu2..`.

use crate::peer::PeerId;
use p2p_wire::{Framed, put_framed, put_varint, read_framed, read_varint};

/// One part of an address.
#[derive(Clone, PartialEq, Eq)]
pub enum Part {
    Ip4([u8; 4]),
    Ip6([u8; 16]),
    Tcp(u16),
    Udp(u16),
    /// A name for both kinds of IP addresses, for one of them, or for whole addresses.
    Dns(Vec<u8>),
    Dns4(Vec<u8>),
    Dns6(Vec<u8>),
    DnsAddr(Vec<u8>),
    Peer(PeerId),
    QuicV1,
    /// Another protocol without a value.
    Bare(Bare),
}

/// Protocols without a value that this library doesn't speak, but may see.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Bare {
    Quic,
    Ws,
    Wss,
    Tls,
    Circuit,
    WebTransport,
    WebRtcDirect,
}

impl Bare {
    fn code(self) -> u64 {
        match self {
            Bare::Quic => 460,
            Bare::Ws => 477,
            Bare::Wss => 478,
            Bare::Tls => 448,
            Bare::Circuit => 290,
            Bare::WebTransport => 465,
            Bare::WebRtcDirect => 280,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Bare::Quic => "quic",
            Bare::Ws => "ws",
            Bare::Wss => "wss",
            Bare::Tls => "tls",
            Bare::Circuit => "p2p-circuit",
            Bare::WebTransport => "webtransport",
            Bare::WebRtcDirect => "webrtc-direct",
        }
    }
}

const BARE: [Bare; 7] = [
    Bare::Quic,
    Bare::Ws,
    Bare::Wss,
    Bare::Tls,
    Bare::Circuit,
    Bare::WebTransport,
    Bare::WebRtcDirect,
];

/// An address, which is a list of parts.
#[derive(Clone, PartialEq, Eq)]
pub struct Multiaddr {
    pub parts: Vec<Part>,
}

/// The most parts of an address, and the longest name in it.
const MOST_PARTS: usize = 16;
const LONGEST_NAME: usize = 253;

/// Takes a value with its length before it.
fn sized(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    match read_framed(bytes, LONGEST_NAME) {
        Framed::Message(value, rest) => Some((value, rest)),
        _ => None,
    }
}

/// Takes a name, which may only have letters that are safe to print.
fn named(bytes: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let (name, rest) = sized(bytes)?;
    if is_name(name) {
        Some((name.to_vec(), rest))
    } else {
        None
    }
}

fn is_name(name: &[u8]) -> bool {
    for letter in name {
        if !(letter.is_ascii_alphanumeric() || matches!(*letter, b'-' | b'.' | b'_')) {
            return false;
        }
    }
    !name.is_empty() && name.len() <= LONGEST_NAME
}

fn read_part(bytes: &[u8]) -> Option<(Part, &[u8])> {
    let (code, size) = read_varint(bytes).ok()??;
    let rest = bytes.get(size..)?;
    match code {
        4 => {
            let (ip, rest) = rest.split_first_chunk::<4>()?;
            Some((Part::Ip4(*ip), rest))
        }
        41 => {
            let (ip, rest) = rest.split_first_chunk::<16>()?;
            Some((Part::Ip6(*ip), rest))
        }
        6 => {
            let (port, rest) = rest.split_first_chunk::<2>()?;
            Some((Part::Tcp(u16::from_be_bytes(*port)), rest))
        }
        273 => {
            let (port, rest) = rest.split_first_chunk::<2>()?;
            Some((Part::Udp(u16::from_be_bytes(*port)), rest))
        }
        53 => {
            let (name, rest) = named(rest)?;
            Some((Part::Dns(name), rest))
        }
        54 => {
            let (name, rest) = named(rest)?;
            Some((Part::Dns4(name), rest))
        }
        55 => {
            let (name, rest) = named(rest)?;
            Some((Part::Dns6(name), rest))
        }
        56 => {
            let (name, rest) = named(rest)?;
            Some((Part::DnsAddr(name), rest))
        }
        421 => {
            let (id, rest) = sized(rest)?;
            Some((Part::Peer(PeerId::from_bytes(id)?), rest))
        }
        461 => Some((Part::QuicV1, rest)),
        _ => {
            for bare in BARE {
                if bare.code() == code {
                    return Some((Part::Bare(bare), rest));
                }
            }
            // How long its value is can't be known.
            None
        }
    }
}

fn put_port(out: &mut Vec<u8>, code: u64, port: u16) {
    put_varint(out, code);
    out.extend_from_slice(&port.to_be_bytes());
}

fn put_name(out: &mut Vec<u8>, code: u64, name: &[u8]) {
    put_varint(out, code);
    put_framed(out, name);
}

/// Reads a decimal number without needless zeros.
fn number(text: &str, most: u32) -> Option<u32> {
    let mut value = 0u32;
    if text.is_empty() || text.len() > 5 || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    for letter in text.as_bytes() {
        if !letter.is_ascii_digit() {
            return None;
        }
        let digit = letter.wrapping_sub(b'0') as u32;
        value = value.saturating_mul(10).saturating_add(digit);
    }
    if value > most { None } else { Some(value) }
}

fn put_decimal(out: &mut String, value: u32) {
    let mut left = value;
    let mut digits = Vec::new();
    while left >= 10 {
        digits.push((left % 10) as u8);
        left /= 10;
    }
    digits.push(left as u8);
    for digit in digits.iter().rev() {
        out.push(b'0'.wrapping_add(*digit) as char);
    }
}

fn put_hex(out: &mut String, value: u16) {
    let mut started = false;
    for shift in [12u32, 8, 4, 0] {
        let digit = (value.checked_shr(shift).unwrap_or(0) & 15) as u8;
        started |= digit != 0 || shift == 0;
        if started {
            let letter = if digit < 10 { b'0' } else { b'a' - 10 };
            out.push(letter.wrapping_add(digit) as char);
        }
    }
}

fn read_ip4(text: &str) -> Option<[u8; 4]> {
    let mut out = Vec::new();
    for piece in text.split('.') {
        out.push(number(piece, 255)? as u8);
    }
    if out.len() == 4 {
        Some(*out.first_chunk::<4>()?)
    } else {
        None
    }
}

fn read_group(text: &str) -> Option<u16> {
    let mut value = 0u16;
    if text.is_empty() || text.len() > 4 {
        return None;
    }
    for letter in text.as_bytes() {
        let digit = match *letter {
            b'0'..=b'9' => letter.wrapping_sub(b'0'),
            b'a'..=b'f' => letter.wrapping_sub(b'a').wrapping_add(10),
            b'A'..=b'F' => letter.wrapping_sub(b'A').wrapping_add(10),
            _ => return None,
        };
        value = value << 4 | digit as u16;
    }
    Some(value)
}

/// Reads groups between colons, into bytes.
fn read_groups(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    if text.is_empty() {
        return Some(out);
    }
    for group in text.split(':') {
        out.extend_from_slice(&read_group(group)?.to_be_bytes());
    }
    Some(out)
}

fn read_ip6(text: &str) -> Option<[u8; 16]> {
    let mut out = [0; 16];
    let (start, end) = match text.split_once("::") {
        Some((start, end)) => (read_groups(start)?, read_groups(end)?),
        None => (read_groups(text)?, Vec::new()),
    };
    let size = start.len().saturating_add(end.len());
    let is_short = text.contains("::");
    if size > 16 || (size == 16) == is_short {
        return None;
    }
    for (place, byte) in out.iter_mut().zip(&start) {
        *place = *byte;
    }
    for (place, byte) in out.iter_mut().rev().zip(end.iter().rev()) {
        *place = *byte;
    }
    Some(out)
}

/// Writes an address as RFC 5952 says: `::` stands for the first of the longest runs of
/// zeros.
fn put_ip6(out: &mut String, ip: &[u8; 16]) {
    let mut groups = Vec::new();
    for pair in ip.chunks(2) {
        if let [high, low] = pair {
            groups.push((*high as u16) << 8 | *low as u16);
        }
    }
    let mut best = 0usize;
    let mut best_end = 0usize;
    let mut run = 0usize;
    let mut at = 0usize;
    for group in &groups {
        at = at.saturating_add(1);
        run = if *group == 0 {
            run.saturating_add(1)
        } else {
            0
        };
        if run > best && run > 1 {
            best = run;
            best_end = at;
        }
    }
    let best_start = best_end.saturating_sub(best);
    let mut at = 0usize;
    for group in &groups {
        if best > 0 && at >= best_start && at < best_end {
            if at == best_start {
                out.push_str("::");
            }
        } else {
            if at != 0 && at != best_end {
                out.push(':');
            }
            put_hex(out, *group);
        }
        at = at.saturating_add(1);
    }
}

impl Multiaddr {
    pub fn from_bytes(bytes: &[u8]) -> Option<Multiaddr> {
        let mut parts = Vec::new();
        let mut rest = bytes;
        while !rest.is_empty() {
            let (part, after) = read_part(rest)?;
            if after.len() >= rest.len() || parts.len() >= MOST_PARTS {
                return None;
            }
            parts.push(part);
            rest = after;
        }
        Some(Multiaddr { parts })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for part in &self.parts {
            match part {
                Part::Ip4(ip) => {
                    put_varint(&mut out, 4);
                    out.extend_from_slice(ip);
                }
                Part::Ip6(ip) => {
                    put_varint(&mut out, 41);
                    out.extend_from_slice(ip);
                }
                Part::Tcp(port) => put_port(&mut out, 6, *port),
                Part::Udp(port) => put_port(&mut out, 273, *port),
                Part::Dns(name) => put_name(&mut out, 53, name),
                Part::Dns4(name) => put_name(&mut out, 54, name),
                Part::Dns6(name) => put_name(&mut out, 55, name),
                Part::DnsAddr(name) => put_name(&mut out, 56, name),
                Part::Peer(id) => put_name(&mut out, 421, id.as_bytes()),
                Part::QuicV1 => put_varint(&mut out, 461),
                Part::Bare(bare) => put_varint(&mut out, bare.code()),
            }
        }
        out
    }

    /// Reads an address such as `/ip4/10.0.0.1/tcp/9000`.
    pub fn from_text(text: &str) -> Option<Multiaddr> {
        let mut parts = Vec::new();
        // The protocol whose value comes next.
        let mut waits: Option<&str> = None;
        for word in text.strip_prefix('/')?.split('/') {
            if parts.len() >= MOST_PARTS {
                return None;
            }
            let Some(kind) = waits else {
                match word {
                    "quic-v1" => parts.push(Part::QuicV1),
                    "ip4" | "ip6" | "tcp" | "udp" | "dns" | "dns4" | "dns6" | "dnsaddr" | "p2p"
                    | "ipfs" => waits = Some(word),
                    _ => {
                        let mut found = None;
                        for bare in BARE {
                            if bare.name() == word {
                                found = Some(bare);
                            }
                        }
                        parts.push(Part::Bare(found?));
                    }
                }
                continue;
            };
            waits = None;
            parts.push(match kind {
                "ip4" => Part::Ip4(read_ip4(word)?),
                "ip6" => Part::Ip6(read_ip6(word)?),
                "tcp" => Part::Tcp(number(word, 65535)? as u16),
                "udp" => Part::Udp(number(word, 65535)? as u16),
                "p2p" | "ipfs" => Part::Peer(PeerId::from_text(word)?),
                _ => {
                    let name = word.as_bytes();
                    if !is_name(name) {
                        return None;
                    }
                    let name = name.to_vec();
                    match kind {
                        "dns" => Part::Dns(name),
                        "dns4" => Part::Dns4(name),
                        "dns6" => Part::Dns6(name),
                        _ => Part::DnsAddr(name),
                    }
                }
            });
        }
        if waits.is_some() {
            return None;
        }
        Some(Multiaddr { parts })
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Ip4(ip) => {
                    out.push_str("/ip4");
                    let mut mark = '/';
                    for byte in ip {
                        out.push(mark);
                        mark = '.';
                        put_decimal(&mut out, *byte as u32);
                    }
                }
                Part::Ip6(ip) => {
                    out.push_str("/ip6/");
                    put_ip6(&mut out, ip);
                }
                Part::Tcp(port) => {
                    out.push_str("/tcp/");
                    put_decimal(&mut out, *port as u32);
                }
                Part::Udp(port) => {
                    out.push_str("/udp/");
                    put_decimal(&mut out, *port as u32);
                }
                Part::Dns(name) => put_word(&mut out, "/dns/", name),
                Part::Dns4(name) => put_word(&mut out, "/dns4/", name),
                Part::Dns6(name) => put_word(&mut out, "/dns6/", name),
                Part::DnsAddr(name) => put_word(&mut out, "/dnsaddr/", name),
                Part::Peer(id) => {
                    out.push_str("/p2p/");
                    out.push_str(&id.text());
                }
                Part::QuicV1 => out.push_str("/quic-v1"),
                Part::Bare(bare) => {
                    out.push('/');
                    out.push_str(bare.name());
                }
            }
        }
        out
    }

    /// The peer at the end of the address, if it names one.
    pub fn peer(&self) -> Option<PeerId> {
        match self.parts.last() {
            Some(Part::Peer(id)) => Some(*id),
            _ => None,
        }
    }
}

fn put_word(out: &mut String, kind: &str, name: &[u8]) {
    out.push_str(kind);
    for letter in name {
        out.push(*letter as char);
    }
}
