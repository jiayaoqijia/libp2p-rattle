# Third-party sources

The code and documents here are under the GNU General Public License, version 3 (see
[LICENSE](LICENSE)). No code comes from another libp2p. This page lists what else went
into them.

## Code from sibling projects

All of them are under the same license as this one.

| Here | From | Changes |
|---|---|---|
| `crates/p2p_sha256` | [eth-cl-rattle](https://github.com/alt-research/eth-cl-rattle), `crates/hashes`, at 662f654 with later work on the same files | Only SHA-256 and HMAC, on one block at a time |
| `crates/p2p_table` | The same, `crates/table` | Only its name |
| `crates/p2p_snappy` | The same, `crates/snappy` | Only the raw format, without frames |
| `crates/p2p_secp256k1` | [eth-rattle](https://github.com/alt-research/eth-rattle), `crates/curves`, at e963488 | Only secp256k1. The loops were rewritten so that they are proved to end. `verify` and `compress` are new. |
| `crates/chacha`, `crates/poly1305`, `crates/chacha20_poly1305` | [openssl-rattle](https://github.com/jiayaoqijia/openssl-rattle), `crypto`, at 43cc374 | None in the code. `plain.rs` is new. |
| `crates/x25519` | [pqc-rattle](https://github.com/jiayaoqijia/pqc-rattle), `crates/x25519`, at 24c18ea | Sums and products wrap, so that nothing can panic |

Some of that derives from elsewhere, whose terms still hold for it:

| Files | Follow | License |
|---|---|---|
| `crates/poly1305/src` | OpenSSL's `crypto/poly1305/poly1305.c`, the half for 128-bit integers. A modified port. Copyright The OpenSSL Project Authors | [Apache-2.0](licenses/openssl/LICENSE) |
| `crates/chacha/src` | The interface of OpenSSL's `crypto/chacha/chacha_enc.c` | [Apache-2.0](licenses/openssl/LICENSE) |
| `crates/chacha/src` | chacha20-rattle, with ideas of RustCrypto's `chacha20` and of sidewinder | [Apache-2.0](licenses/chacha20/LICENSE-APACHE) or [MIT](licenses/chacha20/LICENSE-MIT), and [sidewinder's](licenses/sidewinder/LICENSE) |
| `crates/x25519` | The number layout of TweetNaCl | Public domain |

## Rules and vectors

| What | From | License |
|---|---|---|
| The rules of all protocols, and the examples in the tests of `multistream` and `p2p_address` | [libp2p's specifications](https://github.com/libp2p/specs) at d017f46 | The repository names none. Only facts and short examples are taken. |
| Examples of varints, in the tests of `p2p_wire` | [unsigned-varint](https://github.com/multiformats/unsigned-varint) | MIT |
| The rules of the raw format, in `crates/p2p_snappy` | [google/snappy](https://github.com/google/snappy), `format_description.txt` | BSD-3-Clause |
| The rules of SipHash, in `crates/gossipsub/src/quick.rs` | [SipHash](https://github.com/veorq/SipHash) at 32d0676. The names in the tests are what OpenSSL 3.0.13 gives. | CC0, MIT or Apache-2.0 |
| Gossip's parameters and message ids | [Consensus specs](https://github.com/ethereum/consensus-specs) and [devp2p](https://github.com/ethereum/devp2p) at 9a2eb4d | CC0 |
| 2 handshakes in `tests/vectors/src/noise.rs` | [cacophony](https://github.com/haskell-cryptography/cacophony) and [snow](https://github.com/mcginty/snow), both as in snow's `tests/vectors` | Public domain, and Apache-2.0 or MIT |
| Vectors of ChaCha20-Poly1305, HMAC, X25519 and ECDSA's nonces, in the tests | RFCs [8439](https://www.rfc-editor.org/rfc/rfc8439), [4231](https://www.rfc-editor.org/rfc/rfc4231), [7748](https://www.rfc-editor.org/rfc/rfc7748) and [6979](https://www.rfc-editor.org/rfc/rfc6979) | The [IETF Trust's terms](https://trustee.ietf.org/license-info/) |

## Not in this repository

- **Other implementations.** [docs/DESIGN.md](docs/DESIGN.md) says what was learned from them.
- **The clients** of the private network, which Docker fetches when you run it.
- **Rattle**, with its standard library, which ends up in the programs that you build. It is
  under the
  [Apache License 2.0](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/LICENSE).
