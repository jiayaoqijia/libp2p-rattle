// The crate's small tests. They are apart from the code, because all of that is proved
// never to panic, and a test that fails has to.

use crate::*;

const CONFIG: Config = Config {
    most_unread: 1000,
    most_streams: 3,
};

/// A message with this flag, for a stream whose number is small.
fn message(flag: u8, number: u8, data: &[u8]) -> Vec<u8> {
    assert!(number < 16 && data.len() < 128);
    let mut out = vec![number << 3 | flag, data.len() as u8];
    out.extend_from_slice(data);
    out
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

#[test]
fn headers() {
    // Stream 300 is 2400 with three bits for the flag, which is 18 * 128 + 96.
    let header = Header {
        kind: Kind::Data,
        by_opener: true,
        number: 300,
        length: 200,
    };
    let mut bytes = Vec::new();
    header.write(&mut bytes);
    assert_eq!(bytes, [96 + 128 + 2, 18, 200, 1]);
    for size in 0..4 {
        assert_eq!(Header::read(&bytes[..size]), Ok(None));
    }
    bytes.push(7);
    assert_eq!(Header::read(&bytes), Ok(Some((header, &[7][..]))));
    // Each flag of the specification, and the one that it doesn't have.
    for (flag, kind, by_opener) in [
        (0, Kind::Open, true),
        (1, Kind::Data, false),
        (2, Kind::Data, true),
        (3, Kind::Close, false),
        (4, Kind::Close, true),
        (5, Kind::Reset, false),
        (6, Kind::Reset, true),
    ] {
        let bytes = message(flag, 5, b"");
        let (header, _) = Header::read(&bytes).unwrap().unwrap();
        assert_eq!((header.kind, header.by_opener), (kind, by_opener));
        assert_eq!((header.number, header.length), (5, 0));
        let mut again = Vec::new();
        header.write(&mut again);
        assert_eq!(again, bytes);
    }
    assert_eq!(Header::read(&message(7, 5, b"")), Err(BadHeader));
    // The largest number, and one with a byte more.
    let largest = [0xfa, 255, 255, 255, 255, 255, 255, 255, 127, 0];
    let (header, _) = Header::read(&largest).unwrap().unwrap();
    assert_eq!(header.number, (1 << 60) - 1);
    let mut again = Vec::new();
    header.write(&mut again);
    assert_eq!(again, largest);
    assert_eq!(Header::read(&[255; 9]), Err(BadHeader));
    // 1 MiB of data, and one byte more.
    let good = Header::read(&[2, 0x80, 0x80, 0x40]).unwrap().unwrap();
    assert_eq!(good.0.length, LONGEST_MESSAGE);
    assert_eq!(Header::read(&[2, 0x81, 0x80, 0x40]), Err(BadHeader));
    assert_eq!(Header::read(&[2, 0x80, 0x00]), Err(BadHeader));
    assert_eq!(Header::read(&[2, 0xff, 0xff, 0xff, 0xff, 0xff]), Ok(None));
}

#[test]
fn a_stream_from_start_to_end() {
    let mut first = Mplex::new(CONFIG);
    let mut second = Mplex::new(CONFIG);
    let id = first.open().unwrap();
    assert!(first.send(id, b"hello"));
    assert_eq!(first.waiting(id), 5);
    let sent = first.take_output();
    assert_eq!(first.waiting(id), 0);
    assert_eq!(sent, b"\x08\0\x0a\x05hello");
    let events = second.receive(&sent).unwrap();
    assert_eq!(
        events,
        [Event::Opened(1), Event::Data(1, b"hello".to_vec())]
    );
    second.send(1, b"you too");
    second.finish(1);
    second.finish(1);
    assert!(!second.send(1, b"more"));
    let sent = second.take_output();
    assert_eq!(sent, b"\x09\x07you too\x0b\0");
    let events = first.receive(&sent).unwrap();
    assert_eq!(
        events,
        [Event::Data(id, b"you too".to_vec()), Event::Finished(id)]
    );
    // One half is closed, and the other still works.
    assert!(first.send(id, b"!"));
    first.finish(id);
    let sent = first.take_output();
    assert_eq!(sent, b"\x0a\x01!\x0c\0");
    let events = second.receive(&sent).unwrap();
    assert_eq!(events, [Event::Data(1, b"!".to_vec()), Event::Finished(1)]);
    // Both have forgotten it.
    assert!(!first.send(id, b"more") && !second.send(1, b"more"));
    second.finish(1);
    second.reset(1);
    assert!(second.take_output().is_empty());
}

/// Both sides use the same number for a stream of their own.
#[test]
fn the_same_number_on_both_sides() {
    let mut side = Mplex::new(CONFIG);
    let ours = side.open().unwrap();
    assert_eq!(side.take_output(), message(0, 1, b""));
    let opened = side.receive(&message(0, 1, b"a name")).unwrap();
    let [Event::Opened(theirs)] = opened[..] else {
        panic!("{opened:?}");
    };
    assert!(ours != theirs);
    let mut input = message(1, 1, b"for ours");
    input.extend(message(2, 1, b"for theirs"));
    input.extend(message(3, 1, b""));
    input.extend(message(6, 1, b""));
    let expected = [
        Event::Data(ours, b"for ours".to_vec()),
        Event::Data(theirs, b"for theirs".to_vec()),
        Event::Finished(ours),
        Event::Reset(theirs),
    ];
    assert_eq!(side.receive(&input).unwrap(), expected);
    assert!(side.send(ours, b"x") && !side.send(theirs, b"x"));
    assert_eq!(side.take_output(), message(2, 1, b"x"));
}

#[test]
fn long_data_is_cut_into_pieces() {
    let config = Config {
        most_unread: 0,
        most_streams: 1,
    };
    let text: Vec<u8> = (0..3_000_000u32).map(|i| (i % 253) as u8).collect();
    for step in [1000, 65_536, 65_540, 10_000_000] {
        let mut first = Mplex::new(config);
        let mut second = Mplex::new(config);
        let id = first.open().unwrap();
        first.send(id, &text);
        assert_eq!(first.waiting(id), text.len());
        first.finish(id);
        let sent = first.take_output();
        // 46 pieces with four bytes before each, and two bytes each for the start and end.
        assert_eq!(sent.len(), text.len() + 46 * 4 + 4);
        let mut got = Vec::new();
        let mut finished = false;
        for piece in sent.chunks(step) {
            for event in second.receive(piece).unwrap() {
                match event {
                    Event::Opened(1) => {}
                    Event::Data(1, data) => {
                        assert!(data.len() <= 65_536);
                        got.extend_from_slice(&data);
                        second.consumed(1, data.len());
                    }
                    Event::Finished(1) => finished = true,
                    other => panic!("{other:?}"),
                }
            }
        }
        assert!(finished && got == text);
    }
}

#[test]
fn a_reader_that_does_not_read() {
    let mut side = Mplex::new(CONFIG);
    side.receive(&message(0, 1, b"")).unwrap();
    side.receive(&message(0, 2, b"")).unwrap();
    let data = message(2, 1, &[7; 100]);
    // What comes at once can't be used in between, so it is never too much.
    assert_eq!(side.receive(&data.repeat(10)).unwrap().len(), 10);
    assert_eq!(side.receive(&data).unwrap().len(), 1);
    side.consumed(1, 100);
    assert_eq!(side.receive(&data).unwrap().len(), 1);
    // 1100 bytes are unread now, and so the stream is cut off, but not the other one.
    let mut input = data.repeat(2);
    input.extend(message(2, 2, b"hello"));
    let events = side.receive(&input).unwrap();
    assert_eq!(events, [Event::Reset(1), Event::Data(2, b"hello".to_vec())]);
    assert_eq!(side.take_output(), message(5, 1, b""));
    assert!(!side.send(1, b"x"));
}

#[test]
fn streams_that_are_cut_off() {
    let mut side = Mplex::new(CONFIG);
    let id = side.open().unwrap();
    side.receive(&message(1, 1, b"cut in two")[..6]).unwrap();
    side.reset(id);
    side.reset(id);
    let mut expected = message(0, 1, b"");
    expected.extend(message(6, 1, b""));
    assert_eq!(side.take_output(), expected);
    // What the other side sent before it knew is dropped.
    let mut input = message(1, 1, b"cut in two")[6..].to_vec();
    for flag in [1, 3, 5] {
        input.extend(message(flag, 1, b"late"));
    }
    assert_eq!(side.receive(&input), Ok(Vec::new()));
    // The same for a stream that never was.
    for flag in 1..=6 {
        assert_eq!(side.receive(&message(flag, 9, b"what?")), Ok(Vec::new()));
    }
    let id = side.open().unwrap();
    let cut = side.receive(&message(5, id as u8, b"")).unwrap();
    assert_eq!(cut, [Event::Reset(id)]);
    assert!(!side.send(id, b"x"));
    // Nothing comes after the end of a half.
    let id = side.open().unwrap();
    let mut input = message(3, id as u8, b"");
    input.extend(message(1, id as u8, b"late"));
    input.extend(message(3, id as u8, b""));
    assert_eq!(side.receive(&input).unwrap(), [Event::Finished(id)]);
    assert!(side.send(id, b"x"));
}

#[test]
fn too_many_streams() {
    let mut side = Mplex::new(CONFIG);
    for i in 0..5 {
        let events = side.receive(&message(0, i, b"name")).unwrap();
        assert_eq!(events.len(), (i < 3) as usize);
        let refusal = message(5, i, b"");
        let expected = if i < 3 { &[][..] } else { &refusal };
        assert_eq!(side.take_output(), expected);
    }
    // Once one is gone there is room again.
    side.receive(&message(6, 0, b"")).unwrap();
    assert_eq!(side.receive(&message(0, 4, b"")).unwrap().len(), 1);
    let mut ids = Vec::new();
    for _ in 0..256 {
        ids.push(side.open().unwrap());
    }
    assert_eq!(side.open(), None);
    side.reset(ids[7]);
    assert!(side.open().is_some());
}

#[test]
fn broken_rules() {
    let open = message(0, 1, b"");
    for bad in [
        // A stream that is open, an unknown flag, a message that is too long, and numbers
        // that are no varints.
        open.clone(),
        message(7, 1, b""),
        vec![0x0a, 0x81, 0x80, 0x40],
        vec![0x8a, 0x00],
        vec![0xff; 9],
        [vec![0x0a], vec![0xff; 9]].concat(),
    ] {
        for step in [1, 100] {
            let mut side = Mplex::new(CONFIG);
            side.receive(&open).unwrap();
            let mut results = bad.chunks(step).map(|piece| side.receive(piece));
            assert!(results.any(|result| result == Err(BrokenRules)), "{bad:?}");
            assert_eq!(side.receive(&[]), Err(BrokenRules));
            assert_eq!(side.open(), None);
        }
    }
}

/// Two sides open streams, send, finish and cut off at random. All that was sent has to
/// arrive in order, however the bytes are cut into pieces.
#[test]
fn many_streams_at_random() {
    for seed in 1..=60 {
        let mut numbers = Numbers(seed);
        let config = Config {
            most_unread: 0,
            most_streams: 1000,
        };
        let mut sides = [Mplex::new(config), Mplex::new(config)];
        // What each side has sent and got on each stream, by its own id.
        let mut sent = [vec![Vec::new(); 200], vec![Vec::new(); 200]];
        let mut got = sent.clone();
        let mut ended = [[false; 200]; 2];
        let mut heard_end = ended;
        let mut reset = ended;
        // The streams that a side can use, and those that it has opened itself.
        let mut open = [Vec::new(), Vec::new()];
        let mut opened = [Vec::new(), Vec::new()];
        // The two ids of each stream.
        let mut pairs = Vec::new();
        let mut wires = [Vec::new(), Vec::new()];
        let mut arrived = [0; 2];
        for round in 0..3000 {
            let me = numbers.below(2);
            if round < 2000 {
                match numbers.below(10) {
                    0 if opened[me].len() < 40 => {
                        let id = sides[me].open().unwrap();
                        opened[me].push(id);
                        open[me].push(id);
                    }
                    1..=5 if !open[me].is_empty() => {
                        let id = open[me][numbers.below(open[me].len())];
                        let size = numbers.below(6000) * numbers.below(20);
                        let data: Vec<u8> = (0..size).map(|_| numbers.below(256) as u8).collect();
                        if sides[me].send(id, &data) {
                            sent[me][id as usize].extend(data);
                        }
                    }
                    6 if !open[me].is_empty() => {
                        let id = open[me][numbers.below(open[me].len())];
                        if numbers.below(4) == 0 {
                            sides[me].reset(id);
                            reset[me][id as usize] = true;
                        } else {
                            sides[me].finish(id);
                            ended[me][id as usize] = true;
                        }
                    }
                    _ => {}
                }
            }
            for side in 0..2 {
                let output = sides[side].take_output();
                wires[side].extend(output);
            }
            let other = 1 - me;
            let size = if round < 2000 {
                numbers.below(100_000).min(wires[me].len())
            } else {
                wires[me].len()
            };
            let bytes: Vec<u8> = wires[me].drain(..size).collect();
            for event in sides[other].receive(&bytes).unwrap() {
                match event {
                    Event::Opened(id) => {
                        // They arrive in the order in which they were opened.
                        let theirs = opened[me][arrived[me]];
                        arrived[me] += 1;
                        pairs.push(if me == 0 { (theirs, id) } else { (id, theirs) });
                        open[other].push(id);
                    }
                    Event::Data(id, data) => {
                        assert!(!data.is_empty() && !heard_end[other][id as usize]);
                        got[other][id as usize].extend_from_slice(&data);
                        sides[other].consumed(id, data.len());
                    }
                    Event::Reset(id) => reset[other][id as usize] = true,
                    Event::Finished(id) => heard_end[other][id as usize] = true,
                }
            }
        }
        assert!(wires[0].is_empty() && wires[1].is_empty());
        assert_eq!(pairs.len(), opened[0].len() + opened[1].len());
        for (first, second) in pairs {
            let ids = [first as usize, second as usize];
            let is_cut = reset[0][ids[0]] || reset[1][ids[1]];
            for me in 0..2 {
                let (mine, other) = (ids[me], ids[1 - me]);
                assert!(sent[me][mine].starts_with(&got[1 - me][other]));
                if !is_cut {
                    assert_eq!(sent[me][mine].len(), got[1 - me][other].len(), "{seed}");
                    assert_eq!(ended[me][mine], heard_end[1 - me][other]);
                }
            }
        }
    }
}

/// Bytes at random never do harm, and what is sent and kept stays small.
#[test]
fn noise_as_input() {
    let mut numbers = Numbers(99);
    let mut ends = [0; 2];
    for round in 0..20_000 {
        let mut side = Mplex::new(CONFIG);
        side.open();
        let mut input = Vec::new();
        for _ in 0..numbers.below(12) {
            if round % 2 == 0 {
                input.push(numbers.below(256) as u8);
                continue;
            }
            let flags = 7 + (numbers.below(8) == 0) as usize;
            let flag = numbers.below(flags) as u8;
            let data = vec![1; [0, 1, 5, 100][numbers.below(4)]];
            input.extend(message(flag, numbers.below(6) as u8, &data));
        }
        let mut is_good = true;
        for piece in input.chunks(1 + numbers.below(20)) {
            is_good &= side.receive(piece).is_ok();
        }
        ends[is_good as usize] += 1;
        // At most a refusal of two or more bytes for each message.
        assert!(side.take_output().len() <= 2 + 12 * 11);
    }
    assert!(ends[0] > 1000 && ends[1] > 1000, "{ends:?}");
}
