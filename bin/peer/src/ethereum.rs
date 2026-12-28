// What this program needs of Ethereum's network rules: the names of messages, and answers
// to the few requests without which other clients hang up. A real node takes these from
// eth-cl-rattle.

use gossipsub::{MessageId, Rules};
use p2p_sha256::sha256;
use p2p_snappy::{compress, decompress, decompressed_length};
use p2p_wire::put_varint;

/// `MAX_PAYLOAD_SIZE` of the consensus specification.
const MOST: usize = 10 * 1024 * 1024;

pub const STATUS: [&[u8]; 2] = [
    b"/eth2/beacon_chain/req/status/2/ssz_snappy",
    b"/eth2/beacon_chain/req/status/1/ssz_snappy",
];
pub const PING: &[u8] = b"/eth2/beacon_chain/req/ping/1/ssz_snappy";
pub const GOODBYE: &[u8] = b"/eth2/beacon_chain/req/goodbye/1/ssz_snappy";
/// The later versions have more fields.
pub const METADATA: [&[u8]; 3] = [
    b"/eth2/beacon_chain/req/metadata/3/ssz_snappy",
    b"/eth2/beacon_chain/req/metadata/2/ssz_snappy",
    b"/eth2/beacon_chain/req/metadata/1/ssz_snappy",
];

pub struct Beacon;

impl Rules for Beacon {
    fn message_id(&self, topic: &[u8], data: &[u8]) -> MessageId {
        let plain = decompress(data, MOST);
        let (domain, text) = match &plain {
            Ok(text) => (1u8, &text[..]),
            Err(_) => (0, data),
        };
        let mut input = vec![domain, 0, 0, 0];
        input.extend_from_slice(&(topic.len() as u64).to_le_bytes());
        input.extend_from_slice(topic);
        input.extend_from_slice(text);
        let hash = sha256(&input);
        let mut id = [0; 20];
        for (place, byte) in id.iter_mut().zip(hash) {
            *place = byte;
        }
        id
    }

    fn is_topic(&self, topic: &[u8]) -> bool {
        topic.len() < 100 && topic.starts_with(b"/eth2/") && topic.ends_with(b"/ssz_snappy")
    }

    /// What the message has once it is unpacked counts too.
    fn size(&self, _: &[u8], data: &[u8]) -> usize {
        let plain = decompressed_length(data).unwrap_or(0).min(MOST);
        plain.saturating_add(data.len())
    }
}

/// The slot, the proposer and the size of a signed block, if the message can be one.
pub fn read_block(data: &[u8]) -> Option<(u64, u64, usize)> {
    let text = decompress(data, MOST).ok()?;
    // An offset of 4 bytes and a signature come before the block.
    let (start, _) = text.get(100..)?.split_first_chunk::<16>()?;
    if text.first_chunk::<4>()? != &[100, 0, 0, 0] {
        return None;
    }
    let slot = start.first_chunk::<8>()?;
    let proposer = start.last_chunk::<8>()?;
    Some((
        u64::from_le_bytes(*slot),
        u64::from_le_bytes(*proposer),
        text.len(),
    ))
}

/// A signed block for tests, with nothing after its slot and its proposer.
pub fn make_block(slot: u64) -> Vec<u8> {
    let mut text = vec![100, 0, 0, 0];
    text.resize(100, 0);
    text.extend_from_slice(&slot.to_le_bytes());
    text.extend_from_slice(&[0; 8]);
    compress(&text)
}

/// CRC-32C with the mask of snappy's frames.
fn checksum(data: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in data {
        crc ^= *byte as u32;
        for _ in 0..8 {
            let low = crc & 1;
            crc >>= 1;
            if low == 1 {
                crc ^= 0x82f6_3b78;
            }
        }
    }
    (!crc).rotate_right(15).wrapping_add(0xa282_ead8)
}

/// A short text, in one frame of snappy that isn't compressed.
fn framed(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    put_varint(&mut out, text.len() as u64);
    out.extend_from_slice(b"\xff\x06\0\0sNaPpY\x01");
    out.push(text.len().saturating_add(4) as u8);
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&checksum(text).to_le_bytes());
    out.extend_from_slice(text);
    out
}

/// A successful answer.
fn answer(text: &[u8]) -> Vec<u8> {
    let mut out = vec![0];
    out.extend_from_slice(&framed(text));
    out
}

/// The fork's digest in a topic, such as `/eth2/5eb0bd4f/beacon_block/ssz_snappy`.
pub fn digest_of(topic: &[u8]) -> Option<[u8; 4]> {
    let mut out = [0; 4];
    let digits = topic.strip_prefix(b"/eth2/")?.first_chunk::<8>()?;
    for (place, pair) in out.iter_mut().zip(digits.chunks(2)) {
        for digit in pair {
            let value = match *digit {
                b'0'..=b'9' => digit.wrapping_sub(b'0'),
                b'a'..=b'f' => digit.wrapping_sub(b'a').wrapping_add(10),
                _ => return None,
            };
            *place = *place << 4 | value;
        }
    }
    Some(out)
}

/// The status of a node that knows only the genesis, which the side that has dialed has to
/// send. Version 2 also says from which slot on it has blocks.
pub fn make_status(digest: &[u8; 4], protocol: &[u8]) -> Vec<u8> {
    let mut text = digest.to_vec();
    // The finalized root and epoch, and the head's root and slot.
    text.extend_from_slice(&[0; 80]);
    if protocol == STATUS[0] {
        text.extend_from_slice(&[0; 8]);
    }
    framed(&text)
}

/// The answer to a whole request. It says that this side is as far as the one that asks,
/// so that nobody asks it for blocks.
pub fn respond(protocol: &[u8], request: &[u8]) -> Option<Vec<u8>> {
    if protocol == PING || protocol == STATUS[0] || protocol == STATUS[1] {
        let mut out = vec![0];
        out.extend_from_slice(request);
        return Some(out);
    }
    // A sequence number, the subnets of attestations and of sync committees, and the
    // number of custody groups, of which there are at least four.
    let mut text = vec![0; 16];
    if protocol == METADATA[2] {
        return Some(answer(&text));
    }
    text.push(0);
    if protocol == METADATA[1] {
        return Some(answer(&text));
    }
    if protocol == METADATA[0] {
        text.extend_from_slice(&4u64.to_le_bytes());
        return Some(answer(&text));
    }
    None
}
