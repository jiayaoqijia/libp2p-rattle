// The part of protocol buffers that libp2p's messages need: numbers and byte strings.
//
// A reader goes through the fields of a message in a loop:
//
//     let mut rest = message;
//     while let Some((field, after)) = next_field(rest)? {
//         rest = after;
//         match field { .. }
//     }

use crate::varint::{put_framed, put_varint};

/// Why bytes are no message.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BadMessage;

/// A field with its number. Fields of other types are never used in libp2p, but later
/// versions of a message may have them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field<'a> {
    Number(u64, u64),
    Bytes(u64, &'a [u8]),
    Other,
}

/// A varint as protocol buffers have it, with up to ten bytes. It may be longer than it
/// has to be, and bits above the 64th are dropped.
fn read_loose(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let mut value = 0u64;
    let mut shift = 0u32;
    let mut rest = bytes;
    while let Some((byte, after)) = rest.split_first() {
        if shift > 63 {
            return None;
        }
        value |= ((*byte & 0x7f) as u64) << shift;
        shift += 7;
        rest = after;
        if *byte < 0x80 {
            return Some((value, rest));
        }
    }
    None
}

/// The first field of a message, and what comes after it. It gives nothing at the end.
pub fn next_field(message: &[u8]) -> Result<Option<(Field<'_>, &[u8])>, BadMessage> {
    if message.is_empty() {
        return Ok(None);
    }
    let Some((key, rest)) = read_loose(message) else {
        return Err(BadMessage);
    };
    let number = key >> 3;
    if number == 0 {
        return Err(BadMessage);
    }
    let skipped = match key & 7 {
        0 => {
            return match read_loose(rest) {
                Some((value, after)) => Ok(Some((Field::Number(number, value), after))),
                None => Err(BadMessage),
            };
        }
        2 => {
            let Some((length, rest)) = read_loose(rest) else {
                return Err(BadMessage);
            };
            if length > rest.len() as u64 {
                return Err(BadMessage);
            }
            return match rest.split_at_checked(length as usize) {
                Some((bytes, after)) => Ok(Some((Field::Bytes(number, bytes), after))),
                None => Err(BadMessage),
            };
        }
        1 => 8,
        5 => 4,
        _ => return Err(BadMessage),
    };
    match rest.split_at_checked(skipped) {
        Some((_, after)) => Ok(Some((Field::Other, after))),
        None => Err(BadMessage),
    }
}

/// Appends a number.
pub fn put_number(out: &mut Vec<u8>, number: u32, value: u64) {
    put_varint(out, (number as u64) << 3);
    put_varint(out, value);
}

/// Appends a byte string, a text or a message within the message.
pub fn put_bytes(out: &mut Vec<u8>, number: u32, bytes: &[u8]) {
    put_varint(out, (number as u64) << 3 | 2);
    put_framed(out, bytes);
}
