// Prime fields of 256 bits, in Montgomery form.

/// How many limbs an element has.
const SIZE: usize = 4;

/// An element: four limbs, least significant first, below the modulus, and two that are
/// zero. They leave room for sums.
pub type Fe = [u64; 6];

pub const FE_ZERO: Fe = [0; 6];

/// What point arithmetic needs of a field.
pub trait Arithmetic {
    type Element: Copy + PartialEq;

    fn zero(&self) -> Self::Element;
    fn one(&self) -> Self::Element;
    fn add(&self, a: &Self::Element, b: &Self::Element) -> Self::Element;
    fn sub(&self, a: &Self::Element, b: &Self::Element) -> Self::Element;
    fn mul(&self, a: &Self::Element, b: &Self::Element) -> Self::Element;
    fn neg(&self, a: &Self::Element) -> Self::Element;
    /// The inverse, or zero for zero.
    fn invert(&self, a: &Self::Element) -> Self::Element;
    /// Either square root, if there is one. The modulus has to be 3 modulo 4.
    fn sqrt(&self, a: &Self::Element) -> Option<Self::Element>;
    /// The sign of RFC 9380: the parity of the first coordinate that isn't
    /// zero.
    fn is_odd(&self, a: &Self::Element) -> bool;
}

#[derive(Clone, Copy)]
pub struct Field {
    modulus: Fe,
    /// Minus the inverse of the modulus, modulo 2^64.
    factor: u64,
    /// One, in Montgomery form.
    one: Fe,
    /// The square of the Montgomery radix, which converts into that form.
    radix_squared: Fe,
}

fn is_at_least(a: &Fe, b: &Fe) -> bool {
    let mut i = 6;
    while i > 0 {
        i -= 1;
        if a[i] != b[i] {
            return a[i] > b[i];
        }
    }
    true
}

fn raw_add(a: &Fe, b: &Fe) -> (Fe, bool) {
    let mut out = FE_ZERO;
    let mut carry = 0u128;
    let mut i = 0;
    while i < 6 {
        let sum = a[i] as u128 + b[i] as u128 + carry;
        out[i] = sum as u64;
        carry = sum >> 64;
        i += 1;
    }
    (out, carry != 0)
}

fn raw_sub(a: &Fe, b: &Fe) -> (Fe, bool) {
    let mut out = FE_ZERO;
    let mut borrow = false;
    let mut i = 0;
    while i < 6 {
        let (first, under) = a[i].overflowing_sub(b[i]);
        let (second, under_again) = first.overflowing_sub(borrow as u64);
        out[i] = second;
        borrow = under || under_again;
        i += 1;
    }
    (out, borrow)
}

impl Field {
    /// The field of an odd prime.
    pub fn new(modulus: Fe) -> Field {
        // Newton's iteration doubles the number of correct bits each time.
        let mut inverse = 1u64;
        let mut i = 0;
        while i < 6 {
            let error = modulus[0].wrapping_mul(inverse);
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(error));
            i += 1;
        }
        let mut field = Field {
            modulus,
            factor: inverse.wrapping_neg(),
            one: FE_ZERO,
            radix_squared: FE_ZERO,
        };
        // Double one until it is the radix, and then its square.
        let mut power = FE_ZERO;
        power[0] = 1;
        i = 0;
        while i < 128 * SIZE {
            if i == 64 * SIZE {
                field.one = power;
            }
            power = field.add(&power, &power);
            i += 1;
        }
        field.radix_squared = power;
        field
    }

    /// Converts a number into Montgomery form, if it is below the modulus.
    pub fn element(&self, value: &Fe) -> Option<Fe> {
        if is_at_least(value, &self.modulus) {
            None
        } else {
            Some(self.mul(value, &self.radix_squared))
        }
    }

    /// Converts any number of 256 bits into Montgomery form.
    pub fn reduced(&self, value: &Fe) -> Fe {
        self.mul(value, &self.radix_squared)
    }

    /// The number that an element stands for.
    pub fn value(&self, a: &Fe) -> Fe {
        self.mul(a, &[1, 0, 0, 0, 0, 0])
    }

    /// Reads a big-endian number, if it is below the modulus.
    pub fn read(&self, bytes: &[u8]) -> Option<Fe> {
        self.element(&from_be_bytes(bytes))
    }

    /// Writes an element as a big-endian number that fills `out`.
    pub fn write(&self, a: &Fe, out: &mut [u8]) {
        let value = self.value(a);
        let count = out.len();
        let mut i = 0;
        while i < count {
            out[count - 1 - i] = if i < 48 {
                (value[i / 8] >> (8 * (i % 8))) as u8
            } else {
                0
            };
            i += 1;
        }
    }

    pub fn square(&self, a: &Fe) -> Fe {
        self.mul(a, a)
    }

    /// `a` to the power of a little-endian number.
    pub fn pow(&self, a: &Fe, exponent: &Fe) -> Fe {
        let mut result = self.one;
        let mut i = 64 * SIZE;
        while i > 0 {
            i -= 1;
            result = self.mul(&result, &result);
            if (exponent[i / 64] >> (i % 64)) & 1 == 1 {
                result = self.mul(&result, a);
            }
        }
        result
    }

    /// `(modulus + add) / 2^shift`, for exponents.
    pub fn exponent(&self, add: i64, shift: u32) -> Fe {
        let mut small = FE_ZERO;
        small[0] = add.unsigned_abs();
        let mut value = if add < 0 {
            raw_sub(&self.modulus, &small).0
        } else {
            raw_add(&self.modulus, &small).0
        };
        let mut step = 0;
        while step < shift {
            let mut i = 0;
            while i < 6 {
                let above = if i < 5 { value[i + 1] << 63 } else { 0 };
                value[i] = value[i] >> 1 | above;
                i += 1;
            }
            step += 1;
        }
        value
    }

    /// Whether the number is more than half of the modulus.
    pub fn is_large(&self, a: &Fe) -> bool {
        let half = self.exponent(1, 1);
        is_at_least(&self.value(a), &half)
    }
}

