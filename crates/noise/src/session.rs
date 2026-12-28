// libp2p's use of Noise: messages have two bytes of length before them, and the handshake
// carries the node's identity key with a signature of its static key.

use crate::pattern::{Cipher, Handshake};
use p2p_address::{PeerId, PublicKey, SecretKey};
use p2p_wire::{Field, next_field, put_bytes};

/// What comes before the static key in the text that is signed.
const PREFIX: &[u8] = b"noise-libp2p-static-key:";

/// The most bytes in a message, and in its text, which has 16 fewer because of the tag.
const LARGEST: usize = 65535;
const LARGEST_TEXT: usize = 65519;

/// Why a connection can't go on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoiseError {
    /// A message can't be decrypted, or isn't one.
    Message,
    /// The payload has no key of secp256k1, or its signature is wrong.
    Identity,
    /// The other side isn't who was dialed.
    Peer,
    /// This side's own keys can't be used, or a key has encrypted 2^64 messages.
    Own,
}

/// The random numbers of one handshake, each new and secret.
#[derive(Clone, Copy)]
pub struct Entropy {
    pub secret: [u8; 32],
    pub ephemeral: [u8; 32],
    pub mask: [u8; 32],
}

/// A handshake that isn't over.
pub struct Opening {
    handshake: Handshake,
    /// This side's payload, with its key and signature.
    payload: Vec<u8>,
    expected: Option<PeerId>,
    remote: Option<PublicKey>,
    input: Vec<u8>,
}

/// An open connection.
pub struct Session {
    sends: Cipher,
    receives: Cipher,
    remote: PublicKey,
    pub(crate) input: Vec<u8>,
}

/// Appends a message with its length, if it isn't too long.
fn put(out: &mut Vec<u8>, message: &[u8]) -> Result<(), NoiseError> {
    if message.len() > LARGEST {
        return Err(NoiseError::Own);
    }
    out.extend_from_slice(&(message.len() as u16).to_be_bytes());
    out.extend_from_slice(message);
    Ok(())
}

/// Takes the first message, if all of it is there.
fn take(input: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = input.split_first_chunk::<2>()?;
    rest.split_at_checked(u16::from_be_bytes(*length) as usize)
}

fn signed_text(public: &[u8; 32]) -> Vec<u8> {
    let mut text = PREFIX.to_vec();
    text.extend_from_slice(public);
    text
}

/// Reads the payload with the other side's identity, and checks it.
fn identify(payload: &[u8], public: &[u8; 32]) -> Option<PublicKey> {
    let mut key = None;
    let mut signature = None;
    let mut rest = payload;
    // No payload has more fields than bytes.
    for _ in 0..payload.len() {
        let Some((field, after)) = next_field(rest).ok()? else {
            break;
        };
        rest = after;
        match field {
            Field::Bytes(1, bytes) => key = Some(bytes),
            Field::Bytes(2, bytes) => signature = Some(bytes),
            // The extensions offer to choose a multiplexer early, which is optional.
            _ => {}
        }
    }
    let key = PublicKey::from_message(key?)?;
    if key.verifies(&signed_text(public), signature?) {
        Some(key)
    } else {
        None
    }
}

impl Opening {
    fn new(
        initiates: bool,
        identity: &SecretKey,
        expected: Option<PeerId>,
        entropy: &Entropy,
    ) -> Result<Opening, NoiseError> {
        let handshake = Handshake::new(initiates, &[], &entropy.secret, &entropy.ephemeral);
        let text = signed_text(&x25519::public_key(&entropy.secret));
        let Some(signature) = identity.sign(&text, &entropy.mask) else {
            return Err(NoiseError::Own);
        };
        let mut payload = Vec::new();
        put_bytes(&mut payload, 1, &identity.public().message());
        put_bytes(&mut payload, 2, &signature);
        Ok(Opening {
            handshake,
            payload,
            expected,
            remote: None,
            input: Vec::new(),
        })
    }

