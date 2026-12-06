// SPDX-FileCopyrightText: 2026 Twarge LLC
// SPDX-License-Identifier: Apache-2.0

//! The shim's behavior on top of hdf5-pure, ported from
//! `Sources/HDF5Shim/HiDeFHDF5.c`. Function names follow the C helpers they
//! replace; comments name the C line where the libhdf5 call was.

use std::collections::HashMap;
use std::ffi::{CString, c_char};

use hdf5_pure::{AttrValue, Dataset, Datatype, File, Group, Layout, MaxExtent};

use crate::text::{
    Builder, DBL_DECIMAL_DIG, join_path, last_path_component, parent_path, repeated_precision_list,
};
use crate::types::{
    Class, Number, class_of, decode_float, decode_number, describe, float_display_precision,
    float_roundtrip_digits, is_signed_integer, is_variable_string, memory_size,
};

pub const KIND_UNKNOWN: u32 = 0;
pub const KIND_GROUP: u32 = 1;
pub const KIND_DATASET: u32 = 2;
pub const KIND_NAMED_DATATYPE: u32 = 3;

pub const LINK_HARD: u32 = 0;

/// The state behind an `HDHDFFile *`.
pub struct ShimFile {
    pub file: File,
    pub path: Vec<u8>,
}

/// An object a path resolves to through the public hdf5-pure API.
pub enum Object {
    Group(Group),
    Dataset(Box<Dataset>),
    NamedDatatype(Datatype),
}

/// Resolves `path` to a group, a dataset or a named datatype, following hard
/// and soft links. hdf5-pure has no generic "open object" call, so this tries
/// each kind in turn. External and user-defined links do not resolve.
pub fn open_object(file: &File, path: &str) -> Option<Object> {
    if let Ok(group) = file.group(path) {
        return Some(Object::Group(group));
    }
    if let Ok(dataset) = file.dataset(path) {
        return Some(Object::Dataset(Box::new(dataset)));
    }
    if let Ok(datatype) = file.root().named_datatype(path) {
        return Some(Object::NamedDatatype(datatype));
    }
    None
}

// ---------------------------------------------------------------------------
// Object info
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct ObjectInfo {
    pub name: Vec<u8>,
    pub path: Vec<u8>,
    pub kind: u32,
    pub link_kind: u32,
    pub child_count: u64,
    pub attribute_count: u64,
    pub storage_size: u64,
    pub type_description: Vec<u8>,
    pub shape_description: Vec<u8>,
    pub link_target: Option<Vec<u8>>,
}

/// `hd_group_child_count`: `H5Gget_info().nlinks`.
///
/// hdf5-pure lists hard links only, by object kind, and parses every child's
/// object header to classify it. Soft, external and user-defined links are not
/// counted.
fn group_child_count(group: &Group) -> u64 {
    match (group.groups(), group.datasets(), group.named_datatypes()) {
        (Ok(groups), Ok(datasets), Ok(types)) => (groups.len() + datasets.len() + types.len()) as u64,
        _ => 0,
    }
}

fn object_attribute_count(object: &Object) -> u64 {
    let count = match object {
        Object::Group(group) => group.attr_datatypes().map(|m| m.len()),
        Object::Dataset(dataset) => dataset.attr_datatypes().map(|m| m.len()),
        // hdf5-pure exposes no attributes on a named datatype.
        Object::NamedDatatype(_) => Ok(0),
    };
    count.unwrap_or(0) as u64
}

/// Whether a rank-0 dataset has a null dataspace. hdf5-pure's `shape()` is empty
/// for both scalar and null dataspaces and exposes no dataspace class, so this
/// reads the (single-element or empty) selection.
fn is_null_dataspace(dataset: &Dataset) -> bool {
    matches!(dataset.read_raw_strided_region(&[], &[], &[]), Ok(bytes) if bytes.is_empty())
}

/// `hd_copy_shape_description` for a dataset.
fn dataset_shape_description(dataset: &Dataset) -> Option<String> {
    let dims = dataset.shape().ok()?;
    if dims.is_empty() {
        return Some(if is_null_dataspace(dataset) { "null" } else { "scalar" }.to_string());
    }
    let max = dataset.maxshape().ok().flatten();
    let mut text = String::new();
    for (index, dim) in dims.iter().enumerate() {
        if index > 0 {
            text.push_str(" x ");
        }
        text.push_str(&dim.to_string());
        if let Some(max) = &max
            && matches!(max.get(index), Some(MaxExtent::Unlimited))
        {
            text.push_str(" (unlimited)");
        }
    }
    Some(text)
}

/// `H5Dget_storage_size`: the compact size, the allocated contiguous size, or
/// the sum of the stored sizes of every allocated chunk.
fn dataset_storage_size(dataset: &Dataset) -> u64 {
    match dataset.layout() {
        Ok(Layout::Compact { size }) => size,
        Ok(Layout::Contiguous { address: Some(_), size }) => size,
        Ok(Layout::Chunked { .. }) => dataset
            .chunks()
            .map(|chunks| chunks.iter().map(|chunk| chunk.storage_size).sum())
            .unwrap_or(0),
        _ => 0,
    }
}

