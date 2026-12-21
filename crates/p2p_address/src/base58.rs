// The base 58 of Bitcoin, and the base 32 of RFC 4648 in small letters. Peer ids are
// written in one of these.

const DIGITS: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// No text here is longer. The time grows with the square of the length.
const LONGEST: usize = 128;

/// The digits in base `to`, the lowest first, of a number in base `from`, the highest
/// first. Both bases are at most 256. Zeros at the start are lost.
fn convert(number: &[u8], from: u32, to: u32) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    for digit in number {
        let mut carry = *digit as u32;
        for place in out.iter_mut() {
            carry = carry.saturating_add((*place as u32).saturating_mul(from));
            *place = carry.checked_rem(to).unwrap_or(0) as u8;
            carry = carry.checked_div(to).unwrap_or(0);
        }
        // What is carried is less than `from`, so that takes at most two digits for the
        // two bases of this file.
        let mut left = 2u32;
        while carry > 0 && left > 0 {
            out.push(carry.checked_rem(to).unwrap_or(0) as u8);
            carry = carry.checked_div(to).unwrap_or(0);
            left -= 1;
        }
    }
    out
}

/// Writes at most 128 bytes in base 58, and the rest not at all.
pub fn to_base58(bytes: &[u8]) -> String {
    let bytes = match bytes.get(..LONGEST) {
        Some(start) => start,
        None => bytes,
    };
    let mut out = String::new();
    for byte in bytes {
        if *byte != 0 {
            break;
        }
        out.push('1');
    }
    for digit in convert(bytes, 256, 58).iter().rev() {
        if let Some(letter) = DIGITS.get(*digit as usize) {
            out.push(*letter as char);
        }
    }
    out
}

/// Reads at most 128 digits.
pub fn from_base58(text: &[u8]) -> Option<Vec<u8>> {
    if text.len() > LONGEST {
        return None;
    }
    let mut out = Vec::new();
    let mut starts = true;
    let mut digits = Vec::new();
    for letter in text {
        let mut found = None;
        let mut value = 0u8;
        for digit in DIGITS {
            if digit == letter {
                found = Some(value);
            }
            value = value.saturating_add(1);
        }
        let value = found?;
        if value != 0 {
            starts = false;
        }
        if starts {
            out.push(0);
        }
        digits.push(value);
    }
    for byte in convert(&digits, 58, 256).iter().rev() {
        out.push(*byte);
    }
    Some(out)
}

/// Reads base 32 without padding, where the bits that are left over are zero.
pub fn from_base32(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut bits = 0u32;
    let mut count = 0u32;
    for letter in text {
        let value = match *letter {
            b'a'..=b'z' => letter.wrapping_sub(b'a'),
            b'2'..=b'7' => letter.wrapping_sub(b'2').wrapping_add(26),
            _ => return None,
        };
        // Fewer than 8 bits are waiting.
        bits = (bits & 0xff) << 5 | value as u32;
        count = count.saturating_add(5);
        if count >= 8 {
            count -= 8;
            out.push(bits.checked_shr(count).unwrap_or(0) as u8);
        }
    }
    let left = 1u32.checked_shl(count).unwrap_or(0).wrapping_sub(1);
    if count >= 5 || bits & left != 0 {
        return None;
    }
    Some(out)
}
