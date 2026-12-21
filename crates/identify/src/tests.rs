// The crate's small tests. They are apart from the code, because all of that is proved
// never to panic, and a test that fails has to.

use crate::*;
use p2p_address::{Multiaddr, SecretKey};

fn info() -> Info {
    let key = SecretKey::new(&[3; 32], &[4; 32]).unwrap();
    Info {
        key: Some(*key.public()),
        addresses: vec![Multiaddr::from_text("/ip4/10.0.0.1/tcp/9000").unwrap()],
        protocols: vec![b"/meshsub/1.1.0".to_vec(), IDENTIFY.to_vec()],
        observed: Multiaddr::from_text("/ip6/::1/tcp/4"),
        protocol_version: b"eth2/1.0.0".to_vec(),
        agent: b"test".to_vec(),
    }
}

#[test]
fn there_and_back() {
    let message = info().write();
    // The fields' numbers are those of the specification.
    assert_eq!(message[..4], [0x0a, 37, 0x08, 0x02]);
    assert!(message.ends_with(b"\x2a\x0aeth2/1.0.0\x32\x04test"));
    let read = Info::read(&message).unwrap();
    assert!(read.key == info().key && read.addresses == info().addresses);
    assert!(read.protocols == info().protocols && read.observed == info().observed);
    assert_eq!(read.agent, b"test");
    assert_eq!(read.protocol_version, b"eth2/1.0.0");
    assert_eq!(read.write(), message);
}

#[test]
fn cut_off_at_any_place() {
    let message = info().write();
    let mut whole = 0;
    for end in 0..message.len() {
        if let Some(read) = Info::read(&message[..end]) {
            assert_eq!(read.key.is_some(), end > 0);
            whole += 1;
        }
    }
    // Only where one field ends and the next starts, and at the start.
    assert_eq!(whole, 7);
}

#[test]
fn what_is_unknown_is_left_out() {
    // A key of another kind, an address of another kind, and a later field.
    let message = b"\x0a\x04\x08\x01\x12\x00\x12\x02\x05\x01\x42\x01x\x32\x01a";
    let read = Info::read(message).unwrap();
    assert!(read.key.is_none() && read.addresses.is_empty());
    assert_eq!(read.agent, b"a");
    let many = b"\x1a\x01x".repeat(1000);
    assert_eq!(Info::read(&many).unwrap().protocols.len(), 256);
    assert!(Info::read(&vec![0; LARGEST_INFO + 1]).is_none());
    let mut long = vec![0x32, 0xe8, 0x07];
    long.extend(vec![b'x'; 1000]);
    assert_eq!(Info::read(&long).unwrap().agent.len(), 256);
}
