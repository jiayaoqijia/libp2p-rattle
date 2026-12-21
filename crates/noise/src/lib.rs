// The encryption of libp2p's connections: Noise XX with X25519, ChaCha20-Poly1305 and
// SHA-256, and in it the identity key of each node.
//
// Nothing here makes random numbers. The caller gives them with each handshake.

mod pattern;
mod session;

pub use pattern::{Cipher, Handshake, TAG};
pub use session::{Entropy, NoiseError, Opening, Session};

#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "../../../tests/vectors/src/noise.rs"]
mod vectors;
