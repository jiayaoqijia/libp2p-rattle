# Design

Why things are as they are, and from whom we learned it. All code was written anew from the
specifications. The numbers behind the names are the commits that were read.

| Project | Read at | What for |
|---|---|---|
| [libp2p's specifications](https://github.com/libp2p/specs) | d017f46 | All protocols |
| [devp2p](https://github.com/ethereum/devp2p), `consensus/beacon.md` | 9a2eb4d | Ethereum's parameters |
| [nim-libp2p](https://github.com/vacp2p/nim-libp2p) | bf9a2b3 | The smallest complete one, so the reference for size |
| [Lighthouse](https://github.com/sigp/lighthouse), with rust-libp2p's gossipsub | 57c2abc | Scores |
| [Prysm](https://github.com/OffchainLabs/prysm), with go-libp2p | b469a26 | Scores, IWANT |
| [Teku](https://github.com/Consensys/teku), with jvm-libp2p | 019ea0b | Limits, scores. Copies that are known by their bytes at a41c092. |
| [Lodestar](https://github.com/ChainSafe/lodestar), with js-libp2p | 02a513b | Limits. Copies that are known by their bytes at 88c64c3. |
| [SipHash](https://github.com/veorq/SipHash) | 32d0676 | The hash with a secret key |
| [go-mplex](https://github.com/libp2p/go-mplex) | 266d900 | What to do with late and wrong messages |
| [js-libp2p](https://github.com/libp2p/js-libp2p), its mplex | 8c05200 | The same, as Lodestar has it |
| [rust-libp2p](https://github.com/libp2p/rust-libp2p), its mplex | 1c9b3ca | The same, and streams that nobody reads |
| [rust-yamux](https://github.com/libp2p/rust-yamux) | 057584b | What waits for a window, and updates of any size |
| [go-yamux](https://github.com/libp2p/go-yamux) | 78c3484 | The same |
| [jvm-libp2p](https://github.com/libp2p/jvm-libp2p), its yamux | afcf8e3 | The same, as Teku has it |
| [js-libp2p-yamux](https://github.com/ChainSafe/js-libp2p-yamux) | 011e5c8 | The same |
| [Nimbus](https://github.com/status-im/nimbus-eth2) | 51b25eb | How a client uses nim-libp2p |
| [Grandine](https://github.com/grandinetech/grandine) | 3e3cf5f | How a client uses rust-libp2p |

## Shape

- **No input or output in the crates.** Each one is a state machine: bytes, time and
  randomness go in, bytes and events come out. That makes them testable without a network,
  and it is what makes the proofs possible, since a socket or a thread can't be proved to
  end. The driver is `bin/peer`, with plain blocking threads.
- **One crate per protocol,** and `p2p_connection` joins them. They can be used apart, for
  example `noise` over something that isn't TCP.
- **Nothing is configurable that Ethereum doesn't need to be.** One curve for identities, one
  Noise pattern. There are two multiplexers, but which one is used isn't a setting.

## Connections

- **No round trip more than needed.** With one protocol to propose, multistream-select 1.0
  allows to send it along with the first bytes after it. We do that for Noise and
  streams with one protocol, as go-libp2p and rust-libp2p can. So a dialed connection is
  ready after two round trips, or after three if the other side has no yamux.
- **The key's signature is checked before anything else is believed.** If the dialed address
  has a peer id, another key ends the connection. The low-s rule isn't enforced on others,
  since the specification doesn't ask for it, but our signatures keep it.
- **Yamux first, then mplex.** Ethereum's specification says that a node with TCP must have
  mplex and may have yamux, which then comes first. Nimbus and Lodestar only have mplex over
  TCP. Nothing is sent for yamux before the other side agrees to it, since a node without
  it would read that as the next proposal.
- **A stream of mplex that nobody reads is cut off.** libp2p has deprecated mplex, which has
  no flow control for a stream, so that one slow stream stops all or fills the memory. The
  specification leaves two ways out: stop the whole connection, or cut the stream off.
  Lighthouse does the second when it uses mplex, and so do we, once more than the window's
  size was waiting before the new bytes came. go-libp2p and nim-libp2p wait for five seconds
  first, which needs a clock.
- **mplex is as patient as others with what comes late.** Messages for a stream that is
  unknown or whose half is closed are dropped, as go-libp2p and rust-libp2p do, because they
  may have been on their way when this side cut it off. A stream that is opened twice, an
  unknown flag and more than 1 MiB in a message end the connection. One stream too many is
  refused, as in rust-libp2p, where nim-libp2p ends the connection.
- **Each stream of mplex gets a number of its own here,** since both sides may use the same
  one, and `Connection` promises that one number is one stream.
- **Windows are opened at half**, as nim-libp2p and others do: an update for each read would
  double the frames, and one at the end would make the sender wait.
- **An update costs what it lets out,** however much waits. A stream keeps what its window
  doesn't allow yet in one vector, with the place up to which it was sent, and drops the
  front only once that is more than half. So no more bytes are moved than were sent, and at
  most twice of what waits is kept. js-libp2p and jvm-libp2p have a list of pieces for this,
  and in rust-yamux and go-yamux the writer keeps its bytes and waits. Noise doesn't move the
  start of a message for each part that comes either, nor does `bin/peer` with what waits for
  the socket.
- **A window stays at the most that fits,** which is a byte less than 4 GiB. The specification
  doesn't say what an update beyond that means. rust-yamux and jvm-libp2p end the connection,
  and in go-yamux the window starts again from zero. A frame without flags and length says
  nothing, so its stream isn't even looked for.
- **Streams have limits**: a number of open ones, 256 that aren't accepted, and a window for
  each, which are what Teku and Lodestar guard their multiplexers with.

## Gossipsub

- **The library's user validates.** A message is an event first, and is passed on only when
  the verdict comes. That is how all clients run their libraries. The verdicts are the usual
  three: accept, ignore and reject.
- **Message ids are a hook,** since Ethereum's depend on whether snappy could decompress the
  message. Signed messages are refused, as Ethereum's `StrictNoSign` policy says.
- **A copy is known by its bytes,** before the rules unpack it, as in Teku and Lodestar. Each
  message has a quick name, which is SipHash-1-3 of its topic and its data with 128 bits and
  a key that only this node knows. What came in the same bytes before is the same message,
  and counts as a copy like any other. Only other bytes are unpacked, as one message can be
  packed in many ways, and then its id says whether it was seen. Teku's quick name is a
  SHA-256, and Lodestar's an xxHash with a random start. SipHash is made for a secret key,
  and takes less time than it took to decrypt the message, also where the CPU helps with
  SHA-256.
- **Topics, ids and quick names are looked up by such a hash** (nim-libp2p salts its ids),
  so that nobody can choose some that make a table slow. The last half a million quick names
  are kept, at most twice as many, and none longer than the message's record.
- **A promise for each IWANT** (go-libp2p): one of the ids that we ask for, chosen by chance,
  has to come within three seconds, or the peer's score falls. More would cost more memory
  than it helps. The promises of a topic end when this side leaves it, since it doesn't look at
  its messages from then on.
- **Messages that wait for a verdict share a limited room,** in number (`most_pending`) and in
  bytes (`most_pending_bytes`). `Rules::size` says how many bytes one takes, as only the user
  knows what it unpacks. A peer can take a quarter of the room, or an equal part if fewer than
  four are connected. Topics that aren't `is_vital` leave a quarter of the places and half of
  the bytes to those that are. Lighthouse and Lodestar have a queue for each kind of message
  behind their libraries, which has the same effect for kinds, but not for peers.
- **A message that has no room wasn't seen,** as in go-libp2p, which drops it before it is
  marked if the queue for validation is full. Here it isn't even unpacked. So it can come
  again, also from another peer, and nobody loses score. rust-libp2p marks it first.
- **What is of no use has a limit too.** That a message isn't accepted, or that it was seen in
  other bytes, shows only once it is unpacked. All peers together may send 128 MiB of that
  at once (`most_waste`), and 32 MiB in a second (`waste_rate`). `Rules::size` says how much
  a message counts for, and 1 KiB is added. Beyond the limit, a peer that has sent more than
  a 32nd part of it has to wait. Only exact copies are taken from it then, nobody asks it
  for anything, and it isn't blamed for what wasn't looked at. The others go on. What time
  forgives is shared equally, and nobody gets more than a quarter of it. All behind one IP
  address are one peer here, or behind the first half of one in IPv6, so a new id is no new
  start.
- **Honest peers don't come near it.** If a node has no use for anything, since its clock or
  its execution client is behind, a slot counts for 82 MB: 128 columns of 100 KiB, a block and a
  payload of 1 MiB each, 31,250 votes and 2048 other small messages. All of that may come at
  once and from one peer, and three times as much in its time from many. An exact copy never
  counts, however late it is or how often it comes, so neither do the answers to IWANT.
- **IDONTWANT** (gossipsub 1.2) goes to the mesh for messages of 1000 bytes and
  more, as soon as they come and before they are validated, which is when it saves most.
- **The backoff of a prune counts for peers outside of the mesh too,** as in rust-libp2p. A peer
  that leaves a topic says so before it prunes, so it is out of the mesh by then. Without its
  backoff, this side would graft it too early if it came back, and lose score there. Prunes for
  topics that this side doesn't follow are ignored. A backoff is a day at most (nim-libp2p), and a
  topic remembers 4096 of them, so a peer can't fill lists or lock itself out for years.
- **This side waits 700 ms longer than a backoff** before it grafts, as in rust-libp2p, where it is
  one heartbeat, too. The other one has noted the backoff a little later, and would punish who
  comes before it is over.
- **A graft during the backoff costs score,** and twice that within the first ten seconds, as
  the specification says.
- **Budgets per heartbeat**: 10 IHAVE messages and 5000 ids for each peer, and each message is
  sent again to the same peer three times at most.
- **Peers that we dialed have reserved places** (`degree_out`), and every minute the mesh
  gets better peers if its median score is low, both from gossipsub 1.1. An attacker who
  dials us many times can't fill the mesh alone.
- **Slow peers are swapped.** A mesh is chosen by chance, and in the other libraries only
  its score changes it. So a peer that is always late, or that never sends anything, can keep
  its place for hours. For topics with `is_timed`, this side notes how much later than the
  first copy each peer of the mesh had a message, whether it sent it or said that it wants
  none. About once a minute, the slowest is swapped if it is 40 ms slower on average than the
  fastest. Every other new peer is the fastest that is known, and the rest come by chance.
  The idea is that of [Perigee](https://arxiv.org/abs/2006.14186), and a post on
  [ethresear.ch](https://ethresear.ch/t/selecting-optimal-outbound-neighbors-soon-for-fast-bandwidth-efficient-propagation-in-p2p-networks/23358)
  brought us to it. Three things keep it from being misused: only messages that were accepted
  count, peers by chance keep half of the new places, and `degree_out` holds for swaps too.
  A peer that says that it has messages, and never sends any, still looks fast. Counting
  such words less changed nothing in our simulations.
- **No flood publishing.** Lighthouse turns it off too. Own messages go to the mesh, and
  IDONTWANT and gossip do the rest.

## Scores

The five clients agree on the thresholds: gossip -4000, publish -8000 and graylist -16000,
which is more than nim-libp2p's or go-libp2p's defaults. They differ in the weights. We take
Lighthouse's formulas, which are published and which Teku shares:

- The positive part of all topics is at most 107.5, and a topic can add at most half of it.
- Blocks weigh 0.5, one is expected in a slot, and first deliveries count for 20 epochs.
- An invalid block costs 107.5, two cost four times as much, and 13 in a short time bring a
  peer under the graylist threshold.
- Missing deliveries in the mesh cost nothing for now. Lighthouse and others turn that part
  off or on by topic, and wrong numbers would punish good peers. The code is there.
- More than 8 peers behind one IP address lose score.
- Prysm's weight for bad behavior is -15.92, where the formula gives -15.88. Ours is that of
  the formula. The difference has no effect.

The opportunistic graft threshold is 5, as in most clients. Nimbus has 0.

A score is worked out when it is needed, instead of being kept, so there is one place that
can be wrong. That costs time for each peer at each heartbeat, which is little up to the
hundred or so peers that clients have.

## Open

- **QUIC**, which consensus clients prefer. It needs TLS 1.3 with libp2p's certificate
  extension.
- **Early choice of the multiplexer** inside of Noise, which saves a round trip.
- **Peer exchange** isn't used. Ethereum's clients find peers with discv5.
- **gossipsub 1.3** and partial messages, for columns.
