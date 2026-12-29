// What peers send that this side has no use for: messages that aren't accepted, and copies that
// were packed in another way. Nobody knows that before such a message is unpacked, and a short
// one can get very long. So there is an end to it for all peers together, and then those wait
// that have sent the most. What an exact copy costs is less than what it took to decrypt it, so
// it doesn't count.

use crate::waiting::Load;

/// What a message costs besides its bytes, in bytes.
pub const EACH: usize = 1024;

/// When the limit is reached, everybody may still send one part of so many.
pub const PARTS: usize = 32;

/// Of what is forgiven, nobody gets more than one part of so many.
const SHARES: usize = 4;

/// So many addresses are remembered at most.
const MOST_ORIGINS: usize = 1000;

/// The longest time in milliseconds for which something is forgiven at once.
const LONGEST: u64 = 60_000;

fn cost(load: &Load) -> usize {
    load.bytes
        .saturating_add(load.messages.saturating_mul(EACH))
}

pub struct Waste {
    /// What all have sent together.
    all: usize,
    /// Who has sent how much. They go by their addresses, since a new name costs nothing.
    by_origin: Vec<(Vec<u8>, usize)>,
    /// When something was forgiven last.
    forgiven: u64,
}

impl Waste {
    pub fn new(now: u64) -> Waste {
        Waste {
            all: 0,
            by_origin: Vec::new(),
            forgiven: now,
        }
    }

    /// Whether what comes from an address isn't unpacked for now, if it could turn out to be of
    /// no use either.
    pub fn has_to_wait(&self, origin: &[u8], load: &Load, most: usize) -> bool {
        if self.all <= most {
            return false;
        }
        let mut own = cost(load);
        for (other, sent) in &self.by_origin {
            if &other[..] == origin {
                own = own.saturating_add(*sent);
            }
        }
        own > most / PARTS
    }

    pub fn add(&mut self, origin: &[u8], load: &Load) {
        let new = cost(load);
        self.all = self.all.saturating_add(new);
        for (other, sent) in self.by_origin.iter_mut() {
            if &other[..] == origin {
                *sent = sent.saturating_add(new);
                return;
            }
        }
        if self.by_origin.len() < MOST_ORIGINS {
            self.by_origin.push((origin.to_vec(), new));
            return;
        }
        // Who has sent the least makes room.
        let mut place = (origin.to_vec(), new);
        for other in self.by_origin.iter_mut() {
            if other.1 < place.1 {
                std::mem::swap(other, &mut place);
            }
        }
        self.all = self.all.saturating_sub(place.1);
    }

    /// Forgives some of it, as time passes. The more have sent something, the less each gets.
    pub fn forgive(&mut self, now: u64, rate: usize) {
        let time = now.saturating_sub(self.forgiven).min(LONGEST);
        self.forgiven = now;
        let sum = rate.saturating_mul(time as usize) / 1000;
        let shares = self.by_origin.len().max(SHARES);
        let share = sum.checked_div(shares).unwrap_or(0);
        self.all = 0;
        let by_origin = std::mem::take(&mut self.by_origin);
        for (origin, sent) in by_origin {
            let left = sent.saturating_sub(share);
            if left > 0 {
                self.all = self.all.saturating_add(left);
                self.by_origin.push((origin, left));
            }
        }
    }
}
