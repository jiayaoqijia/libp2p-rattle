// gossipsub v1.1, with the `IDONTWANT` of v1.2: messages go to a few peers in each topic,
// the mesh, and others hear of them by their names. RPCs and the time come in, and RPCs and
// events go out.
//
// The code learns from all the clients, and `docs/DESIGN.md` says which idea is whose.

use crate::config::{Config, TopicConfig};
use crate::peer::{Peer, Version};
use crate::quick::{Name, Quick};
use crate::random::Random;
use crate::records::{MessageId, Place, Record, Records, Verdict};
use crate::score::{shrink, surplus};
use crate::timing::Timing;
use crate::waiting::Load;
use crate::waste::Waste;
use p2p_address::PeerId;
use p2p_table::Table;
use p2p_wire::{BadMessage, Field, next_field};

/// What the network's rules decide.
pub trait Rules {
    /// The name of a message, for which nothing but the topic and the data may count. It isn't
    /// asked for again when the same data comes again soon.
    fn message_id(&self, topic: &[u8], data: &[u8]) -> MessageId;
    /// Whether a topic exists. What peers say of others isn't kept.
    fn is_topic(&self, topic: &[u8]) -> bool;
    /// How many bytes a message takes until its verdict, with what the user makes of it. It
    /// counts for `most_pending_bytes` and `most_waste`, and is asked for before `message_id`,
    /// so it has to be quick to tell.
    fn size(&self, topic: &[u8], data: &[u8]) -> usize;
}

/// What the user of the library has to know.
#[derive(Clone, PartialEq, Eq)]
pub enum Event {
    /// A new message, which waits for a call of `report`.
    Message {
        id: MessageId,
        topic: Vec<u8>,
        data: Vec<u8>,
        from: PeerId,
    },
    /// A peer has joined or left a topic.
    Subscribed(PeerId, Vec<u8>),
    Unsubscribed(PeerId, Vec<u8>),
}

/// The longest time in milliseconds that a peer can make this side wait: a day.
const LONGEST_BACKOFF: u64 = 86_400_000;

/// How many peers a topic remembers at most that have to stay out of its mesh. New peer ids
/// cost nothing.
const MOST_BACKOFFS: usize = 4096;

/// How many messages wait at most for a peer that has promised them.
const MOST_PROMISES: usize = 4096;

/// How many peers with a bad score are kept at most after they have left. New peer ids
/// cost nothing, so more would only make each look-up slower.
const MOST_RETAINED: usize = 1000;

/// A peer that isn't in the mesh has to be so much faster than the one that leaves, in
/// milliseconds, unless this side doesn't know it yet.
const GAIN: f64 = 20.0;

/// A peer that is known to be less late than this is worth being asked back.
const FAST: f64 = 60.0;

struct Topic {
    name: Vec<u8>,
    config: TopicConfig,
    /// Whether this side is subscribed.
    joined: bool,
    /// The numbers of the peers that send each other everything.
    mesh: Vec<u64>,
    /// Who can't be in the mesh before some time.
    backoff: Vec<(PeerId, u64)>,
    /// Whom messages are sent to if this side isn't subscribed, and when it last was so.
    fanout: Vec<u64>,
    published: u64,
    /// Whether nothing refers to the place any more, so that another topic can have it.
    is_free: bool,
}

impl Topic {
    fn new(name: &[u8]) -> Topic {
        Topic {
            name: name.to_vec(),
            config: TopicConfig::neutral(),
            joined: false,
            mesh: Vec::new(),
            backoff: Vec::new(),
            fanout: Vec::new(),
            published: 0,
            is_free: false,
        }
    }
}

/// A message that a peer says it has, and that it was asked for.
struct Promise {
    number: u64,
    topic: usize,
    id: MessageId,
    until: u64,
}

pub struct Gossipsub {
    config: Config,
    random: Random,
    topics: Vec<Topic>,
    /// The places of the topics, by a secret hash of their names, which others choose.
    names: Table<Name, usize>,
    quick: Quick,
    peers: Vec<Peer>,
    records: Records,
    promises: Vec<Promise>,
    timing: Timing,
    waste: Waste,
    events: Vec<Event>,
    /// How many connections and heartbeats there were.
    connections: u64,
    beat: u64,
    decayed: u64,
    /// How many peers were picked for meshes whose messages are timed.
    picks: u64,
}

/// The list without one number.
fn without(list: &[u64], number: u64) -> Vec<u64> {
    let mut out = Vec::new();
    for item in list {
        if *item != number {
            out.push(*item);
        }
    }
    out
}

/// Takes the ids out of a control message in which they have this field's number. Those
/// that don't have 20 bytes are none of Ethereum's.
fn read_ids(message: &[u8], number: u64, most: usize) -> Result<Vec<MessageId>, BadMessage> {
    let mut ids = Vec::new();
    let mut rest = message;
    for _ in 0..message.len() {
        let Some((field, after)) = next_field(rest)? else {
            break;
        };
        rest = after;
        if let Field::Bytes(found, bytes) = field {
            if found == number && bytes.len() == 20 && ids.len() < most {
                if let Some(id) = bytes.first_chunk::<20>() {
                    ids.push(*id);
                }
            }
        }
    }
    Ok(ids)
}

/// The topic in a control message, and the number in its field 3, which is a time in
/// seconds.
fn read_topic(message: &[u8]) -> Result<(&[u8], Option<u64>), BadMessage> {
    let mut topic = &message[..0];
    let mut seconds = None;
    let mut rest = message;
    for _ in 0..message.len() {
        let Some((field, after)) = next_field(rest)? else {
            break;
        };
        rest = after;
        match field {
            Field::Bytes(1, bytes) => topic = bytes,
            Field::Number(3, value) => seconds = Some(value),
            _ => {}
        }
    }
    Ok((topic, seconds))
}

impl Gossipsub {
    /// `seed` has to be random and secret.
    pub fn new(config: Config, seed: &[u8; 32], now: u64) -> Gossipsub {
        let quick = Quick::new(seed);
        Gossipsub {
            config,
            random: Random::new(seed),
            topics: Vec::new(),
            names: Table::new(),
            quick,
            peers: Vec::new(),
            records: Records::new(quick),
            promises: Vec::new(),
            timing: Timing::new(),
            waste: Waste::new(now),
            events: Vec::new(),
            connections: 0,
            beat: 0,
            decayed: now,
            picks: 0,
        }
    }

