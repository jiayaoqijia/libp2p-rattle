// Which messages are known by their bytes as they came. So a copy is found before anybody
// unpacks it, unless it was packed in another way.

use crate::quick::Name;
use p2p_table::Table;

/// So many of the last names are kept in any case, and twice as many at most.
pub const KEPT: usize = 1 << 19;

pub struct Copies {
    /// Where the records of the messages with these names are.
    pub new: Table<Name, u64>,
    /// Those from before, which go once there are enough new ones.
    pub old: Table<Name, u64>,
}

impl Copies {
    pub fn new() -> Copies {
        Copies {
            new: Table::new(),
            old: Table::new(),
        }
    }

    pub fn get(&self, name: &Name) -> Option<u64> {
        match self.new.get(name) {
            Some(place) => Some(*place),
            None => Some(*self.old.get(name)?),
        }
    }

    pub fn add(&mut self, name: Name, place: u64) {
        if self.new.len() >= KEPT {
            self.old = std::mem::take(&mut self.new);
        }
        self.new.insert(name, place);
    }

    /// Forgets the records before a place.
    pub fn forget(&mut self, before: u64) {
        self.new.retain(|_, place| *place >= before);
        self.old.retain(|_, place| *place >= before);
    }
}
