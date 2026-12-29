// The crate's small tests. They are apart from the code, because all of that is proved
// never to panic, and a test that fails has to.

use crate::frame::*;
use crate::*;

const CONFIG: Config = Config {
    window: FIRST_WINDOW,
    most_streams: 3,
};

fn frame(kind: u8, flags: u16, stream: u32, length: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let header = Header {
        kind,
        flags,
        stream,
        length,
    };
    header.write(&mut out);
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
    // The layout of the specification: version, type, flags, stream and length.
    let bytes = frame(WINDOW, SYN | RST, 0x01020304, 0x05060708);
    assert_eq!(bytes, [0, 1, 0, 9, 1, 2, 3, 4, 5, 6, 7, 8]);
    let mut other: [u8; 12] = bytes.try_into().unwrap();
    assert_eq!(Header::read(&other).unwrap().stream, 0x01020304);
    other[1] = 4;
    assert_eq!(Header::read(&other), None);
    other[1] = 1;
    other[0] = 1;
    assert_eq!(Header::read(&other), None);
}

#[test]
fn a_stream_from_start_to_end() {
    let mut first = Yamux::new(true, CONFIG);
    let mut second = Yamux::new(false, CONFIG);
    let id = first.open().unwrap();
    assert_eq!(id, 1);
    assert!(first.send(id, b"hello"));
    let sent = first.take_output();
    let mut expected = frame(WINDOW, SYN, 1, 0);
    expected.extend(frame(DATA, 0, 1, 5));
    expected.extend(b"hello");
    assert_eq!(sent, expected);
    let events = second.receive(&sent).unwrap();
    assert_eq!(
        events,
        [Event::Opened(1), Event::Data(1, b"hello".to_vec())]
    );
    second.send(1, b"you too");
    second.finish(1);
    assert!(!second.send(1, b"more"));
    let sent = second.take_output();
    let events = first.receive(&sent).unwrap();
    assert_eq!(
        events,
        [Event::Data(1, b"you too".to_vec()), Event::Finished(1)]
    );
    first.finish(1);
    let sent = first.take_output();
    assert_eq!(sent, frame(DATA, FIN, 1, 0));
    assert_eq!(second.receive(&sent).unwrap(), [Event::Finished(1)]);
    // Both have forgotten it, and the numbers go on.
    assert!(!first.send(1, b"more"));
    assert_eq!(first.open(), Some(3));
    assert_eq!(second.open(), Some(2));
}

#[test]
fn data_waits_for_the_window() {
    for window in [FIRST_WINDOW, 1 << 20] {
        let config = Config {
            window,
            most_streams: 3,
        };
        let mut first = Yamux::new(true, config);
        let mut second = Yamux::new(false, config);
        let id = first.open().unwrap();
        let text: Vec<u8> = (0..5_000_000u32).map(|i| (i % 253) as u8).collect();
        second.receive(&first.take_output()).unwrap();
        first.receive(&second.take_output()).unwrap();
        first.send(id, &text);
        first.finish(id);
        assert_eq!(first.waiting(id), text.len() - window as usize);
        let mut got = Vec::new();
        let mut finished = false;
        for _ in 0..200 {
            let sent = first.take_output();
            for event in second.receive(&sent).unwrap() {
                match event {
                    Event::Data(1, data) => {
                        got.extend_from_slice(&data);
                        second.consumed(1, data.len());
                    }
                    Event::Finished(1) => finished = true,
                    other => panic!("{other:?}"),
                }
            }
            first.receive(&second.take_output()).unwrap();
        }
        assert!(finished && got == text);
        assert_eq!(first.waiting(id), 0);
    }
}

/// A side that has a stream with so many bytes waiting, beyond the first window.
fn with_waiting(size: usize) -> (Yamux, Vec<u8>) {
    let mut side = Yamux::new(false, CONFIG);
    side.receive(&frame(WINDOW, SYN, 1, 0)).unwrap();
    let text: Vec<u8> = (0..FIRST_WINDOW as usize + size)
        .map(|i| (i % 253) as u8)
        .collect();
    assert!(side.send(1, &text));
    side.take_output();
    assert_eq!(side.waiting(1), size);
    (side, text[FIRST_WINDOW as usize..].to_vec())
}

