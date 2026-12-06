// SPDX-FileCopyrightText: 2026 Twarge LLC
// SPDX-License-Identifier: Apache-2.0

//! Datatype classification and descriptions in libhdf5's terms, and decoding of
//! single numeric elements the shim reads as raw bytes (compound members, and
//! the float layouts hdf5-pure does not convert).

use hdf5_pure::{
    Datatype, DatatypeByteOrder, FixedPointType, FloatingPointType, MantissaNormalization,
    VariableLengthType,
};

use crate::text::{DBL_DECIMAL_DIG, FLT_DECIMAL_DIG};

/// The `H5T_class_t` a libhdf5 caller would see for a datatype.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Integer,
    Float,
    String,
    Bitfield,
    Opaque,
    Compound,
    Reference,
    Enum,
    Vlen,
    Array,
    /// `H5T_TIME`, `H5T_COMPLEX` and anything newer: the C shim's `default:` arm.
    Other,
}

pub fn class_of(datatype: &Datatype) -> Class {
    match datatype {
        Datatype::FixedPoint(_) => Class::Integer,
        Datatype::FloatingPoint(_) => Class::Float,
        Datatype::String { .. } => Class::String,
        Datatype::BitField(_) => Class::Bitfield,
        Datatype::Opaque { .. } => Class::Opaque,
        Datatype::Compound { .. } => Class::Compound,
        Datatype::Reference { .. } => Class::Reference,
        Datatype::Enumeration(_) => Class::Enum,
        Datatype::VariableLength(VariableLengthType::String(_)) => Class::String,
        Datatype::VariableLength(_) => Class::Vlen,
        Datatype::Array { .. } => Class::Array,
        _ => Class::Other,
    }
}

/// `H5Tis_variable_str`.
pub fn is_variable_string(datatype: &Datatype) -> bool {
    matches!(datatype, Datatype::VariableLength(VariableLengthType::String(_)))
}

pub fn is_signed_integer(datatype: &Datatype) -> bool {
    matches!(datatype, Datatype::FixedPoint(fixed) if fixed.layout().signed())
}

/// `H5Tget_size` of the in-memory copy `H5Dget_type`/`H5Aget_type` return.
pub fn memory_size(datatype: &Datatype) -> u64 {
    match datatype {
        // char * for a variable-length string, hvl_t for a sequence.
        Datatype::VariableLength(VariableLengthType::String(_)) => 8,
        Datatype::VariableLength(_) => 16,
        // hobj_ref_t for an 8-byte object reference, H5R_ref_t otherwise.
        Datatype::Reference { size, .. } => {
            if *size <= 8 {
                8
            } else {
                64
            }
        }
        Datatype::Array { base_type, dimensions } => {
            let count = dimensions.iter().fold(1u64, |acc, &d| acc.saturating_mul(u64::from(d)));
            memory_size(base_type).saturating_mul(count)
        }
        other => u64::from(other.type_size()),
    }
}

/// `hd_copy_datatype_description`.
pub fn describe(datatype: &Datatype) -> String {
    let bits = |bytes: u32| u64::from(bytes) * 8;
    match datatype {
        Datatype::FixedPoint(fixed) => {
            let prefix = if fixed.layout().signed() { "signed" } else { "unsigned" };
            format!("{prefix} {}-bit integer", bits(fixed.size().get()))
        }
        Datatype::FloatingPoint(float) => format!("{}-bit float", bits(float.size().get())),
        Datatype::String { size, .. } => format!("fixed-length string[{size}]"),
        Datatype::VariableLength(VariableLengthType::String(_)) => "variable-length string".to_string(),
        Datatype::BitField(bitfield) => format!("{}-bit bitfield", bits(bitfield.size().get())),
        Datatype::Opaque { size, .. } => format!("opaque[{size}]"),
        Datatype::Compound { members, .. } => format!("compound ({} members)", members.len()),
        Datatype::Reference { .. } => "reference".to_string(),
        Datatype::Enumeration(enumeration) => format!("enum ({}-bit)", bits(enumeration.size().get())),
        Datatype::VariableLength(_) => "variable-length sequence".to_string(),
        Datatype::Array { .. } => "array".to_string(),
        _ => "unknown datatype".to_string(),
    }
}

/// `hd_float_roundtrip_digits`.
pub fn float_roundtrip_digits(datatype: &Datatype) -> i32 {
    if datatype.type_size() <= 4 { 9 } else { 17 }
}

/// `hd_float_display_precision`.
pub fn float_display_precision(datatype: &Datatype) -> i32 {
    if datatype.type_size() <= 4 { FLT_DECIMAL_DIG } else { DBL_DECIMAL_DIG }
}

