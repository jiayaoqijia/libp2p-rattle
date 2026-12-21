// Peer ids: the hash of a node's public key, or the key itself if it is short, as those
// of secp256k1 are.

use crate::base58::{from_base32, from_base58, to_base58};
use p2p_sha256::sha256;

/// The most bytes that a peer id has: a key of at most 42 bytes, after two that say so.
const LONGEST: usize = 44;

/// The name of a node: a multihash of its public key's message.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PeerId {
    /// Those after `size` are zero.
    bytes: [u8; LONGEST],
    size: u8,
}

impl PeerId {
    /// Takes a multihash, if it is one that names a peer: SHA-256, or the key itself.
    pub fn from_bytes(bytes: &[u8]) -> Option<PeerId> {
        let (kind, length) = match bytes {
            [kind, length, ..] => (*kind, *length),
            _ => return None,
        };
        if length as usize != bytes.len().saturating_sub(2) {
            return None;
        }
        if !(kind == 0x12 && length == 32 || kind == 0 && length > 0 && length <= 42) {
            return None;
        }
        Some(PeerId::filled(bytes))
    }

    /// The id of who has a key, which is given as its message (see `keys`).
    pub fn of_key(message: &[u8]) -> PeerId {
        let mut bytes = Vec::new();
        if message.len() <= 42 {
            bytes.push(0);
            bytes.push(message.len() as u8);
            bytes.extend_from_slice(message);
        } else {
            bytes.push(0x12);
            bytes.push(32);
            bytes.extend_from_slice(&sha256(message));
        }
        PeerId::filled(&bytes)
    }

    fn filled(from: &[u8]) -> PeerId {
        let mut bytes = [0; LONGEST];
        for (place, byte) in bytes.iter_mut().zip(from) {
            *place = *byte;
        }
        PeerId {
            bytes,
            size: from.len().min(LONGEST) as u8,
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        match self.bytes.get(..self.size as usize) {
            Some(bytes) => bytes,
            None => &self.bytes,
        }
    }

    /// The id in base 58, such as `16Uiu2..`.
    pub fn text(&self) -> String {
        to_base58(self.as_bytes())
    }

    /// Reads an id in base 58, or as a CID in base 32.
    pub fn from_text(text: &str) -> Option<PeerId> {
        let text = text.as_bytes();
        match text.split_first() {
            Some((b'b', digits)) => {
                // Version 1, and the code of a libp2p key.
                let bytes = from_base32(digits)?;
                PeerId::from_bytes(bytes.strip_prefix(&[1, 0x72])?)
            }
            Some((b'1', _)) | Some((b'Q', _)) => PeerId::from_bytes(&from_base58(text)?),
            _ => None,
        }
    }
}