/// The data in frames for stream 1, without their headers.
fn data_in(mut frames: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some((header, rest)) = frames.split_first_chunk() {
        let header = Header::read(header).unwrap();
        assert_eq!((header.kind, header.stream), (DATA, 1));
        let (data, after) = rest.split_at(header.length as usize);
        out.extend_from_slice(data);
        frames = after;
    }
    out
}

/// What waits is moved less often than it is sent, whatever the updates let out. And no
/// more is kept of what was sent than of what waits.
#[test]
fn updates_let_out_what_waits() {
    for most in [1, 100, 5000, 70_000] {
        let mut numbers = Numbers(most as u64);
        let (mut side, mut text) = with_waiting(300_000);
        let mut got = Vec::new();
        // The first window has let out some already.
        let (mut sent, mut moved) = (FIRST_WINDOW as usize, 0);
        for round in 0.. {
            // With updates of one byte it would take long to the end.
            if got.len() == text.len() || round == 200_000 {
                break;
            }
            if numbers.below(1000) == 0 && text.len() < 600_000 {
                let more = vec![round as u8; numbers.below(10_000)];
                assert!(side.send(1, &more));
                text.extend(more);
            }
            let place = side.streams[0].waiting.as_ptr();
            let size = 1 + numbers.below(most);
            side.receive(&frame(WINDOW, 0, 1, size as u32)).unwrap();
            let left = side.waiting(1);
            if side.streams[0].waiting.as_ptr() != place {
                moved += left;
            }
            let data = data_in(&side.take_output());
            assert_eq!(data.len(), size.min(text.len() - got.len()));
            sent += data.len();
            got.extend(data);
            assert_eq!(left, text.len() - got.len());
            assert!(moved <= sent, "{moved} {sent}");
            assert!(side.streams[0].waiting.len() <= 2 * left);
        }
        assert!(text.starts_with(&got) && got.len() > 150_000);
    }
}

/// Updates that add nothing, that are for no stream, and that add more than fits.
#[test]
fn updates_of_any_size() {
    let (mut side, text) = with_waiting(100_000);
    let place = side.streams[0].waiting.as_ptr();
    for update in [
        frame(WINDOW, 0, 1, 0),
        frame(DATA, 0, 1, 0),
        frame(WINDOW, 0, 3, 0),
        frame(WINDOW, 0, 3, u32::MAX),
        frame(WINDOW, ACK, 1, 0),
    ] {
        assert_eq!(side.receive(&update.repeat(100)), Ok(Vec::new()));
        assert_eq!(side.take_output(), Vec::new());
    }
    assert_eq!(side.streams[0].waiting.as_ptr(), place);
    assert_eq!(side.waiting(1), text.len());
    // No stream may have the number 0, whatever is said of it.
    let (mut other, _) = with_waiting(1);
    assert_eq!(other.receive(&frame(WINDOW, 0, 0, 0)), Err(BrokenRules));
    // The window stays at the most that fits, and doesn't start again from zero.
    side.receive(&frame(WINDOW, 0, 1, u32::MAX)).unwrap();
    assert_eq!(data_in(&side.take_output()), text);
    let more = text.len() as u32 + 1;
    assert_eq!(side.receive(&frame(WINDOW, 0, 1, more)), Ok(Vec::new()));
    for _ in 0..20 {
        side.send(1, &text);
        assert_eq!(data_in(&side.take_output()), text);
    }
    assert_eq!(side.waiting(1), 0);
}

