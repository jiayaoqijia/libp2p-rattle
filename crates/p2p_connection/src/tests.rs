// The crate's small tests. They are apart from the code, because all of that is proved
// never to panic, and a test that fails has to.

use crate::*;
use noise::{Entropy, NoiseError};
use p2p_address::{PeerId, SecretKey};
use yamux::Config;

const CONFIG: Config = Config {
    window: 1 << 20,
    most_streams: 100,
};

fn identity(seed: u8) -> SecretKey {
    SecretKey::new(&[seed; 32], &[9; 32]).unwrap()
}

fn entropy(seed: u8) -> Entropy {
    Entropy {
        secret: [seed; 32],
        ephemeral: [seed + 1; 32],
        mask: [seed + 2; 32],
    }
}

fn names(names: &[&str]) -> Vec<Vec<u8>> {
    names.iter().map(|name| name.as_bytes().to_vec()).collect()
}

fn both(expected: Option<PeerId>) -> (Connection, Connection) {
    let accepts = names(&["/echo", "/other"]);
    let first = Connection::dial(
        &identity(1),
        expected,
        &entropy(10),
        accepts.clone(),
        CONFIG,
    );
    let second = Connection::listen(&identity(2), &entropy(20), accepts, CONFIG);
    (first.ok().unwrap(), second.ok().unwrap())
}

/// Carries bytes between two connections, `step` at a time, until both are quiet.
fn carry(
    first: &mut Connection,
    second: &mut Connection,
    step: usize,
) -> Result<(Vec<Event>, Vec<Event>), ConnectionError> {
    let (mut at_first, mut at_second) = (Vec::new(), Vec::new());
    loop {
        let there = first.take_output();
        for piece in there.chunks(step) {
            at_second.extend(second.receive(piece)?);
        }
        let back = second.take_output();
        for piece in back.chunks(step) {
            at_first.extend(first.receive(piece)?);
        }
        if there.is_empty() && back.is_empty() {
            return Ok((at_first, at_second));
        }
    }
}

#[test]
fn from_the_first_byte_to_a_stream() {
    for step in [1, 7, 100, 100_000] {
        let (mut first, mut second) = both(Some(identity(2).public().peer_id()));
        assert!(first.open(names(&["/echo"])).is_none());
        let (at_first, at_second) = carry(&mut first, &mut second, step).unwrap();
        assert!(at_first == [Event::Secured(*identity(2).public()), Event::Ready]);
        assert!(at_second == [Event::Secured(*identity(1).public()), Event::Ready]);
        let id = first.open(names(&["/echo"])).unwrap();
        // It doesn't wait for the answer.
        assert!(first.send(id, b"hello"));
        first.finish(id);
        let (at_first, at_second) = carry(&mut first, &mut second, step).unwrap();
        let opened = |ours| Event::Opened {
            stream: id,
            protocol: b"/echo".to_vec(),
            ours,
        };
        assert!(at_first == [opened(true)]);
        assert!(at_second[0] == opened(false));
        let mut text = Vec::new();
        for event in &at_second[1..at_second.len() - 1] {
            match event {
                Event::Data(found, data) if *found == id => text.extend_from_slice(data),
                _ => panic!(),
            }
        }
        assert_eq!(text, b"hello");
        assert!(at_second[at_second.len() - 1] == Event::Finished(id));
        assert!(second.send(id, b"hello yourself"));
        second.finish(id);
        let (at_first, _) = carry(&mut first, &mut second, 100_000).unwrap();
        assert!(
            at_first
                == [
                    Event::Data(id, b"hello yourself".to_vec()),
                    Event::Finished(id)
                ]
        );
        assert!(!first.send(id, b"x") && !second.send(id, b"x"));
    }
}

#[test]
fn protocols_of_streams() {
    let (mut first, mut second) = both(None);
    carry(&mut first, &mut second, 1000).unwrap();
    // The second choice is taken, and the side that answered opens a stream too.
    let id = second.open(names(&["/new", "/other"])).unwrap();
    assert!(!second.send(id, b"early"));
    let (at_first, at_second) = carry(&mut first, &mut second, 1000).unwrap();
    for (events, is_ours) in [(at_first, false), (at_second, true)] {
        let expected = Event::Opened {
            stream: id,
            protocol: b"/other".to_vec(),
            ours: is_ours,
        };
        assert!(events == [expected]);
    }
    let id = first.open(names(&["/new", "/newer"])).unwrap();
    let (at_first, at_second) = carry(&mut first, &mut second, 1000).unwrap();
    assert!(at_first == [Event::Refused(id)] && at_second.is_empty());
    let id = first.open(names(&["/echo"])).unwrap();
    first.reset(id);
    let (at_first, at_second) = carry(&mut first, &mut second, 1000).unwrap();
    assert!(at_first.is_empty() && at_second.len() == 2);
    assert!(at_second[1] == Event::Reset(id));
    first.go_away(0);
    let (_, at_second) = carry(&mut first, &mut second, 1000).unwrap();
    assert!(at_second == [Event::GoAway(0)]);
    assert!(second.open(names(&["/echo"])).is_none());
}

