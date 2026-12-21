// The crate's small tests. They are apart from the code, because all of that is proved
// never to panic, and a test that fails has to.

use crate::*;

fn names(names: &[&str]) -> Vec<Vec<u8>> {
    names.iter().map(|name| name.as_bytes().to_vec()).collect()
}

/// Passes bytes back and forth, `step` at a time, until nothing more is said.
fn talk(dials: &[&str], listens: &[&str], step: usize) -> (Outcome, Outcome) {
    let mut to_listener = Vec::new();
    let mut dialer = Negotiation::dial(names(dials), &mut to_listener);
    let mut listener = Negotiation::listen(names(listens));
    let (mut first, mut second) = (Outcome::Waiting, Outcome::Waiting);
    while !to_listener.is_empty() {
        let mut to_dialer = Vec::new();
        for piece in to_listener.chunks(step) {
            if second == Outcome::Waiting {
                second = listener.receive(piece, &mut to_dialer);
            }
        }
        to_listener.clear();
        for piece in to_dialer.chunks(step) {
            if first == Outcome::Waiting {
                first = dialer.receive(piece, &mut to_listener);
            }
        }
    }
    (first, second)
}

/// The bytes that the specification shows.
#[test]
fn bytes_of_the_specification() {
    let mut out = Vec::new();
    Negotiation::dial(names(&["/noise"]), &mut out);
    assert_eq!(out, b"\x13/multistream/1.0.0\n\x07/noise\n");
    let mut answer = Vec::new();
    let mut listener = Negotiation::listen(names(&["/tls/1.0.0"]));
    assert_eq!(listener.receive(&out, &mut answer), Outcome::Waiting);
    assert_eq!(answer, b"\x13/multistream/1.0.0\n\x03na\n");
}

#[test]
fn both_agree() {
    for step in 1..60 {
        let (first, second) = talk(&["/b", "/c", "/a"], &["/d", "/a"], step);
        assert_eq!(first, Outcome::Agreed(2, Vec::new()));
        assert_eq!(second, Outcome::Agreed(1, Vec::new()));
        let (first, second) = talk(&["/b", "/c"], &["/a"], step);
        assert_eq!(first, Outcome::Failed);
        assert_eq!(second, Outcome::Waiting);
    }
}

#[test]
fn bytes_after_the_negotiation() {
    let mut out = Vec::new();
    let mut dialer = Negotiation::dial(names(&["/noise"]), &mut out);
    // It doesn't wait for the answer.
    out.extend_from_slice(b"hello");
    let mut answer = Vec::new();
    let mut listener = Negotiation::listen(names(&["/noise"]));
    let agreed = Outcome::Agreed(0, b"hello".to_vec());
    assert_eq!(listener.receive(&out, &mut answer), agreed);
    answer.extend_from_slice(b"you too");
    let agreed = Outcome::Agreed(0, b"you too".to_vec());
    assert_eq!(dialer.receive(&answer, &mut Vec::new()), agreed);
    assert_eq!(dialer.receive(b"", &mut Vec::new()), Outcome::Failed);
}

#[test]
fn what_is_no_negotiation() {
    let good = b"\x13/multistream/1.0.0\n";
    for bad in [
        &b"\x13/multistream/1.0.1\n"[..],
        b"\x13/multistream/1.0.0 ",
        b"GET / HTTP/1.1\r\n\r\n",
        b"\0",
        b"\xff\xff\x03",
        b"\x80\0",
        b"\x01\n",
    ] {
        let mut listener = Negotiation::listen(names(&["/noise"]));
        let mut outcome = listener.receive(bad, &mut Vec::new());
        if outcome == Outcome::Waiting {
            outcome = listener.receive(&[0; 100], &mut Vec::new());
        }
        assert_eq!(outcome, Outcome::Failed, "{bad:?}");
    }
    let mut dialer = Negotiation::dial(names(&["/a"]), &mut Vec::new());
    assert_eq!(dialer.receive(good, &mut Vec::new()), Outcome::Waiting);
    // An answer with another protocol than the one that was proposed.
    assert_eq!(
        dialer.receive(b"\x03/b\n", &mut Vec::new()),
        Outcome::Failed
    );
    let mut nothing = Negotiation::dial(Vec::new(), &mut Vec::new());
    assert_eq!(nothing.receive(good, &mut Vec::new()), Outcome::Failed);
}

/// Neither side goes on for ever.
#[test]
fn endless_proposals() {
    let many: Vec<Vec<u8>> = (0..200).map(|i| format!("/{i}").into_bytes()).collect();
    let mut out = Vec::new();
    let mut dialer = Negotiation::dial(many, &mut out);
    let mut refusals = b"\x13/multistream/1.0.0\n".to_vec();
    for _ in 0..200 {
        refusals.extend_from_slice(b"\x03na\n");
    }
    assert_eq!(dialer.receive(&refusals, &mut out), Outcome::Failed);
    let mut proposals = b"\x13/multistream/1.0.0\n".to_vec();
    for _ in 0..200 {
        proposals.extend_from_slice(b"\x03/x\n");
    }
    let mut answer = Vec::new();
    let mut listener = Negotiation::listen(names(&["/noise"]));
    assert_eq!(listener.receive(&proposals, &mut answer), Outcome::Failed);
    assert_eq!(answer.len(), 20 + 4 * 64);
}