/// The end of a stream comes after all that waited, and the stream is forgotten then if the
/// other side had finished before.
#[test]
fn the_end_waits_for_the_window() {
    for is_first in [true, false] {
        let (mut side, text) = with_waiting(50_000);
        let end = frame(WINDOW, FIN, 1, 0);
        if is_first {
            assert_eq!(side.receive(&end).unwrap(), [Event::Finished(1)]);
        }
        side.finish(1);
        side.receive(&frame(WINDOW, 0, 1, 49_999)).unwrap();
        assert_eq!(data_in(&side.take_output()), text[..49_999]);
        assert_eq!(side.waiting(1), 1);
        assert_eq!(side.receive(&frame(WINDOW, 0, 1, 7)), Ok(Vec::new()));
        let mut expected = frame(DATA, 0, 1, 1);
        expected.push(text[49_999]);
        expected.extend(frame(DATA, FIN, 1, 0));
        assert_eq!(side.take_output(), expected);
        assert_eq!(side.streams.len(), !is_first as usize);
        if !is_first {
            assert_eq!(side.receive(&end).unwrap(), [Event::Finished(1)]);
            assert_eq!(side.streams.len(), 0);
        }
    }
}

#[test]
fn a_reader_that_does_not_read() {
    let mut second = Yamux::new(false, CONFIG);
    let mut input = frame(WINDOW, SYN, 1, 0);
    input.extend(frame(DATA, 0, 1, FIRST_WINDOW));
    input.extend(vec![7; FIRST_WINDOW as usize]);
    second.receive(&input).unwrap();
    // The window is used up, so one byte more is too much.
    assert_eq!(second.receive(&frame(DATA, 0, 1, 1)), Err(BrokenRules));
    let output = second.take_output();
    assert!(output.ends_with(&frame(GO_AWAY, 0, 0, 1)));
    assert_eq!(second.receive(&[]), Err(BrokenRules));
    assert_eq!(second.open(), None);
}

#[test]
fn streams_that_are_cut_off() {
    let mut first = Yamux::new(true, CONFIG);
    let id = first.open().unwrap();
    first.reset(id);
    first.take_output();
    // What the other side sent before it knew is dropped.
    let mut input = frame(DATA, ACK, id, 4);
    input.extend(b"late");
    input.extend(frame(WINDOW, 0, id, 9));
    input.extend(frame(PING, SYN, 0, 77));
    assert_eq!(first.receive(&input), Ok(Vec::new()));
    assert_eq!(first.take_output(), frame(PING, ACK, 0, 77));
    let id = first.open().unwrap();
    let cut = first.receive(&frame(WINDOW, RST, id, 0)).unwrap();
    assert_eq!(cut, [Event::Reset(id)]);
    assert!(!first.send(id, b"x"));
}

#[test]
fn too_many_streams() {
    let mut second = Yamux::new(false, CONFIG);
    for i in 0..5 {
        let id = 2 * i + 1;
        let events = second.receive(&frame(DATA, SYN, id, 0)).unwrap();
        assert_eq!(events.len(), (i < 3) as usize);
        let flags = if i < 3 { ACK } else { RST };
        assert_eq!(second.take_output(), frame(WINDOW, flags, id, 0));
    }
    let mut first = Yamux::new(true, CONFIG);
    for _ in 0..256 {
        first.open().unwrap();
    }
    assert_eq!(first.open(), None);
    // Once one is accepted there is room again.
    first.receive(&frame(WINDOW, ACK, 1, 0)).unwrap();
    assert!(first.open().is_some());
    let gone = first.receive(&frame(GO_AWAY, 0, 0, 0)).unwrap();
    assert_eq!(gone, [Event::GoAway(0)]);
    first.receive(&frame(WINDOW, ACK, 3, 0)).unwrap();
    assert_eq!(first.open(), None);
}

