// multistream-select 1.0, by which two nodes agree on a protocol.

mod negotiation;

pub use negotiation::{Negotiation, Outcome};

#[cfg(test)]
mod tests;
