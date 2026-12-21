// A libp2p connection from the first byte on, made of the other crates: multistream-select,
// Noise and yamux.

mod connection;

pub use connection::{Connection, ConnectionError, Event, NOISE, YAMUX};

#[cfg(test)]
mod tests;