#[test]
fn broken_rules() {
    let open = frame(WINDOW, SYN, 1, 0);
    for bad in [
        // A number of the wrong side, a stream that is open, and stream 0.
        frame(WINDOW, SYN, 2, 0),
        open.clone(),
        frame(DATA, 0, 0, 1),
        frame(PING, SYN, 1, 1),
        frame(GO_AWAY, 0, 1, 1),
        vec![1; 12],
        [frame(DATA, FIN, 1, 0), frame(DATA, 0, 1, 1)].concat(),
        frame(DATA, RST, 1, 1),
    ] {
        let mut second = Yamux::new(false, CONFIG);
        second.receive(&open).unwrap();
        assert_eq!(second.receive(&bad), Err(BrokenRules), "{bad:?}");
    }
}

/// Two sides open streams, send, finish and cut off at random. All that was sent has to
/// arrive in order, however the bytes are cut into pieces.
#[test]
fn many_streams_at_random() {
    for seed in 1..=60 {
        let mut numbers = Numbers(seed);
        let config = Config {
            window: FIRST_WINDOW,
            most_streams: 1000,
        };
        let mut sides = [Yamux::new(true, config), Yamux::new(false, config)];
        // What each side has sent and got on each stream.
        let mut sent = [vec![Vec::new(); 200], vec![Vec::new(); 200]];
        let mut got = sent.clone();
        let mut open = [Vec::new(), Vec::new()];
        let mut reset = [false; 200];
        let mut ended = [vec![false; 200], vec![false; 200]];
        let mut wires = [Vec::new(), Vec::new()];
        for round in 0..3000 {
            let me = numbers.below(2);
            if round < 2000 {
                match numbers.below(10) {
                    0 if open[me].len() < 40 => {
                        let id = sides[me].open().unwrap();
                        open[me].push(id);
                    }
                    1..=5 if !open[me].is_empty() => {
                        let id = open[me][numbers.below(open[me].len())];
                        let size = numbers.below(60_000);
                        let data: Vec<u8> = (0..size).map(|_| numbers.below(256) as u8).collect();
                        if sides[me].send(id, &data) {
                            sent[me][id as usize].extend(data);
                        }
                    }
                    6 if !open[me].is_empty() => {
                        let id = open[me][numbers.below(open[me].len())];
                        if numbers.below(4) == 0 {
                            sides[me].reset(id);
                            reset[id as usize] = true;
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
                    Event::Opened(id) => open[other].push(id),
                    Event::Data(id, data) => {
                        assert!(!ended[me][id as usize] || !data.is_empty());
                        got[other][id as usize].extend_from_slice(&data);
                        sides[other].consumed(id, data.len());
                    }
                    Event::Reset(id) => reset[id as usize] = true,
                    Event::Finished(id) => assert!(ended[me][id as usize]),
                    other => panic!("{other:?}"),
                }
            }
        }
        assert!(wires[0].is_empty() && wires[1].is_empty());
        for id in 0..200 {
            for me in 0..2 {
                let (sent, got) = (&sent[me][id], &got[1 - me][id]);
                assert!(sent.starts_with(got));
                assert!(reset[id] || sent == got, "{seed} {id}");
            }
        }
    }
}

/// Bytes at random never do harm, and what is sent stays small.
#[test]
fn noise_as_input() {
    let mut numbers = Numbers(99);
    let mut ends = [0; 2];
    for _ in 0..20_000 {
        let mut side = Yamux::new(numbers.below(2) == 0, CONFIG);
        side.open();
        let mut input = Vec::new();
        for _ in 0..numbers.below(12) {
            let length = [0, 1, 5, 300_000][numbers.below(4)];
            let flags = 1 << numbers.below(5) | 1 << numbers.below(5);
            let (kind, id) = (numbers.below(4) as u8, numbers.below(5) as u32);
            input.extend(frame(kind, flags & 15, id, length));
            if kind == DATA {
                input.extend(vec![1; numbers.below(6).min(length as usize)]);
            }
        }
        let mut is_good = true;
        for piece in input.chunks(1 + numbers.below(20)) {
            is_good &= side.receive(piece).is_ok();
        }
        ends[is_good as usize] += 1;
        assert!(side.take_output().len() <= 12 * 14);
    }
    assert!(ends[0] > 1000 && ends[1] > 1000, "{ends:?}");
}
