// The crate's small tests. They are apart from the code, because all of that is proved
// never to panic, and a test that fails has to.

use crate::base::{Base, Element};
use crate::field::{Arithmetic, FE_ZERO, Fe, Field};
use crate::point::Jacobian;
use crate::secp256k1::{CURVE, G, LAMBDA, N, add_multiples, digits, split, write_point};
use crate::{compress, expand, is_low_s, public_key, sign, verify};

const SECRET: [u8; 32] = [0x11; 32];
const EXCESS: u64 = 0x1_0000_03d1;
const P: Fe = [u64::MAX - EXCESS + 1, u64::MAX, u64::MAX, u64::MAX, 0, 0];

/// The quick field agrees with the one that takes any modulus.
#[test]
fn agrees_with_the_general_field() {
    let field = Field::new(P);
    let wide = |a: &Element| field.reduced(&[a[0], a[1], a[2], a[3], 0, 0]);
    let same = |a: &Element, b: &Fe| {
        let b = field.value(b);
        assert_eq!(a[..], b[..4]);
    };
    let top = u64::MAX;
    let mut numbers: Vec<Element> = vec![
        [0; 4],
        [1, 0, 0, 0],
        [EXCESS, 0, 0, 0],
        [0, 0, 0, 1 << 63],
        [top - EXCESS, top, top, top],
        [top - EXCESS - 1, top, top, top],
        [top, top, top, top - 1],
    ];
    let mut seed = 1u64;
    while numbers.len() < 60 {
        let mut number = [0; 4];
        for limb in number.iter_mut() {
            seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(11);
            *limb = seed ^ seed >> 31;
        }
        numbers.push(number);
    }
    for a in &numbers {
        let wide_a = wide(a);
        same(&Base.neg(a), &field.neg(&wide_a));
        same(&Base.invert(a), &field.invert(&wide_a));
        match (Base.sqrt(a), field.sqrt(&wide_a)) {
            (Some(a), Some(b)) => same(&a, &b),
            (None, None) => {}
            _ => panic!("only one has a root of {a:?}"),
        }
        assert_eq!(Base.read(&Base.write(a)), Some(*a));
        for b in &numbers {
            let wide_b = wide(b);
            same(&Base.add(a, b), &field.add(&wide_a, &wide_b));
            same(&Base.sub(a, b), &field.sub(&wide_a, &wide_b));
            same(&Base.mul(a, b), &field.mul(&wide_a, &wide_b));
        }
    }
    assert_eq!(Base.read(&[0xff; 32]), None);
}

/// `p` times a little-endian number, bit by bit.
fn slowly(p: &Jacobian<Element>, scalar: &[u64]) -> Jacobian<Element> {
    let mut result = CURVE.infinity();
    for i in (0..64 * scalar.len()).rev() {
        result = CURVE.double(&result);
        if scalar[i / 64] >> (i % 64) & 1 == 1 {
            result = CURVE.add(&result, p);
        }
    }
    result
}

/// The split and the digits give what doubling and adding bit by bit gives.
#[test]
fn multiples_are_right() {
    let scalars = Field::new(N);
    let g = CURVE.jacobian(&Some(G));
    let mut seed = 5u64;
    let mut random = || {
        let mut number = FE_ZERO;
        for limb in number.iter_mut().take(4) {
            seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(11);
            *limb = seed ^ seed >> 31;
        }
        number
    };
    let mut numbers = vec![FE_ZERO, [1, 0, 0, 0, 0, 0], [16, 0, 0, 0, 0, 0], LAMBDA];
    for change in [1, 2, 16, 17] {
        let mut number = N;
        number[0] -= change;
        numbers.push(number);
    }
    for _ in 0..40 {
        numbers.push(random());
    }
    for (i, a) in numbers.iter().enumerate() {
        let a = scalars.reduced(a);
        let b = scalars.reduced(&numbers[(i * 7 + 3) % numbers.len()]);
        for part in split(&scalars, &a) {
            assert!(digits(&scalars, &part).count < 131);
        }
        let q = slowly(&g, &random()[..4]);
        let point = CURVE.affine(&q).unwrap();
        let (u, v) = (scalars.value(&a), scalars.value(&b));
        let slow = CURVE.add(&slowly(&g, &u), &slowly(&q, &v));
        let fast = add_multiples(&scalars, &G, &a, &point, &b);
        assert_eq!(write_point(&fast), write_point(&slow));
    }
}

#[test]
fn signatures_hold_for_their_key() {
    let key = public_key(&SECRET, &[7; 32]).unwrap();
    assert_eq!(public_key(&SECRET, &[0xee; 32]), Some(key));
    let other = public_key(&[0x22; 32], &[7; 32]).unwrap();
    for i in 1..20 {
        let hash = [i; 32];
        let made = sign(&hash, &SECRET, &[i ^ 0x55; 32], &[i; 32]).unwrap();
        assert!(is_low_s(&made.s));
        assert!(verify(&hash, &made.r, &made.s, &key));
        assert!(!verify(&hash, &made.r, &made.s, &other));
        assert!(!verify(&[i + 1; 32], &made.r, &made.s, &key));
        assert!(!verify(&hash, &made.s, &made.r, &key));
        // The other of the two values of s.
        let mut high = [0; 32];
        let scalars = Field::new(N);
        scalars.write(&scalars.neg(&scalars.read(&made.s).unwrap()), &mut high);
        assert!(!is_low_s(&high) && verify(&hash, &made.r, &high, &key));
    }
    let short = compress(&key);
    assert_eq!(short[0], 2 + (key[63] & 1));
    assert_eq!(expand(&short), Some(key));
}

#[test]
fn what_is_no_signature() {
    let key = public_key(&SECRET, &[7; 32]).unwrap();
    let made = sign(&[1; 32], &SECRET, &[2; 32], &[3; 32]).unwrap();
    assert!(!verify(&[1; 32], &[0; 32], &made.s, &key));
    assert!(!verify(&[1; 32], &made.r, &[0; 32], &key));
    assert!(!verify(&[1; 32], &[0xff; 32], &made.s, &key));
    // Not on the curve.
    assert!(!verify(&[1; 32], &made.r, &made.s, &[1; 64]));
    assert_eq!(expand(&[0xff; 33]), None);
    assert_eq!(expand(&[4; 33]), None);
    assert_eq!(public_key(&[0; 32], &[1; 32]), None);
    assert_eq!(public_key(&[0xff; 32], &[1; 32]), None);
}

/// The keys 1 and 2 have the generator and its double.
#[test]
fn known_keys() {
    let mut secret = [0u8; 32];
    secret[31] = 1;
    let key = public_key(&secret, &[9; 32]).unwrap();
    assert_eq!(key[..4], [0x79, 0xbe, 0x66, 0x7e]);
    assert_eq!(key[60..], [0xfb, 0x10, 0xd4, 0xb8]);
    secret[31] = 2;
    let key = public_key(&secret, &[9; 32]).unwrap();
    assert_eq!(key[..4], [0xc6, 0x04, 0x7f, 0x94]);
}
