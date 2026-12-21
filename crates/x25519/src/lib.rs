// X25519, the Diffie-Hellman function of RFC 7748.

mod curve;

pub use curve::{agree, public_key, x25519};

#[cfg(test)]
mod tests;
