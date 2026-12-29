// gossipsub, by which the nodes of a network pass on messages in topics.

mod config;
mod copies;
mod peer;
mod quick;
mod random;
mod records;
mod router;
mod score;
mod timing;
mod waiting;
mod waste;

pub use config::{Clock, Config, ScoreConfig, TopicConfig, decay};
pub use peer::Version;
pub use records::{MessageId, Verdict};
pub use router::{Event, Gossipsub, Rules};

/// The names of the protocol, the newest first.
pub const PROTOCOLS: [&[u8]; 3] = [b"/meshsub/1.2.0", b"/meshsub/1.1.0", b"/meshsub/1.0.0"];

#[cfg(test)]
mod tests;
