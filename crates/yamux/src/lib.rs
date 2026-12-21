// yamux 1.0.0, which carries many streams on one connection.

mod connection;
mod frame;

pub use connection::{BrokenRules, Config, Event, FIRST_WINDOW, Yamux};
pub use frame::Header;

#[cfg(test)]
mod tests;
