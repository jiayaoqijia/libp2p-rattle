// The Noise protocol framework's `Noise_XX_25519_ChaChaPoly_SHA256`:
//
//     -> e
//     <- e, ee, s, es
//     -> s, se
//
// The names are those of the framework's section 5: `ck` is the chaining key, `h` the hash
// of all that was said, and `k` the key for what is encrypted.

use chacha20_poly1305::{ChaCha20_Poly1305_open, ChaCha20_Poly1305_seal};
use p2p_sha256::{hmac_sha256, sha256};
use x25519::{agree, public_key};

/// It has 32 bytes, so it is the first hash as it is.
const NAME: &[u8; 32] = b"Noise_XX_25519_ChaChaPoly_SHA256";

/// How many bytes a tag takes.
pub const TAG: usize = 16;

/// A key with the number of the next message, which is never used twice.
pub struct Cipher {
    key: [u8; 32],
    next: u64,
}

impl Cipher {
    pub fn new(key: &[u8; 32]) -> Cipher {
        Cipher { key: *key, next: 0 }
    }

    /// The nonce of the next message. The largest one is reserved.
    fn nonce(&mut self) -> Option<[u8; 12]> {
        let number = self.next;
        self.next = number.checked_add(1)?;
        let n = number.to_le_bytes();
        Some([0, 0, 0, 0, n[0], n[1], n[2], n[3], n[4], n[5], n[6], n[7]])
    }

    /// Encrypts a text, and appends the tag.
    pub fn seal(&mut self, aad: &[u8], text: &[u8]) -> Option<Vec<u8>> {
        let nonce = self.nonce()?;
        let mut sealed = text.to_vec();
        let tag = ChaCha20_Poly1305_seal(&self.key, &nonce, aad, &mut sealed).ok()?;
        sealed.extend_from_slice(&tag);
        Some(sealed)
    }

    /// Decrypts a text that has its tag at the end.
    pub fn open(&mut self, aad: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
        let size = sealed.len().checked_sub(TAG)?;
        let (text, tag) = sealed.split_at_checked(size)?;
        let nonce = self.nonce()?;
        let mut text = text.to_vec();
        let tag = tag.first_chunk::<TAG>()?;
        ChaCha20_Poly1305_open(&self.key, &nonce, aad, &mut text, tag).ok()?;
        Some(text)
    }
}

/// HKDF with two outputs.
fn hkdf(ck: &[u8; 32], input: &[u8]) -> ([u8; 32], [u8; 32]) {
    let secret = hmac_sha256(ck, input);
    let first = hmac_sha256(&secret, &[1]);
    let mut text = first.to_vec();
    text.push(2);
    let second = hmac_sha256(&secret, &text);
    (first, second)
}

/// Where a handshake is, and all that it knows.
pub struct Handshake {
    initiates: bool,
    /// How many messages were sent or received.
    messages: u8,
    ck: [u8; 32],
    h: [u8; 32],
    cipher: Option<Cipher>,
    secret: [u8; 32],
    ephemeral: [u8; 32],
    /// The other side's keys, once they are known.
    remote_ephemeral: [u8; 32],
    remote_static: [u8; 32],
}

impl Handshake {
    /// Both sides must have the same prologue. `secret` is the static key, and `ephemeral`
    /// must be new for each handshake.
    pub fn new(
        initiates: bool,
        prologue: &[u8],
        secret: &[u8; 32],
        ephemeral: &[u8; 32],
    ) -> Handshake {
        let mut handshake = Handshake {
            initiates,
            messages: 0,
            ck: *NAME,
            h: *NAME,
            cipher: None,
            secret: *secret,
            ephemeral: *ephemeral,
            remote_ephemeral: [0; 32],
            remote_static: [0; 32],
        };
        handshake.mix_hash(prologue);
        handshake
    }

    fn mix_hash(&mut self, data: &[u8]) {
        let mut text = self.h.to_vec();
        text.extend_from_slice(data);
        self.h = sha256(&text);
    }

