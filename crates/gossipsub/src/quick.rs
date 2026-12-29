// Quick names for what others send: SipHash-1-3 with 128 bits and a secret key. Without the
// key, nobody can make two texts with the same name, or choose which names share a place in a
// table. No name ever leaves this node.

use p2p_sha256::sha256;

pub type Name = (u64, u64);

/// A round of SipHash on its four words.
macro_rules! round {
    ($a:ident, $b:ident, $c:ident, $d:ident) => {
        $a = $a.wrapping_add($b);
        $c = $c.wrapping_add($d);
        $b = $b.rotate_left(13) ^ $a;
        $d = $d.rotate_left(16) ^ $c;
        $a = $a.rotate_left(32);
        $c = $c.wrapping_add($b);
        $a = $a.wrapping_add($d);
        $b = $b.rotate_left(17) ^ $c;
        $d = $d.rotate_left(21) ^ $a;
        $c = $c.rotate_left(32);
    };
}

#[derive(Clone, Copy)]
pub struct Quick {
    key: Name,
}

impl Quick {
    /// `seed` has to be secret. Other secrets that are made from it don't show this one.
    pub fn new(seed: &[u8; 32]) -> Quick {
        let mut text = seed.to_vec();
        text.extend_from_slice(b"quick names");
        let h = sha256(&text);
        Quick::with_key((
            u64::from_le_bytes([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]]),
            u64::from_le_bytes([h[8], h[9], h[10], h[11], h[12], h[13], h[14], h[15]]),
        ))
    }

    pub fn with_key(key: Name) -> Quick {
        Quick { key }
    }

    /// For the texts that belong to something, such as a topic. The same text has another name
    /// elsewhere.
    pub fn within(&self, what: &[u8]) -> Quick {
        Quick::with_key(self.name(what))
    }

    pub fn name(&self, text: &[u8]) -> Name {
        let mut a = self.key.0 ^ 0x736f_6d65_7073_6575;
        // The last number asks for 128 bits, as does the one below.
        let mut b = self.key.1 ^ 0x646f_7261_6e64_6f6d ^ 0xee;
        let mut c = self.key.0 ^ 0x6c79_6765_6e65_7261;
        let mut d = self.key.1 ^ 0x7465_6462_7974_6573;
        let mut rest = text;
        while let Some((block, after)) = rest.split_first_chunk::<8>() {
            let word = u64::from_le_bytes(*block);
            d ^= word;
            round!(a, b, c, d);
            a ^= word;
            rest = after;
        }
        // What is left, with the length in the highest byte.
        let mut word = 0u64;
        for byte in rest.iter().rev() {
            word = word << 8 | *byte as u64;
        }
        word |= (text.len() as u64) << 56;
        d ^= word;
        round!(a, b, c, d);
        a ^= word;
        c ^= 0xee;
        round!(a, b, c, d);
        round!(a, b, c, d);
        round!(a, b, c, d);
        let first = a ^ b ^ c ^ d;
        b ^= 0xdd;
        round!(a, b, c, d);
        round!(a, b, c, d);
        round!(a, b, c, d);
        (first, a ^ b ^ c ^ d)
    }
}
