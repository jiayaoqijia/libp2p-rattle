# Formal verification in libp2p-rattle: scope, assumptions, risks

This page says what the proofs are about, what they take for granted, and where they could
mislead you. It follows the one of
[eth-cl-rattle](https://github.com/alt-research/eth-cl-rattle/blob/main/SOUNDNESS.md).

What you would like to know is: *this code speaks libp2p, and nobody can fool or stop it.*
What is proved is less: *no input makes it panic, run forever or have undefined behavior.*

## What is proved

| Code | Claim | Where it is made |
|---|---|---|
| All 17 crates in `crates/` | No function panics, and each one ends, whatever its input | `#![total]` in `src/total.rt`, or in `src/lib.rt` for the cipher |
| The programs `bin/peer` and `tests/vectors` | They never panic, whatever comes from the network, the arguments and the files | `#![never_panics]` in `src/never_panics.rt` |
| `chacha`, `poly1305`, `chacha20_poly1305` | They compute what RFC 8439 defines, as written down in `specs/` | `ensures` in `src/lib.rt` |

There are no unproved modules, no axioms, no foreign code and no `unsafe`. You can check
that, and that no crate is left out. All of these print nothing:

```bash
grep -rnE "proved|axioms|cc_deps" --include=BUILD.bazel bin crates tests
grep -rnE "\b(unsafe|extern)\b" --include='*.rs' --include='*.rt' bin crates tests
grep -L '^#!\[total\]' crates/*/src/total.rt crates/*/src/lib.rt
```

`tools/break_proofs.py` breaks the code in many places and shows that the build refuses it.
[docs/TESTS.md](docs/TESTS.md#broken-code) has the result.

## What is not proved

| Property | What there is instead |
|---|---|
| The protocols are right: Noise, yamux, mplex, multistream-select, identify, gossipsub | Public vectors, the examples of the specifications, and runs with [five clients](docs/TESTS.md#a-private-network) |
| Nobody can pose as another node, or read a connection | Tests with wrong keys, signatures and changed bytes. The handshake as a whole has no proof. |
| secp256k1, X25519 and SHA-256 compute the right thing | Vectors. The arithmetic of X25519 wraps in case of an overflow, so it can't panic. That it never does wrap is argued in a comment, and not proved. |
| What a peer can make a node keep | Limits in the code, and tests of some. Nothing proves a bound, and a program that runs out of memory stops. |
| How long a call takes | Each one ends. Nothing is proved about how soon. |
| Secrets don't leak through time or memory | X25519 has no branch and no index that depends on a secret, in its source. ECDSA isn't constant-time: a random number splits the key in two parts for each signature. Nothing is wiped from memory. |
| What Cargo builds | Nothing. Those programs rely on `rustc`, and encrypt with `crates/chacha20_poly1305/src/plain.rs`, which has no proof at all. Use Cargo for tests and Bazel for the rest. |

## What the caller has to do right

- **Randomness.** `Entropy` has to be new and unpredictable for each connection. Nothing can
  check that. Who repeats it gives away the connection's keys.
- **`Rules`.** The hooks of gossipsub are your code. The proofs cover them only if they are
  part of a program that Rattle builds, as in `bin/peer`.
- **Verdicts.** Gossipsub passes on what you call valid. `bin/peer` calls each block valid
  that it can decompress, since it has no chain to check it with. That is good enough to try
  things out in a network of your own, and nowhere else.
- **Time.** It has to go forward, in milliseconds. If it doesn't, nothing panics, but scores
  and time limits mean little.
- **Limits.** Close connections that don't finish the handshake, and those above the number
  that you want. Look at `waiting` before you send more on a stream: what a slow peer doesn't
  take is kept, without a limit. `bin/peer` cuts off peers with more than 32 MiB waiting.
  With mplex, `waiting` only knows of what `take_output` hasn't given yet, so count what
  waits for the socket too.

"Never panics" isn't "right". Where a sum or an index couldn't be shown to be fine, the code
gives an error, or goes on with a limit. That is meant for cases that can't come up, but
nothing proves that they can't.

## What the proofs rest on

The proofs are about models of the language, of x86-64 and of Linux, and they are checked by
AnTT's kernel. A mistake in Rattle's front end, in those models, in the kernel or in the
build could make a proof worthless. Rattle's
[threat model](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md)
has the full lists. For a result that matters, build once more in a new folder:

```bash
bazel --output_base=/tmp/fresh build //...
```
