// ECDSA signatures on secp256k1.

use crate::base::{Base, Element};
use crate::field::{Arithmetic, FE_ZERO, Fe, Field, from_be_bytes};
use crate::point::{Curve, Jacobian};

pub(crate) const N: Fe = [
    0xbfd25e8cd0364141,
    0xbaaedce6af48a03b,
    0xfffffffffffffffe,
    0xffffffffffffffff,
    0,
    0,
];
/// The generator.
pub(crate) const G: (Element, Element) = (
    [
        0x59f2815b16f81798,
        0x029bfcdb2dce28d9,
        0x55a06295ce870b07,
        0x79be667ef9dcbbac,
    ],
    [
        0x9c47d08ffb10d4b8,
        0xfd17b448a6855419,
        0x5da4fbfc0e1108a8,
        0x483ada7726a3c465,
    ],
);

// LAMBDA times a point is the point with BETA times its x. So a number can be split
// in two with half as many bits, where the second one is for that other point. The
// other constants find the two: they come from a short basis of all pairs (a, b)
// for which a + LAMBDA b is a multiple of the order.
pub(crate) const LAMBDA: Fe = [
    0xdf02967c1b23bd72,
    0x122e22ea20816678,
    0xa5261c028812645a,
    0x5363ad4cc05c30e0,
    0,
    0,
];
const BETA: Element = [
    0xc1396c28719501ee,
    0x9cf0497512f58995,
    0x6e64479eac3434e9,
    0x7ae96a2b657c0710,
];
const SHARES: [[u64; 4]; 2] = [
    [
        0xe893209a45dbb031,
        0x3daa8a1471e8ca7f,
        0xe86c90e49284eb15,
        0x3086d221a7d46bcd,
    ],
    [
        0x1571b4ae8ac47f71,
        0x221208ac9df506c6,
        0x6f547fa90abfe4c4,
        0xe4437ed6010e8828,
    ],
];
const SECONDS: [Fe; 2] = [
    [0x6f547fa90abfe4c3, 0xe4437ed6010e8828, 0, 0, 0, 0],
    [
        0xd765cda83db1562c,
        0x8a280ac50774346d,
        0xfffffffffffffffe,
        0xffffffffffffffff,
        0,
        0,
    ],
];

/// Whether `s` is at most half of the group's order, as a transaction's must
/// be.
pub fn is_low_s(s: &[u8; 32]) -> bool {
    let scalars = Field::new(N);
    match scalars.read(s) {
        Some(value) => !scalars.is_large(&value),
        None => false,
    }
}

pub(crate) const CURVE: Curve<'static, Base> = Curve {
    field: &Base,
    a: [0; 4],
    b: [7, 0, 0, 0],
};

/// Whether `r` and `s` are a signature of `hash` by a public key, which is given as
/// x and y. Both `s` and its negative are taken, as other libp2p libraries do.
pub fn verify(hash: &[u8; 32], r: &[u8; 32], s: &[u8; 32], public: &[u8; 64]) -> bool {
    let scalars = Field::new(N);
    let (Some(r), Some(s)) = (read_secret(&scalars, r), read_secret(&scalars, s)) else {
        return false;
    };
    let Some(key) = read_point(public) else {
        return false;
    };
    let inverse = scalars.invert(&s);
    let hash = scalars.reduced(&from_be_bytes(hash));
    let u1 = scalars.mul(&hash, &inverse);
    let u2 = scalars.mul(&r, &inverse);
    match CURVE.affine(&add_multiples(&scalars, &G, &u1, &key, &u2)) {
        Some((x, _)) => scalars.reduced(&from_be_bytes(&Base.write(&x))) == r,
        None => false,
    }
}

/// Reads x and y, if they are a point of the curve.
fn read_point(public: &[u8; 64]) -> Option<(Element, Element)> {
    let (x, y) = public.split_first_chunk::<32>()?;
    let x = Base.read(x)?;
    let y = Base.read(y.first_chunk::<32>()?)?;
    if CURVE.contains(&x, &y) {
        Some((x, y))
    } else {
        None
    }
}