/// A numeric element decoded the way libhdf5 converts it to `long long`,
/// `unsigned long long` or `double`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Number {
    Signed(i64),
    Unsigned(u64),
    Float(f64),
}

fn element_bits(bytes: &[u8], order: DatatypeByteOrder) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let mut value = 0u64;
    match order {
        DatatypeByteOrder::LittleEndian => {
            for (index, &byte) in bytes.iter().enumerate() {
                value |= u64::from(byte) << (8 * index);
            }
        }
        DatatypeByteOrder::BigEndian => {
            for &byte in bytes {
                value = (value << 8) | u64::from(byte);
            }
        }
        _ => return None,
    }
    Some(value)
}

fn low_mask(bits: u32) -> u64 {
    if bits >= 64 { u64::MAX } else { (1u64 << bits) - 1 }
}

pub fn decode_fixed(bytes: &[u8], fixed: &FixedPointType) -> Option<Number> {
    let raw = element_bits(bytes, fixed.byte_order())?;
    let layout = fixed.layout();
    let offset = u32::from(layout.bit_offset());
    let precision = u32::from(layout.bit_precision());
    if precision == 0 || offset + precision > 64 {
        return None;
    }
    let value = (raw >> offset) & low_mask(precision);
    if layout.signed() {
        let shift = 64 - precision;
        Some(Number::Signed(((value << shift) as i64) >> shift))
    } else {
        Some(Number::Unsigned(value))
    }
}

/// Decodes any HDF5 floating-point layout up to 8 bytes into a double, as
/// libhdf5's soft float conversion does. Covers float16 and bfloat16, which
/// hdf5-pure's numeric readers reject.
pub fn decode_float(bytes: &[u8], float: &FloatingPointType) -> Option<f64> {
    let raw = element_bits(bytes, float.byte_order())?;
    let layout = float.layout();
    let size = float.size().get();
    if size == 4 && is_ieee(float, 31, 23, 8, 0, 23, 127) {
        return Some(f64::from(f32::from_bits(raw as u32)));
    }
    if size == 8 && is_ieee(float, 63, 52, 11, 0, 52, 1023) {
        return Some(f64::from_bits(raw));
    }
    let offset = u32::from(layout.bit_offset());
    let bits = raw >> offset;
    let sign = (bits >> layout.sign_location()) & 1 == 1;
    let exponent_size = u32::from(layout.exponent_size());
    let mantissa_size = u32::from(layout.mantissa_size());
    if exponent_size == 0 || exponent_size > 16 || mantissa_size > 60 {
        return None;
    }
    let exponent = (bits >> layout.exponent_location()) & low_mask(exponent_size);
    let mantissa = (bits >> layout.mantissa_location()) & low_mask(mantissa_size);
    let bias = i64::from(layout.exponent_bias());
    let fraction = mantissa as f64 / (2f64).powi(mantissa_size as i32);
    let magnitude = if exponent == low_mask(exponent_size) {
        if mantissa == 0 { f64::INFINITY } else { f64::NAN }
    } else {
        match layout.mantissa_normalization() {
            MantissaNormalization::ImpliedLeadingOne => {
                if exponent == 0 {
                    fraction * (2f64).powi((1 - bias) as i32)
                } else {
                    (1.0 + fraction) * (2f64).powi((exponent as i64 - bias) as i32)
                }
            }
            _ => fraction * (2f64).powi((exponent as i64 - bias) as i32),
        }
    };
    Some(if sign { -magnitude } else { magnitude })
}

fn is_ieee(
    float: &FloatingPointType,
    sign: u8,
    exponent_location: u8,
    exponent_size: u8,
    mantissa_location: u8,
    mantissa_size: u8,
    bias: u32,
) -> bool {
    let layout = float.layout();
    layout.bit_offset() == 0
        && layout.sign_location() == sign
        && layout.exponent_location() == exponent_location
        && layout.exponent_size() == exponent_size
        && layout.mantissa_location() == mantissa_location
        && layout.mantissa_size() == mantissa_size
        && layout.exponent_bias() == bias
        && matches!(layout.mantissa_normalization(), MantissaNormalization::ImpliedLeadingOne)
}

/// Decodes one numeric element of an integer or floating-point datatype.
pub fn decode_number(bytes: &[u8], datatype: &Datatype) -> Option<Number> {
    match datatype {
        Datatype::FixedPoint(fixed) => decode_fixed(bytes, fixed),
        Datatype::FloatingPoint(float) => decode_float(bytes, float).map(Number::Float),
        _ => None,
    }
}