/// `hd_fill_object_info` for a hard link (or a path lookup). On failure the
/// partially filled info is returned with the error, as the C helper leaves it.
pub fn fill_object_info(
    file: &File,
    path: &str,
    name_override: Option<&str>,
    object: Option<Object>,
) -> (ObjectInfo, Option<String>) {
    let mut info = ObjectInfo {
        name: match name_override {
            Some(name) => name.as_bytes().to_vec(),
            None => last_path_component(path.as_bytes()),
        },
        path: path.as_bytes().to_vec(),
        link_kind: LINK_HARD,
        kind: KIND_UNKNOWN,
        ..ObjectInfo::default()
    };

    let object = match object.or_else(|| open_object(file, path)) {
        Some(object) => object,
        None => return (info, Some(format!("Could not inspect object at {path}"))),
    };

    info.attribute_count = object_attribute_count(&object);
    match &object {
        Object::Group(group) => {
            info.kind = KIND_GROUP;
            info.child_count = group_child_count(group);
        }
        Object::Dataset(dataset) => {
            info.kind = KIND_DATASET;
            if let Some(shape) = dataset_shape_description(dataset) {
                info.shape_description = shape.into_bytes();
            }
            if let Ok(datatype) = dataset.datatype() {
                info.type_description = describe(&datatype).into_bytes();
            }
            info.storage_size = dataset_storage_size(dataset);
        }
        Object::NamedDatatype(datatype) => {
            info.kind = KIND_NAMED_DATATYPE;
            info.type_description = describe(datatype).into_bytes();
        }
    }
    (info, None)
}

/// `HDHDFCopyChildren` without the C allocation. Children come back in
/// `strcmp` order of their names, as `H5Literate2(H5_INDEX_NAME, H5_ITER_INC)`
/// returns them.
pub fn copy_children(file: &File, group_path: &str) -> (Vec<ObjectInfo>, Option<String>) {
    let Ok(group) = file.group(group_path) else {
        return (Vec::new(), Some(format!("Could not open group {group_path}")));
    };

    let mut entries: Vec<(String, Object)> = Vec::new();
    match group.iter_groups() {
        Ok(groups) => entries.extend(groups.map(|(name, g)| (name, Object::Group(g)))),
        Err(_) => return (Vec::new(), Some("Could not read group children".to_string())),
    }
    match group.iter_datasets() {
        Ok(datasets) => entries.extend(datasets.map(|(name, d)| (name, Object::Dataset(Box::new(d))))),
        Err(_) => return (Vec::new(), Some("Could not read group children".to_string())),
    }
    match group.named_datatypes() {
        Ok(names) => {
            for name in names {
                match group.named_datatype(&name) {
                    Ok(datatype) => entries.push((name, Object::NamedDatatype(datatype))),
                    Err(_) => return (Vec::new(), Some("Could not read group children".to_string())),
                }
            }
        }
        Err(_) => return (Vec::new(), Some("Could not read group children".to_string())),
    }
    entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

    let mut items = Vec::with_capacity(entries.len());
    for (name, object) in entries {
        let child_path = join_path(group_path, &name);
        let (info, error) = fill_object_info(file, &child_path, Some(&name), Some(object));
        if let Some(error) = error {
            return (items, Some(error));
        }
        items.push(info);
    }
    (items, None)
}

// ---------------------------------------------------------------------------
// Attributes
// ---------------------------------------------------------------------------

/// Attribute values flattened into the cells the C shim formats.
enum Cells {
    Signed(Vec<i64>),
    Unsigned(Vec<u64>),
    Float(Vec<f64>),
    Strings(Vec<String>),
}

impl Cells {
    fn len(&self) -> usize {
        match self {
            Cells::Signed(v) => v.len(),
            Cells::Unsigned(v) => v.len(),
            Cells::Float(v) => v.len(),
            Cells::Strings(v) => v.len(),
        }
    }
}

/// Splits an `AttrValue` into "was the dataspace scalar" and its cells.
/// `None` for a variant the shim has no use for.
fn attr_cells(value: &AttrValue) -> Option<(bool, Cells)> {
    use AttrValue as V;
    let signed = |v: &[i64]| Cells::Signed(v.to_vec());
    Some(match value {
        V::F32(x) => (true, Cells::Float(vec![f64::from(*x)])),
        V::F32Array(v) => (false, Cells::Float(v.iter().map(|&x| f64::from(x)).collect())),
        V::F64(x) => (true, Cells::Float(vec![*x])),
        V::F64Array(v) => (false, Cells::Float(v.clone())),
        V::I8(x) => (true, signed(&[i64::from(*x)])),
        V::I8Array(v) => (false, Cells::Signed(v.iter().map(|&x| i64::from(x)).collect())),
        V::I16(x) => (true, signed(&[i64::from(*x)])),
        V::I16Array(v) => (false, Cells::Signed(v.iter().map(|&x| i64::from(x)).collect())),
        V::I32(x) => (true, signed(&[i64::from(*x)])),
        V::I32Array(v) => (false, Cells::Signed(v.iter().map(|&x| i64::from(x)).collect())),
        V::I64(x) => (true, signed(&[*x])),
        V::I64Array(v) => (false, Cells::Signed(v.clone())),
        V::U8(x) => (true, Cells::Unsigned(vec![u64::from(*x)])),
        V::U8Array(v) => (false, Cells::Unsigned(v.iter().map(|&x| u64::from(x)).collect())),
        V::U16(x) => (true, Cells::Unsigned(vec![u64::from(*x)])),
        V::U16Array(v) => (false, Cells::Unsigned(v.iter().map(|&x| u64::from(x)).collect())),
        V::U32(x) => (true, Cells::Unsigned(vec![u64::from(*x)])),
        V::U32Array(v) => (false, Cells::Unsigned(v.iter().map(|&x| u64::from(x)).collect())),
        V::U64(x) => (true, Cells::Unsigned(vec![*x])),
        V::U64Array(v) => (false, Cells::Unsigned(v.clone())),
        V::String(s) | V::AsciiString(s) | V::VarLenString(s) | V::VarLenAsciiString(s) => {
            (true, Cells::Strings(vec![s.clone()]))
        }
        V::StringSized { value, .. } | V::AsciiStringSized { value, .. } => {
            (true, Cells::Strings(vec![value.clone()]))
        }
        V::StringArray(v)
        | V::AsciiStringArray(v)
        | V::VarLenStringArray(v)
        | V::VarLenAsciiStringArray(v)
        | V::VarLenAsciiCharArray(v) => (false, Cells::Strings(v.clone())),
        V::StringArraySized { values, .. } | V::AsciiStringArraySized { values, .. } => {
            (false, Cells::Strings(values.clone()))
        }
        _ => return None,
    })
}