pub(crate) fn write_point(point: &Jacobian<Element>) -> Option<[u8; 64]> {
    let (x, y) = CURVE.affine(point)?;
    let mut out = [0u8; 64];
    out[..32].copy_from_slice(&Base.write(&x));
    out[32..].copy_from_slice(&Base.write(&y));
    Some(out)
}

/// The upper half of `a * b`, divided by 2^128 and rounded.
fn share(a: &Fe, b: &[u64; 4]) -> Fe {
    let mut wide = [0u64; 8];
    let mut i = 0;
    while i < 4 {
        let mut carry = 0u64;
        let mut j = 0;
        while j < 4 {
            let term = a[j] as u128 * b[i] as u128 + wide[i + j] as u128 + carry as u128;
            wide[i + j] = term as u64;
            carry = (term >> 64) as u64;
            j += 1;
        }
        wide[i + 4] = carry;
        i += 1;
    }
    let rounded = (wide[7] as u128) << 64 | wide[6] as u128;
    let rounded = rounded.wrapping_add((wide[5] >> 63) as u128);
    [rounded as u64, (rounded >> 64) as u64, 0, 0, 0, 0]
}

/// Splits a number into `a + LAMBDA b` with short ones.
pub(crate) fn split(scalars: &Field, scalar: &Fe) -> [Fe; 2] {
    let value = scalars.value(scalar);
    let mut second = FE_ZERO;
    let mut i = 0;
    while i < 2 {
        let part = scalars.reduced(&share(&value, &SHARES[i]));
        second = scalars.add(&second, &scalars.mul(&part, &scalars.reduced(&SECONDS[i])));
        i += 1;
    }
    let first = scalars.sub(scalar, &scalars.mul(&second, &scalars.reduced(&LAMBDA)));
    [first, second]
}

/// The odd digits from -15 to 15, with zeros between them, that make up a number.
/// The first is the least significant, and one for 2^i is at i.
pub(crate) struct Digits {
    digits: [i8; 260],
    pub(crate) count: usize,
}

pub(crate) fn digits(scalars: &Field, scalar: &Fe) -> Digits {
    // The negative of a large number is short.
    let is_negative = scalars.is_large(scalar);
    let mut value = if is_negative {
        scalars.value(&scalars.neg(scalar))
    } else {
        scalars.value(scalar)
    };
    let mut out = Digits {
        digits: [0; 260],
        count: 0,
    };
    let mut at = 0;
    // The fifth limb is empty, so that nothing is lost when a digit is taken away.
    while at < 260 && value != FE_ZERO {
        if value[0] & 1 == 1 {
            let low = (value[0] & 31) as i8;
            let digit = if low > 16 { low - 32 } else { low };
            value[0] &= !31;
            if digit < 0 {
                let mut carry = 32;
                let mut i = 0;
                'carry: while i < 5 {
                    let (sum, is_over) = value[i].overflowing_add(carry);
                    value[i] = sum;
                    carry = is_over as u64;
                    i += 1;
                }
            }
            out.digits[at] = if is_negative { -digit } else { digit };
            out.count = at + 1;
        }
        let mut i = 0;
        'shift: while i < 5 {
            value[i] = value[i] >> 1 | value[i + 1] << 63;
            i += 1;
        }
        at += 1;
    }
    out
}

/// The odd multiples of a point, from 1 to 15.
fn multiples(point: &(Element, Element)) -> [Jacobian<Element>; 8] {
    let mut out = [CURVE.jacobian(&Some(*point)); 8];
    let twice = CURVE.double(&out[0]);
    let mut i = 1;
    while i < 8 {
        out[i] = CURVE.add(&out[i - 1], &twice);
        i += 1;
    }
    out
}

/// LAMBDA times each point.
fn others(points: &[Jacobian<Element>; 8]) -> [Jacobian<Element>; 8] {
    let mut out = *points;
    let mut i = 0;
    while i < 8 {
        out[i].x = Base.mul(&out[i].x, &BETA);
        i += 1;
    }
    out
}

