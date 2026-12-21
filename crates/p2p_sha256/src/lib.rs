// SHA-256 and HMAC-SHA256.

mod sha256;

pub use sha256::{Hasher, hmac_sha256, sha256};

#[cfg(test)]
mod tests;
