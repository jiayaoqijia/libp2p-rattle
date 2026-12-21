# Contributing

Issues and pull requests are welcome.

## Before you send a change

```sh
cargo fmt --check
cargo clippy --release --all-targets
cargo test --release
bazel build //...    # if you have Rattle
```

If the change is about what goes over the wire, also run it with real clients, as
[docs/TESTS.md](docs/TESTS.md#a-private-network) says, and write in the pull request what you
ran and what came out. There is no CI here.

## Rules

- No dependencies, no `unsafe`, no axioms, no foreign code and no unproved modules. The
  claims in the [README](README.md) rest on this.
- Input is hostile. It may give an error, but never a panic, and it can't make a node keep
  more than a fixed amount for each peer. Each list that a peer can add to needs a limit.
- The crates open no sockets, read no clocks, make no random numbers and start no threads.
- If the build refuses a change, `bazel run //crates/yamux:yamux.dev` names the line. Give
  each function checks of its own, such as `get` for an index, since a caller's checks don't
  count in it. A `while` needs its invariant in `proofs/Invariants.antt`, and a `for` mostly
  doesn't. Don't take `#![total]` out of `src/total.rt`.
- A module that is new in `src/lib.rs` goes into `src/total.rt` too. Neither has code of its
  own. The exceptions are what only Cargo builds: `crates/chacha20_poly1305/src/plain.rs`
  stands in for the proved cipher, which stable `rustc` can't read, and `clock` in
  `bin/peer/src/main.rs` for the parts of Rattle's library that can't panic.
- Write plain loops and short comments. People and the prover both have to follow the code.
  The sources have to compile with stable `rustc` too.
- Don't copy code from other implementations. Ideas are fine, with credit in
  [docs/DESIGN.md](docs/DESIGN.md). Anything else that comes from elsewhere goes into
  [THIRD_PARTY.md](THIRD_PARTY.md), with its license.
- If a number in `docs` changes, measure it again and say how.
- A bug fix comes with a test that fails without it.

By sending a change, you agree that it is under the
[GNU General Public License, version 3](LICENSE), like the rest.
