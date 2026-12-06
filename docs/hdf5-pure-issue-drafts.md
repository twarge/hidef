# hdf5-pure issue drafts

Drafts for CramBL/hdf5-pure. Its `AI_POLICY.md` expects issues and comments in the filer's own words,
so treat these as notes to rewrite, not text to paste.

Every result below was observed on `4eb3f1fd` (upstream `main` on 2026-12-06) with the libhdf5 2.2.0
that `hdf5-metno` bundles. The reproducers are tests in one crosscheck module,
[`Tools/HDF5Spike/upstream/hidef_gaps.rs`](../Tools/HDF5Spike/upstream/hidef_gaps.rs). To run them, copy it
to `crates/crosscheck/tests/main/hidef_gaps.rs`, add `mod hidef_gaps;` to
`crates/crosscheck/tests/main/main.rs`, and run:

```sh
just interop::test-bundled -E "'test(/hidef_gaps/)'"
```

(`interop::test-bundled` passes its arguments to the shell unquoted, so a filter expression needs the
inner quotes.)

Already tracked upstream, so these are comments rather than new issues:
- layout version 5: #1154
- soft and external link listing: #648
- the revised reference datatype: #1159

| # | Kind | Title |
|---|---|---|
| 1 | New issue, feature | Read strided dataset regions (precedes the PR) |
| 2 | New issue, bug | A user-defined link makes group listings fail with `InvalidLinkType(255)` |
| 3 | New issue, bug | A float16 attribute makes `attrs()` fail for every attribute on its object |
| 4 | Comment on #1154 | Filtered chunked datasets under V200 bounds are unreadable |
| 5 | Comment on #648 | Listings omit soft and external links, and no API enumerates links |
| 6 | New issue, feature | Read float16 datasets as `f32` and `f64` |
| 7 | New issue, feature | Expose an attribute's dataspace shape |
| 8 | New issue, feature | Read object-reference attributes, as dimension scales store them |
| 9 | New issue, feature | Read the attributes of a named datatype |
| 10 | Comment on #1159 | A revised reference dataset can't be described |

---

## 1. Read strided dataset regions

**Kind:** new issue, feature. `CONTRIBUTING.md` asks for an issue before a change over about 500 lines.
The branch is about 1,200 lines, most of them tests.

### Need

A viewer plotting a long series, or showing a thumbnail of a large image, needs every nth element. In
libhdf5 that is a hyperslab with a stride. hdf5-pure reads unit-stride regions only, so today a caller
has two choices:
- read one region per sample, which decodes a chunk once for every sample in it
- read the whole span and decimate

### Proposed API

```rust
impl Dataset {
    pub fn read_raw_strided_region(&self, start: &[u64], count: &[u64], stride: &[u64])
        -> Result<Vec<u8>, Error>;
    // read_{f64,f32,i8,i16,i32,i64,u8,u16,u32,u64}_strided_region, same arguments
    pub fn read_string_strided_region(&self, start: &[u64], count: &[u64], stride: &[u64])
        -> Result<Vec<String>, Error>;
}
```

Semantics:
- Dimension `i` selects the `count[i]` coordinates `start[i] + k * stride[i]`. This is the hyperslab
  `H5Sselect_hyperslab` selects with a block of one.
- The last selected coordinate must lie inside the current extent.
- A stride of one in every dimension selects exactly what `read_raw_region` selects.
- A dimension with a count of zero or one ignores its stride, except that a zero stride is still
  rejected.

Three new `FormatError` variants:
- `RegionStrideRankMismatch`: the stride slice has the wrong length.
- `RegionZeroStride`: a stride is zero. libhdf5 rejects it too.
- `RegionStrideOutOfBounds`: the start, or the last selected coordinate, lies past the extent.

Unit-stride dimensions keep `RegionOutOfBounds`.

### Implementation

- `RegionAxis` gains a step. `RegionAxis::selected_in(low, high)` returns the first selected coordinate
  in an interval and how many follow.
- Chunk filtering and the coverage proof both use `selected_in`. So only chunks that hold a selected
  element are decoded, and the coverage behind `SelectedAssembly::finish` stays exact.
- The scatter steps through each chunk by its row-major strides scaled by the selection's step.
  - A strided last dimension gets a trailing axis of extent one, so each element is a run of its own.
  - The band copy applies only when every step is one.
- Compact and contiguous reads go through `visit_runs`, which merges only unit-step dimensions.

A first commit moves the per-chunk element count into `selected_in` without changing behavior.

### Tests

- Unit tests:
  - parsing errors
  - byte runs, including a stride near `u64::MAX`
  - `selected_in`
  - strided chunk selection and its coverage
