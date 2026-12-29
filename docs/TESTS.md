# Tests

What was run, what came out, and how to repeat it. What is proved is in
[SOUNDNESS.md](../SOUNDNESS.md), and not here. The numbers are of 21 December 2026,
those of the broken code, of the copies and of Cargo's tests of 29 December.

| What | Result |
|---|---|
| [Cargo's tests](#cargos-tests) | 130 of 130 pass |
| [Vectors with the proved program](#vectors-with-the-proved-program) | 3 of 3 pass |
| [Swapped peers](#swapped-peers) | Messages come 6 to 7 % sooner in a simulated network |
| [Copies](#copies) | One of 100 KiB takes 34 µs instead of 542 |
| [Broken code](#broken-code) | 49 of 49 faults refused, 4 of 4 harmless changes accepted |
| [Hostile connections](#hostile-connections) | 5000, and the program goes on |
| [A private network](#a-private-network) | Blocks from Lighthouse, Prysm and Teku over yamux, and from Nimbus and Lodestar over mplex |

## Cargo's tests

```sh
cargo test --release
```

They run on any system. In these builds the cipher is a stand-in without a proof, see
[SOUNDNESS.md](../SOUNDNESS.md#what-is-not-proved).

| Crate | Tests | Among them |
|---|---|---|
| `gossipsub` | 47 | Networks of nodes in memory, scores, floods, shares of the room for messages that wait, broken promises, grafts during a backoff, slow peers, copies in the same bytes and in others, the limit for what is of no use, SipHash as OpenSSL has it |
| `yamux` | 12 | Windows, updates of any size and how many bytes they move, limits, resets, broken rules, streams and nonsense at random |
| `mplex` | 10 | The specification's bytes, the same number on both sides, limits, resets, broken rules, streams and nonsense at random |
| `p2p_connection` | 10 | Both multiplexers, a side with only mplex that dials or listens, and one that refuses yamux and sees each byte that is sent. 2000 conversations with a peer that has a good key and sends nonsense inside of the encryption. |
| `p2p_address` | 9 | The keys and ids of libp2p's specification, a signature with the nonce of RFC 6979 |
| `noise` | 8 | Vectors of cacophony and snow, long messages in small parts, changed and cut messages, keys that don't fit |
| `multistream`, `p2p_secp256k1`, `p2p_wire` | 5 each | The specifications' bytes |
| `x25519` | 4 | RFC 7748 |
| `identify`, `p2p_sha256`, `p2p_snappy` | 3 each | RFC 4231 |
| `chacha20_poly1305`, `p2p_table` | 2 each | RFC 8439, on the stand-in |
| `bin/peer` | 2 | A socket that takes the output in parts, and a long RPC in parts |

## Vectors with the proved program

```sh
bazel build //... && bazel-bin/tests/vectors/vectors
```

The program that Rattle builds checks the vector of RFC 8439, also with each byte of the
sealed text changed, and two whole conversations in Noise, message by message.

## Swapped peers

```sh
cargo test --release -p gossipsub -- --nocapture a_network_in_which
```

Three networks of 80 nodes each, in four regions that are 8 to 110 ms apart. A node takes 4 to
23 ms to check a message, and one of ten nodes takes 150 to 299 ms. These are the mean times
until a message is with the nodes that check quickly, in the second half of 16 minutes:

| Who swaps slow peers | Those who do | The others |
|---|---|---|
| Every eighth node | 79.5 ms, against 84.4 without | 80.4 ms, against 83.0 |
| All nodes | 77.1 ms, against 83.1 without | |

Every node still gets every message. A simulation says little about real networks, which is
why [eth-cl-rattle](https://github.com/alt-research/eth-cl-rattle/blob/main/docs/TESTS.md)
measured it on one.

## Copies

A node gets most messages several times. This is the median time in microseconds that `receive`
takes for the first one and for one from another peer, with 100 peers and Ethereum's rules,
which unpack a message and hash it with SHA-256 for its id:

| Message | The first, before | Now | A copy, before | Now |
|---|---|---|---|---|
| A vote, 240 bytes | 6.3 | 4.6 | 5.7 | 1.7 |
| A column, 100 KiB | 562 | 596 | 542 | 34 |
| A block, 1 MiB, of which half can be packed | 6575 | 6377 | 6497 | 188 |

And this is what a made-up slot takes in milliseconds, with each message once and three copies
of it. On Hoodi, a node got about three times as many bytes in copies as in new messages. The
usual node has two subnets of votes with 488 each, 8 columns, 1024 aggregates, 128 messages of a
sync committee, and a block and a payload of 200 KiB each. The other one has 64 subnets, 128
columns, 4 subnets of the sync committee, and 1 MiB each.

| Node | Before | Now | Of that for copies, before | Now |
|---|---|---|---|---|
| A usual one, 2138 messages | 118 | 53 | 66 | 13 |
| One with everything, 32,898 messages | 1510 | 808 | 881 | 250 |

A small program around the library measured it, which isn't kept here, on a Xeon at 2.2 GHz
without instructions for SHA-256 that was busy with other work. These are the middle ones of
three runs of both in turns. Copies that were packed in another way still have to be unpacked.

## Broken code

```sh
tools/break_proofs.py ../broken
```

It changes the code in 49 ways that could make it panic or never end, one at a time: a bound
that is off by one, a check that is gone, a loop that doesn't move on. Each one leaves a goal
open. Four changes that look alike but are harmless are accepted. It took 12 minutes on 32 cores
that were busy with other work. This says that the proofs watch these places. It says nothing
about faults that lead to a wrong answer, which they don't look for.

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
images, so the versions will differ from these: Lighthouse v8.3.3, Prysm v7.4.0, Teku
v26.12.0, Nimbus v26.12.0 and Lodestar v2.0.0, each with geth. The `peer` is the one with
the proofs. `ENCLAVE` gives the network another name than `libp2p`.

Over TCP, Nimbus and Lodestar only offer mplex. The others take yamux, which Teku only has
with `--Xp2p-yamux-enabled=true`, as in `tools/network/network.yaml`.

| Run | Seconds | Blocks | Slots | Connections at the end |
|---|---|---|---|---|
| Dials Lighthouse alone | 29 | 3 | 1 to 3 | 1 |
| Dials Prysm alone | 36 | 3 | 4 to 6 | 1 |
| Dials Teku alone | 36 | 3 | 7 to 9 | 1 |
| Dials Nimbus alone, with mplex | 36 | 3 | 10 to 12 | 1 |
| Dials Lodestar alone, with mplex | 36 | 3 | 13 to 15 | 1 |
| Dials all five | 600 | 51, and 177 copies sent on | 15 to 65, each once | 5 |
| Listens, and all five dial | whole run | 65 | 1 to 65, each once | not looked at |

Of the blocks from all five at once, 9 came first from Nimbus and 11 from Lodestar when the
peer had dialed, and 11 and 12 when it had listened.

Before the end, all five clients said over their APIs that they were connected to the peer
that had dialed them, and Teku gave it a score of 0.80.

What these runs don't show: subnets, large messages, blocks at mainnet's size, many peers, or
a network with attackers. The blocks had 1388 bytes compressed.

Before there was mplex, a run of 20 minutes with Lighthouse and Prysm got 100 blocks, slots
30 to 129, each once, and sent 81 copies on. Lighthouse gave the peer a gossipsub score of
0.06 after a minute. Neither client's log had a word about a penalty or an error for it.

### What the runs taught us

- Prysm says goodbye after ten seconds to a peer that has dialed it and doesn't send its
  status. `peer` now sends one, with the genesis as its head.
- Lighthouse v8.3.3 reads `--libp2p-addresses` and never dials them. `--boot-nodes` does.
- Nimbus closed the connection right after a status whose head was all zeros, though every
  stream had worked. `peer` now says the same as the other side's status, if that came
  first, and Nimbus stays. The reason is likely that Nimbus looks for a head that it doesn't
  know, and `peer` serves no blocks.
