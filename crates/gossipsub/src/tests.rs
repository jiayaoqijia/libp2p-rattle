// The crate's small tests. They are apart from the code, because all of that is proved
// never to panic, and a test that fails has to.

use crate::*;
use p2p_address::PeerId;
use p2p_wire::{Field, next_field, put_bytes, put_number};

const TOPIC: &[u8] = b"/eth2/01020304/beacon_block/ssz_snappy";
const VOTES: &[u8] = b"/eth2/01020304/beacon_attestation_1/ssz_snappy";

/// A network whose messages are named by their first 20 bytes.
struct Simple;

impl Rules for Simple {
    fn message_id(&self, topic: &[u8], data: &[u8]) -> MessageId {
        let mut id = [topic.len() as u8; 20];
        for (place, byte) in id.iter_mut().zip(data) {
            *place = *byte;
        }
        id
    }

    fn is_topic(&self, topic: &[u8]) -> bool {
        topic.starts_with(b"/eth2/")
    }

    fn size(&self, _: &[u8], data: &[u8]) -> usize {
        data.len()
    }
}

fn config() -> Config {
    Config::ethereum(&Clock::mainnet())
}

fn block_topic() -> TopicConfig {
    TopicConfig::beacon_block(&Clock::mainnet())
}

fn peer(number: usize) -> PeerId {
    let mut key = [7; 37];
    key[..8].copy_from_slice(&(number as u64).to_le_bytes());
    PeerId::of_key(&key)
}

fn router(seed: u8) -> Gossipsub {
    Gossipsub::new(config(), &[seed; 32], 0)
}

/// What an RPC says, in words that are easy to compare.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Said {
    Subscribe(bool),
    Message(Vec<u8>),
    Ihave(Vec<Vec<u8>>),
    Iwant(Vec<Vec<u8>>),
    Graft,
    Prune(Option<u64>),
    Idontwant(Vec<Vec<u8>>),
}

fn fields(message: &[u8]) -> Vec<Field<'_>> {
    let mut out = Vec::new();
    let mut rest = message;
    while let Some((field, after)) = next_field(rest).unwrap() {
        out.push(field);
        rest = after;
    }
    out
}

fn ids(message: &[u8], number: u64) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for field in fields(message) {
        if let Field::Bytes(found, bytes) = field {
            if found == number {
                out.push(bytes.to_vec());
            }
        }
    }
    out
}

fn said(rpc: &[u8]) -> Vec<Said> {
    let mut out = Vec::new();
    for field in fields(rpc) {
        match field {
            Field::Bytes(1, bytes) => match fields(bytes)[..] {
                [Field::Number(1, value), Field::Bytes(2, _)] => {
                    out.push(Said::Subscribe(value == 1));
                }
                _ => panic!(),
            },
            Field::Bytes(2, bytes) => match fields(bytes)[..] {
                [Field::Bytes(2, data), Field::Bytes(4, TOPIC)] => {
                    out.push(Said::Message(data.to_vec()));
                }
                _ => panic!(),
            },
            Field::Bytes(3, bytes) => {
                for field in fields(bytes) {
                    out.push(match field {
                        Field::Bytes(1, bytes) => Said::Ihave(ids(bytes, 2)),
                        Field::Bytes(2, bytes) => Said::Iwant(ids(bytes, 1)),
                        Field::Bytes(3, _) => Said::Graft,
                        Field::Bytes(4, bytes) => match fields(bytes)[..] {
                            [_, Field::Number(3, seconds)] => Said::Prune(Some(seconds)),
                            [_] => Said::Prune(None),
                            _ => panic!(),
                        },
                        Field::Bytes(5, bytes) => Said::Idontwant(ids(bytes, 1)),
                        _ => panic!(),
                    });
                }
            }
            _ => panic!(),
        }
    }
    out
}

/// All that a node says to one peer.
fn heard(node: &mut Gossipsub, by: &PeerId) -> Vec<Said> {
    let mut out = Vec::new();
    for (id, rpc) in node.take_rpcs() {
        if id == *by {
            out.extend(said(&rpc));
        }
    }
    out
}

fn subscription(subscribes: bool) -> Vec<u8> {
    let mut inner = Vec::new();
    put_number(&mut inner, 1, subscribes as u64);
    put_bytes(&mut inner, 2, TOPIC);
    let mut out = Vec::new();
    put_bytes(&mut out, 1, &inner);
    out
}

fn control(number: u32, inner: &[u8]) -> Vec<u8> {
    let mut control = Vec::new();
    put_bytes(&mut control, number, inner);
    let mut out = Vec::new();
    put_bytes(&mut out, 3, &control);
    out
}

fn named(number: u32, more: &[&[u8]]) -> Vec<u8> {
    let mut inner = Vec::new();
    put_bytes(&mut inner, 1, TOPIC);
    for id in more {
        put_bytes(&mut inner, 2, id);
    }
    control(number, &inner)
}

fn graft() -> Vec<u8> {
    named(3, &[])
}

fn prune(seconds: u64) -> Vec<u8> {
    let mut inner = Vec::new();
    put_bytes(&mut inner, 1, TOPIC);
    put_number(&mut inner, 3, seconds);
    control(4, &inner)
}

fn with_ids(number: u32, ids: &[&[u8]]) -> Vec<u8> {
    let mut inner = Vec::new();
    for id in ids {
        put_bytes(&mut inner, 1, id);
    }
    control(number, &inner)
}

fn message(data: &[u8]) -> Vec<u8> {
    message_on(TOPIC, data)
}

fn message_on(topic: &[u8], data: &[u8]) -> Vec<u8> {
    let mut inner = Vec::new();
    put_bytes(&mut inner, 2, data);
    put_bytes(&mut inner, 4, topic);
    let mut out = Vec::new();
    put_bytes(&mut out, 2, &inner);
    out
}

/// A node that follows the topic, with `count` peers that do too. Every second one was
/// dialed, starting with the first.
fn node_with(count: usize) -> Gossipsub {
    let mut node = router(1);
    node.subscribe(TOPIC, block_topic(), 0);
    for i in 0..count {
        node.connect(&peer(i), Version::V12, i % 2 == 0, &[], 0);
        node.receive(&peer(i), &subscription(true), &Simple, 0)
            .unwrap();
    }
    node
}

fn messages(node: &mut Gossipsub) -> Vec<MessageId> {
    let mut out = Vec::new();
    for event in node.take_events() {
        if let Event::Message { id, .. } = event {
            out.push(id);
        }
    }
    out
}

/// The factors against the standard library's power.
#[test]
fn factors() {
    for (rest, ticks) in [(0.01, 320.0), (0.01, 640.0), (0.01, 1600.0), (0.5, 1.0)] {
        let expected = f64::powf(rest, 1.0 / ticks);
        assert!((decay(rest, ticks) - expected).abs() < 1e-12);
    }
}

