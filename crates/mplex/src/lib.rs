// mplex 6.7.0, which carries many streams on one connection, and has no flow control.

mod connection;
mod frame;

pub use connection::{BrokenRules, Config, Event, Mplex};
pub use frame::{BadHeader, Header, Kind, LONGEST_MESSAGE};

#[cfg(test)]
mod tests;
