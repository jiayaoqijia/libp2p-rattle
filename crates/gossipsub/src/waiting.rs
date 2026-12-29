// The room for messages that wait for a verdict. Neither one peer nor the many messages that
// a network can do without get all of it, or a flood of them would keep out the others.

/// How many messages there are, and how many bytes they take.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Load {
    pub messages: usize,
    pub bytes: usize,
}

impl Load {
    const NONE: Load = Load {
        messages: 0,
        bytes: 0,
    };

    fn add(&mut self, bytes: usize) {
        self.messages = self.messages.saturating_add(1);
        self.bytes = self.bytes.saturating_add(bytes);
    }

    fn remove(&mut self, bytes: usize) {
        self.messages = self.messages.saturating_sub(1);
        self.bytes = self.bytes.saturating_sub(bytes);
    }

    /// Whether there may be one more, of so many bytes.
    fn has_room(&self, bytes: usize, most: &Load) -> bool {
        self.messages < most.messages && self.bytes.saturating_add(bytes) <= most.bytes
    }
}

/// What waits, and how much of that isn't vital.
#[derive(Clone, Copy)]
struct Share {
    all: Load,
    spare: Load,
}

impl Share {
    const NONE: Share = Share {
        all: Load::NONE,
        spare: Load::NONE,
    };

    fn add(&mut self, is_vital: bool, bytes: usize) {
        self.all.add(bytes);
        if !is_vital {
            self.spare.add(bytes);
        }
    }

    fn remove(&mut self, is_vital: bool, bytes: usize) {
        self.all.remove(bytes);
        if !is_vital {
            self.spare.remove(bytes);
        }
    }

    /// What isn't vital leaves a quarter of the places and half of the bytes to the rest.
    fn has_room(&self, is_vital: bool, bytes: usize, most: &Load) -> bool {
        let spare = Load {
            messages: most.messages.saturating_sub(most.messages / 4),
            bytes: most.bytes / 2,
        };
        self.all.has_room(bytes, most) && (is_vital || self.spare.has_room(bytes, &spare))
    }
}

pub struct Waiting {
    total: Share,
    /// What came first from which peer, for those that have something here.
    by_peer: Vec<(u64, Share)>,
}

impl Waiting {
    pub fn new() -> Waiting {
        Waiting {
            total: Share::NONE,
            by_peer: Vec::new(),
        }
    }

    /// Whether a peer's message of so many bytes may wait. One peer of four or more can take
    /// a quarter of the room, and one of fewer has an equal part.
    pub fn has_room(
        &self,
        number: u64,
        is_vital: bool,
        bytes: usize,
        most: &Load,
        peers: usize,
    ) -> bool {
        if !self.total.has_room(is_vital, bytes, most) {
            return false;
        }
        let parts = peers.min(4);
        let part = Load {
            messages: most.messages.checked_div(parts).unwrap_or(0),
            bytes: most.bytes.checked_div(parts).unwrap_or(0),
        };
        self.share(number).has_room(is_vital, bytes, &part)
    }

    fn share(&self, number: u64) -> Share {
        for (other, share) in &self.by_peer {
            if *other == number {
                return *share;
            }
        }
        Share::NONE
    }

    /// All that waits and came first from a peer.
    pub fn load(&self, number: u64) -> Load {
        self.share(number).all
    }

    pub fn add(&mut self, number: u64, is_vital: bool, bytes: usize) {
        self.total.add(is_vital, bytes);
        for (other, share) in self.by_peer.iter_mut() {
            if *other == number {
                share.add(is_vital, bytes);
                return;
            }
        }
        let mut share = Share::NONE;
        share.add(is_vital, bytes);
        self.by_peer.push((number, share));
    }

    /// Takes out what `add` has put in with the same values.
    pub fn remove(&mut self, number: u64, is_vital: bool, bytes: usize) {
        self.total.remove(is_vital, bytes);
        let by_peer = std::mem::take(&mut self.by_peer);
        for (other, mut share) in by_peer {
            if other == number {
                share.remove(is_vital, bytes);
            }
            if share.all.messages > 0 {
                self.by_peer.push((other, share));
            }
        }
    }
}