/// The numbers that Lighthouse's formulas give on mainnet, worked out by hand with `powf`.
#[test]
fn numbers_of_mainnet() {
    let scores = config().scores;
    assert_eq!(scores.gossip_threshold, -4000.0);
    assert_eq!(scores.publish_threshold, -8000.0);
    assert_eq!(scores.graylist_threshold, -16000.0);
    let base: f64 = 0.01;
    let behaviour = base.powf(1.0 / 320.0);
    let target = (10.0 / 32.0) / (1.0 - behaviour) - 6.0;
    let expected = -4000.0 / (target * target);
    assert!((scores.behaviour_weight - expected).abs() < 1e-6);
    // Prysm has -15.92 written out.
    assert!((scores.behaviour_weight + 15.92).abs() < 0.05);
    assert_eq!(scores.topic_cap, 53.75);
    let topic = block_topic();
    let first = base.powf(1.0 / 640.0);
    assert!((topic.first_cap - 0.25 / (1.0 - first)).abs() < 1e-6);
    assert_eq!(topic.mesh_cap, 300.0);
    assert_eq!(topic.invalid_weight, -215.0);
    // A perfect peer gets the most that a block can give.
    let most =
        topic.weight * (topic.mesh_cap * topic.mesh_weight + topic.first_cap * topic.first_weight);
    assert!((most - 25.0).abs() < 1e-9);
}

#[test]
fn a_mesh_is_made_and_a_message_passed_on() {
    let mut node = node_with(10);
    node.take_rpcs();
    node.heartbeat(700);
    let mesh = node.mesh(TOPIC);
    assert_eq!(mesh.len(), 8);
    let mut grafts = 0;
    for (id, rpc) in node.take_rpcs() {
        assert_eq!(said(&rpc), [Said::Graft]);
        assert!(mesh.contains(&id));
        grafts += 1;
    }
    assert_eq!(grafts, 8);
    // A large message comes from a peer in the mesh.
    let data = vec![5; 1000];
    node.receive(&mesh[0], &message(&data), &Simple, 800)
        .unwrap();
    assert_eq!(messages(&mut node), [[5; 20]]);
    let rpcs = node.take_rpcs();
    assert_eq!(rpcs.len(), 7);
    for (id, rpc) in rpcs {
        assert_eq!(said(&rpc), [Said::Idontwant(vec![vec![5; 20]])]);
        assert!(id != mesh[0]);
    }
    // One sends it too, and one says that it has it.
    node.receive(&mesh[1], &message(&data), &Simple, 800)
        .unwrap();
    let refusal = with_ids(5, &[&[5; 20]]);
    node.receive(&mesh[2], &refusal, &Simple, 800).unwrap();
    assert!(messages(&mut node).is_empty() && node.take_rpcs().is_empty());
    node.report(&[5; 20], Verdict::Accept, 900);
    let rpcs = node.take_rpcs();
    assert_eq!(rpcs.len(), 5);
    for (id, rpc) in rpcs {
        assert_eq!(said(&rpc), [Said::Message(data.clone())]);
        assert!(mesh[3..].contains(&id));
    }
    // A second verdict changes nothing.
    node.report(&[5; 20], Verdict::Reject, 900);
    assert!(node.score(&mesh[0], 900) > Some(0.0));
    // The two others hear of it with the next heartbeat.
    node.heartbeat(1400);
    let rpcs = node.take_rpcs();
    assert_eq!(rpcs.len(), 2);
    for (id, rpc) in rpcs {
        assert_eq!(said(&rpc), [Said::Ihave(vec![vec![5; 20]])]);
        assert!(!mesh.contains(&id));
        let wants = with_ids(2, &[&[5; 20], &[6; 20]]);
        for i in 0..5 {
            node.receive(&id, &wants, &Simple, 1500).unwrap();
            let answer = heard(&mut node, &id);
            // It gets the message only a few times.
            assert_eq!(answer.len(), (i < 3) as usize);
        }
    }
}

#[test]
fn announcements() {
    let mut node = node_with(1);
    node.take_rpcs();
    let id = peer(0);
    node.receive(&id, &message(&[1; 30]), &Simple, 10).unwrap();
    let ihave = named(1, &[&[1; 20], &[2; 20], &[3; 19]]);
    node.receive(&id, &ihave, &Simple, 10).unwrap();
    // It knows the first, and the last is no id.
    assert_eq!(heard(&mut node, &id), [Said::Iwant(vec![vec![2; 20]])]);
    // The peer keeps its promise.
    node.receive(&id, &message(&[2; 30]), &Simple, 20).unwrap();
    node.heartbeat(4000);
    assert!(node.score(&id, 4000) >= Some(0.0));
    // It breaks the next ones. The first six are forgiven.
    for i in 0..20u8 {
        let now = 5000 + 4000 * i as u64;
        let ihave = named(1, &[&[100 + i; 20]]);
        node.receive(&id, &ihave, &Simple, now).unwrap();
        node.heartbeat(now + 3500);
    }
    assert!(node.score(&id, 90_000) < Some(0.0));
    // No more than ten announcements count between two heartbeats.
    let mut node = node_with(1);
    node.take_rpcs();
    for i in 0..20u8 {
        let ihave = named(1, &[&[100 + i; 20]]);
        node.receive(&id, &ihave, &Simple, 10).unwrap();
    }
    assert_eq!(heard(&mut node, &id).len(), 10);
    // And no more than 5000 messages are asked for.
    let mut node = node_with(1);
    node.take_rpcs();
    let many: Vec<[u8; 20]> = (0..6000u32)
        .map(|i| {
            let mut id = [0; 20];
            id[..4].copy_from_slice(&i.to_le_bytes());
            id
        })
        .collect();
    for part in many.chunks(3000) {
        let part: Vec<&[u8]> = part.iter().map(|id| &id[..]).collect();
        node.receive(&id, &named(1, &part), &Simple, 10).unwrap();
    }
    let mut count = 0;
    for part in heard(&mut node, &id) {
        match part {
            Said::Iwant(ids) => count += ids.len(),
            _ => panic!(),
        }
    }
    assert_eq!(count, 5000);
}

/// A peer's promise doesn't count against it if this side publishes the message meanwhile, as a
/// node does that has put a column together itself.
#[test]
fn a_promise_of_what_this_side_publishes() {
    let mut node = node_with(1);
    node.take_rpcs();
    let id = peer(0);
    for i in 0..20u8 {
        let now = 5000 + 4000 * i as u64;
        let ihave = named(1, &[&[100 + i; 20]]);
        node.receive(&id, &ihave, &Simple, now).unwrap();
        assert!(node.publish(TOPIC, &[100 + i; 30], &[100 + i; 20], now));
        node.receive(&id, &message(&[100 + i; 30]), &Simple, now + 10)
            .unwrap();
        node.heartbeat(now + 3500);
    }
    assert!(node.score(&id, 90_000) >= Some(0.0));
}