    /// The events since the last call.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// The RPCs since the last call, without a length before them.
    pub fn take_rpcs(&mut self) -> Vec<(PeerId, Vec<u8>)> {
        let mut out = Vec::new();
        for peer in self.peers.iter_mut() {
            let id = peer.id;
            for rpc in peer.take_rpcs() {
                out.push((id, rpc));
            }
        }
        out
    }

    // Looking up.

    /// The place of a peer that is connected.
    fn place(&self, id: &PeerId) -> Option<usize> {
        let mut place = 0usize;
        for peer in &self.peers {
            if peer.left.is_none() && peer.id == *id {
                return Some(place);
            }
            place = place.saturating_add(1);
        }
        None
    }

    fn numbered(&mut self, number: u64) -> Option<&mut Peer> {
        for peer in self.peers.iter_mut() {
            if peer.number == number && peer.left.is_none() {
                return Some(peer);
            }
        }
        None
    }

    fn topic(&self, name: &[u8]) -> Option<usize> {
        let place = *self.names.get(&self.quick.name(name))?;
        match self.topics.get(place) {
            Some(topic) if !topic.is_free && &topic.name[..] == name => Some(place),
            _ => None,
        }
    }

    /// The place of a topic, which is added if there is room. A place that was freed is
    /// taken first.
    fn topic_or_new(&mut self, name: &[u8]) -> Option<usize> {
        if let Some(place) = self.topic(name) {
            return Some(place);
        }
        let key = self.quick.name(name);
        let mut place = 0usize;
        for topic in self.topics.iter_mut() {
            if topic.is_free {
                *topic = Topic::new(name);
                self.names.insert(key, place);
                return Some(place);
            }
            place = place.saturating_add(1);
        }
        if self.topics.len() >= self.config.most_topics {
            return None;
        }
        self.topics.push(Topic::new(name));
        let place = self.topics.len().saturating_sub(1);
        self.names.insert(key, place);
        Some(place)
    }

    /// Frees the places of the topics to which nothing refers any more: neither this side
    /// nor a peer follows them, no message of theirs is remembered, and no peer has to
    /// stay out of their mesh. The counters of their scores go with them. Without this,
    /// the topics of each fork would stay, and after a few forks there would be no room
    /// for new ones.
    fn forget_topics(&mut self) {
        let mut used = Vec::new();
        for topic in &self.topics {
            let is_used = topic.joined
                || !topic.mesh.is_empty()
                || !topic.fanout.is_empty()
                || !topic.backoff.is_empty();
            used.push(is_used);
        }
        for peer in &self.peers {
            for place in &peer.topics {
                if let Some(is_used) = used.get_mut(*place) {
                    *is_used = true;
                }
            }
        }
        self.records.mark_topics(&mut used);
        self.timing.mark_topics(&mut used);
        for peer in self.peers.iter_mut() {
            let counters = std::mem::take(&mut peer.counters);
            for counters in counters {
                if used.get(counters.topic) == Some(&true) {
                    peer.counters.push(counters);
                }
            }
        }
        let mut place = 0usize;
        for topic in self.topics.iter_mut() {
            if used.get(place) == Some(&false) && !topic.is_free {
                *topic = Topic::new(&[]);
                topic.is_free = true;
            }
            place = place.saturating_add(1);
        }
        self.names
            .retain(|_, place| used.get(*place) == Some(&true));
    }

    fn score_at(&self, place: usize, now: u64) -> f64 {
        let Some(peer) = self.peers.get(place) else {
            return 0.0;
        };
        let scores = &self.config.scores;
        let mut score = 0.0;
        for counters in &peer.counters {
            if let Some(topic) = self.topics.get(counters.topic) {
                score += counters.score(&topic.config, now);
            }
        }
        if scores.topic_cap > 0.0 && score > scores.topic_cap {
            score = scores.topic_cap;
        }
        score += peer.application * scores.application_weight;
        if !peer.ip.is_empty() {
            let mut same = 0.0;
            for other in &self.peers {
                if other.left.is_none() && other.ip == peer.ip {
                    same += 1.0;
                }
            }
            score += surplus(same, scores.colocation_threshold) * scores.colocation_weight;
        }
        score + surplus(peer.behaviour, scores.behaviour_threshold) * scores.behaviour_weight
    }

    /// The score of a peer that is connected.
    pub fn score(&self, id: &PeerId, now: u64) -> Option<f64> {
        let place = self.place(id)?;
        Some(self.score_at(place, now))
    }

