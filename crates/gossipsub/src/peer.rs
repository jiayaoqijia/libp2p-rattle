// What is known of a peer, and the RPC that is being made for it.

use crate::records::MessageId;
use crate::score::Counters;
use p2p_address::PeerId;
use p2p_wire::{put_bytes, put_number, put_varint};

/// Which version of gossipsub a peer speaks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Version {
    /// Without a time to stay away.
    V10,
    V11,
    /// With `IDONTWANT`.
    V12,
}

/// So many messages a peer can refuse to be sent.
const MOST_UNWANTED: usize = 1000;

pub struct Peer {
    /// A new number for each connection, by which others refer to the peer.
    pub number: u64,
    pub id: PeerId,
    /// When it left, if it has.
    pub left: Option<u64>,
    pub version: Version,
    /// Whether this side dialed it.
    pub dialed: bool,
    /// Its IP address, if it counts for the score.
    pub ip: Vec<u8>,
    /// The topics that it is subscribed to.
    pub topics: Vec<usize>,
    pub counters: Vec<Counters>,
    /// How often it broke a rule, and what the application thinks of it.
    pub behaviour: f64,
    pub application: f64,
    /// Announcements since the last heartbeat, and messages that it was asked for.
    pub ihaves: u32,
    pub asked: usize,
    /// The messages that it has no need of, with the heartbeat in which it said so.
    pub unwanted: Vec<(u64, MessageId)>,
    /// When a message of it was dropped last without a look at which one it was.
    pub unread: Option<u64>,
    rpcs: Vec<Vec<u8>>,
    /// The fields of the next RPC, and those of its control message.
    fields: Vec<u8>,
    control: Vec<u8>,
}

impl Peer {
    pub fn new(number: u64, id: &PeerId, version: Version, dialed: bool, ip: &[u8]) -> Peer {
        Peer {
            number,
            id: *id,
            left: None,
            version,
            dialed,
            ip: ip.to_vec(),
            topics: Vec::new(),
            counters: Vec::new(),
            behaviour: 0.0,
            application: 0.0,
            ihaves: 0,
            asked: 0,
            unwanted: Vec::new(),
            unread: None,
            rpcs: Vec::new(),
            fields: Vec::new(),
            control: Vec::new(),
        }
    }

    /// Where it comes from, which is harder to change than an id. Of IPv6, whoever has an
    /// address mostly has all that begin with the same half.
    pub fn origin(&self) -> &[u8] {
        if self.ip.is_empty() {
            return self.id.as_bytes();
        }
        match self.ip.first_chunk::<8>() {
            Some(half) => half,
            None => &self.ip,
        }
    }

    /// Whether it follows a topic.
    pub fn follows(&self, topic: usize) -> bool {
        self.topics.contains(&topic)
    }

    /// The counters for a topic, which start at zero.
    pub fn counters(&mut self, topic: usize) -> &mut Counters {
        let mut place = 0usize;
        for counters in &self.counters {
            if counters.topic == topic {
                break;
            }
            place = place.saturating_add(1);
        }
        if place >= self.counters.len() {
            self.counters.push(Counters::new(topic));
            place = self.counters.len() - 1;
        }
        &mut self.counters[place]
    }

    pub fn unwants(&mut self, beat: u64, id: &MessageId) {
        if self.unwanted.len() < MOST_UNWANTED {
            self.unwanted.push((beat, *id));
        }
    }

    /// How many more messages the peer can refuse.
    pub fn unwanted_room(&self) -> usize {
        MOST_UNWANTED.saturating_sub(self.unwanted.len())
    }

    pub fn has_unwanted(&self, id: &MessageId) -> bool {
        for (_, unwanted) in &self.unwanted {
            if unwanted == id {
                return true;
            }
        }
        false
    }

    /// Ends the RPC if it would get too large with `more` bytes.
    fn make_room(&mut self, more: usize, limit: usize) {
        let size = self.fields.len().saturating_add(self.control.len());
        if size > 0 && size.saturating_add(more).saturating_add(32) > limit {
            self.end_rpc();
        }
    }

    fn end_rpc(&mut self) {
        let mut rpc = std::mem::take(&mut self.fields);
        let control = std::mem::take(&mut self.control);
        if !control.is_empty() {
            put_bytes(&mut rpc, 3, &control);
        }
        if !rpc.is_empty() {
            self.rpcs.push(rpc);
        }
    }

    /// All RPCs that wait to be sent.
    pub fn take_rpcs(&mut self) -> Vec<Vec<u8>> {
        self.end_rpc();
        std::mem::take(&mut self.rpcs)
    }

    pub fn put_subscription(&mut self, name: &[u8], subscribes: bool) {
        let mut text = Vec::new();
        put_number(&mut text, 1, subscribes as u64);
        put_bytes(&mut text, 2, name);
        put_bytes(&mut self.fields, 1, &text);
    }

    /// Adds a message, which has only its data and its topic on Ethereum.
    pub fn put_message(&mut self, name: &[u8], data: &[u8], limit: usize) {
        self.make_room(data.len().saturating_add(name.len()), limit);
        let mut text = Vec::new();
        put_bytes(&mut text, 2, data);
        put_bytes(&mut text, 4, name);
        put_bytes(&mut self.fields, 2, &text);
    }

    pub fn put_ihave(&mut self, name: &[u8], ids: &[MessageId], limit: usize) {
        let mut text = Vec::new();
        put_bytes(&mut text, 1, name);
        for id in ids {
            put_bytes(&mut text, 2, id);
        }
        self.make_room(text.len(), limit);
        put_bytes(&mut self.control, 1, &text);
    }

    /// Asks for messages.
    pub fn put_iwant(&mut self, ids: &[MessageId], limit: usize) {
        self.put_ids(2, ids, limit);
    }

    pub fn put_idontwant(&mut self, id: &MessageId, limit: usize) {
        self.put_ids(5, &[*id], limit);
    }

    fn put_ids(&mut self, number: u32, ids: &[MessageId], limit: usize) {
        let mut text = Vec::new();
        for id in ids {
            put_bytes(&mut text, 1, id);
        }
        self.make_room(text.len(), limit);
        put_bytes(&mut self.control, number, &text);
    }

    pub fn put_graft(&mut self, name: &[u8]) {
        let mut text = Vec::new();
        put_bytes(&mut text, 1, name);
        put_bytes(&mut self.control, 3, &text);
    }

    /// Takes a peer out of the mesh. The time to stay away is in milliseconds here, and in
    /// seconds in the message.
    pub fn put_prune(&mut self, name: &[u8], backoff: u64) {
        let mut text = Vec::new();
        put_bytes(&mut text, 1, name);
        if self.version != Version::V10 {
            put_varint(&mut text, 3 << 3);
            put_varint(&mut text, backoff / 1000);
        }
        put_bytes(&mut self.control, 4, &text);
    }
}