/// A node that follows votes too, with `count` peers.
fn node_with_votes(count: usize, config: Config) -> Gossipsub {
    let mut node = Gossipsub::new(config, &[1; 32], 0);
    node.subscribe(TOPIC, block_topic(), 0);
    let votes = TopicConfig::ethereum(&Clock::mainnet(), 0.1, 10.0, 5.0);
    node.subscribe(VOTES, votes, 0);
    for i in 0..count {
        node.connect(&peer(i), Version::V12, true, &[], 0);
    }
    node
}

/// Has a peer send new messages of so many bytes, and gives how many of them came through.
/// Their ids start with `first`.
fn send_many(
    node: &mut Gossipsub,
    by: usize,
    topic: &[u8],
    first: u32,
    count: u32,
    size: usize,
) -> usize {
    for i in first..first + count {
        let mut data = vec![0; size];
        data[..4].copy_from_slice(&i.to_le_bytes());
        node.receive(&peer(by), &message_on(topic, &data), &Simple, 0)
            .unwrap();
    }
    messages(node).len()
}

/// One peer can't take the room of the others, whatever it sends. What it takes is free again
/// with the verdicts, or once nobody gives any.
#[test]
fn each_peer_has_a_share() {
    for topic in [TOPIC, VOTES] {
        let spare = if topic == TOPIC { 1024 } else { 768 };
        let mut node = node_with_votes(6, config());
        assert_eq!(send_many(&mut node, 0, topic, 0, 2000, 30), spare);
        assert_eq!(send_many(&mut node, 0, topic, 2000, 10, 30), 0);
        // Blocks of the same peer have room yet, if it has sent votes.
        let more = send_many(&mut node, 0, TOPIC, 5000, 2000, 30);
        assert_eq!(more, 1024 - spare);
        assert_eq!(send_many(&mut node, 1, topic, 10_000, 500, 30), 500);
        // Those of another peer make no room for this one, but its own do.
        let id = |i: u32| {
            let mut id = [0; 20];
            id[..4].copy_from_slice(&i.to_le_bytes());
            id
        };
        for i in 10_000..10_500 {
            node.report(&id(i), Verdict::Ignore, 0);
        }
        assert_eq!(send_many(&mut node, 0, topic, 20_000, 10, 30), 0);
        for (i, verdict) in [Verdict::Accept, Verdict::Ignore, Verdict::Reject]
            .into_iter()
            .enumerate()
        {
            node.report(&id(i as u32), verdict, 0);
            // A second verdict counts for nothing.
            node.report(&id(i as u32), verdict, 0);
        }
        assert_eq!(send_many(&mut node, 0, topic, 30_000, 10, 30), 3);
        // All of these are given up.
        node.heartbeat(768_001);
        for i in 0..2000u32 {
            let mut data = [0; 30];
            data[..4].copy_from_slice(&(40_000 + i).to_le_bytes());
            node.receive(&peer(0), &message_on(topic, &data), &Simple, 768_001)
                .unwrap();
        }
        assert_eq!(messages(&mut node).len(), spare);
    }
}

/// With fewer than four peers nothing is kept for others who aren't there.
#[test]
fn few_peers_share_all_of_the_room() {
    for (count, places) in [(1, 4096), (2, 2048), (3, 1365), (4, 1024), (100, 1024)] {
        let mut node = node_with_votes(count, config());
        assert_eq!(send_many(&mut node, 0, TOPIC, 0, 5000, 30), places);
        // One that has left isn't there either, though its bad score is kept.
        if count == 4 {
            let mut inner = Vec::new();
            put_bytes(&mut inner, 2, &[1; 30]);
            put_bytes(&mut inner, 4, TOPIC);
            put_bytes(&mut inner, 5, b"signature");
            let mut signed = Vec::new();
            put_bytes(&mut signed, 2, &inner);
            node.receive(&peer(3), &signed, &Simple, 0).unwrap();
            node.disconnect(&peer(3), 0);
            let more = send_many(&mut node, 0, TOPIC, 5000, 5000, 30);
            assert_eq!(more, 1365 - 1024);
        }
    }
}

/// Votes of any number of peers leave room for blocks.
#[test]
fn blocks_have_room_of_their_own() {
    let mut node = node_with_votes(20, config());
    let mut votes = 0;
    for i in 0..20 {
        votes += send_many(&mut node, i, VOTES, 10_000 * i as u32, 700, 30);
    }
    assert_eq!(votes, 3072);
    let mut blocks = 0;
    for i in 0..20 {
        blocks += send_many(&mut node, i, TOPIC, 1_000_000 * (1 + i as u32), 100, 30);
    }
    assert_eq!(blocks, 1024);
}

/// The same for the bytes, of which votes can't have more than half.
#[test]
fn bytes_have_shares_too() {
    let mut small = config();
    small.most_pending_bytes = 80_000;
    let mut node = node_with_votes(20, small);
    // A quarter for each peer, and half of that for its votes.
    assert_eq!(send_many(&mut node, 0, VOTES, 0, 30, 1000), 10);
    assert_eq!(send_many(&mut node, 0, TOPIC, 100, 30, 1000), 10);
    let mut votes = 10;
    for i in 1..20 {
        votes += send_many(&mut node, i, VOTES, 1000 * i as u32, 30, 1000);
    }
    assert_eq!(votes, 40);
    let mut blocks = 10;
    for i in 1..20 {
        blocks += send_many(&mut node, i, TOPIC, 100_000 * i as u32, 30, 1000);
    }
    assert_eq!(blocks, 40);
    // One that has just room, and one that has a byte too many.
    let mut node = node_with_votes(20, small);
    assert_eq!(send_many(&mut node, 0, TOPIC, 0, 1, 20_001), 0);
    assert_eq!(send_many(&mut node, 0, TOPIC, 0, 1, 20_000), 1);
}

/// What had no room can come again, from the same peer or from another one. Nobody is asked
/// for it before there is room, and nobody is told not to send it.
#[test]
fn what_had_no_room_was_not_seen() {
    let mut node = node_with_votes(6, config());
    assert_eq!(send_many(&mut node, 0, TOPIC, 0, 1025, 2000), 1024);
    let mut late = vec![0; 2000];
    late[..4].copy_from_slice(&1024u32.to_le_bytes());
    let mut id = [0; 20];
    id.copy_from_slice(&late[..20]);
    for i in 0..6 {
        let said = heard(&mut node, &peer(i));
        let is_refused = said.iter().any(|said| match said {
            Said::Idontwant(ids) => ids.contains(&id.to_vec()),
            _ => false,
        });
        assert!(!is_refused);
    }
    let ihave = named(1, &[&id]);
    node.receive(&peer(0), &ihave, &Simple, 0).unwrap();
    assert!(heard(&mut node, &peer(0)).is_empty());
    node.receive(&peer(1), &ihave, &Simple, 0).unwrap();
    assert_eq!(heard(&mut node, &peer(1)), [Said::Iwant(vec![id.to_vec()])]);
    node.receive(&peer(1), &message(&late), &Simple, 0).unwrap();
    assert_eq!(messages(&mut node), [id]);
    // Now it was seen.
    node.receive(&peer(2), &message(&late), &Simple, 0).unwrap();
    assert!(messages(&mut node).is_empty());
}