    /// Starts a handshake with a node that was dialed, whose id is checked if it is known.
    pub fn dial(
        identity: &SecretKey,
        expected: Option<PeerId>,
        entropy: &Entropy,
        out: &mut Vec<u8>,
    ) -> Result<Opening, NoiseError> {
        let mut opening = Opening::new(true, identity, expected, entropy)?;
        // Nothing is encrypted yet, so the first message says nothing.
        match opening.handshake.write(&[]) {
            Some(message) => put(out, &message)?,
            None => return Err(NoiseError::Own),
        }
        Ok(opening)
    }

    /// Waits for the handshake of a node that dialed.
    pub fn listen(identity: &SecretKey, entropy: &Entropy) -> Result<Opening, NoiseError> {
        Opening::new(false, identity, None, entropy)
    }

    /// Takes in bytes, and appends what to send to `out`. When the handshake is over it
    /// gives the session, which has already taken in the bytes after the handshake: call
    /// its `receive` once with nothing to get their text.
    pub fn receive(
        &mut self,
        bytes: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<Option<Session>, NoiseError> {
        let mut input = std::mem::take(&mut self.input);
        input.extend_from_slice(bytes);
        let mut rest = &input[..];
        // A handshake has three messages.
        for _ in 0..3 {
            if self.handshake.is_over() {
                break;
            }
            let Some((message, after)) = take(rest) else {
                break;
            };
            rest = after;
            let Some(payload) = self.handshake.read(message) else {
                return Err(NoiseError::Message);
            };
            // The first message has no static key yet, so what it says is not signed.
            if self.handshake.knows_static() {
                let Some(key) = identify(&payload, self.handshake.remote_static()) else {
                    return Err(NoiseError::Identity);
                };
                if let Some(expected) = &self.expected {
                    if key.peer_id() != *expected {
                        return Err(NoiseError::Peer);
                    }
                }
                self.remote = Some(key);
            }
            if self.handshake.is_our_turn() {
                match self.handshake.write(&self.payload) {
                    Some(message) => put(out, &message)?,
                    None => return Err(NoiseError::Message),
                }
            }
        }
        let rest = rest.to_vec();
        match (self.handshake.split(), self.remote) {
            (Some((sends, receives)), Some(remote)) => Ok(Some(Session {
                sends,
                receives,
                remote,
                input: rest,
            })),
            _ => {
                self.input = rest;
                Ok(None)
            }
        }
    }
}

impl Session {
    /// The key of the other side, which has proved that it owns it.
    pub fn remote(&self) -> &PublicKey {
        &self.remote
    }

    /// Encrypts bytes to send, and appends them to `out`.
    pub fn send(&mut self, bytes: &[u8], out: &mut Vec<u8>) -> Result<(), NoiseError> {
        for text in bytes.chunks(LARGEST_TEXT) {
            match self.sends.seal(&[], text) {
                Some(sealed) => put(out, &sealed)?,
                None => return Err(NoiseError::Own),
            }
        }
        Ok(())
    }

    /// Takes in bytes, and appends the text of all whole messages to `text`. An error is
    /// for good: the connection has to be closed.
    pub fn receive(&mut self, bytes: &[u8], text: &mut Vec<u8>) -> Result<(), NoiseError> {
        let mut input = std::mem::take(&mut self.input);
        input.extend_from_slice(bytes);
        let mut rest = &input[..];
        // Every message has two bytes of length.
        for _ in 0..input.len() {
            let Some((message, after)) = take(rest) else {
                break;
            };
            rest = after;
            match self.receives.open(&[], message) {
                Some(part) => text.extend_from_slice(&part),
                None => return Err(NoiseError::Message),
            }
        }
        // A long message comes in many parts, so it isn't moved for each of them.
        self.input = if rest.len() < input.len() {
            rest.to_vec()
        } else {
            input
        };
        Ok(())
    }
}
