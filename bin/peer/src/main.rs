// A small peer over TCP, which joins a topic of the beacon chain and shows what comes.

mod commands;
mod ethereum;
mod link;
#[cfg(test)]
mod tests;

/// The time. `never_panics.rt` has this with calls that Rust's library doesn't have.
mod clock {
    use std::thread::sleep;
    use std::time::{Duration, UNIX_EPOCH};

    /// Milliseconds since 1970, or zero if Linux doesn't say.
    pub fn milliseconds() -> u64 {
        match UNIX_EPOCH.elapsed() {
            Ok(time) => time.as_millis() as u64,
            Err(_) => 0,
        }
    }

    /// Waits for so many milliseconds.
    pub fn rest(time: u64) {
        sleep(Duration::from_millis(time));
    }
}

use std::process::ExitCode;

fn main() -> ExitCode {
    commands::main()
}
