// SPDX-FileCopyrightText: 2026 Twarge LLC
// SPDX-License-Identifier: Apache-2.0

//! Text building that matches the C shim's `printf` formatting byte for byte.

use std::io::Write as _;

/// `FLT_DECIMAL_DIG` and `DBL_DECIMAL_DIG` on Apple platforms.
pub const FLT_DECIMAL_DIG: i32 = 9;
pub const DBL_DECIMAL_DIG: i32 = 17;

/// A byte buffer, the counterpart of the C shim's `HDStringBuilder`.
///
/// It holds bytes rather than a `String` because the C shim copies string
/// values through untouched; text that is not UTF-8 stays as it was.
#[derive(Default)]
pub struct Builder {
    pub bytes: Vec<u8>,
}

impl Builder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a C string: bytes up to the first NUL, as `strlen` sees them.
    pub fn push_cstr(&mut self, bytes: &[u8]) {
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        self.bytes.extend_from_slice(&bytes[..end]);
    }

    pub fn push_str(&mut self, text: &str) {
        self.push_cstr(text.as_bytes());
    }

    pub fn push_i64(&mut self, value: i64) {
        let _ = write!(self.bytes, "{value}");
    }

    pub fn push_u64(&mut self, value: u64) {
        let _ = write!(self.bytes, "{value}");
    }

    /// `hd_append_floating_value`: `%.*g` with `significant_digits`, or
    /// `DBL_DECIMAL_DIG` when that is not positive.
    pub fn push_float(&mut self, value: f64, significant_digits: i32) {
        let digits = if significant_digits <= 0 { DBL_DECIMAL_DIG } else { significant_digits };
        format_g(&mut self.bytes, value, digits);
    }
}

/// Writes `value` as C's `printf("%.*g", precision, value)` does on Apple
/// platforms (correctly rounded, `nan` without a sign, two-digit exponents).
pub fn format_g(out: &mut Vec<u8>, value: f64, precision: i32) {
    let precision = if precision <= 0 { 1 } else { precision } as usize;
    if value.is_nan() {
        out.extend_from_slice(b"nan");
        return;
    }
    if value.is_infinite() {
        out.extend_from_slice(if value < 0.0 { b"-inf" } else { b"inf" });
        return;
    }

    // The exponent %e would print at this precision, after rounding.
    let scientific = format!("{:.*e}", precision - 1, value);
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i64 = exponent.parse().unwrap_or(0);

    if exponent < -4 || exponent >= precision as i64 {
        out.extend_from_slice(strip_fraction_zeros(mantissa).as_bytes());
        out.push(b'e');
        out.push(if exponent < 0 { b'-' } else { b'+' });
        let magnitude = exponent.unsigned_abs();
        if magnitude < 10 {
            out.push(b'0');
        }
        let _ = write!(out, "{magnitude}");
    } else {
        let decimals = (precision as i64 - 1 - exponent).max(0) as usize;
        let fixed = format!("{:.*}", decimals, value);
        out.extend_from_slice(strip_fraction_zeros(&fixed).as_bytes());
    }
}

/// `%g` without `#`: trailing zeros of the fraction go, then a bare point.
fn strip_fraction_zeros(text: &str) -> &str {
    if !text.contains('.') {
        return text;
    }
    let trimmed = text.trim_end_matches('0');
    trimmed.strip_suffix('.').unwrap_or(trimmed)
}

/// `hd_copy_repeated_precision_list`.
pub fn repeated_precision_list(precision: i32, count: u64) -> Vec<u8> {
    let mut builder = Builder::new();
    for index in 0..count {
        if index > 0 {
            builder.push_str("\t");
        }
        builder.push_i64(i64::from(precision));
    }
    builder.bytes
}

/// `hd_last_path_component`.
pub fn last_path_component(path: &[u8]) -> Vec<u8> {
    if path.is_empty() || path == b"/" {
        return b"/".to_vec();
    }
    match path.iter().rposition(|&b| b == b'/') {
        Some(slash) => path[slash + 1..].to_vec(),
        None => path.to_vec(),
    }
}

/// `hd_join_path`.
pub fn join_path(parent: &str, name: &str) -> String {
    if parent.is_empty() || parent == "/" {
        format!("/{name}")
    } else {
        format!("{parent}/{name}")
    }
}

/// `hd_parent_path`.
pub fn parent_path(path: &str) -> String {
    if path.is_empty() || path == "/" {
        return "/".to_string();
    }
    match path.rfind('/') {
        None | Some(0) => "/".to_string(),
        Some(slash) => path[..slash].to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" {
        fn snprintf(buffer: *mut std::ffi::c_char, size: usize, format: *const std::ffi::c_char, ...) -> i32;
    }

    fn c_g(value: f64, precision: i32) -> String {
        let mut buffer = [0 as std::ffi::c_char; 128];
        // SAFETY: the buffer is large enough for any %.17g output and NUL-terminated by snprintf.
        unsafe {
            snprintf(buffer.as_mut_ptr(), buffer.len(), c"%.*g".as_ptr(), precision, value);
            std::ffi::CStr::from_ptr(buffer.as_ptr()).to_string_lossy().into_owned()
        }
    }

    fn rust_g(value: f64, precision: i32) -> String {
        let mut out = Vec::new();
        format_g(&mut out, value, precision);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn matches_libc_on_edge_values() {
        let values = [
            0.0, -0.0, 1.0, -1.0, 0.1, 0.5, 1e-4, 1e-5, 9.9999e-5, 123456789.0, 1e16, 1e17, 1e21,
            5e-324, 1e-310, f64::MAX, f64::MIN_POSITIVE, 1.0 / 3.0, 2.0 / 3.0, 0.125, 1e15, 99999999999999999.0,
            123456789012345680.0, 1717080000.123456, 0.30000000000000004, 1e100, 6.02214076e23, 0.000123456789,
            f64::NAN, -f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.25, 2.5, 1e-7, 100.0, 1000000.0,
        ];
        for &value in &values {
            for precision in [1, 2, 6, 9, 15, 17] {
                assert_eq!(rust_g(value, precision), c_g(value, precision), "value {value:e} precision {precision}");
            }
        }
    }

    #[test]
    fn matches_libc_on_pseudo_random_bits() {
        let mut state = 0x9e3779b97f4a7c15u64;
        for _ in 0..200_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let value = f64::from_bits(state);
            let as_f32 = f32::from_bits((state >> 32) as u32) as f64;
            assert_eq!(rust_g(value, 17), c_g(value, 17), "bits {state:#x}");
            assert_eq!(rust_g(as_f32, 9), c_g(as_f32, 9), "f32 bits {state:#x}");
            assert_eq!(rust_g(value, 15), c_g(value, 15), "bits {state:#x}");
        }
    }

    #[test]
    fn paths_match_the_c_helpers() {
        assert_eq!(parent_path("/a/b"), "/a");
        assert_eq!(parent_path("/a"), "/");
        assert_eq!(parent_path("a"), "/");
        assert_eq!(parent_path("a/b"), "a");
        assert_eq!(join_path("/", "x"), "/x");
        assert_eq!(join_path("", "x"), "/x");
        assert_eq!(join_path("/a", "x"), "/a/x");
        assert_eq!(last_path_component(b"/dir/file.h5"), b"file.h5");
        assert_eq!(last_path_component(b"/"), b"/");
        assert_eq!(last_path_component(b"name"), b"name");
    }
}
