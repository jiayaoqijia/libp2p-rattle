// The checks. Cargo's tests of the crates have more of them, but there the encryption is a
// stand-in, since stable rustc can't read Rattle's own language.

use crate::noise::{VECTORS, Vector};
use chacha20_poly1305::{ChaCha20_Poly1305_open, ChaCha20_Poly1305_seal};
use noise::{Cipher, Handshake};
use std::io::{Write, stdout};
use std::process::ExitCode;

fn hex(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for pair in text.as_bytes().chunks(2) {
        let mut byte = 0u8;
        for digit in pair {
            let value = match *digit {
                b'0'..=b'9' => digit.wrapping_sub(b'0'),
                _ => digit.wrapping_sub(b'a').wrapping_add(10),
            };
            byte = byte << 4 | value & 15;
        }
        out.push(byte);
    }
    out
}

fn key(text: &str) -> Option<[u8; 32]> {
    Some(*hex(text).first_chunk::<32>()?)
}

/// RFC 8439, section 2.8.2, also with each byte of what is sealed changed.
fn aead() -> Option<bool> {
    let key = key("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f")?;
    let iv = hex("070000004041424344454647");
    let iv = iv.first_chunk::<12>()?;
    let aad = hex("50515253c0c1c2c3c4c5c6c7");
    let message: &[u8] = b"Ladies and Gentlemen of the class of '99: \
        If I could offer you only one tip for the future, sunscreen would be it.";
    let sealed = hex(concat!(
        "d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d6",
        "3dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b36",
        "92ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc",
        "3ff4def08e4b7a9de576d26586cec64b6116",
    ));
    let mut text = message.to_vec();
    let tag = ChaCha20_Poly1305_seal(&key, iv, &aad, &mut text).ok()?;
    if tag.to_vec() != hex("1ae10b594f09e26a7e902ecbd0600691") || text != sealed {
        return Some(false);
    }
    for place in 0..sealed.len() {
        let mut changed = sealed.clone();
        if let Some(byte) = changed.get_mut(place) {
            *byte ^= 1;
        }
        if ChaCha20_Poly1305_open(&key, iv, &aad, &mut changed, &tag).is_ok() {
            return Some(false);
        }
    }
    ChaCha20_Poly1305_open(&key, iv, &aad, &mut text, &tag).ok()?;
    Some(text == message)
}

/// Goes through a whole vector of Noise as both sides.
fn conversation(vector: &Vector) -> Option<bool> {
    let [secret, ephemeral, other_secret, other_ephemeral] = &vector.keys;
    let prologue = hex(vector.prologue);
    let mut first = Handshake::new(true, &prologue, &key(secret)?, &key(ephemeral)?);
    let other = (key(other_secret)?, key(other_ephemeral)?);
    let mut second = Handshake::new(false, &prologue, &other.0, &other.1);
    let mut ciphers: Option<[(Cipher, Cipher); 2]> = None;
    let mut firsts_turn = true;
    for (payload, message) in vector.messages {
        let (payload, message) = (hex(payload), hex(message));
        let (written, read) = match &mut ciphers {
            None if firsts_turn => (first.write(&payload), second.read(&message)),
            None => (second.write(&payload), first.read(&message)),
            Some([ours, theirs]) if firsts_turn => {
                (ours.0.seal(&[], &payload), theirs.1.open(&[], &message))
            }
            Some([ours, theirs]) => (theirs.0.seal(&[], &payload), ours.1.open(&[], &message)),
        };
        if written != Some(message) || read != Some(payload) {
            return Some(false);
        }
        firsts_turn = !firsts_turn;
        if ciphers.is_none() && first.is_over() {
            ciphers = Some([first.split()?, second.split()?]);
        }
    }
    let hash_is_right = vector.hash.is_empty() || first.hash()[..] == hex(vector.hash)[..];
    Some(ciphers.is_some() && hash_is_right)
}

pub fn main() -> ExitCode {
    let mut passed = 0u32;
    let mut all = 1u32;
    if aead() == Some(true) {
        passed = passed.saturating_add(1);
    }
    for vector in VECTORS {
        all = all.saturating_add(1);
        if conversation(vector) == Some(true) {
            passed = passed.saturating_add(1);
        }
    }
    let line = format!("{passed} of {all} vectors passed\n");
    if stdout().write_all(line.as_bytes()).is_err() || passed != all {
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
