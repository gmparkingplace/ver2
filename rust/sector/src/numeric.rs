//! 판정 경계에 쓰는 양수·유한 종가의 정확한 이진 계산.
//!
//! `f64` 종가는 정수 가수 × 2의 거듭제곱이다. 종가의 합과 가격 비율 차의
//! 분자를 정수로 계산하고, 비율만 최종 이진 배정밀도 값으로 한 번 반올림한다.
//! 표시용 소수 네 자리나 비교용 허용오차는 이 단계에 들어가지 않는다.
use std::cmp::Ordering;

const FRACTION_BITS: u32 = 52;
const HIDDEN_BIT: u64 = 1 << FRACTION_BITS;
const MIN_UNIT_EXP: i32 = -1074;

#[derive(Clone, Copy)]
struct Dyadic {
    mantissa: u128,
    exp: i32,
}

impl Dyadic {
    fn positive(value: f64) -> Self {
        debug_assert!(value.is_finite() && value > 0.0);
        let bits = value.to_bits();
        let exponent = ((bits >> FRACTION_BITS) & 0x7ff) as i32;
        let fraction = bits & (HIDDEN_BIT - 1);
        let (mantissa, exp) = if exponent == 0 {
            (fraction, MIN_UNIT_EXP)
        } else {
            (
                fraction | HIDDEN_BIT,
                exponent - 1023 - FRACTION_BITS as i32,
            )
        };
        Self {
            mantissa: mantissa.into(),
            exp,
        }
    }

    fn product(self, other: Self) -> Self {
        Self {
            mantissa: self.mantissa * other.mantissa,
            exp: self.exp + other.exp,
        }
    }
}

// 두 종가 곱의 가수는 최대 106비트, 지수 차는 최대 4090이다.
// 분자 4196비트와 나눗셈 정렬·나머지 비교의 여유를 담는다. 이동평균 합도 이보다 작다.
const WORDS: usize = 68;
struct Uint([u64; WORDS]);

impl Uint {
    const ZERO: Self = Self([0; WORDS]);

    fn add_word(&mut self, mut word: usize, mut addend: u64) {
        while addend != 0 {
            let (sum, carry) = self.0[word].overflowing_add(addend);
            self.0[word] = sum;
            addend = u64::from(carry);
            word += 1;
        }
    }

    fn add_shifted_word(&mut self, value: u64, shift: usize) {
        let (word, bit) = (shift / 64, shift % 64);
        self.add_word(word, value << bit);
        if bit != 0 {
            self.add_word(word + 1, value >> (64 - bit));
        }
    }

    fn add_term(&mut self, value: u128, shift: usize) {
        self.add_shifted_word(value as u64, shift);
        self.add_shifted_word((value >> 64) as u64, shift + 64);
    }

    fn term(value: u128, shift: usize) -> Self {
        let mut out = Self::ZERO;
        out.add_term(value, shift);
        out
    }

    fn shl(&self, shift: usize) -> Self {
        let mut out = Self::ZERO;
        for (i, &word) in self.0.iter().enumerate() {
            if word != 0 {
                out.add_shifted_word(word, 64 * i + shift);
            }
        }
        out
    }

    fn bit_len(&self) -> i32 {
        self.0
            .iter()
            .rposition(|w| *w != 0)
            .map_or(0, |i| 64 * i as i32 + 64 - self.0[i].leading_zeros() as i32)
    }

    fn cmp(&self, rhs: &Self) -> Ordering {
        self.0.iter().rev().cmp(rhs.0.iter().rev())
    }

    fn sub_assign(&mut self, rhs: &Self) {
        let mut borrow = false;
        for (word, &right) in self.0.iter_mut().zip(&rhs.0) {
            let (rest, first) = word.overflowing_sub(right);
            let (rest, second) = rest.overflowing_sub(u64::from(borrow));
            *word = rest;
            borrow = first || second;
        }
        debug_assert!(!borrow);
    }
}