/// Whoever was asked for a message of a topic that this side has left since then can't keep
/// the promise, and loses nothing, whether the message comes or not.
#[test]
fn promises_end_with_the_topic() {
    for comes in [true, false] {
        for leaves in [true, false] {
            let mut node = node_with(1);
            let id = peer(0);
            node.take_rpcs();
            for i in 0..20u8 {
                let now = 5000 + 10_000 * i as u64;
                let ihave = named(1, &[&[100 + i; 20]]);
                node.receive(&id, &ihave, &Simple, now).unwrap();
                assert!(matches!(heard(&mut node, &id)[..], [Said::Iwant(_)]));
                if leaves {
                    node.unsubscribe(TOPIC, now);
                }
                if comes {
                    let late = message(&[100 + i; 30]);
                    node.receive(&id, &late, &Simple, now + 100).unwrap();
                }
                node.heartbeat(now + 3500);
                if leaves {
                    node.subscribe(TOPIC, block_topic(), now + 4000);
                }
                node.take_rpcs();
            }
            let is_good = node.score(&id, 210_000) >= Some(0.0);
            assert_eq!(is_good, comes || leaves, "{comes} {leaves}");
        }
    }
}

/// Only the promises of that topic end.
#[test]
fn promises_of_other_topics_stay() {
    let mut node = node_with_votes(1, config());
    let id = peer(0);
    for i in 0..20u8 {
        let now = 5000 + 10_000 * i as u64;
        let ihave = named(1, &[&[100 + i; 20]]);
        node.receive(&id, &ihave, &Simple, now).unwrap();
        node.unsubscribe(VOTES, now);
        node.heartbeat(now + 3500);
        let votes = TopicConfig::ethereum(&Clock::mainnet(), 0.1, 10.0, 5.0);
        node.subscribe(VOTES, votes, now + 4000);
        node.take_rpcs();
    }
    assert!(node.score(&id, 210_000) < Some(0.0));
}

#[test]
fn grafts_and_prunes() {
    let mut node = node_with(1);
    node.take_rpcs();
    let id = peer(0);
    node.receive(&id, &graft(), &Simple, 0).unwrap();
    assert!(node.mesh(TOPIC) == [id] && node.take_rpcs().is_empty());
    node.receive(&id, &prune(30), &Simple, 1000).unwrap();
    assert!(node.mesh(TOPIC).is_empty());
    // The node itself waits as long as it was told.
    node.heartbeat(30_900);
    assert!(node.mesh(TOPIC).is_empty());
    node.heartbeat(31_100);
    assert_eq!(heard(&mut node, &id), [Said::Graft]);
    node.unsubscribe(TOPIC, 40_000);
    let said = heard(&mut node, &id);
    assert_eq!(said, [Said::Subscribe(false), Said::Prune(Some(10))]);
    // A graft for a topic that the node doesn't follow has no answer.
    node.receive(&id, &graft(), &Simple, 41_000).unwrap();
    assert!(heard(&mut node, &id).is_empty());
    node.subscribe(TOPIC, block_topic(), 42_000);
    assert_eq!(heard(&mut node, &id), [Said::Subscribe(true)]);
    // One that comes too early is refused and noted.
    for _ in 0..4 {
        node.receive(&id, &graft(), &Simple, 43_000).unwrap();
        assert_eq!(heard(&mut node, &id), [Said::Prune(Some(60))]);
    }
    assert!(node.score(&id, 43_000) < Some(0.0));
    // Nobody can make the node wait for ever.
    let mut node = node_with(1);
    node.receive(&id, &graft(), &Simple, 0).unwrap();
    node.receive(&id, &prune(u64::MAX), &Simple, 0).unwrap();
    node.heartbeat(86_400_001);
    assert!(node.mesh(TOPIC) == [id]);
}

#[test]
fn a_mesh_that_is_too_large() {
    let mut node = node_with(30);
    for i in 0..30 {
        node.receive(&peer(i), &graft(), &Simple, 0).unwrap();
    }
    // After 12, only the peers that were dialed come in.
    let mesh = node.mesh(TOPIC);
    assert_eq!(mesh.len(), 12 + 9);
    // The best four stay.
    for i in 0..4u8 {
        let data = [i; 30];
        node.receive(&peer(i as usize), &message(&data), &Simple, 0)
            .unwrap();
        node.report(&[i; 20], Verdict::Accept, 0);
    }
    node.take_rpcs();
    node.heartbeat(700);
    let mesh = node.mesh(TOPIC);
    assert_eq!(mesh.len(), 8);
    for i in 0..4 {
        assert!(mesh.contains(&peer(i)));
    }
    let mut prunes = 0;
    for (_, rpc) in node.take_rpcs() {
        prunes += said(&rpc).contains(&Said::Prune(Some(60))) as usize;
    }
    assert_eq!(prunes, 13);
}

/// A mesh always has two peers that this side has dialed, if there are any.
#[test]
fn peers_that_were_dialed() {
    let mut node = router(3);
    node.subscribe(TOPIC, block_topic(), 0);
    for i in 0..10 {
        node.connect(&peer(i), Version::V11, false, &[], 0);
        node.receive(&peer(i), &subscription(true), &Simple, 0)
            .unwrap();
    }
    node.heartbeat(700);
    assert_eq!(node.mesh(TOPIC).len(), 8);
    for i in 10..13 {
        node.connect(&peer(i), Version::V11, true, &[], 1000);
        node.receive(&peer(i), &subscription(true), &Simple, 1000)
            .unwrap();
    }
    node.heartbeat(1400);
    let mesh = node.mesh(TOPIC);
    assert_eq!(mesh.len(), 10);
    assert_eq!((10..13).filter(|i| mesh.contains(&peer(*i))).count(), 2);
}

#[test]
fn bad_peers_lose_their_place() {
    let mut node = node_with(3);
    node.heartbeat(700);
    node.take_rpcs();
    let id = peer(1);
    assert!(node.mesh(TOPIC).contains(&id));
    node.receive(&id, &message(&[9; 30]), &Simple, 800).unwrap();
    // Another one sends the same after the verdict, and one before.
    node.receive(&peer(0), &message(&[9; 30]), &Simple, 800)
        .unwrap();
    node.report(&[9; 20], Verdict::Reject, 900);
    node.receive(&peer(2), &message(&[9; 30]), &Simple, 900)
        .unwrap();
    for i in 0..3 {
        let score = node.score(&peer(i), 900).unwrap();
        assert!((-107.6..-107.4).contains(&score), "{score}");
    }
    node.heartbeat(1400);
    assert!(node.mesh(TOPIC).is_empty());
    assert_eq!(heard(&mut node, &id), [Said::Prune(Some(60))]);
    // Enough of them, and nothing that the peer says is read.
    for i in 10..23u8 {
        node.receive(&id, &message(&[i; 30]), &Simple, 1500)
            .unwrap();
        node.report(&[i; 20], Verdict::Reject, 1500);
    }
    messages(&mut node);
    assert!(node.score(&id, 1500) < Some(-16000.0));
    node.receive(&id, &message(&[99; 30]), &Simple, 1500)
        .unwrap();
    assert!(messages(&mut node).is_empty());
    // It keeps its score when it comes back, until a hundred epochs have passed.
    node.disconnect(&id, 2000);
    assert_eq!(node.score(&id, 2000), None);
    node.connect(&id, Version::V12, false, &[], 3000);
    assert!(node.score(&id, 3000) < Some(-16000.0));
    node.disconnect(&id, 4000);
    node.heartbeat(100_000_000);
    node.connect(&id, Version::V12, false, &[], 100_000_000);
    assert_eq!(node.score(&id, 100_000_000), Some(0.0));
}