/// The attribute maps of an object: datatypes always, values when hdf5-pure
/// can decode every attribute of the object.
struct AttributeMaps {
    datatypes: HashMap<String, Datatype>,
    values: HashMap<String, AttrValue>,
}

fn attribute_maps_of_group(group: &Group) -> Option<AttributeMaps> {
    Some(AttributeMaps {
        datatypes: group.attr_datatypes().ok()?,
        values: group.attrs().unwrap_or_default(),
    })
}

fn attribute_maps_of_dataset(dataset: &Dataset) -> Option<AttributeMaps> {
    Some(AttributeMaps {
        datatypes: dataset.attr_datatypes().ok()?,
        values: dataset.attrs().unwrap_or_default(),
    })
}

pub struct AttributeInfo {
    pub name: Vec<u8>,
    pub type_description: Vec<u8>,
    pub shape_description: Vec<u8>,
    pub value_preview: Vec<u8>,
    pub is_value_truncated: bool,
}

/// `hd_can_preview_attribute_value`.
fn can_preview_attribute_value(datatype: &Datatype, element_count: u64, value_byte_limit: u64) -> bool {
    if element_count == 0 || element_count > 256 {
        return false;
    }
    if is_variable_string(datatype) {
        return true;
    }
    let size = memory_size(datatype);
    if size == 0 {
        return false;
    }
    element_count <= value_byte_limit / size
}

/// The attribute branch of `hd_read_values_into_builder`: every value on one
/// tab-separated line.
fn format_attribute_cells(datatype: &Datatype, cells: &Cells) -> Option<Builder> {
    let mut builder = Builder::new();
    let separator = |builder: &mut Builder, index: usize| {
        if index > 0 {
            builder.push_str("\t");
        }
    };
    match (class_of(datatype), cells) {
        (Class::Integer, Cells::Signed(values)) => {
            for (index, value) in values.iter().enumerate() {
                separator(&mut builder, index);
                builder.push_i64(*value);
            }
        }
        (Class::Integer, Cells::Unsigned(values)) => {
            for (index, value) in values.iter().enumerate() {
                separator(&mut builder, index);
                builder.push_u64(*value);
            }
        }
        (Class::Float, Cells::Float(values)) => {
            let digits = float_roundtrip_digits(datatype);
            for (index, value) in values.iter().enumerate() {
                separator(&mut builder, index);
                builder.push_float(*value, digits);
            }
        }
        (Class::String, Cells::Strings(values)) => {
            for (index, value) in values.iter().enumerate() {
                separator(&mut builder, index);
                builder.push_str(value);
            }
        }
        _ => return None,
    }
    Some(builder)
}

/// `HDHDFCopyAttributes` without the C allocation. Attributes come back in
/// `strcmp` order of their names, as `H5Aiterate2(H5_INDEX_NAME)` returns them.
pub fn copy_attributes(file: &File, object_path: &str, value_byte_limit: u64) -> (Vec<AttributeInfo>, Option<String>) {
    let Some(object) = open_object(file, object_path) else {
        return (Vec::new(), Some(format!("Could not open object {object_path}")));
    };
    let maps = match &object {
        Object::Group(group) => attribute_maps_of_group(group),
        Object::Dataset(dataset) => attribute_maps_of_dataset(dataset),
        Object::NamedDatatype(_) => Some(AttributeMaps { datatypes: HashMap::new(), values: HashMap::new() }),
    };
    let Some(maps) = maps else {
        return (Vec::new(), Some("Could not read object attributes".to_string()));
    };

    let mut names: Vec<&String> = maps.datatypes.keys().collect();
    names.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));

    let mut items = Vec::with_capacity(names.len());
    for name in names {
        let datatype = &maps.datatypes[name];
        let mut item = AttributeInfo {
            name: name.as_bytes().to_vec(),
            type_description: describe(datatype).into_bytes(),
            shape_description: Vec::new(),
            value_preview: Vec::new(),
            is_value_truncated: false,
        };

        match maps.values.get(name).and_then(attr_cells) {
            Some((scalar, cells)) => {
                let element_count = if scalar { 1 } else { cells.len() as u64 };
                // hdf5-pure flattens an attribute's rank and gives a null
                // dataspace the empty value of a zero-length one; an empty
                // array is reported as the far more common null dataspace.
                item.shape_description = if scalar {
                    b"scalar".to_vec()
                } else if element_count == 0 {
                    b"null".to_vec()
                } else {
                    element_count.to_string().into_bytes()
                };
                if can_preview_attribute_value(datatype, element_count, value_byte_limit) {
                    item.value_preview = match format_attribute_cells(datatype, &cells) {
                        Some(builder) => builder.bytes,
                        None => b"Preview unavailable for this attribute type".to_vec(),
                    };
                } else if element_count > 0 {
                    item.is_value_truncated = true;
                    item.value_preview = format!("{element_count} values").into_bytes();
                }
            }
            None => {
                // No AttrValue: a datatype hdf5-pure does not decode for
                // attributes (compound, array, reference, VLEN sequence, opaque,
                // float16...), or another attribute of the object failed to
                // decode and took the whole map with it. Neither the rank nor
                // the element count is available.
                item.shape_description = b"unknown shape".to_vec();
                item.value_preview = b"Preview unavailable for this attribute type".to_vec();
            }
        }
        items.push(item);
    }
    (items, None)
}