impl Arithmetic for Field {
    type Element = Fe;

    fn zero(&self) -> Fe {
        FE_ZERO
    }

    fn one(&self) -> Fe {
        self.one
    }

    fn add(&self, a: &Fe, b: &Fe) -> Fe {
        // Six limbs hold the sum of any two elements.
        let sum = raw_add(a, b).0;
        if is_at_least(&sum, &self.modulus) {
            raw_sub(&sum, &self.modulus).0
        } else {
            sum
        }
    }

    fn sub(&self, a: &Fe, b: &Fe) -> Fe {
        let (difference, borrow) = raw_sub(a, b);
        if borrow {
            raw_add(&difference, &self.modulus).0
        } else {
            difference
        }
    }

    /// Montgomery multiplication, one limb of `b` at a time.
    fn mul(&self, a: &Fe, b: &Fe) -> Fe {
        let n = SIZE;
        let mut t = [0u64; 8];
        let mut i = 0;
        while i < n {
            let mut carry = 0u64;
            let mut j = 0;
            while j < n {
                let term = a[j] as u128 * b[i] as u128 + t[j] as u128 + carry as u128;
                t[j] = term as u64;
                carry = (term >> 64) as u64;
                j += 1;
            }
            let sum = t[n] as u128 + carry as u128;
            t[n] = sum as u64;
            t[n + 1] = (sum >> 64) as u64;

            let scale = t[0].wrapping_mul(self.factor);
            let first = scale as u128 * self.modulus[0] as u128 + t[0] as u128;
            carry = (first >> 64) as u64;
            j = 1;
            while j < n {
                let term = scale as u128 * self.modulus[j] as u128 + t[j] as u128 + carry as u128;
                t[j - 1] = term as u64;
                carry = (term >> 64) as u64;
                j += 1;
            }
            let last = t[n] as u128 + carry as u128;
            t[n - 1] = last as u64;
            // This never wraps, since the sum is less than twice the modulus.
            t[n] = t[n + 1].wrapping_add((last >> 64) as u64);
            i += 1;
        }
        // The fifth limb may hold a carry.
        let mut out = FE_ZERO;
        i = 0;
        while i <= n {
            out[i] = t[i];
            i += 1;
        }
        if is_at_least(&out, &self.modulus) {
            raw_sub(&out, &self.modulus).0
        } else {
            out
        }
    }

    fn neg(&self, a: &Fe) -> Fe {
        self.sub(&FE_ZERO, a)
    }

    fn invert(&self, a: &Fe) -> Fe {
        self.pow(a, &self.exponent(-2, 0))
    }

    fn sqrt(&self, a: &Fe) -> Option<Fe> {
        let root = self.pow(a, &self.exponent(1, 2));
        if self.square(&root) == *a {
            Some(root)
        } else {
            None
        }
    }

    fn is_odd(&self, a: &Fe) -> bool {
        self.value(a)[0] & 1 == 1
    }
}

/// Reads a big-endian number of at most 48 bytes. Any before those are
/// ignored.
pub fn from_be_bytes(bytes: &[u8]) -> Fe {
    let mut out = FE_ZERO;
    let mut i = 0;
    while i < 48 && i < bytes.len() {
        out[i / 8] |= (bytes[bytes.len() - 1 - i] as u64) << (8 * (i % 8));
        i += 1;
    }
    out
}
