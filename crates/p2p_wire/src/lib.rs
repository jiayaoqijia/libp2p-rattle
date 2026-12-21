// The two encodings that all of libp2p's messages are made of: unsigned varints, and
// protocol buffers.

mod protobuf;
mod varint;

pub use protobuf::{BadMessage, Field, next_field, put_bytes, put_number};
pub use varint::{BadVarint, Framed, put_framed, put_varint, read_framed, read_varint};

#[cfg(test)]
mod tests;