/// 정확한 `종가 × 창 > 창의 종가 합`을 비교한다. 평균과 같으면 false다.
pub(crate) fn above_mean(values: impl Iterator<Item = f64>, last: f64, count: usize) -> bool {
    let last = Dyadic::positive(last);
    let weighted_last = Uint::term(
        last.mantissa * count as u128,
        (last.exp - MIN_UNIT_EXP) as usize,
    );
    let mut sum = Uint::ZERO;
    for value in values {
        let term = Dyadic::positive(value);
        sum.add_term(term.mantissa, (term.exp - MIN_UNIT_EXP) as usize);
    }
    weighted_last.cmp(&sum).is_gt()
}

/// 정확한 `(a-b)/d`를 가장 가까운 `f64`로 반올림한다(동점은 짝수).
fn difference_ratio(a: Dyadic, b: Dyadic, d: Dyadic) -> f64 {
    let common_exp = a.exp.min(b.exp);
    let mut a = Uint::term(a.mantissa, (a.exp - common_exp) as usize);
    let mut b = Uint::term(b.mantissa, (b.exp - common_exp) as usize);
    let (negative, magnitude) = match a.cmp(&b) {
        Ordering::Equal => return 0.0,
        Ordering::Greater => {
            a.sub_assign(&b);
            (false, a)
        }
        Ordering::Less => {
            b.sub_assign(&a);
            (true, b)
        }
    };
    let sign = if negative { 1 << 63 } else { 0 };
    let d_exp = d.exp;
    let divisor = Uint::term(d.mantissa, 0);
    let exp_offset = common_exp - d_exp;

    // 정수 분수의 이진 지수를 먼저 찾아 마지막 유효 비트의 단위를 정한다.
    let mut k = magnitude.bit_len() - divisor.bit_len();
    let comparison = if k >= 0 {
        magnitude.cmp(&divisor.shl(k as usize))
    } else {
        magnitude.shl((-k) as usize).cmp(&divisor)
    };
    if comparison.is_lt() {
        k -= 1;
    }
    let exponent = k + exp_offset;
    if exponent > 1023 {
        return f64::from_bits(sign | f64::INFINITY.to_bits());
    }
    if exponent < MIN_UNIT_EXP - 1 {
        return f64::from_bits(sign);
    }
    let unit_exp = (exponent - FRACTION_BITS as i32).max(MIN_UNIT_EXP);
    let scale = exp_offset - unit_exp;
    let (mut remainder, divisor) = if scale >= 0 {
        (magnitude.shl(scale as usize), divisor)
    } else {
        (magnitude, divisor.shl((-scale) as usize))
    };

    // 단위 정렬 후 몫은 최대 53비트다. 남은 분수로 마지막 비트를 반올림한다.
    let mut mantissa = 0_u64;
    for i in (0..=remainder.bit_len() - divisor.bit_len()).rev() {
        let step = divisor.shl(i as usize);
        if !remainder.cmp(&step).is_lt() {
            remainder.sub_assign(&step);
            mantissa |= 1 << i;
        }
    }
    let half = remainder.shl(1).cmp(&divisor);
    if half.is_gt() || (half.is_eq() && mantissa & 1 == 1) {
        mantissa += 1;
    }
    let exponent_bits = (exponent + 1022).max(0) as u64;
    // 가수의 숨은 비트가 정상수 지수에 더해지며, 반올림 올림도 그대로 전파된다.
    f64::from_bits(sign | ((exponent_bits << FRACTION_BITS) + mantissa))
}

pub(crate) fn change(close: f64, base: f64) -> f64 {
    let base = Dyadic::positive(base);
    difference_ratio(Dyadic::positive(close), base, base)
}

pub(crate) fn excess(close: f64, base: f64, reference: f64, reference_base: f64) -> f64 {
    let base = Dyadic::positive(base);
    let reference_base = Dyadic::positive(reference_base);
    difference_ratio(
        Dyadic::positive(close).product(reference_base),
        Dyadic::positive(reference).product(base),
        base.product(reference_base),
    )
}
