// What a peer did in each topic, and what that is worth.

use crate::config::{ScoreConfig, TopicConfig};
use crate::timing::Lateness;

/// A peer's counters for one topic.
#[derive(Clone, Copy)]
pub struct Counters {
    pub topic: usize,
    /// Since when the peer is in this side's mesh.
    pub meshed: Option<u64>,
    /// Whether it has been there long enough to be punished for missing messages.
    pub active: bool,
    /// Messages that it sent first, and those that it sent while in the mesh.
    pub first: f64,
    pub delivered: f64,
    pub failed: f64,
    pub invalid: f64,
    /// How late it has messages while it is in the mesh, which isn't part of the score.
    pub lateness: Lateness,
}

fn at_most(value: f64, limit: f64) -> f64 {
    if value > limit { limit } else { value }
}

/// The square of what is above a limit.
pub fn surplus(value: f64, limit: f64) -> f64 {
    if value > limit {
        (value - limit) * (value - limit)
    } else {
        0.0
    }
}

pub fn shrink(value: f64, decay: f64, zero: f64) -> f64 {
    let less = value * decay;
    if less < zero { 0.0 } else { less }
}

impl Counters {
    pub fn new(topic: usize) -> Counters {
        Counters {
            topic,
            meshed: None,
            active: false,
            first: 0.0,
            delivered: 0.0,
            failed: 0.0,
            invalid: 0.0,
            lateness: Lateness::new(),
        }
    }

    pub fn score(&self, topic: &TopicConfig, now: u64) -> f64 {
        let mut score = 0.0;
        if let Some(since) = self.meshed {
            let units = now.saturating_sub(since) as f64 / topic.mesh_quantum as f64;
            if topic.mesh_quantum > 0 {
                score += at_most(units, topic.mesh_cap) * topic.mesh_weight;
            }
        }
        score += self.first * topic.first_weight;
        if self.active {
            score += self.deficit(topic) * topic.delivery_weight;
        }
        score += self.failed * topic.failure_weight;
        score += self.invalid * self.invalid * topic.invalid_weight;
        score * topic.weight
    }

    fn deficit(&self, topic: &TopicConfig) -> f64 {
        surplus(topic.delivery_threshold, self.delivered)
    }

    pub fn join(&mut self, now: u64) {
        self.meshed = Some(now);
        self.active = false;
    }

    /// Takes the peer out of the mesh. What it still owes stays with it.
    pub fn leave(&mut self, topic: &TopicConfig) {
        if self.active {
            self.failed += self.deficit(topic);
        }
        self.meshed = None;
        self.active = false;
    }

    pub fn delivers(&mut self, topic: &TopicConfig, is_first: bool) {
        if is_first {
            self.first = at_most(self.first + 1.0, topic.first_cap);
        }
        if self.meshed.is_some() {
            self.delivered = at_most(self.delivered + 1.0, topic.delivery_cap);
        }
    }

    pub fn decay(&mut self, topic: &TopicConfig, scores: &ScoreConfig, now: u64) {
        let zero = scores.decay_to_zero;
        self.first = shrink(self.first, topic.first_decay, zero);
        self.delivered = shrink(self.delivered, topic.delivery_decay, zero);
        self.failed = shrink(self.failed, topic.failure_decay, zero);
        self.invalid = shrink(self.invalid, topic.invalid_decay, zero);
        if let Some(since) = self.meshed {
            if now.saturating_sub(since) > topic.delivery_activation {
                self.active = true;
            }
        }
    }
}