    /// The topics that this side is subscribed to.
    pub fn subscriptions(&self) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for topic in &self.topics {
            if topic.joined {
                out.push(topic.name.clone());
            }
        }
        out
    }

    pub fn is_subscribed(&self, name: &[u8]) -> bool {
        match self.topic(name) {
            Some(place) => match self.topics.get(place) {
                Some(topic) => topic.joined,
                None => false,
            },
            None => false,
        }
    }

    /// The peers in the mesh of a topic.
    pub fn mesh(&self, name: &[u8]) -> Vec<PeerId> {
        let mut out = Vec::new();
        if let Some(place) = self.topic(name) {
            if let Some(topic) = self.topics.get(place) {
                for peer in &self.peers {
                    if topic.mesh.contains(&peer.number) {
                        out.push(peer.id);
                    }
                }
            }
        }
        out
    }

    /// The numbers and scores of the peers that follow a topic and have at least a score.
    fn followers(&self, topic: usize, least: f64, now: u64) -> Vec<(u64, f64)> {
        let mut out = Vec::new();
        let mut place = 0usize;
        for peer in &self.peers {
            if peer.left.is_none() && peer.follows(topic) {
                let score = self.score_at(place, now);
                if score >= least {
                    out.push((peer.number, score));
                }
            }
            place = place.saturating_add(1);
        }
        out
    }

    // Peers.

    /// Adds a peer with which there is a stream for RPCs, and tells it this side's topics.
    /// Its old score counts if it is known. `ip` has 4 bytes or 16, or none if it is one behind
    /// which there can be everybody, since peers with the same one share some limits.
    pub fn connect(&mut self, id: &PeerId, version: Version, dialed: bool, ip: &[u8], now: u64) {
        if self.place(id).is_some() {
            self.disconnect(id, now);
        }
        self.connections = self.connections.saturating_add(1);
        let mut peer = Peer::new(self.connections, id, version, dialed, ip);
        let peers = std::mem::take(&mut self.peers);
        for old in peers {
            if old.id == *id {
                peer.behaviour = old.behaviour;
                peer.application = old.application;
                peer.counters = old.counters;
            } else {
                self.peers.push(old);
            }
        }
        for topic in &self.topics {
            if topic.joined {
                peer.put_subscription(&topic.name, true);
            }
        }
        self.peers.push(peer);
    }

    /// Takes a peer out. If its score is bad it is kept for a while.
    pub fn disconnect(&mut self, id: &PeerId, now: u64) {
        let Some(place) = self.place(id) else {
            return;
        };
        let Some(number) = self.peers.get(place).map(|peer| peer.number) else {
            return;
        };
        for topic in 0..self.topics.len() {
            self.leave_mesh(topic, number);
            if let Some(topic) = self.topics.get_mut(topic) {
                topic.fanout = without(&topic.fanout, number);
            }
        }
        let is_bad = self.score_at(place, now) < 0.0;
        // Once it is gone, nobody knows any more who sent what still waits.
        let load = self.records.waiting.load(number);
        if let Some(peer) = self.peers.get_mut(place) {
            peer.left = Some(now);
            if load.messages > 0 {
                self.waste.add(peer.origin(), &load);
            }
            peer.topics = Vec::new();
            peer.unwanted = Vec::new();
            peer.take_rpcs();
            for counters in peer.counters.iter_mut() {
                counters.first = 0.0;
            }
        }
        if !is_bad {
            self.forget(number);
            return;
        }
        // The one that left first makes room.
        let mut kept = 0usize;
        let mut first: Option<(u64, u64)> = None;
        for peer in &self.peers {
            if let Some(left) = peer.left {
                kept = kept.saturating_add(1);
                match first {
                    Some((earliest, _)) if earliest <= left => {}
                    _ => first = Some((left, peer.number)),
                }
            }
        }
        if kept > MOST_RETAINED {
            if let Some((_, number)) = first {
                self.forget(number);
            }
        }
    }

    fn forget(&mut self, number: u64) {
        let peers = std::mem::take(&mut self.peers);
        for peer in peers {
            if peer.number != number {
                self.peers.push(peer);
            }
        }
    }

    /// Sets what the application thinks of a peer, which is added to its score.
    pub fn rate(&mut self, id: &PeerId, score: f64) {
        if let Some(place) = self.place(id) {
            if let Some(peer) = self.peers.get_mut(place) {
                peer.application = score;
            }
        }
    }

    fn punish(&mut self, number: u64, points: f64) {
        if let Some(peer) = self.numbered(number) {
            peer.behaviour += points;
        }
    }

    // Meshes.

    fn is_in_mesh(&self, topic: usize, number: u64) -> bool {
        match self.topics.get(topic) {
            Some(topic) => topic.mesh.contains(&number),
            None => false,
        }
    }

    /// Whether a peer has to stay out of a mesh, and until when.
    fn backoff(&self, topic: usize, id: &PeerId, now: u64) -> Option<u64> {
        let topic = self.topics.get(topic)?;
        for (peer, until) in &topic.backoff {
            if peer == id && *until > now {
                return Some(*until);
            }
        }
        None
    }

    fn set_backoff(&mut self, topic: usize, id: &PeerId, until: u64) {
        let Some(topic) = self.topics.get_mut(topic) else {
            return;
        };
        for (peer, old) in topic.backoff.iter_mut() {
            if peer == id {
                // It never gets shorter.
                *old = until.max(*old);
                return;
            }
        }
        if topic.backoff.len() < MOST_BACKOFFS {
            topic.backoff.push((*id, until));
        }
    }

    fn join_mesh(&mut self, place: usize, number: u64, now: u64) {
        if let Some(topic) = self.topics.get_mut(place) {
            topic.mesh.push(number);
        }
        if let Some(peer) = self.numbered(number) {
            peer.counters(place).join(now);
        }
    }

    fn leave_mesh(&mut self, place: usize, number: u64) {
        let Some(topic) = self.topics.get_mut(place) else {
            return;
        };
        if !topic.mesh.contains(&number) {
            return;
        }
        topic.mesh = without(&topic.mesh, number);
        let config = topic.config;
        if let Some(peer) = self.numbered(number) {
            peer.counters(place).leave(&config);
        }
    }

    /// Takes a peer into a mesh, and tells it.
    fn graft(&mut self, place: usize, number: u64, now: u64) {
        let Some(topic) = self.topics.get(place) else {
            return;
        };
        let name = topic.name.clone();
        self.join_mesh(place, number, now);
        if let Some(peer) = self.numbered(number) {
            peer.put_graft(&name);
        }
    }

    /// Takes a peer out of a mesh if it is there, and tells it to stay away for a time.
    fn prune(&mut self, place: usize, number: u64, backoff: u64, now: u64) {
        self.leave_mesh(place, number);
        let Some(topic) = self.topics.get(place) else {
            return;
        };
        let name = topic.name.clone();
        let mut id = None;
        if let Some(peer) = self.numbered(number) {
            peer.put_prune(&name, backoff);
            id = Some(peer.id);
        }
        if let Some(id) = id {
            self.set_backoff(place, &id, now.saturating_add(backoff));
        }
    }

    /// Peers that could come into a mesh, with their scores. This side waits a little longer
    /// than the other one: that one has heard of the backoff later, and punishes who comes
    /// before it is over.
    fn candidates(&self, topic: usize, now: u64) -> Vec<(u64, f64)> {
        let mut out = Vec::new();
        let over = now.saturating_sub(self.config.backoff_slack);
        for (number, score) in self.followers(topic, 0.0, now) {
            if self.is_in_mesh(topic, number) {
                continue;
            }
            let mut waits = false;
            for peer in &self.peers {
                if peer.number == number {
                    waits = self.backoff(topic, &peer.id, over).is_some();
                }
            }
            if !waits {
                out.push((number, score));
            }
        }
        out
    }

    fn numbers(list: &[(u64, f64)]) -> Vec<u64> {
        let mut out = Vec::new();
        for (number, _) in list {
            out.push(*number);
        }
        out
    }

    // Topics.

    /// Subscribes to a topic. If this side is subscribed already, only the numbers for the
    /// score change.
    pub fn subscribe(&mut self, name: &[u8], config: TopicConfig, now: u64) -> bool {
        let Some(place) = self.topic_or_new(name) else {
            return false;
        };
        let mut chosen = Vec::new();
        if let Some(topic) = self.topics.get_mut(place) {
            topic.config = config;
            if topic.joined {
                return true;
            }
            topic.joined = true;
            chosen = std::mem::take(&mut topic.fanout);
        }
        for peer in self.peers.iter_mut() {
            if peer.left.is_none() {
                peer.put_subscription(name, true);
            }
        }
        // Those to which this side has published come first.
        let candidates = Gossipsub::numbers(&self.candidates(place, now));
        let mut others = Vec::new();
        let mut count = 0usize;
        for number in candidates {
            if chosen.contains(&number) && count < self.config.degree {
                self.graft(place, number, now);
                count = count.saturating_add(1);
            } else {
                others.push(number);
            }
        }
        let missing = self.config.degree.saturating_sub(count);
        for number in self.random.choose(others, missing) {
            self.graft(place, number, now);
        }
        true
    }

    pub fn unsubscribe(&mut self, name: &[u8], now: u64) {
        let Some(place) = self.topic(name) else {
            return;
        };
        let mut mesh = Vec::new();
        if let Some(topic) = self.topics.get_mut(place) {
            if !topic.joined {
                return;
            }
            topic.joined = false;
            mesh = topic.mesh.clone();
        }
        for peer in self.peers.iter_mut() {
            if peer.left.is_none() {
                peer.put_subscription(name, false);
            }
        }
        for number in mesh {
            self.prune(place, number, self.config.unsubscribe_backoff, now);
        }
        // From now on this side doesn't look at messages of the topic, so nobody could keep
        // a promise.
        let promises = std::mem::take(&mut self.promises);
        for promise in promises {
            if promise.topic != place {
                self.promises.push(promise);
            }
        }
    }

    // Messages.

    /// Sends a message of this side, unless it was seen before.
    pub fn publish(&mut self, name: &[u8], data: &[u8], id: &MessageId, now: u64) -> bool {
        if self.records.has(id) {
            return false;
        }
        let Some(place) = self.topic_or_new(name) else {
            return false;
        };
        // What a peer has promised of it will be a copy, and so would keep no promise.
        self.keep_promise(id);
        let bytes = self.quick.within(name).name(data);
        let record = Record {
            id: *id,
            topic: place,
            verdict: Some(Verdict::Accept),
            arrived: now,
            decided: now,
            beat: self.beat,
            data: data.to_vec(),
            senders: Vec::new(),
            asked: Vec::new(),
            // It has its verdict, and takes no room.
            place: Place {
                number: 0,
                is_vital: false,
                bytes: 0,
            },
        };
        self.records.add(record, bytes);
        let least = self.config.scores.publish_threshold;
        let good = Gossipsub::numbers(&self.followers(place, least, now));
        let joined = match self.topics.get(place) {
            Some(topic) => topic.joined,
            None => false,
        };
        let mut chosen = Vec::new();
        if self.config.flood_publish {
            chosen = good;
        } else {
            let mut others = Vec::new();
            if let Some(topic) = self.topics.get(place) {
                let known = if joined { &topic.mesh } else { &topic.fanout };
                for number in good {
                    if known.contains(&number) {
                        chosen.push(number);
                    } else {
                        others.push(number);
                    }
                }
            }
            // A small mesh isn't enough for a message that nobody else has.
            let missing = self.config.degree.saturating_sub(chosen.len());
            for number in self.random.choose(others, missing) {
                chosen.push(number);
            }
            if !joined {
                if let Some(topic) = self.topics.get_mut(place) {
                    topic.fanout = chosen.clone();
                    topic.published = now;
                }
            }
        }
        self.send(name, data, id, &chosen);
        true
    }

    fn send(&mut self, name: &[u8], data: &[u8], id: &MessageId, to: &[u64]) {
        let limit = self.config.largest_rpc;
        for number in to {
            if let Some(peer) = self.numbered(*number) {
                if !peer.has_unwanted(id) {
                    peer.put_message(name, data, limit);
                }
            }
        }
    }

    /// Says what the user thinks of a message that an event has brought. Each message
    /// takes one verdict.
    pub fn report(&mut self, id: &MessageId, verdict: Verdict, now: u64) {
        let beat = self.beat;
        let Some(record) = self.records.decide(id, verdict) else {
            return;
        };
        record.decided = now;
        record.beat = beat;
        let place = record.topic;
        let (first, bytes) = (record.place.number, record.place.bytes);
        let senders = record.senders.clone();
        let mut data = Vec::new();
        if verdict == Verdict::Accept {
            data = record.data.clone();
        } else {
            self.add_waste(first, bytes);
        }
        let Some(topic) = self.topics.get(place) else {
            return;
        };
        let (name, config, mesh) = (topic.name.clone(), topic.config, topic.mesh.clone());
        let mut is_first = true;
        for number in &senders {
            if let Some(peer) = self.numbered(*number) {
                let counters = peer.counters(place);
                match verdict {
                    Verdict::Accept => counters.delivers(&config, is_first),
                    Verdict::Reject => counters.invalid += 1.0,
                    Verdict::Ignore => {}
                }
            }
            is_first = false;
        }
        if verdict == Verdict::Accept {
            let mut to = Vec::new();
            for number in &mesh {
                if !senders.contains(number) {
                    to.push(*number);
                }
            }
            self.send(&name, &data, id, &to);
        }
    }

    /// Handles a message that was seen before.
    fn receive_copy(&mut self, id: &MessageId, number: u64, now: u64) {
        let Some(record) = self.records.get(id) else {
            return;
        };
        if record.senders.contains(&number) {
            return;
        }
        let place = record.topic;
        let (verdict, decided) = (record.verdict, record.decided);
        // Once the data is gone, nobody needs to know the senders.
        if !record.data.is_empty() {
            record.senders.push(number);
        }
        let Some(topic) = self.topics.get(place) else {
            return;
        };
        let config = topic.config;
        let is_in_time = now.saturating_sub(decided) <= config.delivery_window;
        if let Some(peer) = self.numbered(number) {
            match verdict {
                Some(Verdict::Accept) if is_in_time => {
                    peer.counters(place).delivers(&config, false);
                }
                Some(Verdict::Reject) => peer.counters(place).invalid += 1.0,
                _ => {}
            }
        }
    }

    /// Whether another message may wait for its verdict, if so many bytes of it come first
    /// from this peer.
    fn has_room(&self, topic: usize, number: u64, bytes: usize) -> bool {
        let is_vital = match self.topics.get(topic) {
            Some(topic) => topic.config.is_vital,
            None => false,
        };
        let mut peers = 0usize;
        for peer in &self.peers {
            peers = peers.saturating_add(peer.left.is_none() as usize);
        }
        let most = Load {
            messages: self.config.most_pending,
            bytes: self.config.most_pending_bytes,
        };
        let waiting = &self.records.waiting;
        waiting.has_room(number, is_vital, bytes, &most, peers)
    }

    /// Counts a message of so many bytes that a peer has sent without use.
    fn add_waste(&mut self, number: u64, bytes: usize) {
        let load = Load { messages: 1, bytes };
        for peer in &self.peers {
            if peer.number == number && peer.left.is_none() {
                self.waste.add(peer.origin(), &load);
            }
        }
    }

    /// Whether a peer has sent so much without use that only exact copies of it are taken for
    /// now. What still waits for a verdict counts too.
    fn has_to_wait(&self, number: u64) -> bool {
        let load = self.records.waiting.load(number);
        for peer in &self.peers {
            if peer.number == number {
                let most = self.config.most_waste;
                return self.waste.has_to_wait(peer.origin(), &load, most);
            }
        }
        false
    }

    /// Notes who has sent a message that was seen before.
    fn has_again(&mut self, id: &MessageId, number: u64, now: u64) {
        self.timing.has(id, number, now);
        self.receive_copy(id, number, now);
    }

    fn receive_message<R: Rules>(
        &mut self,
        number: u64,
        from: &PeerId,
        message: &[u8],
        rules: &R,
        now: u64,
    ) -> Result<(), BadMessage> {
        let mut data = &message[..0];
        let mut name = &message[..0];
        let mut is_signed = false;
        let mut rest = message;
        for _ in 0..message.len() {
            let Some((field, after)) = next_field(rest)? else {
                break;
            };
            rest = after;
            match field {
                Field::Bytes(2, bytes) => data = bytes,
                Field::Bytes(4, bytes) => name = bytes,
                // The author, a number, a signature or a key, which Ethereum forbids.
                Field::Bytes(1 | 3 | 5 | 6, _) => is_signed = true,
                _ => {}
            }
        }
        let Some(place) = self.topic(name) else {
            return Ok(());
        };
        let is_vital = match self.topics.get(place) {
            Some(topic) if topic.joined => topic.config.is_vital,
            _ => return Ok(()),
        };
        if is_signed {
            if let Some(peer) = self.numbered(number) {
                peer.counters(place).invalid += 1.0;
            }
            return Ok(());
        }
        let quick = self.quick.within(name).name(data);
        if let Some(id) = self.records.id_of(&quick) {
            self.has_again(&id, number, now);
            return Ok(());
        }
        // To know more of the message, the rules have to unpack it. Without room for it that is
        // no use. It doesn't count as seen then, so that it can come again from any peer.
        let bytes = rules.size(name, data);
        if self.has_to_wait(number) || !self.has_room(place, number, bytes) {
            if let Some(peer) = self.numbered(number) {
                peer.unread = Some(now);
            }
            return Ok(());
        }
        let id = rules.message_id(name, data);
        if self.records.has(&id) {
            // It was packed in another way.
            self.records.add_copy(&id, quick);
            self.add_waste(number, bytes);
            self.has_again(&id, number, now);
            return Ok(());
        }
        // Promises are made only for messages that weren't seen, so a copy keeps none.
        self.keep_promise(&id);
        let record = Record {
            id,
            topic: place,
            verdict: None,
            arrived: now,
            decided: now,
            beat: self.beat,
            data: data.to_vec(),
            senders: vec![number],
            asked: Vec::new(),
            place: Place {
                number,
                is_vital,
                bytes,
            },
        };
        self.records.add(record, quick);
        if self.is_timed(place) {
            self.start_timing(place, &id, number, now);
        }
        if data.len() >= self.config.idontwant_size {
            self.refuse_copies(place, &id, number);
        }
        self.events.push(Event::Message {
            id,
            topic: name.to_vec(),
            data: data.to_vec(),
            from: *from,
        });
        Ok(())
    }

    /// Tells the rest of the mesh that a large message has come.
    fn refuse_copies(&mut self, place: usize, id: &MessageId, from: u64) {
        let mesh = match self.topics.get(place) {
            Some(topic) => topic.mesh.clone(),
            None => return,
        };
        let limit = self.config.largest_rpc;
        for number in mesh {
            if number != from {
                if let Some(peer) = self.numbered(number) {
                    if peer.version == Version::V12 {
                        peer.put_idontwant(id, limit);
                    }
                }
            }
        }
    }

    fn keep_promise(&mut self, id: &MessageId) {
        if self.promises.is_empty() {
            return;
        }
        let promises = std::mem::take(&mut self.promises);
        for promise in promises {
            if promise.id != *id {
                self.promises.push(promise);
            }
        }
    }

    // RPCs.

    /// Takes in an RPC, without the length before it. After an error the stream that it
    /// came on is of no more use.
    pub fn receive<R: Rules>(
        &mut self,
        from: &PeerId,
        rpc: &[u8],
        rules: &R,
        now: u64,
    ) -> Result<(), BadMessage> {
        let Some(place) = self.place(from) else {
            return Ok(());
        };
        let score = self.score_at(place, now);
        let number = match self.peers.get(place) {
            Some(peer) if score >= self.config.scores.graylist_threshold => peer.number,
            _ => return Ok(()),
        };
        let mut rest = rpc;
        for _ in 0..rpc.len() {
            let Some((field, after)) = next_field(rest)? else {
                break;
            };
            rest = after;
            match field {
                Field::Bytes(1, bytes) => self.receive_subscription(number, from, bytes, rules)?,
                Field::Bytes(2, bytes) => {
                    self.receive_message(number, from, bytes, rules, now)?;
                }
                Field::Bytes(3, bytes) => {
                    self.receive_control(number, from, bytes, score, now)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn receive_subscription<R: Rules>(
        &mut self,
        number: u64,
        from: &PeerId,
        message: &[u8],
        rules: &R,
    ) -> Result<(), BadMessage> {
        let mut subscribes = false;
        let mut name = &message[..0];
        let mut rest = message;
        for _ in 0..message.len() {
            let Some((field, after)) = next_field(rest)? else {
                break;
            };
            rest = after;
            match field {
                Field::Number(1, value) => subscribes = value != 0,
                Field::Bytes(2, bytes) => name = bytes,
                _ => {}
            }
        }
        if !rules.is_topic(name) {
            return Ok(());
        }
        let Some(place) = self.topic_or_new(name) else {
            return Ok(());
        };
        let Some(peer) = self.numbered(number) else {
            return Ok(());
        };
        if peer.follows(place) == subscribes {
            return Ok(());
        }
        if subscribes {
            peer.topics.push(place);
            self.events.push(Event::Subscribed(*from, name.to_vec()));
        } else {
            let topics = std::mem::take(&mut peer.topics);
            for topic in topics {
                if topic != place {
                    peer.topics.push(topic);
                }
            }
            self.leave_mesh(place, number);
            if let Some(topic) = self.topics.get_mut(place) {
                topic.fanout = without(&topic.fanout, number);
            }
            self.events.push(Event::Unsubscribed(*from, name.to_vec()));
        }
        Ok(())
    }

    fn receive_control(
        &mut self,
        number: u64,
        from: &PeerId,
        message: &[u8],
        score: f64,
        now: u64,
    ) -> Result<(), BadMessage> {
        let gossips = score >= self.config.scores.gossip_threshold;
        let mut rest = message;
        for _ in 0..message.len() {
            let Some((field, after)) = next_field(rest)? else {
                break;
            };
            rest = after;
            match field {
                Field::Bytes(1, bytes) if gossips => self.receive_ihave(number, bytes, now)?,
                Field::Bytes(2, bytes) if gossips => self.receive_iwant(number, bytes)?,
                Field::Bytes(3, bytes) => self.receive_graft(number, from, bytes, score, now)?,
                Field::Bytes(4, bytes) => self.receive_prune(number, from, bytes, now)?,
                Field::Bytes(5, bytes) => {
                    let beat = self.beat;
                    // Once a peer has refused all it may, the rest isn't looked at.
                    let mut most = self.config.most_ihave_ids;
                    if let Some(peer) = self.numbered(number) {
                        if peer.unwanted_room() < most {
                            most = peer.unwanted_room();
                        }
                    }
                    let ids = read_ids(bytes, 1, most)?;
                    for id in &ids {
                        self.timing.has(id, number, now);
                    }
                    if let Some(peer) = self.numbered(number) {
                        for id in &ids {
                            peer.unwants(beat, id);
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Asks for the announced messages that weren't seen yet.
    fn receive_ihave(&mut self, number: u64, message: &[u8], now: u64) -> Result<(), BadMessage> {
        let (name, _) = read_topic(message)?;
        let topic = self.topic(name);
        let (most, most_messages) = (self.config.most_ihave_ids, self.config.most_ihave_messages);
        let mut room = 0;
        if let Some(peer) = self.numbered(number) {
            peer.ihaves = peer.ihaves.saturating_add(1);
            if peer.ihaves <= most_messages {
                room = most.saturating_sub(peer.asked);
            }
        }
        let Some(topic) = topic else {
            return Ok(());
        };
        let is_joined = match self.topics.get(topic) {
            Some(topic) => topic.joined,
            None => false,
        };
        // What isn't looked at now would be dropped again. Peers announce it more than once.
        let is_read = !self.has_to_wait(number) && self.has_room(topic, number, 0);
        if !is_joined || room == 0 || !is_read {
            return Ok(());
        }
        let mut wanted: Vec<MessageId> = Vec::new();
        for id in read_ids(message, 2, most)? {
            if !self.records.has(&id) {
                wanted.push(id);
            }
        }
        let wanted = self.random.choose(wanted, room);
        let Some(first) = wanted.first() else {
            return Ok(());
        };
        // One of them, by chance, shows whether the peer sends what it announces.
        if self.promises.len() < MOST_PROMISES {
            let until = now.saturating_add(self.config.iwant_followup);
            self.promises.push(Promise {
                number,
                topic,
                id: *first,
                until,
            });
        }
        let limit = self.config.largest_rpc;
        if let Some(peer) = self.numbered(number) {
            peer.asked = peer.asked.saturating_add(wanted.len());
            peer.put_iwant(&wanted, limit);
        }
        Ok(())
    }

    /// Sends the messages that a peer asks for, each a few times at most.
    fn receive_iwant(&mut self, number: u64, message: &[u8]) -> Result<(), BadMessage> {
        for id in read_ids(message, 1, self.config.most_ihave_ids)? {
            let Some(record) = self.records.get(&id) else {
                continue;
            };
            if record.verdict != Some(Verdict::Accept) || record.data.is_empty() {
                continue;
            }
            let mut count = 0;
            for (peer, times) in record.asked.iter_mut() {
                if *peer == number {
                    *times = times.saturating_add(1);
                    count = *times;
                }
            }
            if count == 0 {
                record.asked.push((number, 1));
            }
            if count > self.config.retransmissions {
                continue;
            }
            let (place, data) = (record.topic, record.data.clone());
            if let Some(topic) = self.topics.get(place) {
                let name = topic.name.clone();
                self.send(&name, &data, &id, &[number]);
            }
        }
        Ok(())
    }

    fn receive_graft(
        &mut self,
        number: u64,
        from: &PeerId,
        message: &[u8],
        score: f64,
        now: u64,
    ) -> Result<(), BadMessage> {
        let (name, _) = read_topic(message)?;
        // An answer for topics that this side doesn't follow would only help to flood it.
        let Some(place) = self.topic(name) else {
            return Ok(());
        };
        let size = match self.topics.get(place) {
            Some(topic) if topic.joined => topic.mesh.len(),
            _ => return Ok(()),
        };
        if self.is_in_mesh(place, number) {
            return Ok(());
        }
        let backoff = self.config.prune_backoff;
        if let Some(until) = self.backoff(place, from, now) {
            self.punish(number, 1.0);
            // It was told to stay away only a moment ago.
            let since = now.saturating_add(backoff).saturating_sub(until);
            if since < self.config.graft_flood {
                self.punish(number, 1.0);
            }
            self.prune(place, number, backoff, now);
            return Ok(());
        }
        let dialed = match self.numbered(number) {
            Some(peer) => peer.dialed,
            None => false,
        };
        if score < 0.0 || (size >= self.config.degree_high && !dialed) {
            self.prune(place, number, backoff, now);
            return Ok(());
        }
        self.join_mesh(place, number, now);
        Ok(())
    }

    fn receive_prune(
        &mut self,
        number: u64,
        from: &PeerId,
        message: &[u8],
        now: u64,
    ) -> Result<(), BadMessage> {
        let (name, seconds) = read_topic(message)?;
        let Some(place) = self.topic(name) else {
            return Ok(());
        };
        // A peer that leaves a topic says so first, and is out of the mesh by then. The backoff
        // that it asks for counts nevertheless. For topics that this side doesn't follow, it
        // would only fill the list.
        let joined = match self.topics.get(place) {
            Some(topic) => topic.joined,
            None => false,
        };
        if !joined {
            return Ok(());
        }
        self.leave_mesh(place, number);
        let backoff = match seconds {
            Some(seconds) => seconds.saturating_mul(1000).min(LONGEST_BACKOFF),
            None => self.config.prune_backoff,
        };
        self.set_backoff(place, from, now.saturating_add(backoff));
        Ok(())
    }

    // Heartbeats.

    /// Keeps the meshes in shape and spreads gossip. Call it every 700 ms on Ethereum.
    pub fn heartbeat(&mut self, now: u64) {
        self.beat = self.beat.saturating_add(1);
        self.break_promises(now);
        self.waste.forgive(now, self.config.waste_rate);
        let interval = self.config.scores.decay_interval;
        let decays = now.saturating_sub(self.decayed) >= interval;
        if decays {
            self.decayed = now;
            self.decay(now);
        }
        self.settle(now);
        let over = now.saturating_sub(self.config.backoff_slack);
        for topic in 0..self.topics.len() {
            let (joined, sends) = match self.topics.get_mut(topic) {
                Some(topic) => {
                    if now.saturating_sub(topic.published) > self.config.fanout_ttl {
                        topic.fanout = Vec::new();
                    }
                    let backoff = std::mem::take(&mut topic.backoff);
                    for (peer, until) in backoff {
                        if until > over {
                            topic.backoff.push((peer, until));
                        }
                    }
                    (topic.joined, !topic.fanout.is_empty())
                }
                None => (false, false),
            };
            if joined {
                if self.is_time_to_swap(topic) {
                    self.swap_slowest(topic, now);
                }
                self.tend_mesh(topic, now);
            }
            if joined || sends {
                self.gossip(topic, now);
            }
        }
        let from = self.beat.saturating_add(1);
        let from = from.saturating_sub(self.config.history_length);
        let expired = now.saturating_sub(self.config.seen_ttl);
        self.records.clean(from, expired);
        if decays {
            self.forget_topics();
        }
        let history = self.beat.saturating_sub(self.config.history_length);
        for peer in self.peers.iter_mut() {
            peer.ihaves = 0;
            peer.asked = 0;
            let unwanted = std::mem::take(&mut peer.unwanted);
            for (beat, id) in unwanted {
                if beat >= history {
                    peer.unwanted.push((beat, id));
                }
            }
        }
    }

    /// Punishes the peers that haven't sent what they announced. If something of a peer was
    /// dropped meanwhile without a look at it, that may have been the message.
    fn break_promises(&mut self, now: u64) {
        let promises = std::mem::take(&mut self.promises);
        for promise in promises {
            if promise.until > now {
                self.promises.push(promise);
                continue;
            }
            let made = promise.until.saturating_sub(self.config.iwant_followup);
            let unread = match self.numbered(promise.number) {
                Some(peer) => peer.unread,
                None => continue,
            };
            match unread {
                Some(time) if time >= made => {}
                _ => self.punish(promise.number, 1.0),
            }
        }
    }

    fn decay(&mut self, now: u64) {
        let scores = self.config.scores;
        let peers = std::mem::take(&mut self.peers);
        for mut peer in peers {
            if let Some(left) = peer.left {
                if now.saturating_sub(left) > scores.retain {
                    continue;
                }
            }
            let decay = scores.behaviour_decay;
            peer.behaviour = shrink(peer.behaviour, decay, scores.decay_to_zero);
            for counters in peer.counters.iter_mut() {
                if let Some(topic) = self.topics.get(counters.topic) {
                    counters.decay(&topic.config, &scores, now);
                }
            }
            self.peers.push(peer);
        }
    }

    // Slow peers.

    fn is_timed(&self, topic: usize) -> bool {
        match self.topics.get(topic) {
            Some(topic) => topic.config.is_timed && self.config.swap_ticks > 0,
            None => false,
        }
    }

    /// Times a new message. Some of the mesh may have said already that they have it.
    fn start_timing(&mut self, topic: usize, id: &MessageId, from: u64, now: u64) {
        let mut had = vec![from];
        for peer in &self.peers {
            if self.is_in_mesh(topic, peer.number) && peer.number != from && peer.has_unwanted(id) {
                had.push(peer.number);
            }
        }
        self.timing.start(id, topic, now, &had);
    }

    /// Notes how late the peers of the meshes had the last messages. Only good messages
    /// count, or a peer could make the others look slow with some that nobody else has.
    fn settle(&mut self, now: u64) {
        for timed in self.timing.take_settled(now) {
            let is_good = match self.records.get(&timed.id) {
                Some(record) => record.verdict == Some(Verdict::Accept),
                None => false,
            };
            let mesh = match self.topics.get(timed.topic) {
                Some(topic) if is_good => topic.mesh.clone(),
                _ => continue,
            };
            for number in mesh {
                if let Some(peer) = self.numbered(number) {
                    let counters = peer.counters(timed.topic);
                    match counters.meshed {
                        Some(joined) if joined < timed.since => {
                            counters.lateness.add(timed.lateness(number));
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// How late a peer has a topic's messages, if enough of them are known.
    fn lateness(&self, topic: usize, number: u64) -> Option<f64> {
        for peer in &self.peers {
            if peer.number == number {
                for counters in &peer.counters {
                    if counters.topic == topic {
                        return counters.lateness.mean();
                    }
                }
            }
        }
        None
    }

    /// Not all topics swap at the same time.
    fn is_time_to_swap(&self, topic: usize) -> bool {
        let turn = self.beat.saturating_add((topic as u64).saturating_mul(7));
        self.is_timed(topic) && turn.checked_rem(self.config.swap_ticks) == Some(0)
    }

    /// Swaps the slowest peer of a mesh for another one if it is much slower than the
    /// fastest. A small mesh gets another peer without losing one.
    fn swap_slowest(&mut self, topic: usize, now: u64) {
        let config = self.config;
        let mesh = self.ranked(topic, now);
        let mut dialed = 0usize;
        for (_, _, is_dialed) in &mesh {
            dialed = dialed.saturating_add(*is_dialed as usize);
        }
        let mut fastest: Option<f64> = None;
        let mut slowest: Option<(u64, f64)> = None;
        for (number, _, is_dialed) in &mesh {
            let Some(late) = self.lateness(topic, *number) else {
                continue;
            };
            fastest = match fastest {
                Some(other) if other <= late => Some(other),
                _ => Some(late),
            };
            // Peers that all came by themselves could be one attacker.
            if *is_dialed && dialed <= config.degree_out {
                continue;
            }
            slowest = match slowest {
                Some((other, most)) if most >= late => Some((other, most)),
                _ => Some((*number, late)),
            };
        }
        let (Some(fastest), Some((number, late))) = (fastest, slowest) else {
            return;
        };
        let is_slow = late > fastest + config.swap_gap;
        if !is_slow && mesh.len() >= config.degree {
            return;
        }
        let mut candidates = Vec::new();
        for (other, _) in self.candidates(topic, now) {
            match self.lateness(topic, other) {
                Some(known) if known + GAIN >= late => {}
                _ => candidates.push(other),
            }
        }
        let chosen = self.pick(topic, candidates, 1);
        let Some(other) = chosen.first() else {
            return;
        };
        if is_slow && mesh.len() >= config.degree_low {
            self.prune(topic, number, config.prune_backoff, now);
        }
        self.graft(topic, *other, now);
    }

    /// Picks new peers for a mesh by chance. If its messages are timed, every other one is
    /// the fastest that is known. The rest still come by chance, so that this side gets to
    /// know more of them, and nobody can fill a mesh by being fast.
    fn pick(&mut self, topic: usize, candidates: Vec<u64>, count: usize) -> Vec<u64> {
        if !self.is_timed(topic) {
            return self.random.choose(candidates, count);
        }
        let mut left = candidates;
        let mut out = Vec::new();
        for _ in 0..count {
            self.picks = self.picks.wrapping_add(1);
            let mut best: Option<(u64, f64)> = None;
            if self.picks & 1 == 0 {
                for number in &left {
                    if let Some(late) = self.lateness(topic, *number) {
                        best = match best {
                            Some((other, least)) if least <= late => Some((other, least)),
                            _ if late < FAST => Some((*number, late)),
                            _ => best,
                        };
                    }
                }
            }
            let number = match best {
                Some((number, _)) => number,
                None => match self.random.choose(left.clone(), 1).first() {
                    Some(number) => *number,
                    None => break,
                },
            };
            left = without(&left, number);
            out.push(number);
        }
        out
    }

    /// The peers in a mesh with their scores, the best first.
    fn ranked(&self, topic: usize, now: u64) -> Vec<(u64, f64, bool)> {
        let mut out: Vec<(u64, f64, bool)> = Vec::new();
        let mut place = 0usize;
        for peer in &self.peers {
            if peer.left.is_none() && self.is_in_mesh(topic, peer.number) {
                let mut new = (peer.number, self.score_at(place, now), peer.dialed);
                for old in out.iter_mut() {
                    if new.1 > old.1 {
                        std::mem::swap(&mut new, old);
                    }
                }
                out.push(new);
            }
            place = place.saturating_add(1);
        }
        out
    }

    /// Brings a mesh back to its size, without peers that have done more harm than good.
    fn tend_mesh(&mut self, topic: usize, now: u64) {
        let config = self.config;
        let backoff = config.prune_backoff;
        let mut mesh = Vec::new();
        for (number, score, dialed) in self.ranked(topic, now) {
            if score < 0.0 {
                self.prune(topic, number, backoff, now);
            } else {
                mesh.push((number, score, dialed));
            }
        }
        let mut size = mesh.len();
        if size < config.degree_low {
            let candidates = Gossipsub::numbers(&self.candidates(topic, now));
            let missing = config.degree.saturating_sub(size);
            for number in self.pick(topic, candidates, missing) {
                self.graft(topic, number, now);
            }
        }
        if size > config.degree_high {
            size = self.cut_mesh(topic, &mesh, now);
        }
        let mut dialed = 0usize;
        for (number, _, is_dialed) in &mesh {
            if *is_dialed && self.is_in_mesh(topic, *number) {
                dialed = dialed.saturating_add(1);
            }
        }
        // Peers that all came by themselves could be one attacker.
        if size >= config.degree_low && dialed < config.degree_out {
            let mut candidates = Vec::new();
            for (number, _) in self.candidates(topic, now) {
                if let Some(peer) = self.numbered(number) {
                    if peer.dialed {
                        candidates.push(number);
                    }
                }
            }
            let missing = config.degree_out.saturating_sub(dialed);
            for number in self.random.choose(candidates, missing) {
                self.graft(topic, number, now);
            }
        }
        let is_time = self.beat.checked_rem(config.opportunistic_ticks) == Some(0);
        if let Some((_, median, _)) = mesh.get(mesh.len() / 2) {
            if is_time && *median < config.scores.opportunistic_graft_threshold {
                let mut better = Vec::new();
                for (number, score) in self.candidates(topic, now) {
                    if score > *median {
                        better.push(number);
                    }
                }
                for number in self.random.choose(better, config.opportunistic_peers) {
                    self.graft(topic, number, now);
                }
            }
        }
    }

    /// Cuts a mesh that is too large: the best stay, then by chance, but enough of those
    /// that this side has dialed. It gives the new size.
    fn cut_mesh(&mut self, topic: usize, ranked: &[(u64, f64, bool)], now: u64) -> usize {
        let config = self.config;
        let mut kept = Vec::new();
        let mut others = Vec::new();
        let mut dialed = 0usize;
        for (number, _, is_dialed) in ranked {
            if kept.len() < config.degree_score {
                kept.push(*number);
                if *is_dialed {
                    dialed = dialed.saturating_add(1);
                }
            } else {
                others.push((*number, *is_dialed));
            }
        }
        let count = others.len();
        let others = self.random.choose(others, count);
        // First those dialed that are missing, then whoever comes.
        let mut rest = Vec::new();
        for (number, is_dialed) in others {
            if is_dialed && dialed < config.degree_out {
                dialed = dialed.saturating_add(1);
                kept.push(number);
            } else {
                rest.push(number);
            }
        }
        for number in rest {
            if kept.len() < config.degree {
                kept.push(number);
            } else {
                self.prune(topic, number, config.prune_backoff, now);
            }
        }
        kept.len()
    }

    /// Announces the last messages to some peers that aren't in the mesh.
    fn gossip(&mut self, topic: usize, now: u64) {
        let config = self.config;
        let from = self.beat.saturating_sub(config.history_gossip);
        let ids = self.records.recent(topic, from);
        if ids.is_empty() {
            return;
        }
        let (name, fanout) = match self.topics.get(topic) {
            Some(topic) => (topic.name.clone(), topic.fanout.clone()),
            None => return,
        };
        let mut others = Vec::new();
        for (number, _) in self.followers(topic, config.scores.gossip_threshold, now) {
            if !self.is_in_mesh(topic, number) && !fanout.contains(&number) {
                others.push(number);
            }
        }
        let share = (others.len() as f64 * config.gossip_factor) as usize;
        let count = config.degree_lazy.max(share);
        for number in self.random.choose(others, count) {
            // If there are too many, each peer hears of others.
            let some = self.random.choose(ids.clone(), config.most_ihave_ids);
            if let Some(peer) = self.numbered(number) {
                peer.put_ihave(&name, &some, config.largest_rpc);
            }
        }
    }
}
