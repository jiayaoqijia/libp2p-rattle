# Tests

What was run, what came out, and how to repeat it. What is proved is in
[SOUNDNESS.md](../SOUNDNESS.md), and not here. The numbers are of 21 December 2026.

| What | Result |
|---|---|
| [Cargo's tests](#cargos-tests) | 77 of 77 pass |
| [Vectors with the proved program](#vectors-with-the-proved-program) | 3 of 3 pass |
| [Broken code](#broken-code) | 36 of 36 faults refused, 3 of 3 harmless changes accepted |
| [Hostile connections](#hostile-connections) | 5000, and the program goes on |
| [A private network](#a-private-network) | Blocks from Lighthouse, Prysm and Teku. Nimbus and Lodestar can't be reached over TCP. |

## Cargo's tests

```sh
cargo test --release
```

They run on any system. In these builds the cipher is a stand-in without a proof, see
[SOUNDNESS.md](../SOUNDNESS.md#what-is-not-proved).

| Crate | Tests | Among them |
|---|---|---|
| `gossipsub` | 15 | A network of nodes in memory, scores, floods, broken promises, grafts during a backoff |
| `p2p_address` | 9 | The keys and ids of libp2p's specification, a signature with the nonce of RFC 6979 |
| `yamux` | 9 | Windows, limits, resets, broken rules, streams and nonsense at random |
| `noise` | 7 | Vectors of cacophony and snow, changed and cut messages, keys that don't fit |
| `multistream`, `p2p_connection`, `p2p_secp256k1`, `p2p_wire` | 5 each | The specifications' bytes. In `p2p_connection`, 1000 conversations with a peer that has a good key and sends nonsense inside of the encryption. |
| `x25519` | 4 | RFC 7748 |
| `identify`, `p2p_sha256`, `p2p_snappy` | 3 each | RFC 4231 |
| `chacha20_poly1305`, `p2p_table` | 2 each | RFC 8439, on the stand-in |

## Vectors with the proved program

```sh
bazel build //... && bazel-bin/tests/vectors/vectors
```

The program that Rattle builds checks the vector of RFC 8439, also with each byte of the
sealed text changed, and two whole conversations in Noise, message by message.

## Broken code

```sh
tools/break_proofs.py ../broken
```

It changes the code in 36 ways that could make it panic or never end, one at a time: a bound
that is off by one, a check that is gone, a loop that doesn't move on. Each one leaves a goal
open. Three changes that look alike but are harmless are accepted. It took less than 8 minutes on
32 cores. This says that the proofs watch these places. It says nothing about faults that
lead to a wrong answer, which they don't look for.

## Hostile connections

```sh
bazel-bin/bin/peer/peer --listen 19302 --seconds 45 &
tools/hostile.py 127.0.0.1 19302 5000
```

Each connection sends random bytes, or a good start that is cut off, changed or followed by
nonsense. The numbers are the same each time. After 5000 of them, the next good one was
answered, and the program ended by itself with code 0. That is no measure of how it holds up
against many connections at once.

## A private network

```sh
tools/network/run.sh ../net 600
```

It needs docker, [kurtosis](https://github.com/kurtosis-tech/kurtosis) and `jq`, and starts a
network of its own with
[ethereum-package](https://github.com/ethpandaops/ethereum-package). It takes the current
images, so the versions will differ from these: Lighthouse v8.3.3, Prysm v7.4.0 and Teku
v26.12.0, each with geth. The `peer` is the one with the proofs.

| Run | Seconds | Blocks | Slots | Connections at the end |
|---|---|---|---|---|
| Dials Lighthouse alone | 33 | 3 | 4 to 6 | 1 |
| Dials Prysm alone | 36 | 3 | 7 to 9 | 1 |
| Dials Teku alone | 36 | 3 | 10 to 12 | 1 |
| Dials all three | 600 | 50, and 98 copies sent on | 13 to 62, each once | 3 |
| Listens, and Prysm and Teku dial | whole run | 59 | 4 to 62, each once | not looked at |
| Listens, and all three dial, in a second run | whole run | 19, from each of the three | not looked at | not looked at |

Before the end, all three clients said over their APIs that they were connected to the peer
that had dialed them, and Teku gave it a score of 2.76.

An earlier run of 20 minutes with Lighthouse and Prysm, in another network, got 100 blocks,
slots 30 to 129, each once, and sent 81 copies on. Lighthouse gave the peer a gossipsub score
of 0.06 after a minute. Neither client's log had a word about a penalty or an error for it.

What these runs don't show: subnets, large messages, blocks at mainnet's size, many peers, or
a network with attackers. The blocks had 1387 to 1629 bytes compressed.

A last run of 400 seconds, with the program built from the published sources, got 34 blocks,
slots 12 to 45, each once, and sent 67 copies on. The peer that listened got 43, from all three
clients.

### Nimbus and Lodestar

Over TCP, both only offer mplex. The handshake with Noise works with each, and then the
connection ends with "no common protocol". Teku does the same unless it is started with
`--Xp2p-yamux-enabled=true`, as `tools/network/network.yaml` does.

### What the runs taught us

- Prysm says goodbye after ten seconds to a peer that has dialed it and doesn't send its
  status. `peer` now sends one, with the genesis as its head.
- Lighthouse v8.3.3 reads `--libp2p-addresses` and never dials them. `--boot-nodes` does.