#[test]
fn what_the_user_and_the_address_add() {
    let mut node = router(1);
    for i in 0..10 {
        node.connect(&peer(i), Version::V11, false, &[10, 0, 0, 1], 0);
    }
    // Two more than eight, squared, times the weight.
    assert_eq!(node.score(&peer(0), 0), Some(4.0 * -53.75));
    node.disconnect(&peer(9), 0);
    node.disconnect(&peer(8), 0);
    assert_eq!(node.score(&peer(0), 0), Some(0.0));
    node.rate(&peer(0), -7.5);
    assert_eq!(node.score(&peer(0), 0), Some(-7.5));
}

/// The counters for copies in the mesh, which Ethereum's clients turn on only later.
#[test]
fn too_few_messages() {
    let mut node = router(1);
    let mut topic = block_topic();
    topic.delivery_weight = -10.0;
    topic.delivery_threshold = 3.0;
    topic.delivery_cap = 5.0;
    topic.delivery_decay = 1.0;
    topic.delivery_activation = 1000;
    topic.failure_weight = -10.0;
    topic.failure_decay = 1.0;
    topic.mesh_weight = 0.0;
    node.subscribe(TOPIC, topic, 0);
    for i in 0..2 {
        node.connect(&peer(i), Version::V11, true, &[], 0);
        node.receive(&peer(i), &subscription(true), &Simple, 0)
            .unwrap();
        node.receive(&peer(i), &graft(), &Simple, 0).unwrap();
    }
    for i in 0..3u8 {
        node.receive(&peer(0), &message(&[i; 30]), &Simple, 100)
            .unwrap();
        node.report(&[i; 20], Verdict::Accept, 100);
        // The first copy comes in time, and the others don't.
        let later = if i == 0 { 2100 } else { 2101 };
        for _ in 0..2 {
            node.receive(&peer(1), &message(&[i; 30]), &Simple, later)
                .unwrap();
        }
    }
    assert_eq!(node.score(&peer(1), 5000), Some(0.0));
    node.heartbeat(12_000);
    assert!(node.score(&peer(0), 12_000) > Some(0.0));
    // Two are missing: 2 * 2 * 10, times the weight of the topic.
    assert_eq!(node.score(&peer(1), 12_000), Some(-20.0));
    // It is taken out of the mesh with the next heartbeat, and stays in debt.
    node.heartbeat(12_700);
    assert!(node.mesh(TOPIC) == [peer(0)]);
    assert_eq!(node.score(&peer(1), 12_700), Some(-20.0));
}

#[test]
fn topics_that_are_only_published_to() {
    let mut node = router(1);
    for i in 0..20 {
        node.connect(&peer(i), Version::V11, true, &[], 0);
        node.receive(&peer(i), &subscription(true), &Simple, 0)
            .unwrap();
    }
    assert!(node.publish(TOPIC, &[1; 30], &[1; 20], 0));
    assert!(!node.publish(TOPIC, &[1; 30], &[1; 20], 0));
    let mut first: Vec<PeerId> = Vec::new();
    for (id, rpc) in node.take_rpcs() {
        assert_eq!(said(&rpc), [Said::Message(vec![1; 30])]);
        first.push(id);
    }
    assert_eq!(first.len(), 8);
    // The same peers get the next one, and come first in the mesh.
    node.publish(TOPIC, &[2; 30], &[2; 20], 1000);
    assert!(node.take_rpcs().iter().all(|(id, _)| first.contains(id)));
    node.subscribe(TOPIC, block_topic(), 2000);
    let mesh = node.mesh(TOPIC);
    assert!(mesh.len() == 8 && mesh.iter().all(|id| first.contains(id)));
}

#[test]
fn what_is_refused() {
    let mut node = node_with(2);
    node.take_events();
    let id = peer(1);
    // A signed message.
    let mut inner = Vec::new();
    put_bytes(&mut inner, 2, &[1; 30]);
    put_bytes(&mut inner, 4, TOPIC);
    put_bytes(&mut inner, 5, b"signature");
    let mut rpc = Vec::new();
    put_bytes(&mut rpc, 2, &inner);
    node.receive(&id, &rpc, &Simple, 0).unwrap();
    assert!(node.score(&id, 0) < Some(0.0));
    // Topics that don't exist, or that nobody follows here.
    let mut inner = Vec::new();
    put_number(&mut inner, 1, 1);
    put_bytes(&mut inner, 2, b"nonsense");
    let mut rpc = Vec::new();
    put_bytes(&mut rpc, 1, &inner);
    node.receive(&id, &rpc, &Simple, 0).unwrap();
    assert!(node.take_events().is_empty());
    // Someone who isn't connected.
    node.receive(&peer(9), &message(&[1; 30]), &Simple, 0)
        .unwrap();
    assert!(node.take_events().is_empty());
    // What isn't an RPC.
    for bad in [
        &[0xff; 3][..],
        &[0x12, 9, 1],
        &[0x12, 2, 0x12, 9],
        &[0x1a, 1, 7],
    ] {
        assert!(node.receive(&id, bad, &Simple, 0).is_err());
    }
    node.receive(&id, &subscription(false), &Simple, 0).unwrap();
    assert!(matches!(node.take_events()[..], [Event::Unsubscribed(..)]));
}

#[test]
fn messages_are_forgotten() {
    let mut node = node_with(1);
    let id = peer(0);
    messages(&mut node);
    let two_epochs = 768_000;
    node.receive(&id, &message(&[1; 30]), &Simple, 0).unwrap();
    node.report(&[1; 20], Verdict::Accept, 0);
    node.heartbeat(two_epochs);
    node.receive(&id, &message(&[1; 30]), &Simple, two_epochs)
        .unwrap();
    assert_eq!(messages(&mut node).len(), 1);
    node.heartbeat(two_epochs + 1);
    node.receive(&id, &message(&[1; 30]), &Simple, two_epochs + 1)
        .unwrap();
    assert_eq!(messages(&mut node), [[1; 20]]);
    // One that never gets a verdict makes room again too.
    node.heartbeat(3 * two_epochs);
    node.report(&[1; 20], Verdict::Accept, 3 * two_epochs);
    for i in 0..5000u32 {
        let mut data = [0; 30];
        data[..4].copy_from_slice(&i.to_le_bytes());
        node.receive(&id, &message(&data), &Simple, 3 * two_epochs)
            .unwrap();
    }
    assert_eq!(messages(&mut node).len(), 4096);
}