#[test]
fn connections_that_fail() {
    let (mut first, mut second) = both(Some(identity(3).public().peer_id()));
    let wrong = ConnectionError::Noise(NoiseError::Peer);
    assert_eq!(carry(&mut first, &mut second, 1000).err(), Some(wrong));
    assert_eq!(first.receive(&[]).err(), Some(ConnectionError::Closed));
    let (_, mut second) = both(None);
    let request = b"GET / HTTP/1.1\r\nHost: example\r\n\r\n                                    \
        ";
    let refused = second.receive(&request.repeat(3)).err();
    assert_eq!(refused, Some(ConnectionError::Protocol));
}

/// Every byte of a conversation is changed once. Nothing gets through that wasn't sent.
#[test]
fn a_changed_byte() {
    let talk = |change: Option<(bool, usize)>| {
        let (mut first, mut second) = both(None);
        let mut sent = [0, 0];
        let mut got = Vec::new();
        let mut opened = None;
        for _ in 0..8 {
            for side in 0..2 {
                let (from, to) = if side == 0 {
                    (&mut first, &mut second)
                } else {
                    (&mut second, &mut first)
                };
                let mut bytes = from.take_output();
                if let Some((is_first, place)) = change {
                    let place = place.wrapping_sub(sent[side]);
                    if is_first == (side == 0) && place < bytes.len() {
                        bytes[place] ^= 0x10;
                    }
                }
                sent[side] += bytes.len();
                match to.receive(&bytes) {
                    Ok(events) => got.extend(events),
                    Err(_) => return (sent, got),
                }
            }
            if first.is_ready() && opened.is_none() {
                opened = first.open(names(&["/echo"]));
                first.send(opened.unwrap(), b"hello");
            }
        }
        (sent, got)
    };
    let (sizes, all) = talk(None);
    assert_eq!(all.len(), 7);
    for side in 0..2 {
        for place in 0..sizes[side] {
            let (_, got) = talk(Some((side == 0, place)));
            assert!(got.len() < all.len(), "{side} {place}");
            assert!(got.iter().all(|event| all.contains(event)));
        }
    }
}

/// Numbers that look random, but are the same each time.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

/// Someone with a good key sends nonsense inside of the encryption: frames at random, with
/// parts of negotiations in them.
#[test]
fn a_hostile_node_with_a_key() {
    let mut numbers = Numbers(5);
    let (mut failed, mut opened) = (0, 0);
    for round in 0..1000 {
        let accepts = names(&["/echo", "/other"]);
        let mut node = Connection::listen(&identity(2), &entropy(20), accepts, CONFIG).unwrap();
        let mut wire = b"\x13/multistream/1.0.0\n\x07/noise\n".to_vec();
        let mut opening =
            noise::Opening::dial(&identity(1), None, &entropy(10), &mut wire).unwrap();
        node.receive(&wire).unwrap();
        // The node's answer to the choice of Noise comes before its part of the handshake.
        let answer = node.take_output();
        wire.clear();
        let mut session = opening.receive(&answer[28..], &mut wire).unwrap().unwrap();
        let mut text = b"\x13/multistream/1.0.0\n\x0d/yamux/1.0.0\n".to_vec();
        if round % 3 > 0 {
            // A stream that is opened as it should be.
            for (flags, data) in [(1, &b"\x13/multistream/1.0.0\n"[..]), (0, b"\x06/echo\n")] {
                text.extend_from_slice(&[0, 0, 0, flags, 0, 0, 0, 1, 0, 0, 0]);
                text.push(data.len() as u8);
                text.extend_from_slice(data);
            }
        }
        for _ in 0..numbers.below(8) {
            let mut data: &[u8] = match numbers.below(6) {
                0 => b"\x13/multistream/1.0.0\n",
                1 => b"\x06/echo\n",
                2 => b"\x05/new\n",
                3 => b"\xff\xff\xff",
                _ => b"",
            };
            let kind = [0, 0, 0, 1, 1, 2, 3][numbers.below(7 - (round % 2))];
            if kind != 0 {
                data = b"";
            }
            let flags = [0, 0, 1, 2, 4, 8][numbers.below(6)];
            text.extend_from_slice(&[0, kind, 0, flags, 0, 0, 0]);
            text.push([1, 1, 1, 3, 0, 2][numbers.below(4 + 2 * (round % 2))]);
            text.extend_from_slice(&(data.len() as u32).to_be_bytes());
            text.extend_from_slice(data);
        }
        for _ in 0..numbers.below(3) * (round % 2) {
            let place = 34 + numbers.below(text.len() - 33);
            if let Some(byte) = text.get_mut(place) {
                *byte = numbers.below(256) as u8;
            }
        }
        session.send(&text, &mut wire).unwrap();
        let mut is_good = true;
        for piece in wire.chunks(1 + numbers.below(2000)) {
            match node.receive(piece) {
                Ok(events) => {
                    for event in events {
                        opened += matches!(event, Event::Opened { .. }) as usize;
                    }
                }
                Err(_) => is_good = false,
            }
            assert!(node.take_output().len() < 4000);
        }
        failed += !is_good as usize;
    }
    assert!(
        failed > 100 && failed < 900 && opened > 100,
        "{failed} {opened}"
    );
}
