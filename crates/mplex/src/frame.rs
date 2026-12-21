// mplex's header: two varints. The first has a stream's number and, in its lowest three
// bits, a flag. The second is the length of the data that follows.

use p2p_wire::{put_varint, read_varint};

/// No message has more data.
pub const LONGEST_MESSAGE: u32 = 1024 * 1024;

/// What a message is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Opens a stream. The data is a name, which means nothing.
    Open,
    Data,
    /// The sender won't send more on a stream.
    Close,
    /// Cuts a stream off.
    Reset,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Header {
    pub kind: Kind,
    /// Whether the sender has opened the stream. Both sides may use the same number, so
    /// only the two together say which stream it is.
    pub by_opener: bool,
    pub number: u64,
    pub length: u32,
}

/// The flag is unknown, the message is too long, or a number is no varint.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BadHeader;

impl Header {
    /// Reads the header that `bytes` starts with, and gives it with the bytes after it. It
    /// gives nothing if the bytes end too early, which are less than 18 then.
    pub fn read(bytes: &[u8]) -> Result<Option<(Header, &[u8])>, BadHeader> {
        let (first, size) = match read_varint(bytes) {
            Ok(Some(found)) => found,
            Ok(None) => return Ok(None),
            Err(_) => return Err(BadHeader),
        };
        let (kind, by_opener) = match first & 7 {
            0 => (Kind::Open, true),
            1 => (Kind::Data, false),
            2 => (Kind::Data, true),
            3 => (Kind::Close, false),
            4 => (Kind::Close, true),
            5 => (Kind::Reset, false),
            6 => (Kind::Reset, true),
            _ => return Err(BadHeader),
        };
        let Some(rest) = bytes.get(size..) else {
            return Ok(None);
        };
        let (length, size) = match read_varint(rest) {
            Ok(Some(found)) => found,
            Ok(None) => return Ok(None),
            Err(_) => return Err(BadHeader),
        };
        if length > LONGEST_MESSAGE as u64 {
            return Err(BadHeader);
        }
        let Some(rest) = rest.get(size..) else {
            return Ok(None);
        };
        let header = Header {
            kind,
            by_opener,
            number: first >> 3,
            length: length as u32,
        };
        Ok(Some((header, rest)))
    }

    pub fn write(&self, out: &mut Vec<u8>) {
        let flag = match (self.kind, self.by_opener) {
            (Kind::Open, _) => 0,
            (Kind::Data, false) => 1,
            (Kind::Data, true) => 2,
            (Kind::Close, false) => 3,
            (Kind::Close, true) => 4,
            (Kind::Reset, false) => 5,
            (Kind::Reset, true) => 6,
        };
        put_varint(out, self.number << 3 | flag);
        put_varint(out, self.length as u64);
    }
}
