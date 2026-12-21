// Choices that peers can't foresee: SHA-256 of a secret seed and a counter.

use p2p_sha256::sha256;

pub struct Random {
    seed: [u8; 32],
    count: u64,
}

impl Random {
    pub fn new(seed: &[u8; 32]) -> Random {
        Random {
            seed: *seed,
            count: 0,
        }
    }

    fn next(&mut self) -> u64 {
        self.count = self.count.wrapping_add(1);
        let mut text = self.seed.to_vec();
        text.extend_from_slice(&self.count.to_le_bytes());
        let h = sha256(&text);
        u64::from_le_bytes([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]])
    }

    /// Takes at most `count` of the items by chance, and gives them in a random order.
    pub fn choose<T: Copy>(&mut self, items: Vec<T>, count: usize) -> Vec<T> {
        let mut left = items;
        let mut out = Vec::new();
        for _ in 0..count.min(left.len()) {
            let place = self.next().checked_rem(left.len() as u64).unwrap_or(0) as usize;
            let Some(last) = left.pop() else {
                break;
            };
            // The last one takes the place of the one that is chosen.
            match left.get_mut(place) {
                Some(chosen) => {
                    out.push(*chosen);
                    *chosen = last;
                }
                None => out.push(last),
            }
        }
        out
    }
}
