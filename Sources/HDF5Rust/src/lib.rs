// SPDX-FileCopyrightText: 2026 Twarge LLC
// SPDX-License-Identifier: Apache-2.0

//! A drop-in replacement for `Sources/HDF5Shim` built on hdf5-pure.
//!
//! This exports the 18 functions of `Sources/HDF5Shim/include/HiDeFHDF5.h` with
//! the same signatures, struct layouts, ownership rules and error strings.
//! Every string and array it returns is allocated with `malloc` and released by
//! the matching `HDHDFFree*` function (or `free`). No panic crosses the C
//! boundary: each entry point catches it and reports it as an error string.
//!
//! # Safety
//!
//! The caller contract is the C header's: `HDHDFFile` pointers come from
//! `HDHDFOpenFile` and are not used after `HDHDFCloseFile`; paths are NULL or
//! NUL-terminated; out-parameters are NULL or writable; structs passed to the
//! `HDHDFFree*` functions came from this library (or are zeroed) and are freed
//! once.

#![allow(non_snake_case, non_camel_case_types)]
// The crate-level Safety section above covers every exported function.
#![allow(clippy::missing_safety_doc)]

mod shim;
mod text;
mod types;

use std::any::Any;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

use shim::{ShimFile, WindowRequest};

// ---------------------------------------------------------------------------
// C types (HiDeFHDF5.h)
// ---------------------------------------------------------------------------

/// `HDHDFFile`, opaque to C.
pub struct HDHDFFile(ShimFile);

pub type HDHDFObjectKind = u32;
pub type HDHDFLinkKind = u32;

#[repr(C)]
pub struct HDHDFObjectInfo {
    pub name: *mut c_char,
    pub path: *mut c_char,
    pub kind: HDHDFObjectKind,
    pub linkKind: HDHDFLinkKind,
    pub childCount: u64,
    pub attributeCount: u64,
    pub storageSize: u64,
    pub typeDescription: *mut c_char,
    pub shapeDescription: *mut c_char,
    pub linkTarget: *mut c_char,
}

#[repr(C)]
pub struct HDHDFObjectList {
    pub items: *mut HDHDFObjectInfo,
    pub count: usize,
    pub errorMessage: *mut c_char,
}

#[repr(C)]
pub struct HDHDFAttributeInfo {
    pub name: *mut c_char,
    pub typeDescription: *mut c_char,
    pub shapeDescription: *mut c_char,
    pub valuePreview: *mut c_char,
    pub isValueTruncated: bool,
}

#[repr(C)]
pub struct HDHDFAttributeList {
    pub items: *mut HDHDFAttributeInfo,
    pub count: usize,
    pub errorMessage: *mut c_char,
}

#[repr(C)]
pub struct HDHDFDatasetPreview {
    pub text: *mut c_char,
    pub summary: *mut c_char,
    pub columnLabels: *mut c_char,
    pub columnDisplayPrecisions: *mut c_char,
    pub xAxisLabel: *mut c_char,
    pub xAxisValues: *mut c_char,
    pub xAxisSource: *mut c_char,
    pub xAxisDisplayPrecision: c_int,
    pub startRow: u64,
    pub rowStride: u64,
    pub rowCount: u64,
    pub columnCount: u64,
    pub totalRowCount: u64,
    pub totalColumnCount: u64,
    pub isTruncated: bool,
    pub errorMessage: *mut c_char,
}

#[repr(C)]
pub struct HDHDFDatasetImage {
    pub rgba: *mut u8,
    pub width: u32,
    pub height: u32,
    pub channels: u32,
    pub sourceWidth: u64,
    pub sourceHeight: u64,
    pub isDownsampled: bool,
    pub isNormalized: bool,
    pub minValue: f64,
    pub maxValue: f64,
    pub errorMessage: *mut c_char,
}