- Integration tests:
  - every typed and string method
  - exact errors
  - empty selections reading no payload
  - payload accounting: only chunks holding a selected element are fetched, and only selected bytes
    for contiguous storage
  - strided reads equal to decimated full reads, for 1-D, 2-D and 3-D shapes, strides smaller and
    larger than a chunk, partial edge chunks, chunks that span complete rows, contiguous, chunked and
    filtered storage, and both backends
- Crosschecks against libhdf5's own strided hyperslab reads:
  - every numeric type, every string encoding
  - compact, contiguous and filtered chunked storage
  - both backends
  - fill values in unallocated and partly written storage

### Not included

- blocks larger than one
- unions of hyperslabs
- point selections
- strided writes

### Related

The change touches `ReadRegion` and `RegionScatter`, which #1347 plans to consolidate.

---

## 2. A user-defined link makes group listings fail with `InvalidLinkType(255)`

**Kind:** new issue, bug.

A group that holds a user-defined link (kinds 65 to 255) can't be listed at all. Looking up its other
members by name still works.

Configurations tested, all failing:
- version 1 header, from the earliest low bound
- compact link storage in a version 2 header
- dense link storage

### Reproducer

```rust
#[rstest]
fn user_defined_links_leave_group_listings_readable(
    #[values(file::libhdf5_create_earliest, file::libhdf5_create_v18)] create: fn(
        &Path,
    ) -> libhdf5::File,
    #[values(false, true)] dense: bool,
) {
    let _guard = lock::libhdf5_guard();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("user_link.h5");
    {
        let native = create(&path);
        native.new_dataset::<i32>().shape(4).create("data").unwrap();
        if dense {
            for index in 0..12 {
                native.create_group(&format!("g{index:02}")).unwrap();
            }
        }
        user_defined_link::create(&native, c"u", b"payload");
    }
    let file = File::open(&path).unwrap();
    assert_eq!(file.dataset("data").unwrap().shape().unwrap(), [4]); // passes
    assert_eq!(file.root().datasets().unwrap(), ["data"]); // fails
    assert_eq!(file.root().groups().unwrap().len(), if dense { 12 } else { 0 });
}
```

Observed, in all four cases:

```
called `Result::unwrap()` on an `Err` value: Format(InvalidLinkType(255))
```

### Expected

