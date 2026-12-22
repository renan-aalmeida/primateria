//! Integer arithmetic of SILK. Its decoder is defined to the bit, so what
//! overflows wraps as it does in the reference.

/// `a * b / 2^16`, rounded down.
pub(crate) fn mul16(a: i32, b: i32) -> i32 {
    ((i64::from(a) * i64::from(b)) >> 16) as i32
}

/// The same with the low 16 bits of `b`, signed.
pub(crate) fn mul16_low(a: i32, b: i32) -> i32 {
    mul16(a, i32::from(b as i16))
}

/// `a * b / 2^32`, rounded down.
pub(crate) fn mul32(a: i32, b: i32) -> i32 {
    ((i64::from(a) * i64::from(b)) >> 32) as i32
}

/// `a / 2^shift`, rounded half up.
pub(crate) fn round(a: i32, shift: u32) -> i32 {
    ((a >> (shift - 1)) + 1) >> 1
}

pub(crate) fn round_wide(a: i64, shift: u32) -> i64 {
    ((a >> (shift - 1)) + 1) >> 1
}

pub(crate) fn clip(a: i32) -> i16 {
    a.clamp(-0x8000, 0x7FFF) as i16
}

fn shift_left_clipped(a: i32, shift: u32) -> i32 {
    (i64::from(a) << shift.min(31)).clamp(i32::MIN.into(), i32::MAX.into()) as i32
}

/// `value * 2^-shift`.
fn scale(value: i32, shift: i32) -> i32 {
    match shift {
        ..0 => shift_left_clipped(value, shift.unsigned_abs()),
        0..32 => value >> shift,
        _ => 0,
    }
}

/// `value` shifted up until its highest bit is next to the sign, and how far.
fn normalize(value: i32) -> (i32, i32) {
    let room = value.unsigned_abs().leading_zeros() as i32 - 1;
    (value.wrapping_shl(room.max(0) as u32), room)
}

/// About `2^q / b`.
pub(crate) fn inverse(b: i32, q: i32) -> i32 {
    let (b, room) = normalize(b);
    let first = (i32::MAX >> 2) / (b >> 16);
    let error = (1i32 << 29).wrapping_sub(mul16_low(b, first)) << 3;
    let result = (first << 16).wrapping_add(mul16(error, first));
    scale(result, 61 - room - q)
}

/// About `2^q a / b`.
pub(crate) fn divide(a: i32, b: i32, q: i32) -> i32 {
    let (a, a_room) = normalize(a);
    let (b, b_room) = normalize(b);
    let first = (i32::MAX >> 2) / (b >> 16);
    let result = mul16_low(a, first);
    let rest = a.wrapping_sub(mul32(b, result) << 3);
    let result = result.wrapping_add(mul16_low(rest, first));
    scale(result, 29 + a_room - b_room - q)
}

/// About `2^(log / 128)`.
pub(crate) fn exp2(log: i32) -> i32 {
    let whole = 1i32 << (log >> 7);
    let part = log & 0x7F;
    let curved = part + mul16_low(part * (128 - part), -174);
    if log < 2048 {
        whole + ((whole * curved) >> 7)
    } else {
        whole + (whole >> 7) * curved
    }
}
