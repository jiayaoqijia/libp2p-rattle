// The key that names a node, which is one of secp256k1 on Ethereum, and what it signs.

use crate::peer::PeerId;
use p2p_secp256k1::{Signature, compress, expand, public_key, sign, verify};
use p2p_sha256::{hmac_sha256, sha256};
use p2p_wire::{Field, next_field, put_bytes, put_number};

/// The number of secp256k1 among libp2p's kinds of keys.
const SECP256K1: u64 = 2;

/// A public key of secp256k1.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PublicKey {
    x: [u8; 32],
    y: [u8; 32],
}

impl PublicKey {
    /// Reads the short form of 33 bytes.
    pub fn from_short(short: &[u8; 33]) -> Option<PublicKey> {
        PublicKey::from_both(&expand(short)?)
    }

    fn from_both(both: &[u8; 64]) -> Option<PublicKey> {
        let (x, y) = both.split_first_chunk::<32>()?;
        let y = y.first_chunk::<32>()?;
        Some(PublicKey { x: *x, y: *y })
    }

    fn both(&self) -> [u8; 64] {
        let mut both = [0; 64];
        for (place, byte) in both.iter_mut().zip(self.x.iter().chain(&self.y)) {
            *place = *byte;
        }
        both
    }

    pub fn short(&self) -> [u8; 33] {
        compress(&self.both())
    }

    /// Reads the message that libp2p has for keys. Keys of other kinds are refused.
    pub fn from_message(message: &[u8]) -> Option<PublicKey> {
        let mut kind = None;
        let mut data = None;
        let mut rest = message;
        while let Ok(Some((field, after))) = next_field(rest) {
            if after.len() >= rest.len() {
                return None;
            }
            rest = after;
            match field {
                Field::Number(1, value) => kind = Some(value),
                Field::Bytes(2, bytes) => data = Some(bytes),
                _ => {}
            }
        }
        if !rest.is_empty() || kind != Some(SECP256K1) {
            return None;
        }
        let data = data?;
        if data.len() != 33 {
            return None;
        }
        PublicKey::from_short(data.first_chunk::<33>()?)
    }

    pub fn message(&self) -> Vec<u8> {
        let mut out = Vec::new();
        put_number(&mut out, 1, SECP256K1);
        put_bytes(&mut out, 2, &self.short());
        out
    }

    pub fn peer_id(&self) -> PeerId {
        PeerId::of_key(&self.message())
    }

    /// Whether `signature`, in DER, is one of `text` by this key.
    pub fn verifies(&self, text: &[u8], signature: &[u8]) -> bool {
        match read_der(signature) {
            Some((r, s)) => verify(&sha256(text), &r, &s, &self.both()),
            None => false,
        }
    }
}

/// A node's own key.
#[derive(Clone, Copy)]
pub struct SecretKey {
    secret: [u8; 32],
    public: PublicKey,
}

impl SecretKey {
    /// Takes a number from 1 to the order of the group. `random` hides it from whoever
    /// measures the time that this takes.
    pub fn new(secret: &[u8; 32], random: &[u8; 32]) -> Option<SecretKey> {
        let public = PublicKey::from_both(&public_key(secret, random)?)?;
        Some(SecretKey {
            secret: *secret,
            public,
        })
    }

    pub fn public(&self) -> &PublicKey {
        &self.public
    }

    /// A signature of a text, in DER. The nonce is that of RFC 6979, so `random` has no
    /// influence on the result.
    pub fn sign(&self, text: &[u8], random: &[u8; 32]) -> Option<Vec<u8>> {
        let hash = sha256(text);
        let mut nonces = Nonces::new(&self.secret, &hash);
        // The first nonce fails about once in 2^127 times.
        for _ in 0..4 {
            let nonce = nonces.next();
            if let Some(Signature { r, s }) = sign(&hash, &self.secret, &nonce, random) {
                return Some(write_der(&r, &s));
            }
        }
        None
    }
}

/// The generator of nonces in RFC 6979, section 3.2, for SHA-256.
struct Nonces {
    key: [u8; 32],
    value: [u8; 32],
    is_new: bool,
}

