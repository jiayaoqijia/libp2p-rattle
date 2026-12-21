// X25519 (RFC 7748): Diffie-Hellman on Curve25519.
//
// Written from the RFC, with the number layout of TweetNaCl (public domain):
// sixteen limbs of 16 bits in i64, so that no product needs more than 64 bits.
// The sums and products are the wrapping ones, so that nothing can panic. None
// of them wraps, since a limb never has more than 18 bits when it is multiplied.
//
// No branch or index depends on the scalar or the point, except that `agree`
// refuses a result of zero.
//

/// A number modulo 2^255 - 19, not always reduced.
type Fe = [i64; 16];

/// Brings the limbs back to 16 bits, give or take one carry.
fn carry(o: &mut Fe) {
    let mut i = 0;
    while i < 16 {
        let c = o[i] >> 16;
        o[i] = o[i].wrapping_sub(c << 16);
        if i < 15 {
            o[i + 1] = o[i + 1].wrapping_add(c);
        } else {
            o[0] = o[0].wrapping_add(c.wrapping_mul(38));
        }
        i += 1;
    }
}

/// Swaps p and q when bit is 1, and does the same work when it is 0.
fn swap(p: &mut Fe, q: &mut Fe, bit: i64) {
    let mask = bit.wrapping_neg();
    let mut i = 0;
    while i < 16 {
        let t = mask & (p[i] ^ q[i]);
        p[i] ^= t;
        q[i] ^= t;
        i += 1;
    }
}

fn add(a: &Fe, b: &Fe) -> Fe {
    let mut o = [0i64; 16];
    let mut i = 0;
    while i < 16 {
        o[i] = a[i].wrapping_add(b[i]);
        i += 1;
    }
    o
}

fn sub(a: &Fe, b: &Fe) -> Fe {
    let mut o = [0i64; 16];
    let mut i = 0;
    while i < 16 {
        o[i] = a[i].wrapping_sub(b[i]);
        i += 1;
    }
    o
}

fn mul(a: &Fe, b: &Fe) -> Fe {
    let mut t = [0i64; 31];
    let mut i = 0;
    while i < 16 {
        let mut j = 0;
        while j < 16 {
            t[i + j] = t[i + j].wrapping_add(a[i].wrapping_mul(b[j]));
            j += 1;
        }
        i += 1;
    }
    let mut o = [0i64; 16];
    i = 0;
    while i < 15 {
        o[i] = t[i].wrapping_add(t[i + 16].wrapping_mul(38));
        i += 1;
    }
    o[15] = t[15];
    carry(&mut o);
    carry(&mut o);
    o
}

/// 1/a, as a^(2^255 - 21). Gives 0 for 0.
fn invert(a: &Fe) -> Fe {
    let mut c = *a;
    let mut i = 254usize;
    while i > 0 {
        i -= 1;
        c = mul(&c, &c);
        if i != 2 && i != 4 {
            c = mul(&c, a);
        }
    }
    c
}

fn unpack(b: &[u8; 32]) -> Fe {
    let mut o = [0i64; 16];
    let mut i = 0;
    while i < 16 {
        o[i] = b[2 * i] as i64 | (b[2 * i + 1] as i64) << 8;
        i += 1;
    }
    o[15] &= 0x7fff;
    o
}

/// The bytes of the number, fully reduced.
fn pack(n: &Fe) -> [u8; 32] {
    let mut t = *n;
    carry(&mut t);
    carry(&mut t);
    carry(&mut t);
    let mut round = 0usize;
    while round < 2 {
        // m = t - p, whose sign says whether to keep it.
        let mut m = [0i64; 16];
        m[0] = t[0].wrapping_sub(0xffed);
        let mut i = 1;
        while i < 15 {
            m[i] = t[i].wrapping_sub(0xffff + ((m[i - 1] >> 16) & 1));
            m[i - 1] &= 0xffff;
            i += 1;
        }
        m[15] = t[15].wrapping_sub(0x7fff + ((m[14] >> 16) & 1));
        let negative = (m[15] >> 16) & 1;
        m[14] &= 0xffff;
        swap(&mut t, &mut m, 1 - negative);
        round += 1;
    }
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < 16 {
        out[2 * i] = t[i] as u8;
        out[2 * i + 1] = (t[i] >> 8) as u8;
        i += 1;
    }
    out
}

/// X25519 of RFC 7748: the point with u-coordinate `u`, times the scalar.
/// Every input is allowed; a point of small order gives zero.
pub fn x25519(scalar: &[u8; 32], u: &[u8; 32]) -> [u8; 32] {
    let mut k = *scalar;
    k[0] &= 248;
    k[31] = (k[31] & 127) | 64;
    let x = unpack(u);
    let mut a24 = [0i64; 16];
    a24[0] = 0xdb41;
    a24[1] = 1;
    let mut one = [0i64; 16];
    one[0] = 1;
    let mut x2 = one;
    let mut z2 = [0i64; 16];
    let mut x3 = x;
    let mut z3 = one;
    let mut i = 255;
    while i > 0 {
        i -= 1;
        let bit = ((k[i / 8] >> (i % 8) as u32) & 1) as i64;
        swap(&mut x2, &mut x3, bit);
        swap(&mut z2, &mut z3, bit);
        let a = add(&x2, &z2);
        let b = sub(&x2, &z2);
        let c = add(&x3, &z3);
        let d = sub(&x3, &z3);
        let aa = mul(&a, &a);
        let bb = mul(&b, &b);
        let e = sub(&aa, &bb);
        let da = mul(&d, &a);
        let cb = mul(&c, &b);
        let s = add(&da, &cb);
        let t = sub(&da, &cb);
        x3 = mul(&s, &s);
        z3 = mul(&x, &mul(&t, &t));
        x2 = mul(&aa, &bb);
        z2 = mul(&e, &add(&aa, &mul(&a24, &e)));
        swap(&mut x2, &mut x3, bit);
        swap(&mut z2, &mut z3, bit);
    }
    pack(&mul(&x2, &invert(&z2)))
}

/// The public key of a secret one, which can be any 32 random bytes.
pub fn public_key(secret: &[u8; 32]) -> [u8; 32] {
    let mut base = [0u8; 32];
    base[0] = 9;
    x25519(secret, &base)
}

/// The shared secret, or None if it is zero: then the other side sent a point
/// of small order, and the secret depends on neither key.
pub fn agree(secret: &[u8; 32], public: &[u8; 32]) -> Option<[u8; 32]> {
    let out = x25519(secret, public);
    let mut any = 0u8;
    let mut i = 0;
    while i < 32 {
        any |= out[i];
        i += 1;
    }
    if any == 0 { None } else { Some(out) }
}
