// A libp2p connection from the first byte on, made of the other crates: multistream-select,
// Noise, yamux and mplex.

mod connection;
mod multiplexer;

pub use connection::{Connection, ConnectionError, Event, NOISE};
pub use multiplexer::{MPLEX, YAMUX};

#[cfg(test)]
mod tests;