// ---------------------------------------------------------------------------
// Dataset values
// ---------------------------------------------------------------------------

/// A hyperslab: one start, count and stride per dimension (empty for scalar).
struct Selection {
    start: Vec<u64>,
    count: Vec<u64>,
    stride: Vec<u64>,
}

struct ReadOutput {
    text: Builder,
    labels: Option<Vec<u8>>,
    precisions: Option<Vec<u8>>,
}

fn row_column_separator(builder: &mut Builder, index: u64, column_count: u64) {
    if index > 0 {
        builder.push_str(if index.is_multiple_of(column_count) { "\n" } else { "\t" });
    }
}

/// Float values, through hdf5-pure's strided reader when it converts the
/// layout, otherwise decoded here from the raw bytes (float16, bfloat16).
fn read_float_values(dataset: &Dataset, datatype: &Datatype, selection: &Selection) -> Option<Vec<f64>> {
    if let Ok(values) = dataset.read_f64_strided_region(&selection.start, &selection.count, &selection.stride) {
        return Some(values);
    }
    let Datatype::FloatingPoint(float) = datatype else { return None };
    let raw = dataset
        .read_raw_strided_region(&selection.start, &selection.count, &selection.stride)
        .ok()?;
    let size = float.size().get() as usize;
    raw.chunks_exact(size).map(|bytes| decode_float(bytes, float)).collect()
}

/// `hd_read_values_into_builder` for a dataset. The strided hyperslab of the
/// C shim (`H5Sselect_hyperslab` + `H5Dread`) is one
/// `read_*_strided_region` call.
fn read_values(
    dataset: &Dataset,
    datatype: &Datatype,
    selection: &Selection,
    row_count: u64,
    column_count: u64,
    value_count: u64,
    want_labels: bool,
) -> Option<ReadOutput> {
    let class = class_of(datatype);
    if class == Class::Compound {
        return read_compound_values(dataset, datatype, selection, row_count, column_count, want_labels);
    }

    let mut builder = Builder::new();
    let precisions;
    match class {
        Class::Integer => {
            precisions = repeated_precision_list(0, column_count);
            if is_signed_integer(datatype) {
                let values = dataset
                    .read_i64_strided_region(&selection.start, &selection.count, &selection.stride)
                    .ok()?;
                for index in 0..value_count {
                    row_column_separator(&mut builder, index, column_count);
                    builder.push_i64(*values.get(index as usize)?);
                }
            } else {
                let values = dataset
                    .read_u64_strided_region(&selection.start, &selection.count, &selection.stride)
                    .ok()?;
                for index in 0..value_count {
                    row_column_separator(&mut builder, index, column_count);
                    builder.push_u64(*values.get(index as usize)?);
                }
            }
        }
        Class::Float => {
            let digits = float_roundtrip_digits(datatype);
            precisions = repeated_precision_list(float_display_precision(datatype), column_count);
            let values = read_float_values(dataset, datatype, selection)?;
            for index in 0..value_count {
                row_column_separator(&mut builder, index, column_count);
                builder.push_float(*values.get(index as usize)?, digits);
            }
        }
        Class::String if is_variable_string(datatype) => {
            let values = dataset
                .read_string_strided_region(&selection.start, &selection.count, &selection.stride)
                .ok()?;
            for index in 0..value_count {
                row_column_separator(&mut builder, index, column_count);
                builder.push_str(values.get(index as usize)?);
            }
            return Some(ReadOutput { text: builder, labels: None, precisions: None });
        }
        Class::String => {
            // Raw bytes cut at the first NUL (strnlen), as the C shim copies
            // them. hdf5-pure's string reader would strip space padding.
            let width = datatype.type_size() as usize;
            let raw = dataset
                .read_raw_strided_region(&selection.start, &selection.count, &selection.stride)
                .ok()?;
            for index in 0..value_count {
                row_column_separator(&mut builder, index, column_count);
                let start = (index as usize).checked_mul(width)?;
                let cell = raw.get(start..start + width)?;
                builder.push_cstr(cell);
            }
            return Some(ReadOutput { text: builder, labels: None, precisions: None });
        }
        _ => return None,
    }
    Some(ReadOutput { text: builder, labels: None, precisions: Some(precisions) })
}

struct CompoundColumn {
    name: String,
    offset: usize,
    size: usize,
    datatype: Datatype,
    roundtrip_precision: i32,
    display_precision: i32,
}

/// `hd_copy_compound_columns`: the first `max_columns` integer or float
/// members, in member order.
fn compound_columns(datatype: &Datatype, max_columns: u64) -> Vec<CompoundColumn> {
    let Datatype::Compound { members, .. } = datatype else { return Vec::new() };
    if members.is_empty() || max_columns == 0 {
        return Vec::new();
    }
    let capacity = (members.len() as u64).min(max_columns) as usize;
    let mut columns = Vec::with_capacity(capacity);
    for member in members {
        if columns.len() >= capacity {
            break;
        }
        let (roundtrip_precision, display_precision) = match class_of(&member.datatype) {
            Class::Integer => (0, 0),
            Class::Float => (float_roundtrip_digits(&member.datatype), float_display_precision(&member.datatype)),
            _ => continue,
        };
        columns.push(CompoundColumn {
            name: String::from_utf8_lossy(member.name.as_bytes()).into_owned(),
            offset: member.byte_offset as usize,
            size: member.datatype.type_size() as usize,
            datatype: member.datatype.clone(),
            roundtrip_precision,
            display_precision,
        });
    }
    columns
}

