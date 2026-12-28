// The crate's small tests. They are apart from the code, because all of that is proved
// never to panic, and a test that fails has to.

use crate::vectors::VECTORS;
use crate::*;
use p2p_address::SecretKey;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn key(text: &str) -> [u8; 32] {
    hex(text).try_into().unwrap()
}

#[test]
fn public_vectors() {
    assert_eq!(VECTORS.len(), 2);
    for vector in VECTORS {
        let [secret, ephemeral, other_secret, other_ephemeral] = vector.keys.map(key);
        let prologue = hex(vector.prologue);
        let mut first = Handshake::new(true, &prologue, &secret, &ephemeral);
        let mut second = Handshake::new(false, &prologue, &other_secret, &other_ephemeral);
        for (i, (payload, message)) in vector.messages[..3].iter().enumerate() {
            let (writes, reads) = if i % 2 == 0 {
                (&mut first, &mut second)
            } else {
                (&mut second, &mut first)
            };
            assert!(reads.write(&[]).is_none());
            assert_eq!(writes.write(&hex(payload)), Some(hex(message)));
            assert_eq!(reads.read(&hex(message)), Some(hex(payload)));
        }
        assert_eq!(first.hash(), second.hash());
        if !vector.hash.is_empty() {
            assert_eq!(first.hash()[..], hex(vector.hash));
        }
        assert_eq!(*first.remote_static(), x25519::public_key(&other_secret));
        assert_eq!(*second.remote_static(), x25519::public_key(&secret));
        let (mut sends, mut receives) = first.split().unwrap();
        let (mut other_sends, mut other_receives) = second.split().unwrap();
        for (i, (payload, message)) in vector.messages[3..].iter().enumerate() {
            // The one that answered goes first here, since it is its turn.
            let (writes, reads) = if i % 2 == 0 {
                (&mut other_sends, &mut receives)
            } else {
                (&mut sends, &mut other_receives)
            };
            assert_eq!(writes.seal(&[], &hex(payload)), Some(hex(message)));
            assert_eq!(reads.open(&[], &hex(message)), Some(hex(payload)));
        }
    }
}

fn entropy(seed: u8) -> Entropy {
    Entropy {
        secret: [seed; 32],
        ephemeral: [seed + 1; 32],
        mask: [seed + 2; 32],
    }
}

fn identity(seed: u8) -> SecretKey {
    SecretKey::new(&[seed; 32], &[9; 32]).unwrap()
}

/// Both sides' sessions, after a handshake in which bytes come `step` at a time.
fn sessions(step: usize) -> (Session, Session) {
    let (alice, bob) = (identity(1), identity(2));
    let expected = Some(bob.public().peer_id());
    let mut wire = Vec::new();
    let mut dialer = Opening::dial(&alice, expected, &entropy(10), &mut wire).unwrap();
    let mut listener = Opening::listen(&bob, &entropy(20)).unwrap();
    assert_eq!(wire.len(), 34);
    let (mut first, mut second) = (None, None);
    for _ in 0..2 {
        let mut back = Vec::new();
        for piece in wire.chunks(step) {
            if let Some(session) = listener.receive(piece, &mut back).unwrap() {
                second = Some(session);
            }
        }
        wire.clear();
        for piece in back.chunks(step) {
            if let Some(session) = dialer.receive(piece, &mut wire).unwrap() {
                first = Some(session);
            }
        }
    }
    let (first, second) = (first.unwrap(), second.unwrap());
    assert!(first.remote() == bob.public());
    assert!(second.remote() == alice.public());
    (first, second)
}

#[test]
fn a_session_in_pieces() {
    for step in [1, 2, 3, 33, 34, 100, 1000] {
        let (mut first, mut second) = sessions(step);
        let text: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut wire = Vec::new();
        first.send(b"hello", &mut wire).unwrap();
        assert_eq!(wire.len(), 5 + 18);
        first.send(&text, &mut wire).unwrap();
        // Four messages, since each has at most 65519 bytes of text.
        assert_eq!(wire.len(), 5 + text.len() + 5 * 18);
        let mut got = Vec::new();
        for piece in wire.chunks(step * 97) {
            second.receive(piece, &mut got).unwrap();
        }
        assert_eq!(got[..5], b"hello"[..]);
        assert_eq!(got[5..], text);
        wire.clear();
        second.send(b"and back", &mut wire).unwrap();
        got.clear();
        first.receive(&wire, &mut got).unwrap();
        assert_eq!(got, b"and back");
    }
}

/// The start of a long message stays where it is while the rest comes in small parts.
#[test]
fn a_long_message_in_small_parts() {
    let (mut first, mut second) = sessions(1000);
    let text: Vec<u8> = (0..150_000u32).map(|i| (i % 251) as u8).collect();
    let mut wire = Vec::new();
    first.send(&text, &mut wire).unwrap();
    let (mut got, mut moves) = (Vec::new(), 0);
    for piece in wire.chunks(16) {
        let place = second.input.as_ptr();
        second.receive(piece, &mut got).unwrap();
        moves += (second.input.as_ptr() != place) as usize;
    }
    assert_eq!(got, text);
    // It only moves when it needs more room, which doubles.
    assert!(moves < 100, "{moves}");
}