/// Lets heartbeats pass from number `from` on. With every tenth comes a message, which each
/// peer of the mesh has as late as `late` says, or never says that it has.
fn beats(
    node: &mut Gossipsub,
    from: u64,
    count: u64,
    verdict: Verdict,
    late: impl Fn(usize) -> Option<u64>,
) {
    for beat in from..from + count {
        let now = beat * 700;
        if beat % 10 == 0 {
            let mut data = [3; 1500];
            data[..8].copy_from_slice(&beat.to_le_bytes());
            let id = Simple.message_id(TOPIC, &data);
            let mesh = node.mesh(TOPIC);
            let mut order: Vec<(u64, usize)> = Vec::new();
            for i in (0..40).filter(|i| mesh.contains(&peer(*i))) {
                order.extend(late(i).map(|late| (late, i)));
            }
            order.sort_unstable();
            for (place, (late, i)) in order.into_iter().enumerate() {
                // Some send it, and the others only say that they have it.
                let rpc = match (place + i) % 2 {
                    1 if place > 0 => with_ids(5, &[&id]),
                    _ => message(&data),
                };
                node.receive(&peer(i), &rpc, &Simple, now + late).unwrap();
                for id in messages(node) {
                    node.report(&id, verdict, now + late);
                }
            }
        }
        node.heartbeat(now + 699);
    }
}

fn in_mesh(node: &Gossipsub, numbers: std::ops::Range<usize>) -> usize {
    let mesh = node.mesh(TOPIC);
    numbers.filter(|i| mesh.contains(&peer(*i))).count()
}

/// The first eight peers are fast, the next eight are slow, and eight never say anything.
fn three_kinds(i: usize) -> Option<u64> {
    match i {
        0..8 => Some(i as u64),
        8..16 => Some(200 + i as u64),
        _ => None,
    }
}

#[test]
fn slow_peers_are_swapped() {
    let mut node = node_with(24);
    beats(&mut node, 0, 80, Verdict::Accept, three_kinds);
    let before = in_mesh(&node, 0..8);
    assert!(before < 5 && node.mesh(TOPIC).len() == 8, "{before}");
    beats(&mut node, 80, 86 * 40, Verdict::Accept, three_kinds);
    // At any time one of them may be there on trial.
    let after = in_mesh(&node, 0..8);
    assert!(after >= 7 && node.mesh(TOPIC).len() >= 8, "{after}");
}

/// Nothing changes if peers are equally fast, if swapping is off, if nobody waits for the
/// topic's messages, or if the messages are bad or say nothing.
#[test]
fn peers_that_keep_their_place() {
    let even = |i: usize| Some(i as u64);
    let mut off = config();
    off.swap_ticks = 0;
    let mut untimed = block_topic();
    untimed.is_timed = false;
    // A bad message costs nothing here, so that the score doesn't change the mesh.
    let mut mild = block_topic();
    mild.invalid_weight = 0.0;
    type Late = fn(usize) -> Option<u64>;
    let cases: [(Config, TopicConfig, Verdict, Late); 5] = [
        (config(), block_topic(), Verdict::Accept, even),
        (off, block_topic(), Verdict::Accept, three_kinds),
        (config(), untimed, Verdict::Accept, three_kinds),
        (config(), mild, Verdict::Reject, three_kinds),
        (config(), block_topic(), Verdict::Ignore, three_kinds),
    ];
    for (place, (config, topic, verdict, late)) in cases.into_iter().enumerate() {
        let mut node = Gossipsub::new(config, &[1; 32], 0);
        node.subscribe(TOPIC, topic, 0);
        for i in 0..24 {
            node.connect(&peer(i), Version::V12, true, &[], 0);
            node.receive(&peer(i), &subscription(true), &Simple, 0)
                .unwrap();
        }
        beats(&mut node, 0, 1, verdict, late);
        let before = node.mesh(TOPIC);
        assert_eq!(before.len(), 8);
        beats(&mut node, 1, 86 * 10, verdict, late);
        assert!(node.mesh(TOPIC) == before, "case {place}");
    }
}

/// Two slow peers stay, because this side has dialed nobody else.
#[test]
fn slow_peers_that_were_dialed() {
    let mut node = router(5);
    node.subscribe(TOPIC, block_topic(), 0);
    for i in 0..24 {
        node.connect(&peer(i), Version::V12, i / 2 == 5, &[], 0);
        node.receive(&peer(i), &subscription(true), &Simple, 0)
            .unwrap();
    }
    for part in 0..86 * 4 {
        beats(&mut node, part * 10, 10, Verdict::Accept, three_kinds);
        assert_eq!(in_mesh(&node, 10..12), 2);
    }
    assert!(in_mesh(&node, 0..8) >= 5);
}

/// A peer isn't late for a message that came before it was in the mesh.
#[test]
fn peers_that_have_just_joined() {
    let mut node = node_with(24);
    let even = |i: usize| Some(i as u64);
    beats(&mut node, 0, 21, Verdict::Accept, even);
    let new = (0..24).find(|i| in_mesh(&node, *i..*i + 1) == 0).unwrap();
    node.receive(&peer(new), &graft(), &Simple, 14_699).unwrap();
    assert_eq!(node.mesh(TOPIC).len(), 9);
    // The first time that a peer can be swapped is after 86 heartbeats.
    beats(&mut node, 21, 86, Verdict::Accept, even);
    assert_eq!(
        (in_mesh(&node, new..new + 1), node.mesh(TOPIC).len()),
        (1, 9)
    );
}

/// What was said before the message came counts, the first word of a peer counts, and there
/// is a limit.
#[test]
fn how_late_a_message_is() {
    use crate::timing::{LATEST, Lateness, SETTLED, Timing};
    let mut timing = Timing::new();
    timing.start(&[1; 20], 4, 1000, &[7, 8]);
    timing.has(&[1; 20], 9, 1030);
    timing.has(&[1; 20], 9, 1300);
    timing.has(&[1; 20], 7, 1300);
    timing.has(&[1; 20], 10, 1000 + LATEST + 1);
    timing.has(&[2; 20], 11, 1000);
    assert!(timing.take_settled(999 + SETTLED).is_empty());
    let settled = timing.take_settled(1000 + SETTLED);
    assert_eq!(
        (settled.len(), settled[0].topic, settled[0].since),
        (1, 4, 1000)
    );
    for (number, late) in [(7, 0), (8, 0), (9, 30), (10, LATEST), (11, LATEST)] {
        assert_eq!(settled[0].lateness(number), late, "{number}");
    }
    assert!(timing.take_settled(u64::MAX).is_empty());
    for i in 0..1000u32 {
        let mut id = [0; 20];
        id[..4].copy_from_slice(&i.to_le_bytes());
        timing.start(&id, 0, 0, &[]);
    }
    assert_eq!(timing.take_settled(SETTLED).len(), 256);
    let mut late = Lateness::new();
    for i in 0..5 {
        assert!(late.mean().is_none());
        late.add(10 * i);
    }
    assert!((late.mean().unwrap() - 20.0).abs() < 1e-9);
    for _ in 0..100 {
        late.add(300);
    }
    assert!((late.mean().unwrap() - 300.0).abs() < 0.01);
}

struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

/// Forty nodes with some connections each pass messages on. Every node gets every message
/// once, also when a third of all RPCs with messages are lost on the way.
#[test]
fn a_network() {
    const NODES: usize = 40;
    for (seed, loses) in [(1, false), (2, false), (3, true), (4, true)] {
        let mut numbers = Numbers(seed);
        let mut nodes: Vec<Gossipsub> = (0..NODES).map(|i| router(i as u8)).collect();
        for i in 0..NODES {
            nodes[i].subscribe(TOPIC, block_topic(), 0);
            for _ in 0..8 {
                let other = numbers.below(NODES);
                if other != i && nodes[i].score(&peer(other), 0).is_none() {
                    nodes[i].connect(&peer(other), Version::V12, true, &[], 0);
                    nodes[other].connect(&peer(i), Version::V12, false, &[], 0);
                }
            }
        }
        let mut got = vec![0; NODES];
        let mut copies = 0;
        let mut published = 0;
        for beat in 0..200u64 {
            let now = beat * 700;
            if (20..120).contains(&beat) {
                let mut data = [seed as u8; 1500];
                data[..8].copy_from_slice(&beat.to_le_bytes());
                let id = Simple.message_id(TOPIC, &data);
                let from = numbers.below(NODES);
                assert!(nodes[from].publish(TOPIC, &data, &id, now));
                got[from] += 1;
                published += 1;
            }
            // Until nobody has more to say.
            loop {
                let mut quiet = true;
                for i in 0..NODES {
                    for (to, rpc) in nodes[i].take_rpcs() {
                        quiet = false;
                        let has_message = rpc.len() > 1000;
                        copies += has_message as usize;
                        if loses && has_message && numbers.below(3) == 0 {
                            continue;
                        }
                        let to = (0..NODES).find(|j| peer(*j) == to).unwrap();
                        nodes[to].receive(&peer(i), &rpc, &Simple, now).unwrap();
                        for id in messages(&mut nodes[to]) {
                            got[to] += 1;
                            nodes[to].report(&id, Verdict::Accept, now);
                        }
                    }
                }
                if quiet {
                    break;
                }
            }
            for node in nodes.iter_mut() {
                node.heartbeat(now);
            }
        }
        for (i, node) in nodes.iter().enumerate() {
            let size = node.mesh(TOPIC).len();
            assert!((4..=12).contains(&size), "{i} has {size}");
            // A mesh is mutual.
            for other in 0..NODES {
                if node.mesh(TOPIC).contains(&peer(other)) {
                    assert!(nodes[other].mesh(TOPIC).contains(&peer(i)));
                }
            }
            assert_eq!(got[i], published);
        }
        // No node sends a message to more than a full mesh.
        assert!(copies < published * NODES * 12);
    }
}

/// A network of nodes in four regions, in which some take long to check a message and every
/// `share`th swaps slow peers. It gives how long messages take on average to the quick nodes
/// that swap, or would, and to the others.
fn times_in_a_network(seed: u64, share: usize, swaps: bool) -> [f64; 2] {
    use std::collections::BTreeMap;
    const NODES: usize = 80;
    const BEATS: u64 = 86 * 16;
    // From one region to another, in milliseconds.
    const FAR: [[u64; 4]; 4] = [
        [8, 45, 75, 110],
        [45, 8, 32, 100],
        [75, 32, 8, 65],
        [110, 100, 65, 12],
    ];
    let mut numbers = Numbers(seed * 7919 + 13);
    let mut nodes: Vec<Gossipsub> = Vec::new();
    let (mut region, mut own) = (Vec::new(), Vec::new());
    for i in 0..NODES {
        region.push([0, 0, 0, 0, 1, 1, 1, 2, 2, 3][numbers.below(10)]);
        own.push(match numbers.below(10) {
            0 => 150 + numbers.below(150) as u64,
            _ => 4 + numbers.below(20) as u64,
        });
        let mut config = config();
        if !swaps || i % share > 0 {
            config.swap_ticks = 0;
        }
        nodes.push(Gossipsub::new(
            config,
            &[(80 * seed as usize + i) as u8; 32],
            0,
        ));
        nodes[i].subscribe(TOPIC, block_topic(), 0);
    }
    for i in 0..NODES {
        for _ in 0..20 {
            let other = numbers.below(NODES);
            if other != i && nodes[i].score(&peer(other), 0).is_none() {
                nodes[i].connect(&peer(other), Version::V12, true, &[], 0);
                nodes[other].connect(&peer(i), Version::V12, false, &[], 0);
            }
        }
    }
    let places: BTreeMap<Vec<u8>, usize> = (0..NODES)
        .map(|i| (peer(i).as_bytes().to_vec(), i))
        .collect();
    enum Then {
        Hears(usize, Vec<u8>),
        Accepts(MessageId),
    }
    // What happens when and to whom, in the order in which it was caused.
    let mut later: BTreeMap<(u64, u64), (usize, Then)> = BTreeMap::new();
    let mut published: BTreeMap<MessageId, u64> = BTreeMap::new();
    let (mut caused, mut got) = (0, 0);
    let mut sums = [(0, 0); 2];
    for beat in 0..BEATS {
        let now = beat * 700;
        if beat % 5 == 2 {
            let from = numbers.below(NODES);
            let mut data = [seed as u8; 1500];
            data[..8].copy_from_slice(&beat.to_le_bytes());
            let id = Simple.message_id(TOPIC, &data);
            assert!(nodes[from].publish(TOPIC, &data, &id, now));
            published.insert(id, now);
        }
        let mut time = now;
        let mut speakers: Vec<usize> = (0..NODES).collect();
        loop {
            for i in std::mem::take(&mut speakers) {
                for (to, rpc) in nodes[i].take_rpcs() {
                    let to = places[to.as_bytes()];
                    caused += 1;
                    let at = time + FAR[region[i]][region[to]];
                    later.insert((at, caused), (to, Then::Hears(i, rpc)));
                }
            }
            match later.first_key_value() {
                Some((key, _)) if key.0 < now + 700 => {}
                _ => break,
            }
            let ((at, _), (i, then)) = later.pop_first().unwrap();
            time = at;
            speakers.push(i);
            match then {
                Then::Accepts(id) => nodes[i].report(&id, Verdict::Accept, time),
                Then::Hears(from, rpc) => {
                    nodes[i].receive(&peer(from), &rpc, &Simple, time).unwrap();
                }
            }
            for id in messages(&mut nodes[i]) {
                got += 1;
                caused += 1;
                later.insert((time + own[i], caused), (i, Then::Accepts(id)));
                // The second half shows what the swaps have changed.
                if beat > BEATS / 2 && own[i] < 100 {
                    let sum = &mut sums[usize::from(i % share > 0)];
                    *sum = (sum.0 + time - published[&id], sum.1 + 1);
                }
            }
        }
        for node in nodes.iter_mut() {
            node.heartbeat(now + 699);
        }
    }
    assert_eq!(got, published.len() * (NODES - 1));
    for node in &nodes {
        // Others may have joined since the last heartbeat.
        assert!((5..=16).contains(&node.mesh(TOPIC).len()));
    }
    sums.map(|(sum, count)| sum as f64 / f64::max(count as f64, 1.0))
}