// The layouts clang gives the C structs on every Apple target (LP64).
const _: () = assert!(size_of::<HDHDFObjectInfo>() == 72);
const _: () = assert!(size_of::<HDHDFObjectList>() == 24);
const _: () = assert!(size_of::<HDHDFAttributeInfo>() == 40);
const _: () = assert!(size_of::<HDHDFAttributeList>() == 24);
const _: () = assert!(size_of::<HDHDFDatasetPreview>() == 128);
const _: () = assert!(size_of::<HDHDFDatasetImage>() == 72);
const _: () = assert!(std::mem::offset_of!(HDHDFDatasetPreview, startRow) == 64);
const _: () = assert!(std::mem::offset_of!(HDHDFDatasetPreview, errorMessage) == 120);
const _: () = assert!(std::mem::offset_of!(HDHDFDatasetImage, minValue) == 48);

// ---------------------------------------------------------------------------
// C allocation
// ---------------------------------------------------------------------------

unsafe extern "C" {
    fn malloc(size: usize) -> *mut c_void;
    fn free(pointer: *mut c_void);
}

/// A `malloc`ed, NUL-terminated copy of `bytes` (cut at an interior NUL, as
/// any C string is). NULL only if `malloc` fails.
fn c_string(bytes: &[u8]) -> *mut c_char {
    let length = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    // SAFETY: malloc returns either NULL or a buffer of `length + 1` bytes, which
    // the copy and the terminator stay within.
    unsafe {
        let pointer = malloc(length + 1).cast::<u8>();
        if pointer.is_null() {
            return ptr::null_mut();
        }
        ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, length);
        *pointer.add(length) = 0;
        pointer.cast()
    }
}

fn c_string_opt(bytes: Option<&[u8]>) -> *mut c_char {
    bytes.map_or(ptr::null_mut(), c_string)
}

/// A `malloc`ed array holding `items`, or NULL when it is empty (the C shim
/// never allocates for zero items).
fn c_array<T>(items: Vec<T>) -> (*mut T, usize) {
    if items.is_empty() {
        return (ptr::null_mut(), 0);
    }
    let count = items.len();
    // SAFETY: the buffer holds `count` elements of `T`; each is moved in once,
    // and the Vec's own buffer is released without dropping the moved values.
    unsafe {
        let pointer = malloc(count * size_of::<T>()).cast::<T>();
        if pointer.is_null() {
            return (ptr::null_mut(), 0);
        }
        let mut items = std::mem::ManuallyDrop::new(items);
        ptr::copy_nonoverlapping(items.as_ptr(), pointer, count);
        items.set_len(0);
        std::mem::ManuallyDrop::drop(&mut items);
        (pointer, count)
    }
}

unsafe fn free_c<T>(pointer: *mut T) {
    if !pointer.is_null() {
        // SAFETY: every pointer this library hands out came from malloc.
        unsafe { free(pointer.cast()) };
    }
}

/// Reads a C path argument. Invalid UTF-8 is replaced, since hdf5-pure takes
/// `&str` paths.
unsafe fn c_path(pointer: *const c_char) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the caller passes a NUL-terminated string, as the C API requires.
    Some(unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned())
}

unsafe fn set_error(out: *mut *mut c_char, message: &str) {
    if !out.is_null() {
        // SAFETY: `out` is a valid out pointer per the C API.
        unsafe { *out = c_string(message.as_bytes()) };
    }
}

fn panic_message(payload: Box<dyn Any + Send>) -> String {
    let detail = payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string());
    format!("Internal error in the HDF5 reader: {detail}")
}

/// Runs `body`, turning a panic into `on_panic(message)`.
fn guarded<T>(body: impl FnOnce() -> T, on_panic: impl FnOnce(String) -> T) -> T {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(payload) => on_panic(panic_message(payload)),
    }
}

unsafe fn file_ref<'a>(file: *mut HDHDFFile) -> Option<&'a ShimFile> {
    // SAFETY: a non-NULL handle came from HDHDFOpenFile and is still open.
    unsafe { file.as_ref() }.map(|f| &f.0)
}

fn zero_object_info() -> HDHDFObjectInfo {
    HDHDFObjectInfo {
        name: ptr::null_mut(),
        path: ptr::null_mut(),
        kind: shim::KIND_UNKNOWN,
        linkKind: shim::LINK_HARD,
        childCount: 0,
        attributeCount: 0,
        storageSize: 0,
        typeDescription: ptr::null_mut(),
        shapeDescription: ptr::null_mut(),
        linkTarget: ptr::null_mut(),
    }
}

