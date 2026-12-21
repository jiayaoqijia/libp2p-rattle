// identify: what nodes say of themselves on a stream of their own, right after they have
// connected.

use p2p_address::{Multiaddr, PublicKey};
use p2p_wire::{Field, next_field, put_bytes};

/// The names of the protocol in which a node is asked, and of the one in which it tells
/// what has changed.
pub const IDENTIFY: &[u8] = b"/ipfs/id/1.0.0";
pub const IDENTIFY_PUSH: &[u8] = b"/ipfs/id/push/1.0.0";

/// The most bytes of a message. The other clients take between 4 and 64 KiB.
pub const LARGEST_INFO: usize = 65536;

/// The most addresses and protocols that are kept, and the longest text.
const MOST: usize = 256;
const LONGEST: usize = 256;

/// What a node says of itself. None of it is signed, and any of it may be missing.
#[derive(Clone, Default)]
pub struct Info {
    pub key: Option<PublicKey>,
    /// Where it listens.
    pub addresses: Vec<Multiaddr>,
    pub protocols: Vec<Vec<u8>>,
    /// Where the one who asked seems to be.
    pub observed: Option<Multiaddr>,
    pub protocol_version: Vec<u8>,
    pub agent: Vec<u8>,
}

/// A copy of a text without what is too long.
fn short(text: &[u8]) -> Vec<u8> {
    match text.get(..LONGEST) {
        Some(start) => start.to_vec(),
        None => text.to_vec(),
    }
}

impl Info {
    /// The message, without a length before it.
    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(key) = &self.key {
            put_bytes(&mut out, 1, &key.message());
        }
        for address in &self.addresses {
            put_bytes(&mut out, 2, &address.to_bytes());
        }
        for protocol in &self.protocols {
            put_bytes(&mut out, 3, protocol);
        }
        if let Some(observed) = &self.observed {
            put_bytes(&mut out, 4, &observed.to_bytes());
        }
        put_bytes(&mut out, 5, &self.protocol_version);
        put_bytes(&mut out, 6, &self.agent);
        out
    }

    /// Reads a message. Keys and addresses of kinds that are unknown here are left out,
    /// since other nodes may well have them.
    pub fn read(message: &[u8]) -> Option<Info> {
        if message.len() > LARGEST_INFO {
            return None;
        }
        let mut info = Info::default();
        let mut rest = message;
        // No message has more fields than bytes.
        for _ in 0..message.len() {
            let Some((field, after)) = next_field(rest).ok()? else {
                break;
            };
            rest = after;
            match field {
                Field::Bytes(1, bytes) => info.key = PublicKey::from_message(bytes),
                Field::Bytes(2, bytes) => {
                    if let Some(address) = Multiaddr::from_bytes(bytes) {
                        if info.addresses.len() < MOST {
                            info.addresses.push(address);
                        }
                    }
                }
                Field::Bytes(3, bytes) => {
                    if info.protocols.len() < MOST {
                        info.protocols.push(short(bytes));
                    }
                }
                Field::Bytes(4, bytes) => info.observed = Multiaddr::from_bytes(bytes),
                Field::Bytes(5, bytes) => info.protocol_version = short(bytes),
                Field::Bytes(6, bytes) => info.agent = short(bytes),
                _ => {}
            }
        }
        Some(info)
    }
}