/// What comes right after the last message of the handshake isn't lost.
#[test]
fn text_with_the_last_message() {
    let (alice, bob) = (identity(1), identity(2));
    let mut wire = Vec::new();
    let mut dialer = Opening::dial(&alice, None, &entropy(10), &mut wire).unwrap();
    let mut listener = Opening::listen(&bob, &entropy(20)).unwrap();
    let mut back = Vec::new();
    assert!(listener.receive(&wire, &mut back).unwrap().is_none());
    wire.clear();
    let mut first = dialer.receive(&back, &mut wire).unwrap().unwrap();
    first.send(b"early", &mut wire).unwrap();
    let mut second = listener.receive(&wire, &mut Vec::new()).unwrap().unwrap();
    let mut got = Vec::new();
    second.receive(&[], &mut got).unwrap();
    assert_eq!(got, b"early");
}

#[test]
fn a_changed_byte() {
    let (alice, bob) = (identity(1), identity(2));
    let mut wire = Vec::new();
    let make = |wire: &mut Vec<u8>| Opening::dial(&alice, None, &entropy(10), wire).unwrap();
    make(&mut wire);
    let mut back = Vec::new();
    let mut listener = Opening::listen(&bob, &entropy(20)).unwrap();
    listener.receive(&wire, &mut back).unwrap();
    for i in 0..back.len() {
        let mut changed = back.clone();
        changed[i] ^= 1;
        let mut dialer = make(&mut Vec::new());
        match dialer.receive(&changed, &mut Vec::new()) {
            // Only a changed length may leave it waiting.
            Ok(session) => assert!(i < 2 && session.is_none()),
            Err(error) => assert_eq!(error, NoiseError::Message),
        }
        // What is cut off leaves it waiting.
        let mut dialer = make(&mut Vec::new());
        let session = dialer.receive(&back[..i], &mut Vec::new()).unwrap();
        assert!(session.is_none());
    }
    let mut sent = Vec::new();
    let session = make(&mut Vec::new()).receive(&back, &mut sent).unwrap();
    assert!(session.is_some());
    for i in 2..sent.len() {
        let mut changed = sent.clone();
        changed[i] ^= 0x80;
        let mut listener = Opening::listen(&bob, &entropy(20)).unwrap();
        listener.receive(&wire, &mut Vec::new()).unwrap();
        let refused = listener.receive(&changed, &mut Vec::new());
        assert_eq!(refused.err(), Some(NoiseError::Message));
    }
}

#[test]
fn messages_in_another_order() {
    let (mut first, mut second) = sessions(1000);
    let (mut one, mut two) = (Vec::new(), Vec::new());
    first.send(b"1", &mut one).unwrap();
    first.send(b"2", &mut two).unwrap();
    let mut got = Vec::new();
    assert_eq!(second.receive(&two, &mut got), Err(NoiseError::Message));
    let (mut first, mut second) = sessions(1000);
    one.clear();
    first.send(b"1", &mut one).unwrap();
    second.receive(&one, &mut got).unwrap();
    assert_eq!(second.receive(&one, &mut got), Err(NoiseError::Message));
    // A message without room for a tag.
    let (_, mut second) = sessions(1000);
    assert_eq!(second.receive(&[0, 0], &mut got), Err(NoiseError::Message));
}

#[test]
fn another_peer_than_expected() {
    let (alice, bob) = (identity(1), identity(2));
    let mut wire = Vec::new();
    let expected = Some(alice.public().peer_id());
    let mut dialer = Opening::dial(&alice, expected, &entropy(10), &mut wire).unwrap();
    let mut listener = Opening::listen(&bob, &entropy(20)).unwrap();
    let mut back = Vec::new();
    listener.receive(&wire, &mut back).unwrap();
    let refused = dialer.receive(&back, &mut Vec::new());
    assert_eq!(refused.err(), Some(NoiseError::Peer));
}

/// Payloads that are encrypted well, but don't prove who sent them.
#[test]
fn wrong_identities() {
    use p2p_wire::put_bytes;
    let bob = identity(2);
    let keys = entropy(20);
    let mut text = b"noise-libp2p-static-key:".to_vec();
    text.extend_from_slice(&x25519::public_key(&keys.secret));
    let good = bob.sign(&text, &keys.mask).unwrap();
    let other = bob.sign(b"something else", &keys.mask).unwrap();
    let message = bob.public().message();
    let mallory = identity(3).public().message();
    for (key, signature, is_good) in [
        (Some(&message), Some(&good), true),
        (Some(&message), Some(&other), false),
        (Some(&mallory), Some(&good), false),
        (Some(&message), None, false),
        (None, Some(&good), false),
        (None, None, false),
        (Some(&good), Some(&good), false),
    ] {
        let mut wire = Vec::new();
        let mut dialer = Opening::dial(&identity(1), None, &entropy(10), &mut wire).unwrap();
        let mut answers = Handshake::new(false, &[], &keys.secret, &keys.ephemeral);
        answers.read(&wire[2..]).unwrap();
        let mut payload = Vec::new();
        if let Some(key) = key {
            put_bytes(&mut payload, 1, key);
        }
        if let Some(signature) = signature {
            put_bytes(&mut payload, 2, signature);
        }
        // An extension that is unknown here.
        put_bytes(&mut payload, 4, b"\x12\x0c/yamux/1.0.0");
        let answer = answers.write(&payload).unwrap();
        let mut back = (answer.len() as u16).to_be_bytes().to_vec();
        back.extend_from_slice(&answer);
        match dialer.receive(&back, &mut Vec::new()) {
            Ok(session) => assert!(is_good && session.is_some()),
            Err(error) => assert!(!is_good && error == NoiseError::Identity),
        }
    }
}