Listings pass over the user-defined link, as they pass over soft links. Once a link enumeration API
exists (see #648), they report it as user-defined.

### Cause

`LinkMessageView::read_hard_target_with_name_policy`
(`crates/hdf5-pure-format/src/link/view.rs:408-425`) accepts hard, soft and external kinds, and
returns `InvalidLinkType` for every other kind at line 423. `read_target` in the same file accepts
`USER_LINK_MIN..=u8::MAX` at line 379.

Related: #1163 added the wire codec for user-defined links, and #1013 the edit path's error.

---

## 3. A float16 attribute makes `attrs()` fail for every attribute on its object

**Kind:** new issue, bug.

One float16 attribute makes `Dataset::attrs()` (and `Group::attrs()`) return an error, so none of the
object's other attributes can be read. A 16-byte float attribute, by contrast, is passed over as
unsupported.

### Reproducer

```rust
/// IEEE binary16, built as `hdf5-metno` and h5py build it.
fn float16() -> NativeDatatype {
    libhdf5::sync::sync(|| unsafe {
        let id = h5t::H5Tcopy(*globals::H5T_IEEE_F32LE);
        assert!(h5t::H5Tset_fields(id, 15, 10, 5, 0, 10) >= 0);
        assert!(h5t::H5Tset_size(id, 2) >= 0);
        assert!(h5t::H5Tset_ebias(id, 15) >= 0);
        owned(id)
    })
}

#[test]
fn a_float16_attribute_leaves_the_other_attributes_readable() {
    // ... create "data" with an i32 attribute "count" = 3 and a float16 attribute "half" = 1.5
    let attributes = File::open(&path).unwrap().dataset("data").unwrap().attrs();
    assert_eq!(attributes.unwrap().get("count"), Some(&AttrValue::I32(3)));
}
```

Observed:

```
Err(AttributeDecode { name: "half", source: UnsupportedFloatingPointLayout { size: 2, layout:
FloatingPointLayout { ..., bit_precision: 16, exponent_location: 10, exponent_size: 5,
mantissa_location: 0, mantissa_size: 10, exponent_bias: 15 } } })
```

### Cause

`decode_attr_value` (`src/types/mod.rs:240`) sorts floats into three cases:
- more than 8 bytes: `Unsupported` (line 260)
- 4 bytes: `f32` (line 263)
- every other size: through the `f64` decoder (line 271), which rejects a 2-byte layout

#965 keeps an unsupported representation distinct from a failed decode. By that rule a float16 attribute
should be reported as unsupported, or decoded (see issue 6), not fail the whole map.

A per-attribute read, or a map of per-attribute results, would also stop one attribute from hiding the
others. That may belong with #1029.

---

## 4. Comment on #1154: filtered chunked datasets under V200 bounds are unreadable

**Kind:** comment on #1154.

Read-side evidence for this issue, from libhdf5 2.2.0 at `4eb3f1fd`:
- Under `H5F_LIBVER_V200` bounds, libhdf5 writes layout message version 5 for filtered chunked datasets,
  with Fixed Array, Extensible Array, version 2 B-tree and Single Chunk indexes.
- An unfiltered Fixed Array dataset in the same file stays at version 4 and reads correctly.
- `File::dataset` opens the filtered ones, and every read fails:

```
called `Result::unwrap()` on an `Err` value: Format(InvalidLayoutVersion(5))
```

`H5F_LIBVER_LATEST` is `H5F_LIBVER_V200` in HDF5 2.x. So any file written with latest bounds by an HDF5
2.x build has this layout for its compressed datasets.

Reproducer. `hdf5-metno`'s `LibraryVersion` stops at `V110`, so the file is created through the raw
API:

```rust
fn create_v200(path: &Path) -> libhdf5::File {
    let name = CString::new(path.to_str().unwrap()).unwrap();
    libhdf5::sync::sync(|| unsafe {
        let fapl = h5p::H5Pcreate(*globals::H5P_FILE_ACCESS);
        assert!(h5p::H5Pset_libver_bounds(
            fapl,
            H5F_libver_t::H5F_LIBVER_V200,
            H5F_libver_t::H5F_LIBVER_V200
        ) >= 0);
        let id = h5f::H5Fcreate(name.as_ptr(), h5f::H5F_ACC_TRUNC, H5P_DEFAULT, fapl);
        assert!(h5p::H5Pclose(fapl) >= 0);
        libhdf5::from_id::<libhdf5::File>(id).unwrap()
    })
}

#[rstest]
#[case::fixed_array(SimpleExtents::new([64]), 8, true)]                // fails
#[case::fixed_array_unfiltered(SimpleExtents::new([64]), 8, false)]    // passes
#[case::extensible_array(SimpleExtents::resizable([64]), 8, true)]     // fails
#[case::btree2(SimpleExtents::new([Extent::resizable(8), Extent::resizable(8)]), 4, true)] // fails
#[case::single_chunk(SimpleExtents::new([64]), 64, true)]              // fails
fn chunked_datasets_under_v200_bounds_read(
    #[case] shape: SimpleExtents,
    #[case] chunk: usize,
    #[case] filtered: bool,
) {
    let _guard = lock::libhdf5_guard();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v200.h5");
    let values: Vec<i32> = (0..64).collect();
    {
        let native = create_v200(&path);
        let chunk = vec![chunk; shape.ndim()];
        let builder = native.new_dataset::<i32>().shape(shape).chunk(chunk);
        let builder = if filtered { builder.deflate(4) } else { builder };
        builder.create("data").unwrap().write_raw(&values).unwrap();
    }
    let file = File::open(&path).unwrap();
    assert_eq!(file.dataset("data").unwrap().read_i32().unwrap(), values);
}
```

---

## 5. Comment on #648: listings omit soft and external links, and no API enumerates links

**Kind:** comment on #648. If listing is out of this issue's scope, file it as a new feature issue.

Lookup through a soft link works, but no listing names soft or external links. For a root group
holding the dataset `data`, the group `group`, the soft link `soft` to `/data`, and the external link
`external` to `other.h5:/data`:
- libhdf5 lists `data`, `external`, `group`, `soft`.
- hdf5-pure gives `datasets() = ["data"]`, `groups() = ["group"]` and `named_datatypes() = []`.
- `file.dataset("soft")` resolves to the dataset.

A reader that shows a file's structure needs each link's name, kind and target: the equivalent of
`H5Literate`, `H5Lget_info` and `H5Lget_val`. For example, a `Group::links()` that yields each name with
a target such as:

```rust
enum LinkTarget {
    Hard(ObjectKind),
    Soft(String),
    External { file: String, path: String },
    UserDefined { class: u8, value: Vec<u8> },
}
```

A single walk would also save time. Telling a group's children apart today takes three walks
(`groups()`, `datasets()`, `named_datatypes()`), each parsing every child's object header. In a port of
a viewer's listing code, opening a file and listing 1,000 children took 25 ms with hdf5-pure, against
9 ms with libhdf5.

Reproducer:

```rust
#[test]
fn group_listings_omit_soft_and_external_links() {
    let _guard = lock::libhdf5_guard();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("links.h5");
    {
        let native = file::libhdf5_create_v18(&path);
        native.new_dataset::<i32>().shape(4).create("data").unwrap();
        native.create_group("group").unwrap();
        native.link_soft("/data", "soft").unwrap();
        native.link_external("other.h5", "/data", "external").unwrap();
    }
    let file = File::open(&path).unwrap();
    assert_eq!(file.dataset("soft").unwrap().shape().unwrap(), [4]);
    let root = file.root();
    let mut listed = root.datasets().unwrap();
    listed.extend(root.groups().unwrap());
    listed.extend(root.named_datatypes().unwrap());
    listed.sort();
    assert_eq!(listed, ["data", "external", "group", "soft"]); // left: ["data", "group"]
}
```

---

## 6. Read float16 datasets as `f32` and `f64`

**Kind:** new issue, feature.

h5py writes numpy `float16` arrays as IEEE binary16. `Dataset::datatype()` describes such a dataset
correctly, but `read_f32` and `read_f64` reject it:

```
datatype() = Ok(FloatingPoint(FloatingPointType { size: 2, byte_order: LittleEndian, layout:
FloatingPointLayout { ..., sign_location: 15, bit_precision: 16, exponent_location: 10,
exponent_size: 5, mantissa_location: 0, mantissa_size: 10, exponent_bias: 15 } }))
read_f32() = Err(Format(UnsupportedFloatingPointLayout { size: 2, ... }))
```

The float decoders in `src/data_read/mod.rs` (documented at lines 365 and 394) accept only IEEE binary32
and binary64. Widening binary16 to `f32` or `f64` is exact. bfloat16 (size 2, 8-bit exponent, 7-bit
mantissa) would be a small addition alongside.

Reproducer: `float16_datasets_read_as_f32_and_f64` in the module, which writes 1.0, -2.0 and 0.5 and
expects `read_f64()` to return them.

---

## 7. Expose an attribute's dataspace shape

**Kind:** new issue, feature.

A 2 × 3 attribute and a 6-element attribute with the same values decode to the same `AttrValue`, and
no accessor reports either one's dimensions:

```
matrix = I16Array([0, 1, 2, 3, 4, 5]), vector = I16Array([0, 1, 2, 3, 4, 5])
```

`attr_datatypes()` gives each attribute's datatype, and its documentation notes that "neither accessor
exposes an attribute's rank" (`src/type_builders/mod.rs:1811`). A reader that shows attribute metadata
needs:
- the dataspace class (scalar, simple, null)
- the dimensions
- the shape, also for attributes `attrs()` omits for having no `AttrValue`

One option is an `attr_shapes()` beside `attr_datatypes()`. Another is a per-attribute handle with
`datatype()`, `shape()` and `value()`.

Related: #964 separates an array element type from the attribute's dataspace.

Reproducer: `attribute_values_keep_their_dataspace_shape` in the module.

---

## 8. Read object-reference attributes, as dimension scales store them

**Kind:** new issue, feature.

An attribute holding an object reference is omitted from `attrs()` without an error:

```
attrs() = Ok({"count": I32(1)})    // the reference attribute "target" is missing
```

Dimension scales store their links this way. `DIMENSION_LIST` on a dataset is a variable-length
sequence of object references, one sequence per dimension. A viewer uses it to label a plot's axis with
the scale's name and values, and hdf5-pure gives no way to read it.

Options:
- an `AttrValue` variant for object references (the address, or the resolved path) and for
  variable-length sequences of them
- raw attribute bytes, plus a public way to resolve an object reference to a path or object
- a small dimension-scale helper

Related:
- #878 writes object-reference attributes.
- #1159 and #1160 cover the revised reference encodings.

Reproducer: `object_reference_attributes_are_listed` in the module.

---

## 9. Read the attributes of a named datatype

**Kind:** new issue, feature.

`Group::named_datatype` (`src/reader/mod.rs:4867`) returns only the `Datatype`, so an attribute on a
committed datatype can't be read:

```
named_datatype() = Ok(FixedPoint(FixedPointType { size: 2, byte_order: BigEndian, ... }))
```

`attrs()` and `attr_datatypes()` on a named datatype, as `Dataset` and `Group` have them, would cover
it.

Related: #478 (`repack` drops these attributes).

Reproducer: `named_datatype_attributes_are_readable` in the module. It attaches the `i32` attribute
`version` to the committed type `sample` and prints what hdf5-pure returns.

---

## 10. Comment on #1159: a revised reference dataset can't be described

**Kind:** comment on #1159.

Read-side impact: a dataset whose type is `H5T_STD_REF` fails at `Dataset::datatype()`, before any value
is read. So a reader can't even show its type or shape:

```
datatype() = Err(Format(InvalidReferenceType(2)))
```

The error comes from `crates/hdf5-pure-format/src/datatype/references.rs:94`. Parsing the datatype
description, even before values can be decoded, would be enough for a viewer.

Reproducer: `revised_reference_datatypes_are_described` in the module, an unwritten two-element dataset
of `H5T_STD_REF`.
