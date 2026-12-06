#![cfg(feature = "__libhdf5-2")]
//! Reproducers for gaps found while evaluating hdf5-pure as a reader for a viewer.
//! Each test asserts the behavior libhdf5 has, and fails on hdf5-pure today.

use std::ffi::CString;
use std::path::Path;

use hdf5_pure::{AttrValue, File};
use libhdf5::Datatype as NativeDatatype;
use libhdf5::globals;
use libhdf5::{Extent, SimpleExtents};
use libhdf5_sys::h5f::{self, H5F_libver_t};
use libhdf5_sys::h5i::hid_t;
use libhdf5_sys::h5p::{self, H5P_DEFAULT};
use libhdf5_sys::h5t;
use rstest::rstest;
use test_util_hdf5::{file, lock, user_defined_link};

fn owned(id: hid_t) -> NativeDatatype {
    assert!(id >= 0);
    // SAFETY: Every caller transfers a newly created datatype ID exactly once.
    unsafe { libhdf5::from_id::<NativeDatatype>(id) }.unwrap()
}

/// IEEE binary16, built as `hdf5-metno` and h5py build it.
fn float16() -> NativeDatatype {
    libhdf5::sync::sync(|| {
        // SAFETY: The predefined type is live; each call takes the new owned ID.
        unsafe {
            let id = h5t::H5Tcopy(*globals::H5T_IEEE_F32LE);
            assert!(h5t::H5Tset_fields(id, 15, 10, 5, 0, 10) >= 0);
            assert!(h5t::H5Tset_size(id, 2) >= 0);
            assert!(h5t::H5Tset_ebias(id, 15) >= 0);
            owned(id)
        }
    })
}

/// Creates a file whose low and high format bounds are both `H5F_LIBVER_V200`.
fn create_v200(path: &Path) -> libhdf5::File {
    let name = CString::new(path.to_str().unwrap()).unwrap();
    libhdf5::sync::sync(|| {
        // SAFETY: The property list and file IDs are new and passed to `from_id` once.
        unsafe {
            let fapl = h5p::H5Pcreate(*globals::H5P_FILE_ACCESS);
            assert!(
                h5p::H5Pset_libver_bounds(
                    fapl,
                    H5F_libver_t::H5F_LIBVER_V200,
                    H5F_libver_t::H5F_LIBVER_V200
                ) >= 0
            );
            let id = h5f::H5Fcreate(name.as_ptr(), h5f::H5F_ACC_TRUNC, H5P_DEFAULT, fapl);
            assert!(h5p::H5Pclose(fapl) >= 0);
            assert!(id >= 0);
            libhdf5::from_id::<libhdf5::File>(id).unwrap()
        }
    })
}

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
    assert_eq!(file.dataset("data").unwrap().shape().unwrap(), [4]);
    assert_eq!(file.root().datasets().unwrap(), ["data"]);
    assert_eq!(file.root().groups().unwrap().len(), if dense { 12 } else { 0 });
}

#[rstest]
#[case::fixed_array(SimpleExtents::new([64]), 8, true)]
#[case::fixed_array_unfiltered(SimpleExtents::new([64]), 8, false)]
#[case::extensible_array(SimpleExtents::resizable([64]), 8, true)]
#[case::btree2(SimpleExtents::new([Extent::resizable(8), Extent::resizable(8)]), 4, true)]
#[case::single_chunk(SimpleExtents::new([64]), 64, true)]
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
        let mut names = native.member_names().unwrap();
        names.sort();
        assert_eq!(names, ["data", "external", "group", "soft"]);
    }
    let file = File::open(&path).unwrap();
    // Lookup through the soft link works.
    assert_eq!(file.dataset("soft").unwrap().shape().unwrap(), [4]);
    // No listing names it, or the external link.
    let root = file.root();
    println!(
        "datasets() = {:?}, groups() = {:?}, named_datatypes() = {:?}",
        root.datasets().unwrap(),
        root.groups().unwrap(),
        root.named_datatypes().unwrap()
    );
    let mut listed = root.datasets().unwrap();
    listed.extend(root.groups().unwrap());
    listed.extend(root.named_datatypes().unwrap());
    listed.sort();
    assert_eq!(listed, ["data", "external", "group", "soft"]);
}

#[test]
fn a_float16_attribute_leaves_the_other_attributes_readable() {
    let _guard = lock::libhdf5_guard();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("half_attribute.h5");
    {
        let native = file::libhdf5_create_v18(&path);
        let dataset = native.new_dataset::<i32>().shape(4).create("data").unwrap();
        dataset
            .new_attr::<i32>()
            .create("count")
            .unwrap()
            .write_scalar(&3)
            .unwrap();
        let half = float16();
        let attribute = dataset
            .new_attr_builder()
            .empty_as(&half)
            .create("half")
            .unwrap();
        // 1.5 in binary16.
        libhdf5::sync::sync(|| {
            // SAFETY: The attribute and datatype IDs are open and the buffer holds one element.
            assert!(unsafe {
                libhdf5_sys::h5a::H5Awrite(
                    attribute.id(),
                    half.id(),
                    0x3e00u16.to_le_bytes().as_ptr().cast(),
                )
            } >= 0);
        });
    }
    let file = File::open(&path).unwrap();
    let attributes = file.dataset("data").unwrap().attrs();
    println!("attrs() = {attributes:?}");
    assert_eq!(attributes.unwrap().get("count"), Some(&AttrValue::I32(3)));
}

