// identify 1.0.0, by which nodes tell each other who they are and what they speak.

mod message;

pub use message::{IDENTIFY, IDENTIFY_PUSH, Info, LARGEST_INFO};

#[cfg(test)]
mod tests;