/// `hd_read_compound_values_into_builder`. hdf5-pure has no read of selected
/// compound fields, so whole records are read raw and the members decoded here.
fn read_compound_values(
    dataset: &Dataset,
    datatype: &Datatype,
    selection: &Selection,
    row_count: u64,
    column_count: u64,
    want_labels: bool,
) -> Option<ReadOutput> {
    let columns = compound_columns(datatype, column_count);
    if columns.is_empty() {
        return None;
    }
    let record_size = datatype.type_size() as usize;
    let raw = dataset
        .read_raw_strided_region(&selection.start, &selection.count, &selection.stride)
        .ok()?;

    let mut builder = Builder::new();
    for row in 0..row_count as usize {
        if row > 0 {
            builder.push_str("\n");
        }
        let record = raw.get(row.checked_mul(record_size)?..(row + 1).checked_mul(record_size)?)?;
        for (index, column) in columns.iter().enumerate() {
            if index > 0 {
                builder.push_str("\t");
            }
            let cell = record.get(column.offset..column.offset + column.size)?;
            match decode_number(cell, &column.datatype)? {
                Number::Signed(value) => builder.push_i64(value),
                Number::Unsigned(value) => builder.push_u64(value),
                Number::Float(value) => builder.push_float(value, column.roundtrip_precision),
            }
        }
    }

    let labels = want_labels.then(|| {
        let mut labels = Builder::new();
        for (index, column) in columns.iter().enumerate() {
            if index > 0 {
                labels.push_str("\t");
            }
            labels.push_str(&column.name);
        }
        labels.bytes
    });
    let mut precisions = Builder::new();
    for (index, column) in columns.iter().enumerate() {
        if index > 0 {
            precisions.push_str("\t");
        }
        precisions.push_i64(i64::from(column.display_precision));
    }
    Some(ReadOutput { text: builder, labels, precisions: Some(precisions.bytes) })
}

// ---------------------------------------------------------------------------
// X axis
// ---------------------------------------------------------------------------

pub struct XAxis {
    pub values: Vec<u8>,
    pub label: Vec<u8>,
    pub source: Vec<u8>,
    pub display_precision: i32,
}

fn c_atoi(bytes: &[u8]) -> i32 {
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim_start();
    let digits: String = trimmed
        .char_indices()
        .take_while(|(i, c)| c.is_ascii_digit() || (*i == 0 && (*c == '-' || *c == '+')))
        .map(|(_, c)| c)
        .collect();
    digits.parse().unwrap_or(0)
}

/// `hd_read_axis_dataset_values`: the strided hyperslab around line 1264.
fn read_axis_dataset_values(axis: &Dataset, start_row: u64, row_count: u64, row_stride: u64) -> Option<(Vec<u8>, i32)> {
    if row_count == 0 {
        return None;
    }
    let row_stride = row_stride.max(1);
    let datatype = axis.datatype().ok()?;
    let dims = axis.shape().ok()?;
    if dims.len() != 1 || start_row >= dims[0] {
        return None;
    }
    let available_rows = dims[0] - start_row;
    let strided_rows = ((available_rows - 1) / row_stride) + 1;
    let rows = strided_rows.min(row_count);
    if rows != row_count {
        return None;
    }
    let selection = Selection { start: vec![start_row], count: vec![rows], stride: vec![row_stride] };
    let output = read_values(axis, &datatype, &selection, rows, 1, rows, false)?;
    let values: Vec<u8> = output.text.bytes.iter().map(|&b| if b == b'\n' { b'\t' } else { b }).collect();
    let precision = match &output.precisions {
        Some(precisions) => c_atoi(precisions),
        None if class_of(&datatype) == Class::Float => float_display_precision(&datatype),
        None => 0,
    };
    Some((values, precision))
}

/// `hd_copy_named_time_axis`: a sibling dataset named `time`.
fn named_time_axis(file: &File, dataset_path: &str, start_row: u64, row_count: u64, row_stride: u64) -> Option<XAxis> {
    let time_path = join_path(&parent_path(dataset_path), "time");
    let axis = file.dataset(&time_path).ok()?;
    let (values, display_precision) = read_axis_dataset_values(&axis, start_row, row_count, row_stride)?;
    Some(XAxis { values, label: b"time".to_vec(), source: b"time".to_vec(), display_precision })
}

unsafe extern "C" {
    fn strtod(text: *const c_char, end: *mut *mut c_char) -> f64;
}

/// C `strtod` with its "did it parse anything" check.
fn c_strtod(text: &str) -> Option<f64> {
    let end = text.find('\0').unwrap_or(text.len());
    let owned = CString::new(&text[..end]).ok()?;
    let mut end_pointer: *mut c_char = std::ptr::null_mut();
    // SAFETY: `owned` is a valid NUL-terminated string that outlives the call,
    // and `end_pointer` is a valid out pointer.
    let value = unsafe { strtod(owned.as_ptr(), &mut end_pointer) };
    if end_pointer.cast_const() == owned.as_ptr() { None } else { Some(value) }
}

/// `hd_read_numeric_scalar_attribute`.
fn read_numeric_scalar_attribute(maps: Option<&AttributeMaps>, name: &str) -> Option<f64> {
    let maps = maps?;
    let datatype = maps.datatypes.get(name)?;
    let (_, cells) = attr_cells(maps.values.get(name)?)?;
    if cells.len() != 1 {
        return None;
    }
    match (class_of(datatype), &cells) {
        (Class::Float, Cells::Float(v)) => Some(v[0]),
        (Class::Integer, Cells::Signed(v)) => Some(v[0] as f64),
        (Class::Integer, Cells::Unsigned(v)) => Some(v[0] as f64),
        (Class::String, Cells::Strings(v)) => c_strtod(&v[0]),
        _ => None,
    }
}