#[test]
fn float16_datasets_read_as_f32_and_f64() {
    let _guard = lock::libhdf5_guard();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("half_dataset.h5");
    {
        let native = file::libhdf5_create_v18(&path);
        let half = float16();
        let dataset = native
            .new_dataset_builder()
            .empty_as(&half)
            .shape(3)
            .create("data")
            .unwrap();
        // 1.0, -2.0 and 0.5 in binary16.
        let bits: Vec<u8> = [0x3c00u16, 0xc000, 0x3800]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        libhdf5::sync::sync(|| {
            // SAFETY: The dataset and datatype IDs are open and the buffer holds every element.
            assert!(unsafe {
                libhdf5_sys::h5d::H5Dwrite(
                    dataset.id(),
                    half.id(),
                    libhdf5_sys::h5s::H5S_ALL,
                    libhdf5_sys::h5s::H5S_ALL,
                    H5P_DEFAULT,
                    bits.as_ptr().cast(),
                )
            } >= 0);
        });
    }
    let file = File::open(&path).unwrap();
    let dataset = file.dataset("data").unwrap();
    println!("datatype() = {:?}", dataset.datatype());
    println!("read_f32() = {:?}", dataset.read_f32());
    assert_eq!(dataset.read_f64().unwrap(), [1.0, -2.0, 0.5]);
}

#[test]
fn attribute_values_keep_their_dataspace_shape() {
    let _guard = lock::libhdf5_guard();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("attribute_shape.h5");
    let values: Vec<i16> = (0..6).collect();
    {
        let native = file::libhdf5_create_v18(&path);
        native
            .new_attr::<i16>()
            .shape((2, 3))
            .create("matrix")
            .unwrap()
            .write_raw(&values)
            .unwrap();
        native
            .new_attr::<i16>()
            .shape(6)
            .create("vector")
            .unwrap()
            .write_raw(&values)
            .unwrap();
    }
    let attributes = File::open(&path).unwrap().root().attrs().unwrap();
    println!(
        "matrix = {:?}, vector = {:?}",
        attributes["matrix"], attributes["vector"]
    );
    // A 2 x 3 attribute and a 6-element attribute decode to the same value, and no accessor
    // reports either one's dimensions.
    assert_ne!(attributes["matrix"], attributes["vector"]);
}

#[test]
fn object_reference_attributes_are_listed() {
    let _guard = lock::libhdf5_guard();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("reference_attribute.h5");
    {
        let native = file::libhdf5_create_v18(&path);
        native.new_dataset::<f64>().shape(4).create("scale").unwrap();
        let data = native.new_dataset::<f64>().shape(4).create("data").unwrap();
        let reference: libhdf5::ObjectReference1 = native.reference("scale").unwrap();
        data.new_attr::<libhdf5::ObjectReference1>()
            .create("target")
            .unwrap()
            .write_scalar(&reference)
            .unwrap();
        data.new_attr::<i32>()
            .create("count")
            .unwrap()
            .write_scalar(&1)
            .unwrap();
    }
    let attributes = File::open(&path).unwrap().dataset("data").unwrap().attrs();
    println!("attrs() = {attributes:?}");
    assert!(attributes.unwrap().contains_key("target"));
}

#[test]
fn revised_reference_datatypes_are_described() {
    let _guard = lock::libhdf5_guard();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("revised_reference.h5");
    {
        let native = file::libhdf5_create_v18(&path);
        // SAFETY: The predefined type is live and H5Tcopy returns a new owned ID.
        let reference = owned(unsafe { h5t::H5Tcopy(*globals::H5T_STD_REF) });
        native
            .new_dataset_builder()
            .empty_as(&reference)
            .shape(2)
            .create("refs")
            .unwrap();
    }
    let file = File::open(&path).unwrap();
    let datatype = file.dataset("refs").unwrap().datatype();
    println!("datatype() = {datatype:?}");
    datatype.unwrap();
}

#[test]
fn named_datatype_attributes_are_readable() {
    let _guard = lock::libhdf5_guard();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("named_datatype.h5");
    {
        let native = file::libhdf5_create_v18(&path);
        // SAFETY: The predefined type is live and H5Tcopy returns a new owned ID.
        let datatype = owned(unsafe { h5t::H5Tcopy(*globals::H5T_STD_U16BE) });
        native.commit_datatype("sample", &datatype).unwrap();
        libhdf5::sync::sync(|| {
            // SAFETY: The committed datatype ID is open, and each new ID is closed once.
            unsafe {
                let space = libhdf5_sys::h5s::H5Screate(libhdf5_sys::h5s::H5S_class_t::H5S_SCALAR);
                let attribute = libhdf5_sys::h5a::H5Acreate2(
                    datatype.id(),
                    c"version".as_ptr(),
                    *globals::H5T_NATIVE_INT,
                    space,
                    H5P_DEFAULT,
                    H5P_DEFAULT,
                );
                assert!(attribute >= 0);
                let value = 2i32;
                assert!(
                    libhdf5_sys::h5a::H5Awrite(
                        attribute,
                        *globals::H5T_NATIVE_INT,
                        (&raw const value).cast()
                    ) >= 0
                );
                assert!(libhdf5_sys::h5a::H5Aclose(attribute) >= 0);
                assert!(libhdf5_sys::h5s::H5Sclose(space) >= 0);
            }
        });
    }
    let file = File::open(&path).unwrap();
    println!("named_datatype() = {:?}", file.root().named_datatype("sample"));
}