/// The order of secp256k1's group.
const ORDER: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe,
    0xba, 0xae, 0xdc, 0xe6, 0xaf, 0x48, 0xa0, 0x3b, 0xbf, 0xd2, 0x5e, 0x8c, 0xd0, 0x36, 0x41, 0x41,
];

/// A hash modulo the order, which is more than half of 2^256.
fn reduced(hash: &[u8; 32]) -> [u8; 32] {
    let mut out = [0; 32];
    let mut borrow = 0u32;
    let mut i = 32;
    while i > 0 {
        i -= 1;
        let term = (hash[i] as u32 + 256).wrapping_sub(ORDER[i] as u32 + borrow);
        out[i] = term as u8;
        borrow = if term < 256 { 1 } else { 0 };
    }
    if borrow == 0 { out } else { *hash }
}

impl Nonces {
    fn new(secret: &[u8; 32], hash: &[u8; 32]) -> Nonces {
        let mut nonces = Nonces {
            key: [0; 32],
            value: [1; 32],
            is_new: true,
        };
        let mut seed = secret.to_vec();
        seed.extend_from_slice(&reduced(hash));
        nonces.mix(0, &seed);
        nonces.mix(1, &seed);
        nonces
    }

    fn mix(&mut self, step: u8, seed: &[u8]) {
        let mut text = self.value.to_vec();
        text.push(step);
        text.extend_from_slice(seed);
        self.key = hmac_sha256(&self.key, &text);
        self.value = hmac_sha256(&self.key, &self.value);
    }

    fn next(&mut self) -> [u8; 32] {
        if !self.is_new {
            self.mix(0, &[]);
        }
        self.is_new = false;
        self.value = hmac_sha256(&self.key, &self.value);
        self.value
    }
}

/// Appends a number in DER, which has no needless zeros and isn't negative.
fn put_integer(out: &mut Vec<u8>, number: &[u8; 32]) {
    let mut digits = &number[..];
    while let [0, rest @ ..] = digits {
        digits = rest;
    }
    let is_high = match digits.first() {
        Some(first) => *first >= 0x80,
        None => true,
    };
    out.push(2);
    out.push((digits.len() as u8).wrapping_add(is_high as u8));
    if is_high {
        out.push(0);
    }
    out.extend_from_slice(digits);
}

/// Writes a signature in DER.
pub fn write_der(r: &[u8; 32], s: &[u8; 32]) -> Vec<u8> {
    let mut numbers = Vec::new();
    put_integer(&mut numbers, r);
    put_integer(&mut numbers, s);
    let mut out = vec![0x30, numbers.len() as u8];
    out.extend_from_slice(&numbers);
    out
}

/// Reads a number in DER, and gives what comes after it.
fn read_integer(bytes: &[u8]) -> Option<([u8; 32], &[u8])> {
    let (head, rest) = bytes.split_first_chunk::<2>()?;
    if head[0] != 2 {
        return None;
    }
    let (digits, after) = rest.split_at_checked(head[1] as usize)?;
    let digits = match digits {
        [] => return None,
        [0] => digits,
        // A zero is only there if the number would be negative without it.
        [0, next, ..] if *next < 0x80 => return None,
        [0, rest @ ..] => rest,
        [first, ..] if *first >= 0x80 => return None,
        _ => digits,
    };
    if digits.len() > 32 {
        return None;
    }
    let mut out = [0; 32];
    for (place, digit) in out.iter_mut().rev().zip(digits.iter().rev()) {
        *place = *digit;
    }
    Some((out, after))
}

/// Reads a signature in DER. Nothing may come after it.
pub fn read_der(bytes: &[u8]) -> Option<([u8; 32], [u8; 32])> {
    let (head, rest) = bytes.split_first_chunk::<2>()?;
    if head[0] != 0x30 || head[1] as usize != rest.len() {
        return None;
    }
    let (r, rest) = read_integer(rest)?;
    let (s, rest) = read_integer(rest)?;
    if !rest.is_empty() {
        return None;
    }
    Some((r, s))
}