fn object_info_to_c(info: shim::ObjectInfo) -> HDHDFObjectInfo {
    HDHDFObjectInfo {
        name: c_string(&info.name),
        path: c_string(&info.path),
        kind: info.kind,
        linkKind: info.link_kind,
        childCount: info.child_count,
        attributeCount: info.attribute_count,
        storageSize: info.storage_size,
        typeDescription: c_string(&info.type_description),
        shapeDescription: c_string(&info.shape_description),
        linkTarget: c_string_opt(info.link_target.as_deref()),
    }
}

fn empty_list() -> HDHDFObjectList {
    HDHDFObjectList { items: ptr::null_mut(), count: 0, errorMessage: ptr::null_mut() }
}

fn empty_attribute_list() -> HDHDFAttributeList {
    HDHDFAttributeList { items: ptr::null_mut(), count: 0, errorMessage: ptr::null_mut() }
}

fn preview_to_c(preview: shim::Preview) -> HDHDFDatasetPreview {
    HDHDFDatasetPreview {
        text: c_string_opt(preview.text.as_deref()),
        summary: c_string_opt(preview.summary.as_deref()),
        columnLabels: c_string_opt(preview.column_labels.as_deref()),
        columnDisplayPrecisions: c_string_opt(preview.column_display_precisions.as_deref()),
        xAxisLabel: c_string_opt(preview.x_axis_label.as_deref()),
        xAxisValues: c_string_opt(preview.x_axis_values.as_deref()),
        xAxisSource: c_string_opt(preview.x_axis_source.as_deref()),
        xAxisDisplayPrecision: preview.x_axis_display_precision,
        startRow: preview.start_row,
        rowStride: preview.row_stride,
        rowCount: preview.row_count,
        columnCount: preview.column_count,
        totalRowCount: preview.total_row_count,
        totalColumnCount: preview.total_column_count,
        isTruncated: preview.is_truncated,
        errorMessage: c_string_opt(preview.error_message.as_deref().map(str::as_bytes)),
    }
}

fn preview_error(message: &str) -> HDHDFDatasetPreview {
    preview_to_c(shim::Preview { error_message: Some(message.to_string()), ..shim::Preview::default() })
}

fn image_to_c(image: shim::Image) -> HDHDFDatasetImage {
    let rgba = match image.rgba {
        Some(bytes) => c_array(bytes).0,
        None => ptr::null_mut(),
    };
    HDHDFDatasetImage {
        rgba,
        width: image.width,
        height: image.height,
        channels: image.channels,
        sourceWidth: image.source_width,
        sourceHeight: image.source_height,
        isDownsampled: image.is_downsampled,
        isNormalized: image.is_normalized,
        minValue: image.min_value,
        maxValue: image.max_value,
        errorMessage: c_string_opt(image.error_message.as_deref().map(str::as_bytes)),
    }
}

fn image_error(message: &str) -> HDHDFDatasetImage {
    image_to_c(shim::Image { error_message: Some(message.to_string()), ..shim::Image::default() })
}

// ---------------------------------------------------------------------------
// Exported API
// ---------------------------------------------------------------------------

