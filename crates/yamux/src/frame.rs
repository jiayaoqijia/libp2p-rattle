// yamux's header: 12 bytes, with a version, a type, two bytes of flags, a stream's number
// and a length. The numbers are big-endian.

pub const DATA: u8 = 0;
pub const WINDOW: u8 = 1;
pub const PING: u8 = 2;
pub const GO_AWAY: u8 = 3;

pub const SYN: u16 = 1;
pub const ACK: u16 = 2;
pub const FIN: u16 = 4;
pub const RST: u16 = 8;

pub const HEADER: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Header {
    pub kind: u8,
    pub flags: u16,
    pub stream: u32,
    /// The size of the data, what is added to a window, a ping's number, or the reason to
    /// go away.
    pub length: u32,
}

impl Header {
    /// Reads a header, whose version has to be 0 and whose type has to be known.
    pub fn read(b: &[u8; HEADER]) -> Option<Header> {
        let kind = b[1];
        if b[0] != 0 || kind > GO_AWAY {
            return None;
        }
        Some(Header {
            kind,
            flags: u16::from_be_bytes([b[2], b[3]]),
            stream: u32::from_be_bytes([b[4], b[5], b[6], b[7]]),
            length: u32::from_be_bytes([b[8], b[9], b[10], b[11]]),
        })
    }

    pub fn write(&self, out: &mut Vec<u8>) {
        out.push(0);
        out.push(self.kind);
        out.extend_from_slice(&self.flags.to_be_bytes());
        out.extend_from_slice(&self.stream.to_be_bytes());
        out.extend_from_slice(&self.length.to_be_bytes());
    }

    pub fn has(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }
}
