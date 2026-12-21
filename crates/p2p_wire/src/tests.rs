// The crate's small tests. They are apart from the code, because all of that is proved
// never to panic, and a test that fails has to.

use crate::*;

/// The examples of the multiformats' specification.
#[test]
fn varints_of_the_specification() {
    let cases: [(u64, &[u8]); 6] = [
        (1, &[0x01]),
        (127, &[0x7f]),
        (128, &[0x80, 0x01]),
        (255, &[0xff, 0x01]),
        (300, &[0xac, 0x02]),
        (16384, &[0x80, 0x80, 0x01]),
    ];
    for (value, bytes) in cases {
        let mut out = Vec::new();
        put_varint(&mut out, value);
        assert_eq!(out, bytes);
        assert_eq!(read_varint(bytes), Ok(Some((value, bytes.len()))));
        for end in 0..bytes.len() {
            assert_eq!(read_varint(&bytes[..end]), Ok(None));
        }
    }
    // The specification's example of one that could be shorter.
    assert_eq!(read_varint(&[0x81, 0x00]), Err(BadVarint));
    assert_eq!(read_varint(&[0]), Ok(Some((0, 1))));
}

#[test]
fn the_largest_varints() {
    let mut most = vec![0xff; 8];
    most.push(0x7f);
    assert_eq!(read_varint(&most), Ok(Some(((1 << 63) - 1, 9))));
    assert_eq!(read_varint(&[0xff; 8]), Ok(None));
    assert_eq!(read_varint(&[0xff; 9]), Err(BadVarint));
    assert_eq!(read_varint(&[0xff; 10]), Err(BadVarint));
    for shift in 0..63 {
        let mut out = Vec::new();
        put_varint(&mut out, 1 << shift);
        assert_eq!(read_varint(&out), Ok(Some((1 << shift, out.len()))));
    }
}

#[test]
fn messages_with_a_length() {
    let mut out = Vec::new();
    put_framed(&mut out, b"one");
    put_framed(&mut out, b"");
    assert_eq!(read_framed(&out, 3), Framed::Message(b"one", b"\0"));
    assert_eq!(read_framed(&out, 2), Framed::Bad);
    assert_eq!(read_framed(&out[..3], 3), Framed::Part);
    assert_eq!(read_framed(&out[4..], 0), Framed::Message(b"", b""));
    assert_eq!(read_framed(&[], 3), Framed::Part);
}

/// The examples of the protocol buffers' documentation: 150 in field 1, the text
/// "testing" in field 2, and a message in field 3.
#[test]
fn fields_of_the_documentation() {
    assert_eq!(
        next_field(&[0x08, 0x96, 0x01]),
        Ok(Some((Field::Number(1, 150), &[][..])))
    );
    let text = b"\x12\x07testing";
    assert_eq!(
        next_field(text),
        Ok(Some((Field::Bytes(2, b"testing"), &[][..])))
    );
    let mut out = Vec::new();
    put_number(&mut out, 1, 150);
    assert_eq!(out, [0x08, 0x96, 0x01]);
    let mut outer = Vec::new();
    put_bytes(&mut outer, 3, &out);
    assert_eq!(outer, [0x1a, 0x03, 0x08, 0x96, 0x01]);
}

#[test]
fn fields_of_other_types() {
    let message = [9, 1, 2, 3, 4, 5, 6, 7, 8, 21, 1, 2, 3, 4, 0x18, 7];
    let (field, rest) = next_field(&message).unwrap().unwrap();
    assert_eq!(field, Field::Other);
    let (field, rest) = next_field(rest).unwrap().unwrap();
    assert_eq!(field, Field::Other);
    assert_eq!(next_field(rest), Ok(Some((Field::Number(3, 7), &[][..]))));
    assert_eq!(next_field(&[]), Ok(None));
    // Cut off, a group, a field zero, and a varint with eleven bytes.
    for bad in [
        &[8][..],
        &[0x12, 5, 1],
        &[9, 1],
        &[0x0b],
        &[0, 1],
        &[0xff; 11],
    ] {
        assert_eq!(next_field(bad), Err(BadMessage));
    }
    let long = [
        0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 1,
    ];
    assert_eq!(
        next_field(&long),
        Ok(Some((Field::Number(1, u64::MAX), &[][..])))
    );
}