/// `hd_copy_attribute_time_axis`: `sampling_rate` / `start_time` attributes on
/// the dataset or its parent group.
fn attribute_time_axis(
    file: &File,
    dataset: &Dataset,
    dataset_path: &str,
    start_row: u64,
    row_count: u64,
    row_stride: u64,
) -> Option<XAxis> {
    let own = attribute_maps_of_dataset(dataset);
    let parent = file.group(&parent_path(dataset_path)).ok().and_then(|g| attribute_maps_of_group(&g));
    let find = |name: &str| {
        read_numeric_scalar_attribute(own.as_ref(), name).or_else(|| read_numeric_scalar_attribute(parent.as_ref(), name))
    };

    let sampling_rate = find("sampling_rate").filter(|&rate| rate > 0.0)?;
    let start_time = find("start_time").unwrap_or(0.0);
    if row_count == 0 {
        return None;
    }
    let row_stride = row_stride.max(1);
    let mut builder = Builder::new();
    for row in 0..row_count {
        if row > 0 {
            builder.push_str("\t");
        }
        let offset = start_row.wrapping_add(row.wrapping_mul(row_stride));
        builder.push_float(start_time + (offset as f64 / sampling_rate), DBL_DECIMAL_DIG);
    }
    Some(XAxis {
        values: builder.bytes,
        label: b"time".to_vec(),
        source: b"sampling_rate/start_time".to_vec(),
        display_precision: DBL_DECIMAL_DIG,
    })
}

/// `hd_copy_preview_x_axis`.
///
/// The dimension-scale fallback (`hd_copy_dimension_scale_axis`) is not
/// ported: it reads the `DIMENSION_LIST` attribute, a VLEN sequence of object
/// references, and dereferences the first one. hdf5-pure decodes neither VLEN
/// sequences nor references in attributes, so there is nothing to follow.
fn preview_x_axis(
    file: &File,
    dataset: &Dataset,
    dataset_path: &str,
    start_row: u64,
    row_count: u64,
    row_stride: u64,
) -> XAxis {
    if let Some(axis) = named_time_axis(file, dataset_path, start_row, row_count, row_stride) {
        return axis;
    }
    if let Some(axis) = attribute_time_axis(file, dataset, dataset_path, start_row, row_count, row_stride) {
        return axis;
    }
    XAxis { values: Vec::new(), label: Vec::new(), source: Vec::new(), display_precision: 0 }
}

// ---------------------------------------------------------------------------
// Previews
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct Preview {
    pub text: Option<Vec<u8>>,
    pub summary: Option<Vec<u8>>,
    pub column_labels: Option<Vec<u8>>,
    pub column_display_precisions: Option<Vec<u8>>,
    pub x_axis_label: Option<Vec<u8>>,
    pub x_axis_values: Option<Vec<u8>>,
    pub x_axis_source: Option<Vec<u8>>,
    pub x_axis_display_precision: i32,
    pub start_row: u64,
    pub row_stride: u64,
    pub row_count: u64,
    pub column_count: u64,
    pub total_row_count: u64,
    pub total_column_count: u64,
    pub is_truncated: bool,
    pub error_message: Option<String>,
}

impl Preview {
    fn error(message: String) -> Self {
        Preview { error_message: Some(message), ..Preview::default() }
    }

    fn set_empty_strings(&mut self) {
        self.text = Some(Vec::new());
        self.column_labels = Some(Vec::new());
        self.column_display_precisions = Some(Vec::new());
        self.x_axis_label = Some(Vec::new());
        self.x_axis_values = Some(Vec::new());
        self.x_axis_source = Some(Vec::new());
        self.x_axis_display_precision = 0;
    }
}

pub struct WindowRequest<'a> {
    pub start_row: u64,
    pub max_rows: u64,
    pub max_columns: u64,
    pub max_scalar_values: u64,
    pub sample_full_range: bool,
    pub sample_row_count: u64,
    pub slice_starts: &'a [u64],
}

