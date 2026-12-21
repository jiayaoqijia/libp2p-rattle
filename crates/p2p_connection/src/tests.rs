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

/// The same with a side that only speaks mplex, which is the one that dials or the other.
fn both_with_mplex(is_first: bool) -> (Connection, Connection) {
    let (mut first, mut second) = both(None);
    let only = if is_first { &mut first } else { &mut second };
    only.multiplexers = vec![MPLEX.to_vec()];
    (first, second)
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

/// The stream that was opened for a protocol, and whether this side did it.
fn find_opened(events: &[Event], name: &[u8]) -> (u32, bool) {
    for event in events {
        match event {
            Event::Opened {
                stream,
                protocol,
                ours,
            } if protocol == name => return (*stream, *ours),
            _ => {}
        }
    }
    panic!("no such stream");
}

/// All that a connection does, with a node that has no yamux. The two sides have ids of
/// their own for a stream.
#[test]
fn a_side_with_only_mplex() {
    for round in 0..8 {
        let (step, is_first) = ([1, 7, 100, 100_000][round / 2], round % 2 == 0);
        let (mut first, mut second) = both_with_mplex(is_first);
        let (at_first, at_second) = carry(&mut first, &mut second, step).unwrap();
        assert!(at_first == [Event::Secured(*identity(2).public()), Event::Ready]);
        assert!(at_second == [Event::Secured(*identity(1).public()), Event::Ready]);
        // Both open a stream at the same time.
        let ours = first.open(names(&["/echo"])).unwrap();
        let theirs = second.open(names(&["/new", "/other"])).unwrap();
        assert!(first.send(ours, b"hello") && !second.send(theirs, b"early"));
        assert!(first.waiting(ours) > 5);
        first.finish(ours);
        let (at_first, at_second) = carry(&mut first, &mut second, step).unwrap();
        let (other_at_first, is_ours) = find_opened(&at_first, b"/other");
        assert!(!is_ours && find_opened(&at_first, b"/echo") == (ours, true));
        let (echo_at_second, is_ours) = find_opened(&at_second, b"/echo");
        assert!(!is_ours && find_opened(&at_second, b"/other") == (theirs, true));
        let mut text = Vec::new();
        for event in &at_second {
            if let Event::Data(id, data) = event {
                assert_eq!(*id, echo_at_second);
                text.extend_from_slice(data);
            }
        }
        assert_eq!(text, b"hello");
        assert!(at_second.contains(&Event::Finished(echo_at_second)));
        // The answer on the half that is still open, and the end of the other stream.
        assert!(second.send(echo_at_second, b"hello yourself"));
        second.finish(echo_at_second);
        second.reset(theirs);
        let (at_first, _) = carry(&mut first, &mut second, 100_000).unwrap();
        assert!(
            at_first
                == [
                    Event::Data(ours, b"hello yourself".to_vec()),
                    Event::Finished(ours),
                    Event::Reset(other_at_first),
                ]
        );
        assert!(!first.send(ours, b"x") && !second.send(echo_at_second, b"x"));
        let id = first.open(names(&["/new", "/newer"])).unwrap();
        let (at_first, at_second) = carry(&mut first, &mut second, step).unwrap();
        assert!(at_first == [Event::Refused(id)] && at_second.is_empty());
        // There are no words for this.
        first.go_away(0);
        assert!(first.take_output().is_empty());
    }
}

/// With mplex, a stream whose bytes nobody uses is cut off once the window is full.
#[test]
fn bytes_that_nobody_uses() {
    let (mut first, mut second) = both_with_mplex(true);
    carry(&mut first, &mut second, 100_000).unwrap();
    let id = first.open(names(&["/echo"])).unwrap();
    let mut got = 0;
    for round in 0..40 {
        assert!(first.send(id, &[7; 100_000]), "{round}");
        let (at_first, at_second) = carry(&mut first, &mut second, 1 << 20).unwrap();
        let mut is_cut = false;
        for event in at_second {
            match event {
                Event::Data(id, data) => {
                    got += data.len();
                    if round < 20 {
                        second.consumed(id, data.len());
                    }
                }
                Event::Reset(_) => is_cut = true,
                _ => {}
            }
        }
        if is_cut {
            assert!(at_first == [Event::Reset(id)]);
            // 2 MB were used, and more than 1 MiB came after them.
            assert_eq!((round, got), (31, 3_100_000));
            return;
        }
    }
    panic!("the stream was never cut off");
}

/// The bytes inside of the encryption, seen by a node that refuses yamux. It would take
/// everything that is sent too early for the next proposal.
#[test]
fn a_node_that_refuses_yamux() {
    for has_mplex in [true, false] {
        let mut node =
            Connection::dial(&identity(1), None, &entropy(10), Vec::new(), CONFIG).unwrap();
        let mut opening = noise::Opening::listen(&identity(2), &entropy(20)).unwrap();
        // The node proposes Noise and starts it at once.
        let start = node.take_output();
        let mut wire = b"\x13/multistream/1.0.0\n\x07/noise\n".to_vec();
        assert!(start.starts_with(&wire));
        assert!(opening.receive(&start[28..], &mut wire).unwrap().is_none());
        assert_eq!(node.receive(&wire).unwrap().len(), 1);
        // Its part of the handshake has its length before it.
        let sent = node.take_output();
        let size = 2 + u16::from_be_bytes([sent[0], sent[1]]) as usize;
        let mut none = Vec::new();
        let mut session = opening.receive(&sent[..size], &mut none).unwrap().unwrap();
        let mut text = Vec::new();
        session.receive(&sent[size..], &mut text).unwrap();
        assert_eq!(text, b"\x13/multistream/1.0.0\n\x0d/yamux/1.0.0\n");
        node.go_away(0);
        assert!(!node.is_ready() && node.open(names(&["/echo"])).is_none());
        assert!(node.take_output().is_empty());

        let mut say = |node: &mut Connection, words: &[u8]| {
            let (mut wire, mut text) = (Vec::new(), Vec::new());
            session.send(words, &mut wire).unwrap();
            let result = node.receive(&wire);
            session.receive(&node.take_output(), &mut text).unwrap();
            (result, text)
        };
        let (result, text) = say(&mut node, b"\x13/multistream/1.0.0\n\x03na\n");
        assert!(result.unwrap().is_empty() && !node.is_ready());
        assert_eq!(text, b"\x0d/mplex/6.7.0\n");
        if has_mplex {
            // The answer has a stream right after it.
            let (result, text) = say(&mut node, b"\x0d/mplex/6.7.0\n\x28\x01x");
            assert!(result.unwrap() == [Event::Ready] && text.is_empty());
            node.open(names(&["/echo"])).unwrap();
            let (_, text) = say(&mut node, b"");
            assert_eq!(text, b"\x10\0\x12\x1b\x13/multistream/1.0.0\n\x06/echo\n");
        } else {
            let (result, text) = say(&mut node, b"\x03na\n");
            assert_eq!(result.err(), Some(ConnectionError::Protocol));
            assert!(text.is_empty() && !node.is_ready());
        }
    }
}

/// The handshake with a listening node, up to what is sent last, after which comes what is
/// inside of the encryption.
fn dial_by_hand(node: &mut Connection) -> (noise::Session, Vec<u8>) {
    let mut wire = b"\x13/multistream/1.0.0\n\x07/noise\n".to_vec();
    let mut opening = noise::Opening::dial(&identity(1), None, &entropy(10), &mut wire).unwrap();
    node.receive(&wire).unwrap();
    // The node's answer to the choice of Noise comes before its part of the handshake.
    let answer = node.take_output();
    wire.clear();
    let session = opening.receive(&answer[28..], &mut wire).unwrap().unwrap();
    (session, wire)
}

/// If both sides speak both, yamux wins. One that dials for mplex alone gets it at once.
#[test]
fn which_multiplexer_is_taken() {
    let talk = |node: &mut Connection, proposals: &[u8]| {
        let (mut session, mut wire) = dial_by_hand(node);
        session.send(proposals, &mut wire).unwrap();
        let events = node.receive(&wire);
        let mut text = Vec::new();
        session.receive(&node.take_output(), &mut text).unwrap();
        (events, text)
    };
    let listen =
        || Connection::listen(&identity(2), &entropy(20), names(&["/echo"]), CONFIG).unwrap();
    let (events, text) = talk(&mut listen(), b"\x13/multistream/1.0.0\n\x0d/yamux/1.0.0\n");
    assert!(events.unwrap().len() == 2);
    assert_eq!(text, b"\x13/multistream/1.0.0\n\x0d/yamux/1.0.0\n");
    // A stream comes along, and is answered.
    let proposals = b"\x13/multistream/1.0.0\n\x0d/mplex/6.7.0\n\
        \0\x010\x02\x1b\x13/multistream/1.0.0\n\x06/echo\n";
    let (events, text) = talk(&mut listen(), proposals);
    let opened = Event::Opened {
        stream: 1,
        protocol: b"/echo".to_vec(),
        ours: false,
    };
    assert!(events.unwrap()[1..] == [Event::Ready, opened]);
    let answer = b"\x13/multistream/1.0.0\n\x0d/mplex/6.7.0\n\
        \x01\x1b\x13/multistream/1.0.0\n\x06/echo\n";
    assert_eq!(text, answer);
    let (events, text) = talk(
        &mut listen(),
        b"\x13/multistream/1.0.0\n\x06/spdy\n\x06/spdz\n",
    );
    assert_eq!(events.unwrap().len(), 1);
    assert_eq!(text, b"\x13/multistream/1.0.0\n\x03na\n\x03na\n");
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
        let (mut session, mut wire) = dial_by_hand(&mut node);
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

/// The same with mplex.
#[test]
fn a_hostile_node_with_mplex() {
    let mut numbers = Numbers(6);
    let (mut failed, mut opened) = (0, 0);
    for round in 0..1000 {
        let accepts = names(&["/echo", "/other"]);
        let mut node = Connection::listen(&identity(2), &entropy(20), accepts, CONFIG).unwrap();
        let (mut session, mut wire) = dial_by_hand(&mut node);
        let mut text = b"\x13/multistream/1.0.0\n\x0d/mplex/6.7.0\n".to_vec();
        if round % 3 > 0 {
            text.extend_from_slice(b"\x08\0\x0a\x1b\x13/multistream/1.0.0\n\x06/echo\n");
        }
        for _ in 0..numbers.below(12) {
            let data: &[u8] = match numbers.below(6) {
                0 => b"\x13/multistream/1.0.0\n",
                1 => b"\x06/echo\n",
                2 => b"\x05/new\n",
                3 => b"\xff\xff\xff",
                _ => b"",
            };
            let flag = [2, 2, 0, 1, 3, 4, 5, 6, 7][numbers.below(8 + round % 2)];
            text.push((numbers.below(6) as u8) << 3 | flag);
            text.push(data.len() as u8);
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
