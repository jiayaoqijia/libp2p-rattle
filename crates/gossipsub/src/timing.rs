// Which peers of a mesh have messages early, and which late. A mesh is chosen by chance, and
// without this it would keep a slow peer for hours.

use crate::records::MessageId;

/// So many messages are timed at once at most, which is a slot's columns twice.
const MOST_TIMED: usize = 256;

/// How long this side waits for the others' copies of a message, in milliseconds.
pub const SETTLED: u64 = 1000;

/// A peer that has a message later than this, or doesn't say so, counts as this late.
pub const LATEST: u64 = 500;

/// A peer is only compared after so many messages.
pub const KNOWN: u32 = 5;

/// The mean lateness counts about this many of the last messages.
const MEMORY: f64 = 8.0;

/// A message that came first at some time, and how much later which peers had it.
pub struct Timed {
    pub id: MessageId,
    pub topic: usize,
    pub since: u64,
    pub had: Vec<(u64, u64)>,
}

impl Timed {
    /// How late a peer was, at most `LATEST`.
    pub fn lateness(&self, number: u64) -> u64 {
        for (peer, late) in &self.had {
            if *peer == number {
                return LATEST.min(*late);
            }
        }
        LATEST
    }
}

pub struct Timing {
    list: Vec<Timed>,
}

impl Timing {
    pub fn new() -> Timing {
        Timing { list: Vec::new() }
    }

    /// Notes a new message with the peers that have it already.
    pub fn start(&mut self, id: &MessageId, topic: usize, now: u64, peers: &[u64]) {
        if self.list.len() >= MOST_TIMED {
            return;
        }
        let mut had = Vec::new();
        for number in peers {
            had.push((*number, 0));
        }
        self.list.push(Timed {
            id: *id,
            topic,
            since: now,
            had,
        });
    }

    /// Notes that a peer has a message, because it sent it or wants no copy.
    pub fn has(&mut self, id: &MessageId, number: u64, now: u64) {
        for timed in self.list.iter_mut() {
            if timed.id != *id {
                continue;
            }
            for (peer, _) in &timed.had {
                if *peer == number {
                    return;
                }
            }
            timed.had.push((number, now.saturating_sub(timed.since)));
            return;
        }
    }

    /// Marks the topics of the messages that are timed.
    pub fn mark_topics(&self, used: &mut [bool]) {
        for timed in &self.list {
            if let Some(is_used) = used.get_mut(timed.topic) {
                *is_used = true;
            }
        }
    }

    /// Takes out the messages that all peers have had time for.
    pub fn take_settled(&mut self, now: u64) -> Vec<Timed> {
        let mut out = Vec::new();
        let list = std::mem::take(&mut self.list);
        for timed in list {
            if now.saturating_sub(timed.since) >= SETTLED {
                out.push(timed);
            } else {
                self.list.push(timed);
            }
        }
        out
    }
}

/// How late a peer has a topic's messages on average, and of how many this is known.
#[derive(Clone, Copy)]
pub struct Lateness {
    pub mean: f64,
    pub known: u32,
}

impl Lateness {
    pub fn new() -> Lateness {
        Lateness {
            mean: 0.0,
            known: 0,
        }
    }

    pub fn add(&mut self, late: u64) {
        self.known = self.known.saturating_add(1);
        let count = self.known as f64;
        let share = if count < MEMORY { count } else { MEMORY };
        self.mean += (late as f64 - self.mean) / share;
    }

    /// The mean, once it says something.
    pub fn mean(&self) -> Option<f64> {
        if self.known >= KNOWN {
            Some(self.mean)
        } else {
            None
        }
    }
}