/// `hd_copy_dataset_preview_window`.
pub fn dataset_preview_window(file: &File, dataset_path: Option<&str>, request: WindowRequest<'_>) -> Preview {
    let dataset_path = match dataset_path {
        Some(path) if !path.is_empty() => path,
        _ => return Preview::error("No dataset path was provided".to_string()),
    };
    let start_row = request.start_row;
    let max_rows = if request.max_rows == 0 { 200 } else { request.max_rows };
    let max_columns = if request.max_columns == 0 { 32 } else { request.max_columns };
    let max_scalar_values = if request.max_scalar_values == 0 { 4096 } else { request.max_scalar_values };
    let sample_full_range = request.sample_full_range;

    let Ok(dataset) = file.dataset(dataset_path) else {
        return Preview::error(format!("Could not open dataset {dataset_path}"));
    };
    let (Ok(datatype), Ok(dims)) = (dataset.datatype(), dataset.shape()) else {
        return Preview::error(format!("Could not inspect dataset {dataset_path}"));
    };
    let rank = dims.len();

    let total_elements: u64 = if rank == 0 {
        if is_null_dataspace(&dataset) { 0 } else { 1 }
    } else {
        dims.iter().fold(1u64, |acc, &d| acc.wrapping_mul(d))
    };
    let is_compound = class_of(&datatype) == Class::Compound;
    let member_count = match &datatype {
        Datatype::Compound { members, .. } => members.len() as u64,
        _ => 0,
    };
    let mut total_rows: u64 = if rank == 0 { 1 } else { 0 };
    let mut total_columns: u64 = 1;
    if rank > 0 {
        total_rows = dims[0];
        if is_compound {
            total_columns = member_count;
        } else if rank > 1 {
            total_columns = dims[1];
        }
    } else if is_compound {
        total_columns = member_count;
    }

    let mut preview = Preview {
        start_row,
        row_stride: 1,
        total_row_count: total_rows,
        total_column_count: total_columns,
        ..Preview::default()
    };

    let available_rows_from_start = total_rows.saturating_sub(start_row);
    let mut sample_available_rows = available_rows_from_start;
    if sample_full_range && request.sample_row_count > 0 && request.sample_row_count < sample_available_rows {
        sample_available_rows = request.sample_row_count;
    }

    let mut row_stride: u64 = 1;
    if sample_full_range && sample_available_rows > max_rows && max_rows > 0 {
        row_stride = sample_available_rows.wrapping_add(max_rows).wrapping_sub(1) / max_rows;
        if row_stride == 0 {
            row_stride = 1;
        }
    }
    preview.row_stride = row_stride;

    if total_elements == 0 || start_row >= total_rows {
        preview.set_empty_strings();
        preview.summary = Some(if total_elements == 0 {
            b"Empty dataset".to_vec()
        } else {
            format!("No rows at offset {start_row}").into_bytes()
        });
        preview.row_count = 0;
        preview.column_count = total_columns.min(max_columns);
        preview.is_truncated = start_row < total_rows;
        return preview;
    }

    let mut rows: u64 = 1;
    let mut columns: u64 = 1;
    let mut value_count: u64 = 1;
    let mut selection = Selection { start: vec![0; rank], count: vec![1; rank], stride: vec![1; rank] };

    if rank > 0 {
        selection.stride[0] = row_stride;
        let available_rows = if sample_full_range { sample_available_rows } else { available_rows_from_start };
        let strided_rows = ((available_rows - 1) / row_stride) + 1;

        if is_compound {
            rows = strided_rows.min(max_rows);
            columns = compound_columns(&datatype, total_columns.min(max_columns)).len() as u64;
            if columns == 0 {
                columns = total_columns.min(max_columns);
            }
            if rows.checked_mul(columns).is_none_or(|product| product > max_scalar_values) {
                rows = max_scalar_values.checked_div(columns).unwrap_or(0);
                if rows == 0 {
                    rows = 1;
                }
            }
            selection.start[0] = start_row;
            selection.count[0] = rows;
        } else if rank == 1 {
            let limit = max_rows.min(max_scalar_values);
            rows = strided_rows.min(limit);
            columns = 1;
            selection.start[0] = start_row;
            selection.count[0] = rows;
        } else {
            rows = strided_rows.min(max_rows);
            columns = total_columns.min(max_columns);
            if rows.checked_mul(columns).is_none_or(|product| product > max_scalar_values) {
                columns = max_scalar_values.checked_div(rows).unwrap_or(0);
                if columns == 0 {
                    columns = 1;
                }
            }
            selection.start[0] = start_row;
            selection.count[0] = rows;
            selection.count[1] = columns;

            // Pin every dimension past the first two to a caller-chosen slice
            // index (defaulting to 0), so 3D+ datasets show one 2D plane at a time.
            for index in 2..rank {
                let mut slice_index = request.slice_starts.get(index - 2).copied().unwrap_or(0);
                if dims[index] > 0 && slice_index >= dims[index] {
                    slice_index = dims[index] - 1;
                }
                selection.start[index] = slice_index;
            }
        }
        value_count = rows.wrapping_mul(columns);
    }

    match read_values(&dataset, &datatype, &selection, rows, columns, value_count, true) {
        Some(output) => {
            let axis = preview_x_axis(file, &dataset, dataset_path, start_row, rows, row_stride);
            preview.text = Some(output.text.bytes);
            preview.column_labels = Some(output.labels.unwrap_or_default());
            preview.column_display_precisions = Some(output.precisions.unwrap_or_default());
            preview.x_axis_label = Some(axis.label);
            preview.x_axis_values = Some(axis.values);
            preview.x_axis_source = Some(axis.source);
            preview.x_axis_display_precision = axis.display_precision;
            preview.start_row = start_row;
            preview.row_stride = row_stride;
            preview.row_count = rows;
            preview.column_count = columns;
            preview.total_row_count = total_rows;
            preview.total_column_count = total_columns;
            preview.is_truncated =
                start_row.wrapping_add(rows) < total_rows || columns < total_columns || total_elements > value_count;
            let last_row = start_row.wrapping_add((rows - 1).wrapping_mul(row_stride)).wrapping_add(1);
            preview.summary = Some(
                if sample_full_range && row_stride > 1 {
                    format!("Sampled {rows} rows across {sample_available_rows} rows (stride {row_stride})")
                } else if rank <= 1 && !is_compound {
                    format!("Showing values {}-{last_row} of {total_rows}", start_row.wrapping_add(1))
                } else {
                    format!(
                        "Showing rows {}-{last_row}, columns 1-{columns} of {total_rows} x {total_columns}",
                        start_row.wrapping_add(1)
                    )
                }
                .into_bytes(),
            );
        }
        None => {
            preview.set_empty_strings();
            preview.summary = Some(format!("Preview unavailable for {} datasets", describe(&datatype)).into_bytes());
            preview.start_row = start_row;
            preview.row_stride = row_stride;
            preview.row_count = 0;
            preview.column_count = 0;
            preview.total_row_count = total_rows;
            preview.total_column_count = total_columns;
            preview.is_truncated = true;
        }
    }
    preview
}

// ---------------------------------------------------------------------------
// Image
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct Image {
    pub rgba: Option<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub channels: u32,
    pub source_width: u64,
    pub source_height: u64,
    pub is_downsampled: bool,
    pub is_normalized: bool,
    pub min_value: f64,
    pub max_value: f64,
    pub error_message: Option<String>,
}

/// `hd_clamp_to_byte`.
fn clamp_to_byte(value: f64) -> u8 {
    if value.is_nan() || value <= 0.0 {
        return 0;
    }
    if value >= 255.0 {
        return 255;
    }
    (value + 0.5) as u8
}

fn image_error(message: impl Into<String>) -> Image {
    Image { error_message: Some(message.into()), ..Image::default() }
}

