// The vectors of RFC 7748, sections 5.2 and 6.1.

use crate::{agree, public_key, x25519};

fn bytes(text: &str) -> [u8; 32] {
    let mut out = [0; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

#[test]
fn single_products() {
    let cases = [
        (
            "a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4",
            "e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c",
            "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552",
        ),
        (
            "4b66e9d4d1b4673c5ad22691957d6af5c11b6421e0ea01d42ca4169e7918ba0d",
            "e5210f12786811d3f4b7959d0538ae2c31dbe7106fc03c3efc4cd549c715a493",
            "95cbde9476e8907d7aade45cb4b873f88b595a68799fa152e6f8f7647aac7957",
        ),
    ];
    for (scalar, u, out) in cases {
        assert_eq!(x25519(&bytes(scalar), &bytes(u)), bytes(out));
    }
}

#[test]
fn a_thousand_times() {
    let mut k = [0; 32];
    k[0] = 9;
    let mut u = k;
    for i in 0..1000 {
        let next = x25519(&k, &u);
        u = k;
        k = next;
        if i == 0 {
            let once = "422c8e7a6227d7bca1350b3e2bb7279f7897b87bb6854b783c60e80311ae3079";
            assert_eq!(k, bytes(once));
        }
    }
    let thousand = "684cf59ba83309552800ef566f2f4d3c1c3887c49360e3875f2eb94d99532c51";
    assert_eq!(k, bytes(thousand));
}

#[test]
fn both_sides_agree() {
    let alice = bytes("77076d0a7318a57d3c16c17251b26645f6fe2d4f8bdb4f4a4e0c9c5f8a2f5a1e");
    let bob = [0x42; 32];
    let shared = agree(&alice, &public_key(&bob));
    assert!(shared.is_some());
    assert_eq!(shared, agree(&bob, &public_key(&alice)));
    // Points of small order.
    assert_eq!(agree(&alice, &[0; 32]), None);
    let mut one = [0; 32];
    one[0] = 1;
    assert_eq!(agree(&alice, &one), None);
}

/// Numbers whose limbs are as large as they get.
#[test]
fn large_numbers() {
    let mut u = [0xff; 32];
    // 2^255 - 1 is 18.
    u[31] = 0x7f;
    let mut small = [0; 32];
    small[0] = 18;
    assert_eq!(x25519(&[0xff; 32], &u), x25519(&[0xff; 32], &small));
}