    /// Mixes in the secret that two keys agree on. It fails for a point of small order.
    fn mix_key(&mut self, secret: &[u8; 32], public: &[u8; 32]) -> Option<()> {
        let shared = agree(secret, public)?;
        let (ck, key) = hkdf(&self.ck, &shared);
        self.ck = ck;
        self.cipher = Some(Cipher::new(&key));
        Some(())
    }

    fn put(&mut self, out: &mut Vec<u8>, text: &[u8]) -> Option<()> {
        let sealed = match &mut self.cipher {
            Some(cipher) => cipher.seal(&self.h, text)?,
            None => text.to_vec(),
        };
        self.mix_hash(&sealed);
        out.extend_from_slice(&sealed);
        Some(())
    }

    fn take(&mut self, sealed: &[u8]) -> Option<Vec<u8>> {
        let text = match &mut self.cipher {
            Some(cipher) => cipher.open(&self.h, sealed)?,
            None => sealed.to_vec(),
        };
        self.mix_hash(sealed);
        Some(text)
    }

    /// Whether the next message is this side's.
    pub fn is_our_turn(&self) -> bool {
        match self.messages {
            0 | 2 => self.initiates,
            1 => !self.initiates,
            _ => false,
        }
    }

    pub fn is_over(&self) -> bool {
        self.messages >= 3
    }

    /// Writes the next message with a payload.
    pub fn write(&mut self, payload: &[u8]) -> Option<Vec<u8>> {
        if !self.is_our_turn() {
            return None;
        }
        let mut out = Vec::new();
        let (secret, ephemeral) = (self.secret, self.ephemeral);
        let remote = self.remote_ephemeral;
        if self.messages < 2 {
            let public = public_key(&ephemeral);
            self.mix_hash(&public);
            out.extend_from_slice(&public);
        }
        if self.messages > 0 {
            if self.messages == 1 {
                self.mix_key(&ephemeral, &remote)?;
            }
            self.put(&mut out, &public_key(&secret))?;
            // This is `es` for the one that answers, and `se` for the other.
            self.mix_key(&secret, &remote)?;
        }
        self.put(&mut out, payload)?;
        self.messages = self.messages.saturating_add(1);
        Some(out)
    }

    /// Reads the other side's message, and gives its payload. After an error the handshake
    /// can't go on.
    pub fn read(&mut self, message: &[u8]) -> Option<Vec<u8>> {
        if self.is_our_turn() || self.is_over() {
            return None;
        }
        let mut rest = message;
        let ephemeral = self.ephemeral;
        if self.messages < 2 {
            let (public, after) = rest.split_first_chunk::<32>()?;
            self.remote_ephemeral = *public;
            self.mix_hash(public);
            rest = after;
        }
        if self.messages > 0 {
            if self.messages == 1 {
                let remote = self.remote_ephemeral;
                self.mix_key(&ephemeral, &remote)?;
            }
            let (sealed, after) = rest.split_first_chunk::<48>()?;
            let public = self.take(sealed)?;
            let public = *public.first_chunk::<32>()?;
            self.remote_static = public;
            self.mix_key(&ephemeral, &public)?;
            rest = after;
        }
        let payload = self.take(rest)?;
        self.messages = self.messages.saturating_add(1);
        Some(payload)
    }

    /// Whether the other side has sent its static key.
    pub fn knows_static(&self) -> bool {
        if self.initiates {
            self.messages >= 2
        } else {
            self.messages >= 3
        }
    }

    /// The other side's static key, or zeros if it isn't known yet.
    pub fn remote_static(&self) -> &[u8; 32] {
        &self.remote_static
    }

    /// The hash of the whole handshake.
    pub fn hash(&self) -> &[u8; 32] {
        &self.h
    }

    /// The keys to send and to receive with, once the handshake is over.
    pub fn split(&self) -> Option<(Cipher, Cipher)> {
        if !self.is_over() {
            return None;
        }
        let (first, second) = hkdf(&self.ck, &[]);
        if self.initiates {
            Some((Cipher::new(&first), Cipher::new(&second)))
        } else {
            Some((Cipher::new(&second), Cipher::new(&first)))
        }
    }
}
