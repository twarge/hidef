# Spike: replacing libhdf5 with hdf5-pure

Question: can the pure-Rust reader [hdf5-pure](https://github.com/CramBL/hdf5-pure) take over from libhdf5
behind HiDeF's C shim (`Sources/HDF5Shim`), with no change to the Swift side?

Short answer: not yet. The port reproduces the C shim byte for byte on every file that uses only the features
hdf5-pure reads. It matches libhdf5 on data-read speed with far less memory, though group listing is slower.
But gaps in hdf5-pure break features the app has today. The biggest is that it cannot read chunked datasets written by HDF5 2.x with
`libver latest`. Details and the go/no-go list are at the end.

Measured on 2026-12-06 on an Apple M5 (10 cores), macOS 27.2, Rust 1.99.1, Xcode clang. The hdf5-pure
checkout was `strided-region-reads` at `eea91200` (version 0.48.0). libhdf5 was 2.1.0, the macOS slice of
`Vendor/Build/HDF5.xcframework`.

## What was built

- `Sources/HDF5Rust/` is a Rust `staticlib` crate (`libhidef_hdf5.a`) that exports all 18 functions of
  `Sources/HDF5Shim/include/HiDeFHDF5.h`. It keeps their exact C signatures, `#[repr(C)]` struct layouts
  (sizes checked at compile time), `malloc`/`free` ownership and error strings. It is a line-by-line port of
  `HiDeFHDF5.c`: formatting (`%.*g` reproduced, and checked against libc in 600,000 comparisons), previews, windows,
  slices, plot sampling, the x-axis search, the image path and every truncation rule. Each entry point runs
  inside `catch_unwind`, so a panic becomes an error string and never crosses into C. The only dependency is
  hdf5-pure, as a path dependency. Cargo resolves it offline, along with flate2/miniz_oxide (pure Rust).
- The three strided hyperslabs in the C shim map one-to-one onto the new strided reads. Each is a single
  call, with no extra copying.
  - The x-axis dataset read (C line 1264) becomes `read_axis_dataset_values` (`shim.rs:684`), using a
    `[start] [rows] [stride]` selection.
  - The preview/plot read (C line 1843) becomes the `Selection` at `shim.rs:944`, consumed by `read_values`
    (`shim.rs:488`). Integers go through `read_i64/u64_strided_region`. Floats go through
    `read_f64_strided_region`, or `read_raw_strided_region` plus a local decoder for float16/bfloat16 and
    other layouts. Variable-length strings use `read_string_strided_region`. Fixed strings and compound
    records use `read_raw_strided_region`.
  - The image read (C line 2112) becomes `shim.rs:1133-1135`, consumed by `read_image_samples`, which uses
    `read_f32_strided_region` with a 2-D or 3-D stride.
- `Tools/HDF5Spike/` holds the test tools.
  - `make-corpus.c` writes 11 test files with libhdf5: layouts, types, links, dense/libver-latest,
    v1.14 chunk indexes, filters, virtual/external storage, x axes, images, and a file left marked in use.
  - `dump.c` prints everything the 18 functions return for every object in a file. It also probes the error
    paths and NULL handling.
  - `make-bench.c` and `bench.c` are the benchmark.
  - `mutate.c` writes damaged files for the robustness check.
  - `compare.sh` reproduces all of it.

## How to reproduce

```sh
# From the repository root. Nothing is downloaded; cargo runs --offline.
HDF5_SLICE=/path/to/HDF5.xcframework/macos-arm64_x86_64 \
SPIKE_OUT=/some/scratch/dir \
Tools/HDF5Spike/compare.sh            # build, corpus, diffs, smoke tests
Tools/HDF5Spike/compare.sh --fuzz     # + 900 damaged files through both shims
Tools/HDF5Spike/compare.sh --bench    # + writes a 1.8 GB file and times both shims
```

`HDF5_SLICE` defaults to `Vendor/Build/HDF5.xcframework/macos-arm64_x86_64`. Diffs land in
`$SPIKE_OUT/out/<file>.diff`. The script exits non-zero while any difference remains. Today it always does,
for the reasons listed below.

## Differential results

Every corpus file and `Resources/Demo/demo.h5` went through `dump.c`, linked once against the C shim with
libhdf5 and once against the Rust staticlib.

| File | What it covers | Result |
|---|---|---|
| `demo.h5` | the app's demo file | identical (977 lines) |
| `layouts.h5` | contiguous, compact, chunked with deflate+shuffle, 1-4-D, unwritten, scalar, null, zero-length and sparse unlimited, every integer width, both byte orders, f32/f64 specials, float16, bfloat16 | identical (4170 lines) |
| `images.h5` | grey, RGB, RGBA, grey+alpha, NaN, big-endian i16, f64 RGBA, constant, 5000 x 300 downsampled, 5 channels, 1-D, empty, strings, i8 | identical (2674 lines) |
| `indexes114.h5` | chunked with fixed-array, extensible-array, v2 B-tree, single-chunk and implicit indexes (layout message v4, libver 1.14) | identical (991 lines) |
| `inuse.h5` | v3 superblock left marked open by a writer | identical: both refuse to open it |
| `filters.h5` | Fletcher32+deflate, N-bit, scale-offset integer and float | differs: N-bit only |
| `types.h5` | compound (nested strings, arrays, mixed byte order, float16 member), fixed and variable strings, enum, array, vlen sequence, opaque, bitfield, complex, object references, named datatypes, 19 kinds of attribute | differs |
| `links.h5` | hard, soft (absolute, relative, dangling, to group), external (present, missing), user-defined links | differs |
| `dense.h5` | libver latest: dense link storage, 30 dense attributes, creation order, chunk indexes in layout message v5 | differs |
| `axes.h5` | x axes from a `time` sibling, from `sampling_rate`/`start_time` attributes, and from dimension scales | differs: dimension scales only |
| `storage.h5` | virtual dataset, external raw storage | differs |

Smoke test (`Tests/Smoke/SmokeTest.c`): it passes against the C shim. Against the Rust staticlib (with libhdf5
also linked, to write the fixture) it fails at "dimension scale x axis label mismatch". A copy with only those
three dimension-scale checks disabled passes.

Damaged files: 900 copies of six corpus files, half with 1-8 random byte flips and half truncated, went through
both shims with a 20-second limit. Neither shim crashed or hung. The Rust shim opened 441 of them, and no
panics reached the `catch_unwind` guard.

### Every remaining difference

Each line below is a whole category. Repeats across preview variants and attribute limits are folded together.
None of them is a porting error: each traces to the hdf5-pure gap named in brackets (see the gap list).

- **axes.h5**
  - Datasets with dimension scales get an empty x axis, where the C shim shows the scale's label, values and
    source "dimension scale" (11 previews). [G3]
  - Their `DIMENSION_LIST` attribute shows `unknown shape` instead of `1`. [G4]
- **dense.h5**
  - `fixed_array_index`, `extensible_array_index`, `btree2_index` and `single_chunk_index` can't be read:
    `InvalidLayoutVersion(5)`. Storage size reads 0, previews say "Preview unavailable for signed 32-bit integer
    datasets", and images fail. [G1]
  - `dense_group` lists 41 children instead of 42, because the soft link `zz_soft` is missing. Opening
    `zz_soft` by path works and matches. [G2]
- **links.h5**
  - The root lists 3 children instead of 8, and `/data` lists 1 instead of 2. Soft and external links are
    missing. [G2]
  - `/ud_group` (a dataset and a user-defined link) can't be listed at all: "Could not read group children",
    child count 0. [G2b]
  - Soft links opened by path (absolute, relative, dangling, to a group) match exactly. External links opened
    by path fail with "Could not inspect object", where the C shim shows the target dataset. [G5]
- **types.h5**
  - `object_refs_new` (an `H5R_ref_t` reference dataset) has an empty type description. Every preview returns
    "Could not inspect dataset" instead of "Preview unavailable for reference datasets". [G6]
  - The named datatype `named_u16be` shows 0 attributes instead of 1. [G7]
  - Array, compound, opaque and reference attributes show `unknown shape` instead of `scalar`. Their preview
    text matches. [G4]
  - The 2 x 3 attribute `matrix_i16` shows shape `6`. [G4]
  - The space-padded fixed-string attribute shows `pad` instead of `pad     `. [G4]
  - On `f16_attr_host`, both the float16 attribute and its ordinary float64 sibling show "Preview unavailable".
    One undecodable attribute loses all values on the object. [G4]
- **filters.h5**
  - `nbit_i13` can't be read (`UnsupportedFilter(5)`). The preview shows "Preview unavailable". [G8]
- **storage.h5**
  - `virtual` and `external_raw` can't be read (`UnsupportedVirtualLayout`, `UnsupportedExternalStorage`).
  - The storage size of `external_raw` reads 0 instead of 400, because external storage looks the same as
    unallocated contiguous storage. [G8]

### Bug found in the existing C shim

`hd_copy_link_target` (`HiDeFHDF5.c:257-276`) returns the buffer from `H5Lget_val` as the target of an
external link. For external links that buffer starts with a flags byte, which is 0, so `linkTarget` is ""
for every external link and the app never shows the target file or path. `H5Lunpack_elink_val` would fix it.
The Rust port can't see external links at all, so this was not ported.

## Feature pass/fail

| Feature | Result | Evidence |
|---|---|---|
| Open, close, error strings, NULL handling | pass | all files, error probes |
| Root and object info: kind, counts, type, shape (with "(unlimited)") | pass | layouts, demo |
| Storage size: contiguous, compact, chunked (sum of chunk sizes) | pass | layouts, indexes114 |
| Hard links listed from v1 symbol tables, compact and dense link storage, creation-ordered groups | pass | demo, dense |
| Soft and external links in group listings | **fail** | links, dense |
| Groups containing a user-defined link | **fail** (whole listing fails) | links |
| Resolving soft links by path | pass | links |
| Resolving external links | **fail** | links |
| Attributes: compact and dense; integer, float, string values; 1-D shapes; null dataspace; truncation | pass | types, dense |
| Attribute shapes for rank above 1 and for types without an `AttrValue` | **fail** | types |
| Float16 attributes, and objects carrying one | **fail** | types |
| Space-padded fixed-string attributes | **fail** | types |
| Attributes on named datatypes | **fail** | types |
| Chunked, layout message v3 (v1 B-tree) | pass | layouts |
| Chunked, layout message v4 (all five index types) | pass | indexes114 |
| Chunked, layout message v5 (HDF5 2.x, libver latest) | **fail** | dense |
| Deflate, shuffle, Fletcher32, scale-offset | pass | layouts, filters |
| N-bit filter | **fail** | filters |
| Virtual datasets, external raw storage | **fail** | storage |
| Unwritten, fill-value, sparse, zero-length, scalar and null datasets | pass | layouts |
| Integers 8-64 bit, both byte orders; f32/f64 with NaN, inf, subnormals | pass | layouts |
| Float16 and bfloat16 datasets (decoded in the shim from raw bytes) | pass | layouts |
| Fixed strings (null-terminated, null-padded, space-padded, embedded NUL, 2-D); variable strings | pass | types |
| Compound previews: member selection, labels, precisions, mixed byte order, float16 member | pass | types |
| Enum, array, vlen sequence, opaque, bitfield, complex: "unavailable" summaries | pass | types |
| Legacy object references (`hobj_ref_t`) | pass | types |
| Revised references (`H5R_ref_t`, HDF5 1.12+) | **fail** | types |
| Preview, window, sliced 3-D/4-D, plot, plot window (row stride) | pass | all |
| X axis from a `time` sibling or from `sampling_rate`/`start_time` attributes (on the dataset or the group, numeric or string) | pass | axes |
| X axis from dimension scales | **fail** | axes, smoke test |
| Images: every channel layout, normalisation, alpha, NaN, 2-D stride downsampling | pass | images |
| Refusing files marked in use | pass (same as libhdf5) | inuse |
| Damaged files: no crash, hang or panic | pass | `--fuzz` |

## Performance

The benchmark file is `/signal`: 2^28 float64 values (2 GiB uncompressed), a sine plus uniform noise, chunked
65,536 elements with shuffle and deflate level 4. It is 1.78 GB on disk. Alongside it is `/many`, a group of
1,000 small datasets. Writing it took 25 s. Each figure is three runs after one warm-up, with the file in the
page cache. Cold-cache runs were not measured, because purging the cache needs root.

| Operation | C shim + libhdf5 | Rust shim + hdf5-pure |
|---|---|---|
| (a) plot preview over the full range, 4,096 target rows (stride 65,536: every chunk inflated) | 1.30-1.35 s, 50-58 MiB peak RSS | 1.26-1.28 s, 5.9-6.4 MiB peak RSS |
| (a') same with 1,024 target rows (every fourth chunk) | 0.33 s, 26-29 MiB | 0.32-0.34 s, 5.8-6.3 MiB |
| (b) 1,000-row preview window in the middle | 0.001 s, 7.1 MiB | 0.001 s, 4.7 MiB |
| (c) open, root info, list `/` and `/many` (1,000 children) | 0.009 s, 13.7 MiB | 0.025 s, 5.6 MiB |

Both shims returned byte-identical results in every mode. Wall time is the same for data reads, and the Rust
peak memory is 4-8 times lower. Listing is slower in Rust: hdf5-pure has no single "list links" call, so
counting children and listing them takes six walks over the group, at about 4.2 ms per 1,000 children each
(measured directly). One walk would be faster than libhdf5. [G2c]

Sizes (arm64):

| | C | Rust |
|---|---|---|
| Static library | `libhdf5.a` 8.5 MB arm64 slice (16.0 MB universal) + `HiDeFHDF5.o` 37 KB | `libhidef_hdf5.a` 7.7 MB (includes Rust std; most of it is dead-stripped at link) |
| Linked `bench` binary, `-dead_strip`, `strip -x` | 2.65 MB, plus the system `libz` dylib | 1.46 MB, deflate included |

Rust release build time (fat LTO, `codegen-units=1`, `opt-level=3`): 34 s for a clean build of
`aarch64-apple-darwin` (39 s user). Each further target took 35-43 s from clean.

## Target builds

Release staticlib, `cargo build --offline --release --target <triple>`. Each archive was checked to export
all 18 `HDHDF*` symbols.

| Target | Result | Archive | Min OS stamped in objects |
|---|---|---|---|
| aarch64-apple-darwin | ok | 7.70 MB | macOS 11.0 |
| aarch64-apple-ios | ok | 7.74 MB | iOS 10.0 |
| aarch64-apple-ios-sim | ok | 7.72 MB | iOS 14.0 |
| x86_64-apple-ios | ok | 7.84 MB | iOS (version-min 10.0) |
| aarch64-apple-visionos | ok | 7.75 MB | visionOS 1.0 |
| aarch64-apple-visionos-sim | ok | 7.73 MB | visionOS 1.0 |
| x86_64-apple-darwin | **not checked**: target not installed, and installing it was out of scope | | |

Only the macOS build was linked and run. The iOS and visionOS archives were built but never linked into an
app or run. The existing XCFramework also ships an x86_64 visionOS simulator slice, and Rust has no such
target. A real integration should set `MACOSX_DEPLOYMENT_TARGET`, `IPHONEOS_DEPLOYMENT_TARGET` and
`XROS_DEPLOYMENT_TARGET` to 27.0, so the objects carry the app's minimums.

## hdf5-pure gaps (candidate upstream issues)

Paths are relative to the hdf5-pure checkout at `eea91200`.

- **G1. Layout message version 5 is rejected.** HDF5 2.x with `libver latest` (= V200) writes version-5
  layout messages for chunked datasets: fixed-array, extensible-array, v2 B-tree and single-chunk indexes
  were seen; the implicit index stays at v4. hdf5-pure fails with `InvalidLayoutVersion(5)` on layout,
  `chunks()` and every read.
  - `crates/hdf5-pure-format/src/data_layout/layout.rs:657-673`: `TryFrom<u8> for LayoutVersion` accepts
    only 3 and 4.
  - A test pins the rejection: `crates/hdf5-pure-format/src/data_layout/tests.rs:592-596`.
  - `src/libver.rs:51` has `LATEST = V114`.
- **G2. Group listings show hard links only, and there is no link API.**
  - `groups()`, `datasets()` and `named_datatypes()` skip soft and external links:
    `src/group/v1/mod.rs:59` ("passed over"), `src/group/v2/mod.rs:822` and `:905` ("reports soft and
    external links as missing").
  - The entry walker `children()` is private (`src/reader/mod.rs:5596`).
  - Needed: an iterator of `(name, kind, target)` per link, where target is the hard address, the soft path,
    the external file and path, or the user-defined class and bytes. That would cover the equivalents of
    `H5Literate`, `H5Lget_info` and `H5Lget_val`.
  - **G2b (bug).** A user-defined link (class 65-255) makes the whole group listing fail with
    `InvalidLinkType(65)`. The cause is `read_hard_target_with_name_policy` in
    `crates/hdf5-pure-format/src/link/view.rs:419-423`, which accepts only hard, soft and external kinds.
    Yet `read_target` at `view.rs:379` accepts `USER_LINK_MIN..=u8::MAX`. Discovery should skip
    user-defined links as it skips soft ones.
  - **G2c.** Counting children takes three full walks, each parsing every child's header. A cheap link count
    (the equivalent of `H5Gget_info`'s `nlinks`) and one walk that returns each child's kind would remove the
    listing slowdown measured above.
- **G3. Dimension scales can't be read.** `DIMENSION_LIST` is a variable-length sequence of object references.
  The equivalents of `attrs()` return no value for VLEN sequences or references (`src/types/mod.rs:336`,
  `_ => Unsupported`). There is also no raw attribute read and no way to dereference an object reference to a
  path. Needed: raw attribute bytes plus reference-to-path resolution, or a dimension-scale helper.
- **G4. Attribute values lose information, and one failure loses them all.**
  - There is no attribute rank or dataspace class. The docs say so: `src/type_builders/mod.rs:1811-1812`,
    "neither accessor exposes an attribute's rank". The shapes of 2-D attributes and of types without an
    `AttrValue` can't be reported.
  - `attrs_to_map` (`src/types/mod.rs:177-197`) returns at the first attribute that fails to decode, so one
    float16 attribute (`UnsupportedFloatingPointLayout`) removes every attribute value on the object. Needed:
    per-attribute results, or a per-attribute read.
  - Float16 and bfloat16 aren't decoded anywhere: `src/data_read/mod.rs:365` and `:394` accept only IEEE
    binary32/64. The shim works around this for datasets with raw reads; attributes have no raw read.
  - Space padding is stripped from fixed strings (`src/data_read/mod.rs:342-345`). For datasets the shim uses
    raw reads; for attributes there is no workaround.
  - Not covered by the corpus: an attribute with a zero-length simple dataspace probably shows as `null`,
    because a null and an empty attribute both decode to an empty value.
- **G5. External links aren't resolved.** This is documented in `docs/guide/compatibility.md:32`; see also
  `src/group/v2/mod.rs:201` (`ExternalLinkUnsupported`).
- **G6. Revised references are rejected at the datatype.** Reference kind 2 (`H5R_OBJECT2`, the default
  `H5R_ref_t` encoding since HDF5 1.12) fails with `InvalidReferenceType(2)` in
  `crates/hdf5-pure-format/src/datatype/references.rs:86-94`. So `datatype()` and every read fail, and the
  dataset can't even be described. Parsing the type (even without reading values) would be enough for HiDeF.
- **G7. Named datatypes expose no attributes.** `Group::named_datatype` (`src/reader/mod.rs:4867`) returns
  only the `Datatype`.
- **G8. Unsupported storage.**
  - The N-bit filter has no decoder (`crates/hdf5-pure-filter/src/pipeline/mod.rs:548`).
  - Virtual datasets fail at `src/data_read/mod.rs:102` and `:157`; external raw storage fails at
    `src/reader/mod.rs:7836`. Both are documented in `compatibility.md:76-77`.
  - External raw storage can't be told apart from unallocated storage through the public API, so its storage
    size can't be reported (compare `docs/guide/editing.md:796`).
- **Smaller items**
  - There is no dataspace-class accessor on `Dataset`: `dataspace()` is `pub(crate)` at
    `src/reader/mod.rs:7761`. The port detects null dataspaces with an empty strided read.
  - There is no single-field compound read: `read_compound<T: CompoundType>` (`src/reader/mod.rs:8686`) needs
    a Rust type. The port decodes member bytes from raw records itself.
  - `docs/guide/compatibility.md:86` still lists strided selections as unsupported on the
    `strided-region-reads` branch.

hdf5-pure also reads one thing the current libhdf5 build can't: the LZF filter (h5py's `compression="lzf"`).
The XCFramework build has no LZF plugin. This was not part of the corpus.

## Recommendation

**No-go as a drop-in replacement today.** The port itself is done and faithful: every difference above traces
to hdf5-pure. Data reads match libhdf5's speed with much less memory, the binary is smaller, all six installed
Apple targets build, and damaged files caused no crashes. But adopting it now would visibly regress the app.

Blockers, in order of user impact:

1. **G1**: chunked datasets in files written by HDF5 2.x with `libver latest` don't open. This will grow as
   HDF5 2.x spreads (h5py with `libver="latest"`, SWMR writers).
2. **G2/G2b**: soft, external and user-defined links disappear from the sidebar, and a single user-defined
   link hides a whole group.
3. **G3**: the dimension-scale x axis, which is covered by the smoke test, can't be implemented.
4. **G4/G6/G7**: attributes are wrong or missing in common cases (float16 anywhere on an object, 2-D
   attributes, space-padded strings), and `H5R_ref_t` datasets can't be described.
5. A universal macOS build needs `x86_64-apple-darwin`, which was not checked here, unless HiDeF drops Intel.

Lesser: no external links (G5), virtual datasets, external raw storage, or N-bit (G8). These are rarer in the
files HiDeF targets.

If G1, G2 (with G2b), G3 and G4 are fixed upstream, re-run `compare.sh`. With those fixed, the remaining
differences would be the rarer storage features. At that point switching becomes reasonable. It would remove
the libhdf5 XCFramework build (`Scripts/build-hdf5-xcframework.sh`) and its C toolchain from the project.
