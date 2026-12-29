# libp2p-rattle

The parts of [libp2p](https://github.com/libp2p/specs) that an Ethereum consensus client
needs, written in [Rattle](https://github.com/anthropics/rattle). No input from the network
can make them panic or cause undefined behavior, and every function ends: that is proved,
not only tested. That they follow the protocols is tested, also with real clients.
[SOUNDNESS.md](SOUNDNESS.md) says where the line is.

It is new, nobody has audited it, and it is not ready for a node with something to lose.

| Crate | What it does |
|---|---|
| [`p2p_connection`](crates/p2p_connection) | A whole connection, from the first byte to streams with a protocol. Start here. |
| [`gossipsub`](crates/gossipsub) | Passes on messages in topics: gossipsub 1.0, 1.1 with scores, and 1.2 |
| [`identify`](crates/identify) | Says what this node speaks, and reads what others say |
| [`yamux`](crates/yamux) | Many streams on one connection |
| [`mplex`](crates/mplex) | The same for nodes without yamux |
| [`noise`](crates/noise) | Encryption, and the proof of who the other side is |
| [`multistream`](crates/multistream) | Agrees on a protocol |
| [`p2p_address`](crates/p2p_address) | secp256k1 keys, peer ids and multiaddresses |
| [`p2p_wire`](crates/p2p_wire) | Varints, and the little of protobuf that is needed |

Below them are `p2p_sha256`, `p2p_secp256k1`, `p2p_snappy`, `p2p_table`, `x25519`, `chacha`,
`poly1305` and `chacha20_poly1305`, which mostly come from sibling projects:
[THIRD_PARTY.md](THIRD_PARTY.md) says from which. The last three are also proved to compute
what RFC 8439 defines.

## How to use it

None of the crates opens a socket, reads a clock or makes a random number. You give them the
bytes that came, the time and the randomness. They give you bytes to send, and events. So
the same code works with threads, an event loop or a test.

```rust
let mut connection = Connection::dial(&key, Some(peer), &entropy, protocols, config)?;
loop {
    socket.write_all(&connection.take_output())?;
    let size = socket.read(&mut buffer)?;
    for event in connection.receive(&buffer[..size])? {
        // `Ready`, `Opened`, `Data`, `Finished` ..
    }
}
```

`Gossipsub` works alike: `receive` takes an RPC from a peer, `take_rpcs` has those to send,
and `heartbeat` wants to be called every 700 ms. Three things are up to you, through the trait
`Rules`: a message's id, how many bytes it takes once it is unpacked, and which topics exist.
The same bytes are unpacked only once, however many peers send them, and there is a limit to
what they send without use. Each new message comes as an event, and waits until you `report`
whether it is valid. Only valid ones are passed on. [`bin/peer`](bin/peer) shows all of it
together, for Ethereum's topics.

## Try it

`peer` connects to consensus nodes, joins a topic and shows what comes:

```sh
cargo run --release --bin peer -- --topic beacon_block --messages 3 \
    /ip4/172.16.0.15/tcp/9000/p2p/16Uiu2HAmGXnQ..
```

It speaks TCP, with yamux if the other side has it and else with mplex, as Ethereum's
specification asks for. Nimbus and Lodestar only have mplex there.
[docs/TESTS.md](docs/TESTS.md) has the runs with each client.

## Build it

```sh
cargo test --release     # any system with stable Rust, without proofs
bazel build //...        # x86-64 Linux with Rattle in ../rattle: checks every proof
```

The second one stops if a proof fails. [CONTRIBUTING.md](CONTRIBUTING.md) has more.

## What is missing

- QUIC, and other keys than secp256k1.
- Peer exchange, and peers with a fixed place in the mesh. Peers that others suggest when
  they leave a mesh are ignored.
- Time limits and limits on connections. The caller has the clock and the sockets, so it has
  to close a connection that takes too long or that is one too many.
- Speed was never measured beyond [this](docs/TESTS.md#copies) and
  [this](docs/TESTS.md#a-private-network).

[docs/DESIGN.md](docs/DESIGN.md) says why things are as they are, and which client taught
us what.

## License

[GNU General Public License, version 3](LICENSE) only. [THIRD_PARTY.md](THIRD_PARTY.md)
lists what comes from elsewhere.