/// Samples as `float`, the C shim's `H5T_NATIVE_FLOAT` read.
fn read_image_samples(dataset: &Dataset, datatype: &Datatype, selection: &Selection) -> Option<Vec<f32>> {
    if let Ok(values) = dataset.read_f32_strided_region(&selection.start, &selection.count, &selection.stride) {
        return Some(values);
    }
    read_float_values(dataset, datatype, selection).map(|values| values.into_iter().map(|v| v as f32).collect())
}

/// `HDHDFCopyDatasetImage` without the C allocation. The 2-D strided
/// hyperslab around line 2112 is one `read_f32_strided_region` call.
pub fn dataset_image(file: &File, dataset_path: Option<&str>, max_dimension: u32) -> Image {
    let dataset_path = match dataset_path {
        Some(path) if !path.is_empty() => path,
        _ => return image_error("No dataset path was provided"),
    };
    let max_dimension = if max_dimension == 0 { 2048 } else { max_dimension };

    let Ok(dataset) = file.dataset(dataset_path) else {
        return image_error(format!("Could not open dataset {dataset_path}"));
    };
    let (Ok(datatype), Ok(dims)) = (dataset.datatype(), dataset.shape()) else {
        return image_error(format!("Could not inspect dataset {dataset_path}"));
    };

    let class = class_of(&datatype);
    if class != Class::Integer && class != Class::Float {
        return image_error("This dataset isn't numeric, so it can't be shown as an image.");
    }
    let rank = dims.len();
    if rank != 2 && rank != 3 {
        return image_error(format!("Only 2D and 3D datasets can be shown as an image (this one is {rank}D)."));
    }

    let source_height = dims[0];
    let source_width = dims[1];
    let channels = if rank == 3 { dims[2] } else { 1 };
    if source_height == 0 || source_width == 0 {
        return image_error("This dataset is empty.");
    }
    if rank == 3 && !(1..=4).contains(&channels) {
        return image_error(format!(
            "A 3D dataset needs 1-4 channels in its last dimension to be shown as an image (this one has {channels})."
        ));
    }

    let max_side = source_width.max(source_height);
    let mut stride: u64 = 1;
    if max_side > u64::from(max_dimension) {
        stride = (max_side + u64::from(max_dimension) - 1) / u64::from(max_dimension);
    }
    let out_height = (source_height - 1) / stride + 1;
    let out_width = (source_width - 1) / stride + 1;

    let selection = if rank == 3 {
        Selection { start: vec![0, 0, 0], count: vec![out_height, out_width, channels], stride: vec![stride, stride, 1] }
    } else {
        Selection { start: vec![0, 0], count: vec![out_height, out_width], stride: vec![stride, stride] }
    };
    let Some(samples) = read_image_samples(&dataset, &datatype, &selection) else {
        return image_error("Could not read image data");
    };
    let sample_count = (out_height * out_width * channels) as usize;
    if samples.len() < sample_count {
        return image_error("Could not read image data");
    }

    // 8-bit unsigned data is already display-ready and passes through untouched;
    // everything else is min/max scaled into 0..255 over its colour channels.
    let is_uint8 = matches!(&datatype, Datatype::FixedPoint(f) if f.size().get() == 1 && !f.layout().signed());
    let has_alpha = channels == 2 || channels == 4;
    let alpha_channel = channels - 1;

    let mut min_value = 0.0f64;
    let mut max_value = 255.0f64;
    if !is_uint8 {
        let mut have_extent = false;
        for (index, &value) in samples.iter().take(sample_count).enumerate() {
            if has_alpha && index as u64 % channels == alpha_channel {
                continue; // don't let alpha skew the colour range
            }
            if value.is_nan() {
                continue;
            }
            let value = f64::from(value);
            if !have_extent {
                min_value = value;
                max_value = value;
                have_extent = true;
            } else if value < min_value {
                min_value = value;
            } else if value > max_value {
                max_value = value;
            }
        }
        if !have_extent {
            min_value = 0.0;
            max_value = 1.0;
        }
    }
    let range = max_value - min_value;
    let scale = if range > 0.0 { 255.0 / range } else { 0.0 };

    let pixel_count = (out_width * out_height) as usize;
    let channels_usize = channels as usize;
    let mut rgba = vec![0u8; pixel_count * 4];
    for pixel in 0..pixel_count {
        let source = &samples[pixel * channels_usize..pixel * channels_usize + channels_usize];
        let mut component = [0u8; 3];
        for (c, slot) in component.iter_mut().enumerate() {
            // grayscale (1/2 channels) replicates channel 0 across R/G/B.
            let source_channel = if channels >= 3 { c } else { 0 };
            let value = f64::from(source[source_channel]);
            *slot = if is_uint8 { clamp_to_byte(value) } else { clamp_to_byte((value - min_value) * scale) };
        }
        let mut alpha: u32 = 255;
        if has_alpha && is_uint8 {
            alpha = u32::from(clamp_to_byte(f64::from(source[alpha_channel as usize])));
        }
        // Premultiply so the buffer matches kCGImageAlphaPremultipliedLast.
        let out = &mut rgba[pixel * 4..pixel * 4 + 4];
        out[0] = ((u32::from(component[0]) * alpha + 127) / 255) as u8;
        out[1] = ((u32::from(component[1]) * alpha + 127) / 255) as u8;
        out[2] = ((u32::from(component[2]) * alpha + 127) / 255) as u8;
        out[3] = alpha as u8;
    }

    Image {
        rgba: Some(rgba),
        width: out_width as u32,
        height: out_height as u32,
        channels: channels as u32,
        source_width,
        source_height,
        is_downsampled: stride > 1,
        is_normalized: !is_uint8,
        min_value,
        max_value,
        error_message: None,
    }
}