/// `p * a + q * b`.
pub(crate) fn add_multiples(
    scalars: &Field,
    p: &(Element, Element),
    a: &Fe,
    q: &(Element, Element),
    b: &Fe,
) -> Jacobian<Element> {
    let [a, other_a] = split(scalars, a);
    let [b, other_b] = split(scalars, b);
    let (p, q) = (multiples(p), multiples(q));
    let parts = [
        (digits(scalars, &a), p),
        (digits(scalars, &other_a), others(&p)),
        (digits(scalars, &b), q),
        (digits(scalars, &other_b), others(&q)),
    ];
    let mut result = CURVE.infinity();
    let mut at = 260;
    while at > 0 {
        at -= 1;
        result = CURVE.double(&result);
        for (number, table) in &parts {
            let digit = number.digits[at];
            if digit == 0 {
                continue;
            }
            let Some(point) = table.get((digit.unsigned_abs() / 2) as usize) else {
                continue;
            };
            let mut point = *point;
            if digit < 0 {
                point.y = Base.neg(&point.y);
            }
            result = CURVE.add(&result, &point);
        }
    }
    result
}

/// A secret number times a point. The secret is split in two random parts, so
/// that the time says nothing about it.
fn multiply(
    scalars: &Field,
    point: &(Element, Element),
    secret: &Fe,
    random: &[u8; 32],
) -> Jacobian<Element> {
    let one = scalars.reduced(&from_be_bytes(random));
    let other = scalars.sub(secret, &one);
    add_multiples(scalars, point, &one, point, &other)
}

/// Reads a secret key, which is a number from 1 to the group's order.
fn read_secret(scalars: &Field, secret: &[u8; 32]) -> Option<Fe> {
    let secret = scalars.read(secret)?;
    if secret == FE_ZERO {
        None
    } else {
        Some(secret)
    }
}

/// The public key, as x and y, of a secret one.
pub fn public_key(secret: &[u8; 32], random: &[u8; 32]) -> Option<[u8; 64]> {
    let scalars = Field::new(N);
    let secret = read_secret(&scalars, secret)?;
    write_point(&multiply(&scalars, &G, &secret, random))
}

/// A signature. `s` is at most half of the group's order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Signature {
    pub r: [u8; 32],
    pub s: [u8; 32],
}

/// Signs a hash. `nonce` has to be a new secret number for each hash. With one in
/// 2^127 of them this gives nothing.
pub fn sign(
    hash: &[u8; 32],
    secret: &[u8; 32],
    nonce: &[u8; 32],
    random: &[u8; 32],
) -> Option<Signature> {
    let scalars = Field::new(N);
    let secret = read_secret(&scalars, secret)?;
    let nonce = read_secret(&scalars, nonce)?;
    let point = write_point(&multiply(&scalars, &G, &nonce, random))?;
    let mut r = [0u8; 32];
    r.copy_from_slice(&point[..32]);
    let r_scalar = read_secret(&scalars, &r)?;

    let hash_scalar = scalars.reduced(&from_be_bytes(hash));
    let sum = scalars.add(&hash_scalar, &scalars.mul(&r_scalar, &secret));
    let mut s_scalar = scalars.mul(&sum, &scalars.invert(&nonce));
    if s_scalar == FE_ZERO {
        return None;
    }
    if scalars.is_large(&s_scalar) {
        s_scalar = scalars.neg(&s_scalar);
    }
    let mut s = [0u8; 32];
    scalars.write(&s_scalar, &mut s);
    Some(Signature { r, s })
}

/// The short form of a public key: its x after a byte that says whether y is odd.
pub fn compress(key: &[u8; 64]) -> [u8; 33] {
    let mut out = [0u8; 33];
    out[0] = 2 | key[63] & 1;
    out[1..].copy_from_slice(&key[..32]);
    out
}

/// A public key as x and y, from its x after a byte that says whether y is odd.
pub fn expand(key: &[u8; 33]) -> Option<[u8; 64]> {
    if key[0] != 2 && key[0] != 3 {
        return None;
    }
    let mut half = [0u8; 32];
    half.copy_from_slice(&key[1..]);
    let x = Base.read(&half)?;
    let mut y = Base.sqrt(&CURVE.right_side(&x))?;
    if Base.is_odd(&y) != (key[0] == 3) {
        y = Base.neg(&y);
    }
    let mut out = [0u8; 64];
    out[..32].copy_from_slice(&half);
    out[32..].copy_from_slice(&Base.write(&y));
    Some(out)
}
