// Checks the cryptography against public vectors, in the program that Rattle builds.

mod checks;
mod noise;

use std::process::ExitCode;

fn main() -> ExitCode {
    checks::main()
}
