// The crate's small tests. They are apart from the code, because all of that is proved
// never to panic, and a test that fails has to.

use crate::*;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn number(value: u8) -> [u8; 32] {
    let mut out = [0; 32];
    out[31] = value;
    out
}

/// The keys of libp2p's peer id specification.
#[test]
fn keys_of_the_specification() {
    let secret = hex("0802122053DADF1D5A164D6B4ACDB15E24AA4C5B1D3461BDBD42ABEDB0A4404D56CED8FB");
    let public = hex("08021221037777e994e452c21604f91de093ce415f5432f701dd8cd1a7a6fea0e630bfca99");
    let secret: [u8; 32] = secret[4..].try_into().unwrap();
    let key = SecretKey::new(&secret, &[5; 32]).unwrap();
    assert_eq!(key.public().message(), public);
    assert!(PublicKey::from_message(&public).unwrap() == *key.public());
    // Those of other kinds, here Ed25519, are refused.
    let other = hex("080112201ed1e8fae2c4a144b8be8fd4b47bf3d3b34b871c3cacf6010f0e42d474fce27e");
    assert!(PublicKey::from_message(&other).is_none());
    for end in 0..public.len() {
        assert!(PublicKey::from_message(&public[..end]).is_none());
    }
}

/// The ids in libp2p's specification, one of them in two forms.
#[test]
fn ids_of_the_specification() {
    let hashed = "QmYyQSo1c1Ym7orWxLYvCrM2EmxFTANf8wXmmE7DWjhx5N";
    let short = "12D3KooWD3eckifWpRn9wQpMG9R9hX3sD158z7EqHWmweQAJU5SA";
    for text in [hashed, short] {
        let id = PeerId::from_text(text).unwrap();
        assert_eq!(id.text(), text);
        assert!(PeerId::from_bytes(id.as_bytes()) == Some(id));
    }
    let cid = "bafzbeie5745rpv2m6tjyuugywy4d5ewrqgqqhfnf445he3omzpjbx5xqxe";
    assert_eq!(PeerId::from_text(cid).unwrap().as_bytes()[..2], [0x12, 32]);
    // An RSA key is long, so its id is a hash.
    assert_eq!(PeerId::of_key(&[7; 43]).as_bytes()[..2], [0x12, 32]);
    assert_eq!(PeerId::of_key(&[7; 42]).as_bytes()[..3], [0, 42, 7]);
    for bad in [
        "", "1", "Qm", "16Uiu20", "b", "ba", "bafz", "zzz", "Q\u{e9}",
    ] {
        assert!(PeerId::from_text(bad).is_none(), "{bad}");
    }
    assert!(PeerId::from_bytes(&[0; 60]).is_none());
    assert!(PeerId::from_bytes(&[0, 0]).is_none());
}

#[test]
fn the_id_of_an_ethereum_node() {
    let key = SecretKey::new(&number(1), &[5; 32]).unwrap();
    let id = key.public().peer_id();
    assert_eq!(id.as_bytes().len(), 39);
    assert!(id.text().starts_with("16Uiu2HAm"));
    assert!(PeerId::from_text(&id.text()) == Some(id));
}

/// The nonce of RFC 6979 gives the known signature of this text by the key 1.
#[test]
fn a_known_signature() {
    let key = SecretKey::new(&number(1), &[5; 32]).unwrap();
    let signature = key.sign(b"Satoshi Nakamoto", &[6; 32]).unwrap();
    let mut r = [0; 32];
    r.copy_from_slice(&hex(
        "934b1ea10a4b3c1757e2b0c017d0b6143ce3c9a7e6a4a49860d7a6ab210ee3d8",
    ));
    let mut s = [0; 32];
    s.copy_from_slice(&hex(
        "2442ce9d2b916064108014783e923ec36b49743e2ffa1c4496f01a512aafd9e5",
    ));
    assert_eq!(read_der(&signature), Some((r, s)));
    assert_eq!(write_der(&r, &s), signature);
    assert!(key.public().verifies(b"Satoshi Nakamoto", &signature));
    assert!(!key.public().verifies(b"Satoshi Nakamot0", &signature));
    for end in 0..signature.len() {
        assert_eq!(read_der(&signature[..end]), None);
    }
}