/// Swapping slow peers brings messages sooner to a few nodes that do it, costs the others
/// next to nothing, and helps all if all do it.
#[test]
fn a_network_in_which_slow_peers_are_swapped() {
    // The means of three networks.
    let means = |share: usize, swaps: bool| {
        let runs = [1, 2, 3]
            .map(|seed| std::thread::spawn(move || times_in_a_network(seed, share, swaps)));
        let mut means = [0.0; 2];
        for run in runs {
            for (mean, time) in means.iter_mut().zip(run.join().unwrap()) {
                *mean += time / 3.0;
            }
        }
        println!("every {share}. node, {swaps}: {means:.1?} ms");
        means
    };
    let (none, few) = (means(8, false), means(8, true));
    assert!(few[0] < 0.96 * none[0] && few[1] < 1.02 * none[1]);
    let (none, all) = (means(1, false), means(1, true));
    assert!(all[0] < 0.96 * none[0]);
}

/// RPCs at random, some with real parts, never do harm.
#[test]
fn noise_as_input() {
    let mut numbers = Numbers(7);
    let mut node = node_with(12);
    for round in 0..100_000u64 {
        let id = peer(numbers.below(12));
        let mut rpc = match numbers.below(8) {
            0 => subscription(numbers.below(2) == 0),
            1 => graft(),
            2 => prune(numbers.below(3) as u64),
            3 => named(1, &[&[numbers.below(256) as u8; 20]]),
            4 => with_ids(2, &[&[numbers.below(256) as u8; 20]]),
            5 => with_ids(5, &[&[numbers.below(256) as u8; 20]]),
            _ => message(&[numbers.below(256) as u8; 40]),
        };
        for _ in 0..numbers.below(3) {
            let place = numbers.below(rpc.len());
            rpc[place] = numbers.below(256) as u8;
        }
        let _ = node.receive(&id, &rpc, &Simple, round);
        for id in messages(&mut node) {
            let verdicts = [Verdict::Accept, Verdict::Ignore, Verdict::Reject];
            node.report(&id, verdicts[numbers.below(3)], round);
        }
        if round % 50 == 0 {
            node.heartbeat(round);
            node.take_rpcs();
            for i in 0..12 {
                if let Some(score) = node.score(&peer(i), round) {
                    assert!(score.is_finite());
                }
            }
            // They come back with a clean record now and then.
            if numbers.below(10) == 0 {
                node = node_with(12);
            }
        }
    }
}

/// A network in which every name is a topic.
struct Open;

impl Rules for Open {
    fn message_id(&self, topic: &[u8], data: &[u8]) -> MessageId {
        Simple.message_id(topic, data)
    }

    fn is_topic(&self, _: &[u8]) -> bool {
        true
    }

    fn size(&self, _: &[u8], data: &[u8]) -> usize {
        data.len()
    }
}

/// Subscribes to topics, or ends that.
fn follow(names: &[Vec<u8>], subscribes: bool) -> Vec<u8> {
    let mut rpc = Vec::new();
    for name in names {
        let mut inner = Vec::new();
        put_number(&mut inner, 1, subscribes as u64);
        put_bytes(&mut inner, 2, name);
        put_bytes(&mut rpc, 1, &inner);
    }
    rpc
}

/// Each fork brings some 200 new topics, and those of the fork before are left. They
/// have to make room, or a node that runs long enough can't join the topics of a fork.
#[test]
fn old_topics_make_room() {
    let mut node = router(1);
    let id = peer(0);
    node.connect(&id, Version::V12, true, &[], 0);
    let mut now = 0;
    for fork in 0..10u32 {
        let mut names = Vec::new();
        for i in 0..300u32 {
            names.push(format!("/eth2/{fork:08x}/topic_{i:03}/ssz_snappy").into_bytes());
        }
        node.receive(&id, &follow(&names, true), &Open, now)
            .unwrap();
        assert!(node.subscribe(&names[0], block_topic(), now), "{fork}");
        assert!(node.mesh(&names[0]) == [id]);
        // A message, which is remembered for two epochs.
        let mut inner = Vec::new();
        put_bytes(&mut inner, 2, &[fork as u8; 30]);
        put_bytes(&mut inner, 4, &names[0]);
        let mut rpc = Vec::new();
        put_bytes(&mut rpc, 2, &inner);
        node.receive(&id, &rpc, &Open, now).unwrap();
        for id in messages(&mut node) {
            node.report(&id, Verdict::Accept, now);
        }
        // The fork is over for both.
        node.unsubscribe(&names[0], now);
        node.receive(&id, &follow(&names, false), &Open, now)
            .unwrap();
        for _ in 0..3 {
            now += 400_000;
            node.heartbeat(now);
        }
    }
}

/// A peer with a bad score is kept for a while after it leaves, but only so many are.
#[test]
fn few_bad_peers_are_kept() {
    let mut node = node_with(0);
    let mut inner = Vec::new();
    put_bytes(&mut inner, 2, &[1; 30]);
    put_bytes(&mut inner, 4, TOPIC);
    put_bytes(&mut inner, 5, b"signature");
    let mut signed = Vec::new();
    put_bytes(&mut signed, 2, &inner);
    // The first misbehaves, leaves and comes back with its score.
    let first = peer(0);
    node.connect(&first, Version::V12, false, &[], 0);
    node.receive(&first, &signed, &Simple, 0).unwrap();
    node.disconnect(&first, 0);
    node.connect(&first, Version::V12, false, &[], 1);
    assert!(node.score(&first, 1) < Some(0.0));
    node.disconnect(&first, 1);
    // A thousand others do the same later, and the first one is forgotten.
    for p in 1..=1000 {
        let id = peer(p);
        node.connect(&id, Version::V12, false, &[], 2);
        node.receive(&id, &signed, &Simple, 2).unwrap();
        node.disconnect(&id, 2);
    }
    node.connect(&first, Version::V12, false, &[], 3);
    assert!(node.score(&first, 3) >= Some(0.0));
    // The last is still known.
    node.connect(&peer(1000), Version::V12, false, &[], 3);
    assert!(node.score(&peer(1000), 3) < Some(0.0));
}
