// ECDSA signatures on the curve secp256k1, which name the nodes of Ethereum.
//
// Nothing here runs in constant time, which is no loss for public data. The
// functions with a secret take a random number too, which splits the secret in
// two parts that differ each time. That is enough for the key that names a node
// to its peers, but don't sign transactions with this code.

mod base;
mod field;
mod point;
mod secp256k1;

pub use secp256k1::{Signature, compress, expand, is_low_s, public_key, sign, verify};

#[cfg(test)]
mod tests;