#[test]
fn numbers_in_der() {
    // A small number, one whose top bit is set, zero, and the largest.
    let mut high = [0; 32];
    high[30] = 0x80;
    for (r, s) in [(number(1), high), ([0; 32], [0xff; 32])] {
        assert_eq!(read_der(&write_der(&r, &s)), Some((r, s)));
    }
    assert_eq!(
        write_der(&number(1), &high),
        hex("3008020101020300800030080201"[..20].into())
    );
    for bad in [
        "",
        "3006020101020180",   // negative
        "300702010102020001", // a needless zero
        "30050201010200",     // no digits
        "300602010102010100", // something after it
        "3106020101020101",   // another type
        "300602010103020101",
    ] {
        assert_eq!(read_der(&hex(bad)), None, "{bad}");
    }
}

#[test]
fn base58_with_zeros() {
    for (bytes, text) in [
        (&b"Hello World!"[..], "2NEpo7TZRRrLZSi2U"),
        (&[0, 0, 0x28, 0x7f, 0xb4, 0xcd][..], "11233QC4"),
        (&[][..], ""),
        (&[0, 0][..], "11"),
    ] {
        assert_eq!(to_base58(bytes), text);
        assert_eq!(from_base58(text.as_bytes()).unwrap(), bytes);
    }
    for bad in ["0", "O", "I", "l", " ", "\u{e9}"] {
        assert_eq!(from_base58(bad.as_bytes()), None);
    }
    assert_eq!(from_base58(&[b'z'; 129]), None);
    let large = [0xff; 128];
    assert_eq!(
        from_base58(&to_base58(&large[..90]).into_bytes()).unwrap(),
        &large[..90]
    );
}

#[test]
fn addresses_as_text_and_bytes() {
    for (text, bytes) in [
        ("/ip4/127.0.0.1/tcp/9000", "047f000001062328"),
        ("/ip4/1.2.3.4/udp/9001/quic-v1", "0401020304910223 29cd03"),
        (
            "/ip6/::1/tcp/80",
            "2900000000000000000000000000000001060050",
        ),
        (
            "/ip6/2001:db8::a:0:0:1/tcp/1",
            "2920010db800000000000a000000000001060001",
        ),
        (
            "/dns4/a.example/tcp/443/wss",
            "3609612e6578616d706c650601bbde03",
        ),
    ] {
        let bytes = hex(&bytes.replace(' ', ""));
        let address = Multiaddr::from_text(text).unwrap();
        assert_eq!(address.to_bytes(), bytes, "{text}");
        assert!(Multiaddr::from_bytes(&bytes).unwrap() == address);
        assert_eq!(address.text(), text);
        for end in 1..bytes.len() {
            // What is cut off is refused, unless it ends between two parts.
            if let Some(part) = Multiaddr::from_bytes(&bytes[..end]) {
                assert!(part.parts.len() < address.parts.len());
                assert_eq!(part.to_bytes(), &bytes[..end]);
            }
        }
    }
}

#[test]
fn forms_of_ipv6() {
    for (text, short) in [
        ("0:0:0:0:0:0:0:0", "::"),
        ("1:0:0:0:0:0:0:0", "1::"),
        ("0:0:1:0:0:0:0:0", "0:0:1::"),
        ("1:0:0:1:0:0:1:1", "1::1:0:0:1:1"),
        ("1:0:1:1:1:1:1:1", "1:0:1:1:1:1:1:1"),
        ("FE80:0:0:0:ABCD:ef01:2:3", "fe80::abcd:ef01:2:3"),
    ] {
        let address = Multiaddr::from_text(&format!("/ip6/{text}")).unwrap();
        assert_eq!(address.text(), format!("/ip6/{short}"));
        assert!(Multiaddr::from_text(&address.text()) == Some(address));
    }
}

#[test]
fn what_is_no_address() {
    for bad in [
        "",
        "/",
        "ip4/1.2.3.4",
        "/ip4",
        "/ip4/1.2.3",
        "/ip4/1.2.3.4.5",
        "/ip4/256.1.1.1",
        "/ip4/01.1.1.1",
        "/tcp/65536",
        "/tcp/",
        "/ip6/1:2",
        "/ip6/:::",
        "/ip6/1::2::3",
        "/ip6/1:2:3:4:5:6:7:8:9",
        "/ip6/1:2:3:4:5:6:7::8",
        "/ip6/12345::",
        "/foo",
        "/dns/a b",
        "/ip4/1.2.3.4/",
        "/p2p/zz",
    ] {
        assert!(Multiaddr::from_text(bad).is_none(), "{bad}");
    }
    let many = "/ws".repeat(17);
    assert!(Multiaddr::from_text(&many).is_none());
    assert!(Multiaddr::from_text(&many[3..]).is_some());
    // An unknown protocol, and a name that would be printed badly.
    assert!(Multiaddr::from_bytes(&[5, 1]).is_none());
    assert!(Multiaddr::from_bytes(&[54, 1, 10]).is_none());
}
