// Unsigned varints, after the multiformats' specification: seven bits in each byte, the
// lowest first, and a top bit that says whether more bytes follow.

/// Why bytes are no varint: it isn't as short as it could be, or has more than 63 bits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BadVarint;

/// Reads the number that `bytes` starts with, and how many bytes it takes. It gives
/// nothing if the bytes end too early.
pub fn read_varint(bytes: &[u8]) -> Result<Option<(u64, usize)>, BadVarint> {
    let mut value = 0u64;
    let mut size = 0;
    for byte in bytes {
        // The highest bits that nine bytes hold are those from 56 on.
        if size >= 9 {
            return Err(BadVarint);
        }
        value |= ((*byte & 0x7f) as u64) << (7 * size as u32);
        size += 1;
        if *byte < 0x80 {
            if *byte == 0 && size > 1 {
                return Err(BadVarint);
            }
            return Ok(Some((value, size)));
        }
    }
    if size >= 9 {
        return Err(BadVarint);
    }
    Ok(None)
}

pub fn put_varint(out: &mut Vec<u8>, value: u64) {
    let mut left = value;
    while left >= 0x80 {
        out.push(left as u8 | 0x80);
        left >>= 7;
    }
    out.push(left as u8);
}

/// What a stream with a length before each message starts with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Framed<'a> {
    /// A whole message, and what comes after it.
    Message(&'a [u8], &'a [u8]),
    /// More bytes are needed.
    Part,
    /// The length is no number, or more than the limit.
    Bad,
}

/// Takes the first message from bytes in which each has its length before it.
pub fn read_framed(bytes: &[u8], limit: usize) -> Framed<'_> {
    match read_varint(bytes) {
        Err(BadVarint) => Framed::Bad,
        Ok(None) => Framed::Part,
        Ok(Some((length, size))) => {
            if length > limit as u64 {
                return Framed::Bad;
            }
            match bytes.get(size..) {
                Some(rest) => match rest.split_at_checked(length as usize) {
                    Some((message, after)) => Framed::Message(message, after),
                    None => Framed::Part,
                },
                None => Framed::Part,
            }
        }
    }
}

/// Appends a message with its length before it.
pub fn put_framed(out: &mut Vec<u8>, message: &[u8]) {
    put_varint(out, message.len() as u64);
    out.extend_from_slice(message);
}