/// Opens `path` for reading. hdf5-pure's readers take no OS file lock, which
/// matches the C shim's `H5Pset_file_locking(false)`; reads stream from disk,
/// so a multi-gigabyte file is never read whole.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFOpenFile(path: *const c_char, errorMessage: *mut *mut c_char) -> *mut HDHDFFile {
    guarded(
        || {
            // SAFETY: per the C API, `path` is NULL or NUL-terminated.
            let path_text = match unsafe { c_path(path) } {
                Some(text) if !text.is_empty() => text,
                _ => {
                    // SAFETY: `errorMessage` is NULL or a valid out pointer.
                    unsafe { set_error(errorMessage, "No HDF5 file path was provided") };
                    return ptr::null_mut();
                }
            };
            match hdf5_pure::File::open_streaming(&path_text) {
                Ok(file) => {
                    // SAFETY: `path` is non-NULL and NUL-terminated (checked above).
                    let raw_path = unsafe { CStr::from_ptr(path) }.to_bytes().to_vec();
                    Box::into_raw(Box::new(HDHDFFile(ShimFile { file, path: raw_path })))
                }
                Err(_) => {
                    // SAFETY: as above.
                    unsafe { set_error(errorMessage, &format!("Could not open {path_text} as an HDF5 file")) };
                    ptr::null_mut()
                }
            }
        },
        |message| {
            // SAFETY: as above.
            unsafe { set_error(errorMessage, &message) };
            ptr::null_mut()
        },
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFCloseFile(file: *mut HDHDFFile) {
    if file.is_null() {
        return;
    }
    guarded(
        || {
            // SAFETY: a non-NULL handle came from Box::into_raw in HDHDFOpenFile.
            drop(unsafe { Box::from_raw(file) });
        },
        |_| {},
    );
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFCopyRootObjectInfo(file: *mut HDHDFFile, errorMessage: *mut *mut c_char) -> HDHDFObjectInfo {
    guarded(
        || {
            // SAFETY: NULL or a live handle.
            let Some(file) = (unsafe { file_ref(file) }) else {
                // SAFETY: NULL or a valid out pointer.
                unsafe { set_error(errorMessage, "No HDF5 file is open") };
                return zero_object_info();
            };
            let (mut info, error) = shim::fill_object_info(&file.file, "/", Some("/"), None);
            if let Some(error) = error {
                // SAFETY: as above.
                unsafe { set_error(errorMessage, &error) };
                return object_info_to_c(info);
            }
            info.name = text::last_path_component(&file.path);
            object_info_to_c(info)
        },
        |message| {
            // SAFETY: as above.
            unsafe { set_error(errorMessage, &message) };
            zero_object_info()
        },
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFCopyObjectInfo(
    file: *mut HDHDFFile,
    path: *const c_char,
    errorMessage: *mut *mut c_char,
) -> HDHDFObjectInfo {
    guarded(
        || {
            // SAFETY: NULL or a live handle.
            let Some(file) = (unsafe { file_ref(file) }) else {
                // SAFETY: NULL or a valid out pointer.
                unsafe { set_error(errorMessage, "No HDF5 file is open") };
                return zero_object_info();
            };
            // SAFETY: NULL or NUL-terminated.
            let path = match unsafe { c_path(path) } {
                Some(text) if !text.is_empty() => text,
                _ => "/".to_string(),
            };
            let (info, error) = shim::fill_object_info(&file.file, &path, None, None);
            if let Some(error) = error {
                // SAFETY: as above.
                unsafe { set_error(errorMessage, &error) };
            }
            object_info_to_c(info)
        },
        |message| {
            // SAFETY: as above.
            unsafe { set_error(errorMessage, &message) };
            zero_object_info()
        },
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFCopyChildren(file: *mut HDHDFFile, groupPath: *const c_char) -> HDHDFObjectList {
    guarded(
        || {
            // SAFETY: NULL or a live handle.
            let Some(file) = (unsafe { file_ref(file) }) else {
                return HDHDFObjectList { errorMessage: c_string(b"No HDF5 file is open"), ..empty_list() };
            };
            // SAFETY: NULL or NUL-terminated.
            let path = match unsafe { c_path(groupPath) } {
                Some(text) if !text.is_empty() => text,
                _ => "/".to_string(),
            };
            let (items, error) = shim::copy_children(&file.file, &path);
            let (items, count) = c_array(items.into_iter().map(object_info_to_c).collect());
            HDHDFObjectList { items, count, errorMessage: c_string_opt(error.as_deref().map(str::as_bytes)) }
        },
        |message| HDHDFObjectList { errorMessage: c_string(message.as_bytes()), ..empty_list() },
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFCopyAttributes(
    file: *mut HDHDFFile,
    objectPath: *const c_char,
    valueByteLimit: usize,
) -> HDHDFAttributeList {
    guarded(
        || {
            // SAFETY: NULL or a live handle.
            let Some(file) = (unsafe { file_ref(file) }) else {
                return HDHDFAttributeList { errorMessage: c_string(b"No HDF5 file is open"), ..empty_attribute_list() };
            };
            // SAFETY: NULL or NUL-terminated.
            let path = match unsafe { c_path(objectPath) } {
                Some(text) if !text.is_empty() => text,
                _ => "/".to_string(),
            };
            let limit = if valueByteLimit == 0 { 4096 } else { valueByteLimit as u64 };
            let (items, error) = shim::copy_attributes(&file.file, &path, limit);
            let items: Vec<HDHDFAttributeInfo> = items
                .into_iter()
                .map(|item| HDHDFAttributeInfo {
                    name: c_string(&item.name),
                    typeDescription: c_string(&item.type_description),
                    shapeDescription: c_string(&item.shape_description),
                    valuePreview: c_string(&item.value_preview),
                    isValueTruncated: item.is_value_truncated,
                })
                .collect();
            let (items, count) = c_array(items);
            HDHDFAttributeList { items, count, errorMessage: c_string_opt(error.as_deref().map(str::as_bytes)) }
        },
        |message| HDHDFAttributeList { errorMessage: c_string(message.as_bytes()), ..empty_attribute_list() },
    )
}

/// Shared body of the five preview entry points.
unsafe fn preview_entry(file: *mut HDHDFFile, datasetPath: *const c_char, request: WindowRequest<'_>) -> HDHDFDatasetPreview {
    guarded(
        || {
            // SAFETY: NULL or a live handle.
            let Some(file) = (unsafe { file_ref(file) }) else {
                return preview_error("No HDF5 file is open");
            };
            // SAFETY: NULL or NUL-terminated.
            let path = unsafe { c_path(datasetPath) };
            preview_to_c(shim::dataset_preview_window(&file.file, path.as_deref(), request))
        },
        |message| preview_error(&message),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFCopyDatasetPreview(
    file: *mut HDHDFFile,
    datasetPath: *const c_char,
    maxRows: u64,
    maxColumns: u64,
    maxScalarValues: u64,
) -> HDHDFDatasetPreview {
    // SAFETY: forwarded C arguments.
    unsafe { HDHDFCopyDatasetPreviewWindow(file, datasetPath, 0, maxRows, maxColumns, maxScalarValues) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFCopyDatasetPreviewWindow(
    file: *mut HDHDFFile,
    datasetPath: *const c_char,
    startRow: u64,
    maxRows: u64,
    maxColumns: u64,
    maxScalarValues: u64,
) -> HDHDFDatasetPreview {
    let request = WindowRequest {
        start_row: startRow,
        max_rows: maxRows,
        max_columns: maxColumns,
        max_scalar_values: maxScalarValues,
        sample_full_range: false,
        sample_row_count: 0,
        slice_starts: &[],
    };
    // SAFETY: forwarded C arguments.
    unsafe { preview_entry(file, datasetPath, request) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFCopyDatasetPreviewWindowSliced(
    file: *mut HDHDFFile,
    datasetPath: *const c_char,
    startRow: u64,
    maxRows: u64,
    maxColumns: u64,
    maxScalarValues: u64,
    sliceStarts: *const u64,
    sliceCount: usize,
) -> HDHDFDatasetPreview {
    let slices: &[u64] = if sliceStarts.is_null() || sliceCount == 0 {
        &[]
    } else {
        // SAFETY: the caller passes `sliceCount` readable values at `sliceStarts`.
        unsafe { std::slice::from_raw_parts(sliceStarts, sliceCount) }
    };
    let request = WindowRequest {
        start_row: startRow,
        max_rows: maxRows,
        max_columns: maxColumns,
        max_scalar_values: maxScalarValues,
        sample_full_range: false,
        sample_row_count: 0,
        slice_starts: slices,
    };
    // SAFETY: forwarded C arguments.
    unsafe { preview_entry(file, datasetPath, request) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFCopyDatasetPlotPreview(
    file: *mut HDHDFFile,
    datasetPath: *const c_char,
    targetRows: u64,
    maxColumns: u64,
    maxScalarValues: u64,
) -> HDHDFDatasetPreview {
    let request = WindowRequest {
        start_row: 0,
        max_rows: if targetRows == 0 { 1024 } else { targetRows },
        max_columns: maxColumns,
        max_scalar_values: maxScalarValues,
        sample_full_range: true,
        sample_row_count: 0,
        slice_starts: &[],
    };
    // SAFETY: forwarded C arguments.
    unsafe { preview_entry(file, datasetPath, request) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFCopyDatasetPlotPreviewWindow(
    file: *mut HDHDFFile,
    datasetPath: *const c_char,
    startRow: u64,
    rowCount: u64,
    targetRows: u64,
    maxColumns: u64,
    maxScalarValues: u64,
) -> HDHDFDatasetPreview {
    let target_rows = if targetRows == 0 { 1024 } else { targetRows };
    let request = WindowRequest {
        start_row: startRow,
        max_rows: target_rows,
        max_columns: maxColumns,
        max_scalar_values: maxScalarValues,
        sample_full_range: true,
        sample_row_count: if rowCount == 0 { target_rows } else { rowCount },
        slice_starts: &[],
    };
    // SAFETY: forwarded C arguments.
    unsafe { preview_entry(file, datasetPath, request) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFCopyDatasetImage(
    file: *mut HDHDFFile,
    datasetPath: *const c_char,
    maxDimension: u32,
) -> HDHDFDatasetImage {
    guarded(
        || {
            // SAFETY: NULL or a live handle.
            let Some(file) = (unsafe { file_ref(file) }) else {
                return image_error("No HDF5 file is open");
            };
            // SAFETY: NULL or NUL-terminated.
            let path = unsafe { c_path(datasetPath) };
            image_to_c(shim::dataset_image(&file.file, path.as_deref(), maxDimension))
        },
        |message| image_error(&message),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFFreeString(string: *mut c_char) {
    // SAFETY: NULL or a string this library returned.
    unsafe { free_c(string) };
}

unsafe fn free_object_info_fields(info: &mut HDHDFObjectInfo) {
    // SAFETY: each field is NULL or a malloc'd string this library returned.
    unsafe {
        free_c(info.name);
        free_c(info.path);
        free_c(info.typeDescription);
        free_c(info.shapeDescription);
        free_c(info.linkTarget);
    }
    *info = zero_object_info();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFFreeObjectInfo(info: *mut HDHDFObjectInfo) {
    // SAFETY: NULL or a struct this library returned.
    if let Some(info) = unsafe { info.as_mut() } {
        // SAFETY: as above.
        unsafe { free_object_info_fields(info) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFFreeObjectList(list: *mut HDHDFObjectList) {
    // SAFETY: NULL or a struct this library returned; `items` holds `count` entries.
    unsafe {
        let Some(list) = list.as_mut() else { return };
        for index in 0..list.count {
            free_object_info_fields(&mut *list.items.add(index));
        }
        free_c(list.items);
        free_c(list.errorMessage);
        *list = empty_list();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFFreeAttributeList(list: *mut HDHDFAttributeList) {
    // SAFETY: NULL or a struct this library returned; `items` holds `count` entries.
    unsafe {
        let Some(list) = list.as_mut() else { return };
        for index in 0..list.count {
            let item = &mut *list.items.add(index);
            free_c(item.name);
            free_c(item.typeDescription);
            free_c(item.shapeDescription);
            free_c(item.valuePreview);
        }
        free_c(list.items);
        free_c(list.errorMessage);
        *list = empty_attribute_list();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFFreeDatasetPreview(preview: *mut HDHDFDatasetPreview) {
    // SAFETY: NULL or a struct this library returned.
    unsafe {
        let Some(preview) = preview.as_mut() else { return };
        free_c(preview.text);
        free_c(preview.summary);
        free_c(preview.columnLabels);
        free_c(preview.columnDisplayPrecisions);
        free_c(preview.xAxisLabel);
        free_c(preview.xAxisValues);
        free_c(preview.xAxisSource);
        free_c(preview.errorMessage);
        ptr::write_bytes(preview as *mut HDHDFDatasetPreview, 0, 1);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn HDHDFFreeDatasetImage(image: *mut HDHDFDatasetImage) {
    // SAFETY: NULL or a struct this library returned.
    unsafe {
        let Some(image) = image.as_mut() else { return };
        free_c(image.rgba);
        free_c(image.errorMessage);
        ptr::write_bytes(image as *mut HDHDFDatasetImage, 0, 1);
    }
}
