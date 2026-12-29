// The messages that were seen: whether they are good, who sent them, and for a few
// heartbeats their data.

use crate::copies::Copies;
use crate::quick::{Name, Quick};
use crate::waiting::Waiting;
use p2p_table::Table;

/// The name of a message, which has 20 bytes on Ethereum.
pub type MessageId = [u8; 20];

/// What the user of the library thinks of a message.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    /// It is sent on.
    Accept,
    /// It isn't sent on, and nobody is blamed.
    Ignore,
    /// It isn't sent on, and those who sent it lose score.
    Reject,
}

pub struct Record {
    pub id: MessageId,
    pub topic: usize,
    /// Nothing before the user has said what it thinks.
    pub verdict: Option<Verdict>,
    /// When it came, and when the verdict did.
    pub arrived: u64,
    pub decided: u64,
    /// The heartbeat in which it was accepted.
    pub beat: u64,
    /// Kept until the verdict, and for some heartbeats after it if that is `Accept`.
    pub data: Vec<u8>,
    /// The numbers of those who sent it, as long as the data is kept.
    pub senders: Vec<u64>,
    /// Who has asked for it, and how often.
    pub asked: Vec<(u64, u32)>,
    /// What it takes of the room for messages that wait, while it does.
    pub place: Place,
}

/// What a message that waits for a verdict takes up: which peer had it first, whether its
/// topic is vital, and how many bytes it has.
#[derive(Clone, Copy)]
pub struct Place {
    pub number: u64,
    pub is_vital: bool,
    pub bytes: usize,
}

pub struct Records {
    /// Hides from others which ids share a place in the table.
    quick: Quick,
    /// Where the records are, counted from the first one ever.
    places: Table<Name, u64>,
    /// The same by the bytes that came.
    pub copies: Copies,
    /// How many records were dropped before the first one that is kept.
    dropped: u64,
    list: Vec<Record>,
    /// Those whose data is kept, as places like those in the table.
    fresh: Vec<u64>,
    /// Those that wait for a verdict.
    pub waiting: Waiting,
}

impl Records {
    pub fn new(quick: Quick) -> Records {
        Records {
            quick,
            places: Table::new(),
            copies: Copies::new(),
            dropped: 0,
            list: Vec::new(),
            fresh: Vec::new(),
            waiting: Waiting::new(),
        }
    }

    fn key(&self, id: &MessageId) -> Name {
        self.quick.name(id)
    }

    pub fn has(&self, id: &MessageId) -> bool {
        self.places.contains(&self.key(id))
    }

    fn at(&mut self, place: u64) -> Option<&mut Record> {
        let index = place.checked_sub(self.dropped)?;
        self.list.get_mut(index as usize)
    }

    pub fn get(&mut self, id: &MessageId) -> Option<&mut Record> {
        let place = *self.places.get(&self.key(id))?;
        self.at(place)
    }

    /// The id of a message that came in the same bytes before. `bytes` is their quick name.
    pub fn id_of(&mut self, bytes: &Name) -> Option<MessageId> {
        let place = self.copies.get(bytes)?;
        Some(self.at(place)?.id)
    }

    /// Notes that a message that was seen has also come in other bytes.
    pub fn add_copy(&mut self, id: &MessageId, bytes: Name) {
        if let Some(place) = self.places.get(&self.key(id)) {
            self.copies.add(bytes, *place);
        }
    }

    /// Notes the verdict on a message that waits for one.
    pub fn decide(&mut self, id: &MessageId, verdict: Verdict) -> Option<&mut Record> {
        if self.get(id)?.verdict.is_some() {
            return None;
        }
        let place = self.get(id)?.place;
        self.waiting
            .remove(place.number, place.is_vital, place.bytes);
        let record = self.get(id)?;
        record.verdict = Some(verdict);
        Some(record)
    }

    /// Adds a message that wasn't seen before. `bytes` is the quick name of its data.
    pub fn add(&mut self, record: Record, bytes: Name) {
        let place = self.dropped.saturating_add(self.list.len() as u64);
        self.places.insert(self.key(&record.id), place);
        self.copies.add(bytes, place);
        if record.verdict.is_none() {
            let place = record.place;
            self.waiting.add(place.number, place.is_vital, place.bytes);
        }
        self.list.push(record);
        self.fresh.push(place);
    }

    /// The ids of a topic's messages that were accepted in the last heartbeats, from
    /// number `from` on.
    pub fn recent(&mut self, topic: usize, from: u64) -> Vec<MessageId> {
        let mut out = Vec::new();
        let fresh = std::mem::take(&mut self.fresh);
        for place in &fresh {
            if let Some(record) = self.at(*place) {
                let is_accepted = record.verdict == Some(Verdict::Accept);
                if record.topic == topic && is_accepted && record.beat >= from {
                    out.push(record.id);
                }
            }
        }
        self.fresh = fresh;
        out
    }

    /// Drops the data that is no longer needed, and the records that came before
    /// `expired`. Those accepted from heartbeat `from` on keep their data.
    pub fn clean(&mut self, from: u64, expired: u64) {
        let fresh = std::mem::take(&mut self.fresh);
        let mut kept = Vec::new();
        let mut given_up = Vec::new();
        for place in fresh {
            let Some(record) = self.at(place) else {
                continue;
            };
            let keeps = match record.verdict {
                None => {
                    let keeps = record.arrived >= expired;
                    if !keeps {
                        given_up.push(record.place);
                    }
                    keeps
                }
                Some(Verdict::Accept) => record.beat >= from,
                Some(_) => false,
            };
            if keeps {
                kept.push(place);
            } else {
                // A verdict that comes this late has no effect.
                record.verdict = Some(record.verdict.unwrap_or(Verdict::Ignore));
                record.data = Vec::new();
                record.senders = Vec::new();
                record.asked = Vec::new();
            }
        }
        self.fresh = kept;
        for place in given_up {
            self.waiting
                .remove(place.number, place.is_vital, place.bytes);
        }
        let mut old = 0usize;
        for record in &self.list {
            if record.arrived >= expired {
                break;
            }
            old = old.saturating_add(1);
        }
        // Moving the rest costs time, so many are dropped at once.
        if old > 0 && old >= self.list.len() / 4 {
            let list = std::mem::take(&mut self.list);
            let mut index = 0usize;
            for record in list {
                if index >= old {
                    self.list.push(record);
                }
                index = index.saturating_add(1);
            }
            self.dropped = self.dropped.saturating_add(old as u64);
            let dropped = self.dropped;
            self.places.retain(|_, place| *place >= dropped);
            self.copies.forget(dropped);
        }
    }

    /// Marks the topics that records refer to.
    pub fn mark_topics(&self, used: &mut [bool]) {
        for record in &self.list {
            if let Some(is_used) = used.get_mut(record.topic) {
                *is_used = true;
            }
        }
    }
}
