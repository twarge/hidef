// SPDX-FileCopyrightText: 2026 Twarge LLC
// SPDX-License-Identifier: Apache-2.0
//
// Writes the differential-test corpus for the hdf5-pure spike with libhdf5.
//
//   make-corpus <output-dir>
//
// Each file isolates one area of the shim API (layouts, datatypes, links,
// dense storage, x axes, images, a file left marked in use). Tools/HDF5Spike/
// dump.c then walks every file through HiDeFHDF5.h, once against the C shim
// and once against the Rust staticlib, and compare.sh diffs the two outputs.

#include <hdf5.h>

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

#define CHECK(expr)                                                                  \
    do {                                                                             \
        if ((expr) < 0) {                                                            \
            fprintf(stderr, "make-corpus: %s failed at %s:%d\n", #expr, __FILE__, __LINE__); \
            exit(1);                                                                 \
        }                                                                            \
    } while (0)

static char outputDir[4096];

static const char *out_path(const char *name)
{
    static char path[8192];
    snprintf(path, sizeof(path), "%s/%s", outputDir, name);
    return path;
}

static hid_t create_file(const char *name, bool latest)
{
    hid_t fapl = H5Pcreate(H5P_FILE_ACCESS);
    if (latest)
        CHECK(H5Pset_libver_bounds(fapl, H5F_LIBVER_LATEST, H5F_LIBVER_LATEST));
    hid_t file = H5Fcreate(out_path(name), H5F_ACC_TRUNC, H5P_DEFAULT, fapl);
    CHECK(file);
    H5Pclose(fapl);
    return file;
}

// --- attribute helpers -------------------------------------------------------

static void attr_scalar(hid_t obj, const char *name, hid_t fileType, hid_t memType, const void *value)
{
    hid_t space = H5Screate(H5S_SCALAR);
    hid_t attr = H5Acreate2(obj, name, fileType, space, H5P_DEFAULT, H5P_DEFAULT);
    CHECK(attr);
    CHECK(H5Awrite(attr, memType, value));
    H5Aclose(attr);
    H5Sclose(space);
}

static void attr_array(hid_t obj, const char *name, hid_t fileType, hid_t memType, int rank,
                       const hsize_t *dims, const void *values)
{
    hid_t space = H5Screate_simple(rank, dims, NULL);
    hid_t attr = H5Acreate2(obj, name, fileType, space, H5P_DEFAULT, H5P_DEFAULT);
    CHECK(attr);
    CHECK(H5Awrite(attr, memType, values));
    H5Aclose(attr);
    H5Sclose(space);
}

static void attr_fixed_string(hid_t obj, const char *name, const char *value, size_t width, H5T_str_t pad)
{
    hid_t type = H5Tcopy(H5T_C_S1);
    H5Tset_size(type, width);
    H5Tset_strpad(type, pad);
    char *buffer = calloc(width + 1, 1);
    memcpy(buffer, value, strlen(value) < width ? strlen(value) : width);
    if (pad == H5T_STR_SPACEPAD) {
        for (size_t i = strlen(value); i < width; i++)
            buffer[i] = ' ';
    }
    attr_scalar(obj, name, type, type, buffer);
    free(buffer);
    H5Tclose(type);
}

static void attr_vlen_string(hid_t obj, const char *name, const char *value, H5T_cset_t cset)
{
    hid_t type = H5Tcopy(H5T_C_S1);
    H5Tset_size(type, H5T_VARIABLE);
    H5Tset_cset(type, cset);
    attr_scalar(obj, name, type, type, &value);
    H5Tclose(type);
}

static void attr_f64(hid_t obj, const char *name, double value)
{
    attr_scalar(obj, name, H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, &value);
}

// --- dataset helpers ---------------------------------------------------------

static hid_t make_dataset(hid_t loc, const char *name, hid_t fileType, int rank, const hsize_t *dims,
                          const hsize_t *maxDims, hid_t dcpl)
{
    hid_t space = rank < 0 ? H5Screate(H5S_NULL) : rank == 0 ? H5Screate(H5S_SCALAR) : H5Screate_simple(rank, dims, maxDims);
    hid_t dataset = H5Dcreate2(loc, name, fileType, space, H5P_DEFAULT, dcpl, H5P_DEFAULT);
    CHECK(dataset);
    H5Sclose(space);
    return dataset;
}

static void write_dataset(hid_t loc, const char *name, hid_t fileType, hid_t memType, int rank,
                          const hsize_t *dims, hid_t dcpl, const void *values)
{
    hid_t dataset = make_dataset(loc, name, fileType, rank, dims, NULL, dcpl);
    if (values != NULL)
        CHECK(H5Dwrite(dataset, memType, H5S_ALL, H5S_ALL, H5P_DEFAULT, values));
    H5Dclose(dataset);
}

static hid_t chunked_dcpl(int rank, const hsize_t *chunk, bool shuffle, int deflate)
{
    hid_t dcpl = H5Pcreate(H5P_DATASET_CREATE);
    CHECK(H5Pset_chunk(dcpl, rank, chunk));
    if (shuffle)
        CHECK(H5Pset_shuffle(dcpl));
    if (deflate > 0)
        CHECK(H5Pset_deflate(dcpl, (unsigned)deflate));
    return dcpl;
}

// --- layouts.h5 --------------------------------------------------------------

static void make_layouts(void)
{
    hid_t file = create_file("layouts.h5", false);

    // Chunked + shuffle + deflate, 1-D float64.
    {
        hsize_t dims[1] = {10000};
        hsize_t chunk[1] = {1000};
        double *values = malloc(sizeof(double) * dims[0]);
        for (hsize_t i = 0; i < dims[0]; i++)
            values[i] = sin((double)i * 0.01) * 100.0 + (double)(i % 7) * 0.125;
        hid_t dcpl = chunked_dcpl(1, chunk, true, 6);
        write_dataset(file, "chunked_deflate_shuffle", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, dcpl, values);
        H5Pclose(dcpl);
        free(values);
    }

    // Contiguous 2-D int32.
    {
        hsize_t dims[2] = {50, 7};
        int32_t values[50 * 7];
        for (int i = 0; i < 50 * 7; i++)
            values[i] = i * 3 - 500;
        write_dataset(file, "contiguous_i32", H5T_STD_I32LE, H5T_NATIVE_INT32, 2, dims, H5P_DEFAULT, values);
    }

    // Compact 1-D uint8.
    {
        hsize_t dims[1] = {16};
        uint8_t values[16];
        for (int i = 0; i < 16; i++)
            values[i] = (uint8_t)(i * 17);
        hid_t dcpl = H5Pcreate(H5P_DATASET_CREATE);
        CHECK(H5Pset_layout(dcpl, H5D_COMPACT));
        write_dataset(file, "compact_u8", H5T_STD_U8LE, H5T_NATIVE_UINT8, 1, dims, dcpl, values);
        H5Pclose(dcpl);
    }

    // Chunked 2-D float32 with partial edge chunks.
    {
        hsize_t dims[2] = {300, 40};
        hsize_t chunk[2] = {64, 16};
        float *values = malloc(sizeof(float) * 300 * 40);
        for (int r = 0; r < 300; r++)
            for (int c = 0; c < 40; c++)
                values[r * 40 + c] = (float)r * 0.5f + (float)c / 3.0f;
        hid_t dcpl = chunked_dcpl(2, chunk, false, 4);
        write_dataset(file, "chunked_2d_f32", H5T_IEEE_F32LE, H5T_NATIVE_FLOAT, 2, dims, dcpl, values);
        H5Pclose(dcpl);
        free(values);
    }

    // Chunked 3-D int16 for slicing.
    {
        hsize_t dims[3] = {20, 10, 5};
        hsize_t chunk[3] = {8, 4, 5};
        int16_t values[20 * 10 * 5];
        for (int i = 0; i < 1000; i++)
            values[i] = (int16_t)(i - 500);
        hid_t dcpl = chunked_dcpl(3, chunk, true, 1);
        write_dataset(file, "chunked_3d_i16", H5T_STD_I16LE, H5T_NATIVE_INT16, 3, dims, dcpl, values);
        H5Pclose(dcpl);
    }

    // Contiguous 4-D uint16, to pin two slice dimensions.
    {
        hsize_t dims[4] = {6, 5, 4, 3};
        uint16_t values[6 * 5 * 4 * 3];
        for (int i = 0; i < 360; i++)
            values[i] = (uint16_t)(i * 11);
        write_dataset(file, "contiguous_4d_u16", H5T_STD_U16LE, H5T_NATIVE_UINT16, 4, dims, H5P_DEFAULT, values);
    }

    // Never written: unallocated contiguous storage.
    {
        hsize_t dims[1] = {100};
        write_dataset(file, "unwritten_contiguous", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, H5P_DEFAULT, NULL);
    }

    // Scalar, null and zero-length datasets.
    {
        double scalar = 2.718281828459045;
        write_dataset(file, "scalar_f64", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 0, NULL, H5P_DEFAULT, &scalar);
        write_dataset(file, "null_space", H5T_STD_I32LE, H5T_NATIVE_INT32, -1, NULL, H5P_DEFAULT, NULL);
        hsize_t dims[1] = {0};
        hsize_t maxDims[1] = {H5S_UNLIMITED};
        hsize_t chunk[1] = {16};
        hid_t dcpl = chunked_dcpl(1, chunk, false, 0);
        hid_t dataset = make_dataset(file, "zero_length", H5T_STD_I32LE, 1, dims, maxDims, dcpl);
        H5Dclose(dataset);
        H5Pclose(dcpl);
    }

    // Unlimited, extended, chunked 1-D with a sparse chunk set and a fill value.
    {
        hsize_t dims[1] = {64};
        hsize_t maxDims[1] = {H5S_UNLIMITED};
        hsize_t chunk[1] = {8};
        hid_t dcpl = chunked_dcpl(1, chunk, false, 0);
        int32_t fill = -7;
        CHECK(H5Pset_fill_value(dcpl, H5T_NATIVE_INT32, &fill));
        hid_t dataset = make_dataset(file, "sparse_unlimited", H5T_STD_I32LE, 1, dims, maxDims, dcpl);
        hsize_t start[1] = {20};
        hsize_t count[1] = {10};
        hid_t fileSpace = H5Dget_space(dataset);
        CHECK(H5Sselect_hyperslab(fileSpace, H5S_SELECT_SET, start, NULL, count, NULL));
        hid_t memSpace = H5Screate_simple(1, count, NULL);
        int32_t values[10] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10};
        CHECK(H5Dwrite(dataset, H5T_NATIVE_INT32, memSpace, fileSpace, H5P_DEFAULT, values));
        H5Sclose(memSpace);
        H5Sclose(fileSpace);
        H5Dclose(dataset);
        H5Pclose(dcpl);
    }

    // Integer widths and byte orders.
    {
        hsize_t dims[1] = {5};
        uint64_t big[5] = {0, 1, 9007199254740993ULL, 18446744073709551615ULL, 4294967296ULL};
        write_dataset(file, "u64_big", H5T_STD_U64LE, H5T_NATIVE_UINT64, 1, dims, H5P_DEFAULT, big);
        int8_t small[5] = {-128, -1, 0, 1, 127};
        write_dataset(file, "i8_range", H5T_STD_I8LE, H5T_NATIVE_INT8, 1, dims, H5P_DEFAULT, small);
        int32_t be[5] = {-2147483647 - 1, -2, 0, 65536, 2147483647};
        write_dataset(file, "i32_big_endian", H5T_STD_I32BE, H5T_NATIVE_INT32, 1, dims, H5P_DEFAULT, be);
        double bef[5] = {1.5, -2.25, 1e-310, 6.02214076e23, -0.0};
        write_dataset(file, "f64_big_endian", H5T_IEEE_F64BE, H5T_NATIVE_DOUBLE, 1, dims, H5P_DEFAULT, bef);
        int64_t i64[5] = {INT64_MIN, -1, 0, 1, INT64_MAX};
        write_dataset(file, "i64_range", H5T_STD_I64LE, H5T_NATIVE_INT64, 1, dims, H5P_DEFAULT, i64);
    }

    // Floating-point formatting edge cases.
    {
        hsize_t dims[1] = {16};
        double values[16] = {NAN, INFINITY, -INFINITY, -0.0, 0.0, 1e300, 1e-300, 5e-324,
                             0.1, 123456789.123, 1e16, 1e17, 123456789012345680.0, 0.0001, 0.00001, 100.0};
        write_dataset(file, "f64_special", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, H5P_DEFAULT, values);
        float fvalues[16] = {NAN, INFINITY, -INFINITY, -0.0f, 0.0f, 3.4e38f, 1.2e-38f, 1e-45f,
                             0.1f, 123456.789f, 1e7f, 1e8f, 16777217.0f, 0.0001f, 0.00001f, 100.0f};
        write_dataset(file, "f32_special", H5T_IEEE_F32LE, H5T_NATIVE_FLOAT, 1, dims, H5P_DEFAULT, fvalues);
    }

    // Float16 and bfloat16 (stored from float32 through libhdf5's conversion).
    {
        hsize_t dims[1] = {8};
        float values[8] = {0.0f, 1.0f, -2.5f, 0.333251953125f, 65504.0f, 6.1035156e-05f, 1e-7f, 1000.0f};
        write_dataset(file, "f16", H5T_IEEE_F16LE, H5T_NATIVE_FLOAT, 1, dims, H5P_DEFAULT, values);
        write_dataset(file, "bf16", H5T_FLOAT_BFLOAT16LE, H5T_NATIVE_FLOAT, 1, dims, H5P_DEFAULT, values);
        hsize_t imageDims[2] = {4, 2};
        write_dataset(file, "f16_image", H5T_IEEE_F16LE, H5T_NATIVE_FLOAT, 2, imageDims, H5P_DEFAULT, values);
    }

    // A wide 2-D dataset that hits maxColumns and maxScalarValues.
    {
        hsize_t dims[2] = {40, 100};
        int32_t values[40 * 100];
        for (int i = 0; i < 4000; i++)
            values[i] = i;
        write_dataset(file, "wide_i32", H5T_STD_I32LE, H5T_NATIVE_INT32, 2, dims, H5P_DEFAULT, values);
    }

    H5Fclose(file);
}

// --- types.h5 ----------------------------------------------------------------

typedef struct {
    int32_t index;
    double value;
    float ratio;
    uint8_t flag;
    char label[8];
    int16_t pair[2];
} Record;

typedef struct {
    char label[6];
    int16_t pair[2];
} UnsupportedRecord;

static void make_types(void)
{
    hid_t file = create_file("types.h5", false);

    // Compound with supported and unsupported members.
    hid_t recordType = H5Tcreate(H5T_COMPOUND, sizeof(Record));
    {
        hid_t labelType = H5Tcopy(H5T_C_S1);
        H5Tset_size(labelType, 8);
        hsize_t pairDims[1] = {2};
        hid_t pairType = H5Tarray_create2(H5T_NATIVE_INT16, 1, pairDims);
        H5Tinsert(recordType, "index", HOFFSET(Record, index), H5T_NATIVE_INT32);
        H5Tinsert(recordType, "value", HOFFSET(Record, value), H5T_NATIVE_DOUBLE);
        H5Tinsert(recordType, "label", HOFFSET(Record, label), labelType);
        H5Tinsert(recordType, "ratio", HOFFSET(Record, ratio), H5T_NATIVE_FLOAT);
        H5Tinsert(recordType, "pair", HOFFSET(Record, pair), pairType);
        H5Tinsert(recordType, "flag", HOFFSET(Record, flag), H5T_NATIVE_UINT8);
        H5Tclose(labelType);
        H5Tclose(pairType);

        hsize_t dims[1] = {25};
        Record records[25];
        memset(records, 0, sizeof(records));
        for (int i = 0; i < 25; i++) {
            records[i].index = i * 10 - 3;
            records[i].value = (double)i / 7.0;
            records[i].ratio = (float)i * 0.1f;
            records[i].flag = (uint8_t)(250 + i % 6);
            snprintf(records[i].label, sizeof(records[i].label), "r%d", i);
            records[i].pair[0] = (int16_t)i;
            records[i].pair[1] = (int16_t)-i;
        }
        hsize_t chunk[1] = {10};
        hid_t dcpl = chunked_dcpl(1, chunk, true, 3);
        write_dataset(file, "compound_records", recordType, recordType, 1, dims, dcpl, records);
        H5Pclose(dcpl);

        // 2-D compound: the shim reads only column 0 of the second dimension.
        hsize_t dims2[2] = {5, 5};
        write_dataset(file, "compound_2d", recordType, recordType, 2, dims2, H5P_DEFAULT, records);

        // Scalar compound.
        write_dataset(file, "compound_scalar", recordType, recordType, 0, NULL, H5P_DEFAULT, &records[3]);
    }

    // Compound whose members are all unsupported by the shim's column reader.
    {
        hid_t type = H5Tcreate(H5T_COMPOUND, sizeof(UnsupportedRecord));
        hid_t labelType = H5Tcopy(H5T_C_S1);
        H5Tset_size(labelType, 6);
        hsize_t pairDims[1] = {2};
        hid_t pairType = H5Tarray_create2(H5T_NATIVE_INT16, 1, pairDims);
        H5Tinsert(type, "label", HOFFSET(UnsupportedRecord, label), labelType);
        H5Tinsert(type, "pair", HOFFSET(UnsupportedRecord, pair), pairType);
        UnsupportedRecord values[3] = {{"a", {1, 2}}, {"b", {3, 4}}, {"c", {5, 6}}};
        hsize_t dims[1] = {3};
        write_dataset(file, "compound_unsupported", type, type, 1, dims, H5P_DEFAULT, values);
        H5Tclose(labelType);
        H5Tclose(pairType);
        H5Tclose(type);
    }

    // Compound with a big-endian float16 member and a 3-byte-precision integer.
    {
        hid_t type = H5Tcreate(H5T_COMPOUND, 16);
        hid_t f16be = H5Tcopy(H5T_IEEE_F16LE);
        H5Tset_order(f16be, H5T_ORDER_BE);
        H5Tinsert(type, "half", 0, f16be);
        H5Tinsert(type, "be_u32", 2, H5T_STD_U32BE);
        H5Tinsert(type, "le_f64", 8, H5T_IEEE_F64LE);
        hid_t memType = H5Tcreate(H5T_COMPOUND, sizeof(float) + sizeof(uint32_t) + sizeof(double));
        H5Tinsert(memType, "half", 0, H5T_NATIVE_FLOAT);
        H5Tinsert(memType, "be_u32", 4, H5T_NATIVE_UINT32);
        H5Tinsert(memType, "le_f64", 8, H5T_NATIVE_DOUBLE);
        struct { float half; uint32_t u; double d; } values[4] = {
            {1.5f, 1, 0.5}, {-0.25f, 4000000000u, 1e100}, {65504.0f, 7, -3.0}, {0.0f, 0, 0.0}};
        hsize_t dims[1] = {4};
        write_dataset(file, "compound_mixed_order", type, memType, 1, dims, H5P_DEFAULT, values);
        H5Tclose(memType);
        H5Tclose(f16be);
        H5Tclose(type);
    }

    // Fixed strings with each padding, and an embedded NUL.
    {
        const char *words[4] = {"alpha", "be", "", "gamma-delta"};
        H5T_str_t pads[3] = {H5T_STR_NULLTERM, H5T_STR_NULLPAD, H5T_STR_SPACEPAD};
        const char *names[3] = {"fixed_nullterm", "fixed_nullpad", "fixed_spacepad"};
        for (int p = 0; p < 3; p++) {
            hid_t type = H5Tcopy(H5T_C_S1);
            H5Tset_size(type, 12);
            H5Tset_strpad(type, pads[p]);
            char buffer[4][12];
            memset(buffer, 0, sizeof(buffer));
            for (int i = 0; i < 4; i++) {
                strncpy(buffer[i], words[i], 12);
                if (pads[p] == H5T_STR_SPACEPAD)
                    for (size_t j = strlen(words[i]); j < 12; j++)
                        buffer[i][j] = ' ';
            }
            hsize_t dims[1] = {4};
            write_dataset(file, names[p], type, type, 1, dims, H5P_DEFAULT, buffer);
            H5Tclose(type);
        }

        hid_t type = H5Tcopy(H5T_C_S1);
        H5Tset_size(type, 8);
        H5Tset_strpad(type, H5T_STR_NULLPAD);
        char buffer[2][8] = {{'a', 'b', 0, 'c', 'd', 0, 0, 0}, {'x', 'y', 'z', 0, 0, 0, 0, 0}};
        hsize_t dims[1] = {2};
        write_dataset(file, "fixed_embedded_nul", type, type, 1, dims, H5P_DEFAULT, buffer);
        H5Tclose(type);

        // 2-D fixed strings.
        hsize_t dims2[2] = {3, 2};
        hid_t type2 = H5Tcopy(H5T_C_S1);
        H5Tset_size(type2, 4);
        char grid[6][4] = {"a1", "a2", "b1", "b2", "c1", "c2"};
        write_dataset(file, "fixed_2d", type2, type2, 2, dims2, H5P_DEFAULT, grid);
        H5Tclose(type2);
    }

    // Variable-length strings, ASCII and UTF-8, chunked + compressed.
    {
        hid_t type = H5Tcopy(H5T_C_S1);
        H5Tset_size(type, H5T_VARIABLE);
        H5Tset_cset(type, H5T_CSET_UTF8);
        const char *values[6] = {"hello", "", "caf\xc3\xa9", "tab\there", "line\nbreak", "\xe2\x88\x91 sum"};
        hsize_t dims[1] = {6};
        hsize_t chunk[1] = {4};
        hid_t dcpl = chunked_dcpl(1, chunk, false, 5);
        write_dataset(file, "vlen_utf8", type, type, 1, dims, dcpl, values);
        H5Pclose(dcpl);
        H5Tset_cset(type, H5T_CSET_ASCII);
        const char *ascii[3] = {"one", "two", "three"};
        hsize_t dims3[1] = {3};
        write_dataset(file, "vlen_ascii", type, type, 1, dims3, H5P_DEFAULT, ascii);
        const char *scalar = "just one";
        write_dataset(file, "vlen_scalar", type, type, 0, NULL, H5P_DEFAULT, &scalar);
        H5Tclose(type);
    }

    // Enumeration dataset with an enum attribute.
    {
        hid_t type = H5Tenum_create(H5T_NATIVE_INT8);
        int8_t v;
        v = 0; H5Tenum_insert(type, "RED", &v);
        v = 1; H5Tenum_insert(type, "GREEN", &v);
        v = 2; H5Tenum_insert(type, "BLUE", &v);
        int8_t values[6] = {0, 1, 2, 2, 1, 0};
        hsize_t dims[1] = {6};
        hid_t dataset = make_dataset(file, "enum_colors", type, 1, dims, NULL, H5P_DEFAULT);
        CHECK(H5Dwrite(dataset, type, H5S_ALL, H5S_ALL, H5P_DEFAULT, values));
        attr_scalar(dataset, "favorite", type, type, &values[2]);
        hsize_t attrDims[1] = {3};
        attr_array(dataset, "palette", type, type, 1, attrDims, values);
        H5Dclose(dataset);
        H5Tclose(type);
    }

    // Array-type dataset.
    {
        hsize_t arrayDims[2] = {2, 3};
        hid_t type = H5Tarray_create2(H5T_NATIVE_DOUBLE, 2, arrayDims);
        double values[4][6];
        for (int i = 0; i < 24; i++)
            ((double *)values)[i] = i * 0.5;
        hsize_t dims[1] = {4};
        write_dataset(file, "array_2x3", type, type, 1, dims, H5P_DEFAULT, values);
        H5Tclose(type);
    }

    // Variable-length sequence, opaque, bitfield.
    {
        hid_t type = H5Tvlen_create(H5T_NATIVE_INT32);
        int32_t a[3] = {1, 2, 3};
        int32_t b[1] = {4};
        hvl_t values[2] = {{3, a}, {1, b}};
        hsize_t dims[1] = {2};
        write_dataset(file, "vlen_sequence", type, type, 1, dims, H5P_DEFAULT, values);
        H5Tclose(type);

        hid_t opaque = H5Tcreate(H5T_OPAQUE, 4);
        H5Tset_tag(opaque, "four bytes");
        uint8_t raw[8] = {1, 2, 3, 4, 5, 6, 7, 8};
        write_dataset(file, "opaque4", opaque, opaque, 1, dims, H5P_DEFAULT, raw);
        H5Tclose(opaque);

        uint16_t bits[2] = {0xA5A5, 0x0F0F};
        write_dataset(file, "bitfield16", H5T_STD_B16LE, H5T_NATIVE_B16, 1, dims, H5P_DEFAULT, bits);
    }

    // Native complex (HDF5 2.0 class 11), written as raw bytes.
    {
        double values[3][2] = {{1, 2}, {3, -4}, {0.5, 0.25}};
        hsize_t dims[1] = {3};
        write_dataset(file, "complex_f64", H5T_COMPLEX_IEEE_F64LE, H5T_COMPLEX_IEEE_F64LE, 1, dims, H5P_DEFAULT, values);
    }

    // Object references: old-style hobj_ref_t and the 2.x H5R_ref_t.
    {
        hobj_ref_t refs[3];
        CHECK(H5Rcreate(&refs[0], file, "/compound_records", H5R_OBJECT, -1));
        CHECK(H5Rcreate(&refs[1], file, "/enum_colors", H5R_OBJECT, -1));
        CHECK(H5Rcreate(&refs[2], file, "/", H5R_OBJECT, -1));
        hsize_t dims[1] = {3};
        write_dataset(file, "object_refs", H5T_STD_REF_OBJ, H5T_STD_REF_OBJ, 1, dims, H5P_DEFAULT, refs);

        H5R_ref_t newRefs[2];
        CHECK(H5Rcreate_object(file, "/vlen_utf8", H5P_DEFAULT, &newRefs[0]));
        CHECK(H5Rcreate_object(file, "/array_2x3", H5P_DEFAULT, &newRefs[1]));
        hsize_t dims2[1] = {2};
        write_dataset(file, "object_refs_new", H5T_STD_REF, H5T_STD_REF, 1, dims2, H5P_DEFAULT, newRefs);
        H5Rdestroy(&newRefs[0]);
        H5Rdestroy(&newRefs[1]);
    }

    // Named (committed) datatype, a dataset that uses it, and an attribute on it.
    {
        hid_t type = H5Tcopy(H5T_STD_U16BE);
        CHECK(H5Tcommit2(file, "named_u16be", type, H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT));
        uint16_t marker = 7;
        attr_scalar(type, "marker", H5T_STD_U16LE, H5T_NATIVE_UINT16, &marker);
        uint16_t values[4] = {1, 256, 65535, 4660};
        hsize_t dims[1] = {4};
        write_dataset(file, "uses_named_type", type, H5T_NATIVE_UINT16, 1, dims, H5P_DEFAULT, values);
        H5Tclose(type);

        CHECK(H5Tcommit2(file, "named_record", recordType, H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT));
    }

    // A group with attributes of every kind the shim formats or declines.
    {
        hid_t group = H5Gcreate2(file, "attrs", H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
        int32_t i32 = -42;
        attr_scalar(group, "scalar_i32", H5T_STD_I32LE, H5T_NATIVE_INT32, &i32);
        uint64_t u64 = 18446744073709551615ULL;
        attr_scalar(group, "scalar_u64", H5T_STD_U64BE, H5T_NATIVE_UINT64, &u64);
        float f32 = 0.1f;
        attr_scalar(group, "scalar_f32", H5T_IEEE_F32LE, H5T_NATIVE_FLOAT, &f32);
        attr_f64(group, "scalar_f64", 1.0 / 3.0);
        double f64s[4] = {1.5, -2.0, 1e-20, NAN};
        hsize_t d4[1] = {4};
        attr_array(group, "array_f64", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, d4, f64s);
        int16_t grid[6] = {1, 2, 3, 4, 5, 6};
        hsize_t d23[2] = {2, 3};
        attr_array(group, "matrix_i16", H5T_STD_I16LE, H5T_NATIVE_INT16, 2, d23, grid);
        uint8_t one[1] = {9};
        hsize_t d1[1] = {1};
        attr_array(group, "one_element_u8", H5T_STD_U8LE, H5T_NATIVE_UINT8, 1, d1, one);
        {
            hid_t space = H5Screate(H5S_NULL);
            hid_t attr = H5Acreate2(group, "null_attr", H5T_STD_I32LE, space, H5P_DEFAULT, H5P_DEFAULT);
            H5Aclose(attr);
            H5Sclose(space);
        }
        attr_fixed_string(group, "fixed_nullterm", "units", 10, H5T_STR_NULLTERM);
        attr_fixed_string(group, "fixed_spacepad", "pad", 8, H5T_STR_SPACEPAD);
        attr_vlen_string(group, "vlen_utf8", "\xce\xbcV", H5T_CSET_UTF8);
        attr_vlen_string(group, "vlen_ascii", "plain", H5T_CSET_ASCII);
        {
            hid_t type = H5Tcopy(H5T_C_S1);
            H5Tset_size(type, H5T_VARIABLE);
            const char *values[3] = {"x", "", "zz"};
            hsize_t d3[1] = {3};
            attr_array(group, "vlen_array", type, type, 1, d3, values);
            H5Tclose(type);
        }
        attr_scalar(group, "compound_attr", recordType, recordType, &(Record){1, 2.0, 3.0f, 4, "five", {6, 7}});
        {
            hobj_ref_t ref;
            CHECK(H5Rcreate(&ref, file, "/enum_colors", H5R_OBJECT, -1));
            attr_scalar(group, "ref_attr", H5T_STD_REF_OBJ, H5T_STD_REF_OBJ, &ref);
        }
        {
            hsize_t arrayDims[1] = {3};
            hid_t type = H5Tarray_create2(H5T_NATIVE_INT32, 1, arrayDims);
            int32_t values[3] = {7, 8, 9};
            attr_scalar(group, "array_attr", type, type, values);
            H5Tclose(type);
        }
        {
            // 300 elements: beyond the 256-element preview cap.
            int32_t values[300];
            for (int i = 0; i < 300; i++)
                values[i] = i;
            hsize_t d[1] = {300};
            attr_array(group, "many_i32", H5T_STD_I32LE, H5T_NATIVE_INT32, 1, d, values);
        }
        {
            // 200 doubles = 1600 bytes: over a 1 KiB value byte limit, under 4 KiB.
            double values[200];
            for (int i = 0; i < 200; i++)
                values[i] = i * 0.25;
            hsize_t d[1] = {200};
            attr_array(group, "two_hundred_f64", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, d, values);
        }
        {
            uint8_t raw[4] = {0xde, 0xad, 0xbe, 0xef};
            hid_t opaque = H5Tcreate(H5T_OPAQUE, 4);
            attr_scalar(group, "opaque_attr", opaque, opaque, raw);
            H5Tclose(opaque);
        }
        H5Gclose(group);
    }

    // A dataset with one float16 attribute next to an ordinary one.
    {
        hsize_t dims[1] = {3};
        int32_t values[3] = {1, 2, 3};
        hid_t dataset = make_dataset(file, "f16_attr_host", H5T_STD_I32LE, 1, dims, NULL, H5P_DEFAULT);
        CHECK(H5Dwrite(dataset, H5T_NATIVE_INT32, H5S_ALL, H5S_ALL, H5P_DEFAULT, values));
        float half = 0.5f;
        attr_scalar(dataset, "half", H5T_IEEE_F16LE, H5T_NATIVE_FLOAT, &half);
        attr_f64(dataset, "ordinary", 2.5);
        H5Dclose(dataset);
    }

    H5Tclose(recordType);
    H5Fclose(file);
}

// --- links.h5 ----------------------------------------------------------------

static hid_t ud_traverse(const char *linkName, hid_t curGroup, const void *linkData, size_t linkDataSize,
                         hid_t lapl, hid_t dxpl)
{
    (void)linkName; (void)curGroup; (void)linkData; (void)linkDataSize; (void)lapl; (void)dxpl;
    return -1;  // the spike's user-defined links never resolve
}

static void make_links(void)
{
    hid_t file = create_file("links.h5", false);
    hid_t group = H5Gcreate2(file, "data", H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
    hsize_t dims[1] = {4};
    double values[4] = {1, 2, 3, 4};
    write_dataset(group, "values", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, H5P_DEFAULT, values);
    H5Gclose(group);

    CHECK(H5Lcreate_hard(file, "/data/values", file, "hard_alias", H5P_DEFAULT, H5P_DEFAULT));
    CHECK(H5Lcreate_soft("/data/values", file, "soft_absolute", H5P_DEFAULT, H5P_DEFAULT));
    CHECK(H5Lcreate_soft("values", file, "/data/soft_relative", H5P_DEFAULT, H5P_DEFAULT));
    CHECK(H5Lcreate_soft("/does/not/exist", file, "soft_dangling", H5P_DEFAULT, H5P_DEFAULT));
    CHECK(H5Lcreate_soft("/data", file, "soft_to_group", H5P_DEFAULT, H5P_DEFAULT));
    CHECK(H5Lcreate_external("layouts.h5", "/contiguous_i32", file, "external_dataset", H5P_DEFAULT, H5P_DEFAULT));
    CHECK(H5Lcreate_external("missing.h5", "/nothing", file, "external_missing", H5P_DEFAULT, H5P_DEFAULT));

    H5L_class_t udClass = {H5L_LINK_CLASS_T_VERS, (H5L_type_t)65, "hidef-spike-ud", NULL, NULL, NULL, ud_traverse, NULL, NULL};
    CHECK(H5Lregister(&udClass));
    // The user-defined link lives in its own group beside an ordinary dataset,
    // so a reader that rejects the whole group only loses this group.
    hid_t udGroup = H5Gcreate2(file, "ud_group", H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
    write_dataset(udGroup, "plain", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, H5P_DEFAULT, values);
    const char udPayload[] = "opaque user-defined payload";
    CHECK(H5Lcreate_ud(udGroup, "user_defined", (H5L_type_t)65, udPayload, sizeof(udPayload), H5P_DEFAULT, H5P_DEFAULT));
    H5Gclose(udGroup);

    H5Fclose(file);
}

// Chunked datasets with every chunk index type: fixed array, extensible array,
// version 2 B-tree, single chunk and implicit. These need a version 4 or later
// layout message, so they appear only in files with a raised low bound.
static void write_chunk_indexes(hid_t file)
{
    hsize_t d[1] = {1000};
    hsize_t chunk[1] = {100};
    int32_t v[1000];
    for (int i = 0; i < 1000; i++)
        v[i] = i * i;
    hid_t dcpl = chunked_dcpl(1, chunk, true, 6);
    write_dataset(file, "fixed_array_index", H5T_STD_I32LE, H5T_NATIVE_INT32, 1, d, dcpl, v);
    hsize_t maxDims[1] = {H5S_UNLIMITED};
    hid_t ds = make_dataset(file, "extensible_array_index", H5T_STD_I32LE, 1, d, maxDims, dcpl);
    CHECK(H5Dwrite(ds, H5T_NATIVE_INT32, H5S_ALL, H5S_ALL, H5P_DEFAULT, v));
    H5Dclose(ds);
    H5Pclose(dcpl);

    hsize_t d2[2] = {30, 20};
    hsize_t maxDims2[2] = {H5S_UNLIMITED, H5S_UNLIMITED};
    hsize_t chunk2[2] = {7, 6};
    hid_t dcpl2 = chunked_dcpl(2, chunk2, false, 2);
    hid_t ds2 = make_dataset(file, "btree2_index", H5T_STD_I32LE, 2, d2, maxDims2, dcpl2);
    CHECK(H5Dwrite(ds2, H5T_NATIVE_INT32, H5S_ALL, H5S_ALL, H5P_DEFAULT, v));
    H5Dclose(ds2);
    H5Pclose(dcpl2);

    // One chunk covering the whole fixed-size dataset.
    hsize_t single[1] = {1000};
    hid_t dcpl3 = chunked_dcpl(1, single, true, 4);
    write_dataset(file, "single_chunk_index", H5T_STD_I32LE, H5T_NATIVE_INT32, 1, d, dcpl3, v);
    H5Pclose(dcpl3);

    // Early allocation, no filters, fixed size: the implicit index.
    hid_t dcpl4 = chunked_dcpl(1, chunk, false, 0);
    CHECK(H5Pset_alloc_time(dcpl4, H5D_ALLOC_TIME_EARLY));
    write_dataset(file, "implicit_index", H5T_STD_I32LE, H5T_NATIVE_INT32, 1, d, dcpl4, v);
    H5Pclose(dcpl4);
}

// --- indexes114.h5 (libver 1.14: the same chunk indexes in a version 4 layout)

static void make_indexes_v114(void)
{
    hid_t fapl = H5Pcreate(H5P_FILE_ACCESS);
    CHECK(H5Pset_libver_bounds(fapl, H5F_LIBVER_V114, H5F_LIBVER_V114));
    hid_t file = H5Fcreate(out_path("indexes114.h5"), H5F_ACC_TRUNC, H5P_DEFAULT, fapl);
    CHECK(file);
    H5Pclose(fapl);
    write_chunk_indexes(file);
    H5Fclose(file);
}

// --- filters.h5 (the other built-in filters: Fletcher32, N-bit, scale-offset)

static void make_filters(void)
{
    hid_t file = create_file("filters.h5", false);
    hsize_t dims[1] = {500};
    hsize_t chunk[1] = {64};
    int32_t ints[500];
    double doubles[500];
    for (int i = 0; i < 500; i++) {
        ints[i] = (i * 37) % 4000 - 2000;
        doubles[i] = sin(i / 25.0) * 100.0;
    }

    hid_t dcpl = chunked_dcpl(1, chunk, true, 4);
    CHECK(H5Pset_fletcher32(dcpl));
    write_dataset(file, "fletcher32_deflate", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, dcpl, doubles);
    H5Pclose(dcpl);

    // A 13-bit signed integer packed by the N-bit filter.
    hid_t packed = H5Tcopy(H5T_STD_I32LE);
    CHECK(H5Tset_precision(packed, 13));
    dcpl = chunked_dcpl(1, chunk, false, 0);
    CHECK(H5Pset_nbit(dcpl));
    write_dataset(file, "nbit_i13", packed, H5T_NATIVE_INT32, 1, dims, dcpl, ints);
    H5Pclose(dcpl);
    H5Tclose(packed);

    dcpl = chunked_dcpl(1, chunk, false, 0);
    CHECK(H5Pset_scaleoffset(dcpl, H5Z_SO_INT, H5Z_SO_INT_MINBITS_DEFAULT));
    write_dataset(file, "scaleoffset_int", H5T_STD_I32LE, H5T_NATIVE_INT32, 1, dims, dcpl, ints);
    H5Pclose(dcpl);

    dcpl = chunked_dcpl(1, chunk, false, 0);
    CHECK(H5Pset_scaleoffset(dcpl, H5Z_SO_FLOAT_DSCALE, 3));
    write_dataset(file, "scaleoffset_dscale", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, dcpl, doubles);
    H5Pclose(dcpl);

    H5Fclose(file);
}

// --- storage.h5 (virtual dataset and external raw storage) --------------------

static void make_storage(void)
{
    hid_t file = create_file("storage.h5", false);
    hsize_t partDims[1] = {50};
    double first[50], second[50];
    for (int i = 0; i < 50; i++) {
        first[i] = i * 0.5;
        second[i] = 100.0 + i;
    }
    write_dataset(file, "part_a", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, partDims, H5P_DEFAULT, first);
    write_dataset(file, "part_b", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, partDims, H5P_DEFAULT, second);

    // /virtual concatenates part_a and part_b from this same file (".").
    hsize_t virtualDims[1] = {100};
    hid_t virtualSpace = H5Screate_simple(1, virtualDims, NULL);
    hid_t sourceSpace = H5Screate_simple(1, partDims, NULL);
    hid_t dcpl = H5Pcreate(H5P_DATASET_CREATE);
    hsize_t start[1] = {0};
    CHECK(H5Sselect_hyperslab(virtualSpace, H5S_SELECT_SET, start, NULL, partDims, NULL));
    CHECK(H5Pset_virtual(dcpl, virtualSpace, ".", "/part_a", sourceSpace));
    start[0] = 50;
    CHECK(H5Sselect_hyperslab(virtualSpace, H5S_SELECT_SET, start, NULL, partDims, NULL));
    CHECK(H5Pset_virtual(dcpl, virtualSpace, ".", "/part_b", sourceSpace));
    CHECK(H5Sselect_all(virtualSpace));
    hid_t virtualDataset = H5Dcreate2(file, "virtual", H5T_IEEE_F64LE, virtualSpace, H5P_DEFAULT, dcpl, H5P_DEFAULT);
    CHECK(virtualDataset);
    H5Dclose(virtualDataset);
    H5Pclose(dcpl);
    H5Sclose(sourceSpace);
    H5Sclose(virtualSpace);

    // /external_raw keeps its values in storage.raw beside the file.
    hid_t externalDcpl = H5Pcreate(H5P_DATASET_CREATE);
    CHECK(H5Pset_external(externalDcpl, "storage.raw", 0, 50 * sizeof(double)));
    hid_t accessList = H5Pcreate(H5P_DATASET_ACCESS);
    CHECK(H5Pset_efile_prefix(accessList, outputDir));
    hid_t externalSpace = H5Screate_simple(1, partDims, NULL);
    hid_t externalDataset = H5Dcreate2(file, "external_raw", H5T_IEEE_F64LE, externalSpace, H5P_DEFAULT,
                                       externalDcpl, accessList);
    CHECK(externalDataset);
    CHECK(H5Dwrite(externalDataset, H5T_NATIVE_DOUBLE, H5S_ALL, H5S_ALL, H5P_DEFAULT, second));
    H5Dclose(externalDataset);
    H5Sclose(externalSpace);
    H5Pclose(accessList);
    H5Pclose(externalDcpl);

    H5Fclose(file);
}

// --- dense.h5 (libver latest: v3 superblock, compact/dense link storage) -----

static void make_dense(void)
{
    hid_t file = create_file("dense.h5", true);

    // 40 links: past the default 8-link compact limit, so stored densely.
    hid_t dense = H5Gcreate2(file, "dense_group", H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
    for (int i = 0; i < 40; i++) {
        char name[32];
        snprintf(name, sizeof(name), "item_%02d", (i * 17) % 40);
        hsize_t dims[1] = {3};
        int32_t values[3] = {i, i + 1, i + 2};
        write_dataset(dense, name, H5T_STD_I32LE, H5T_NATIVE_INT32, 1, dims, H5P_DEFAULT, values);
    }
    hid_t sub = H5Gcreate2(dense, "zz_subgroup", H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
    H5Gclose(sub);
    CHECK(H5Lcreate_soft("item_00", dense, "zz_soft", H5P_DEFAULT, H5P_DEFAULT));
    H5Gclose(dense);

    // 30 attributes: past the default 8-attribute compact limit.
    hsize_t dims[1] = {2};
    double values[2] = {0.5, 1.5};
    hid_t dataset = make_dataset(file, "many_attrs", H5T_IEEE_F64LE, 1, dims, NULL, H5P_DEFAULT);
    CHECK(H5Dwrite(dataset, H5T_NATIVE_DOUBLE, H5S_ALL, H5S_ALL, H5P_DEFAULT, values));
    for (int i = 0; i < 30; i++) {
        char name[32];
        snprintf(name, sizeof(name), "attr_%02d", (i * 7) % 30);
        attr_f64(dataset, name, i * 1.25);
    }
    H5Dclose(dataset);

    // A group whose attributes use creation-order tracking and dense storage.
    hid_t gcpl = H5Pcreate(H5P_GROUP_CREATE);
    CHECK(H5Pset_link_creation_order(gcpl, H5P_CRT_ORDER_TRACKED | H5P_CRT_ORDER_INDEXED));
    CHECK(H5Pset_attr_creation_order(gcpl, H5P_CRT_ORDER_TRACKED | H5P_CRT_ORDER_INDEXED));
    hid_t ordered = H5Gcreate2(file, "ordered", H5P_DEFAULT, gcpl, H5P_DEFAULT);
    const char *names[12] = {"zeta", "alpha", "Mu", "beta", "_under", "9nine", "eta", "Gamma", "delta", "iota", "kappa", "lambda"};
    for (int i = 0; i < 12; i++) {
        attr_f64(ordered, names[i], (double)i);
        hsize_t d[1] = {1};
        int32_t v[1] = {i};
        write_dataset(ordered, names[i], H5T_STD_I32LE, H5T_NATIVE_INT32, 1, d, H5P_DEFAULT, v);
    }
    H5Gclose(ordered);
    H5Pclose(gcpl);

    write_chunk_indexes(file);

    H5Fclose(file);
}

// --- axes.h5 -----------------------------------------------------------------

static void attach_dimension_scale(hid_t file, hid_t dataset, const char *scalePath)
{
    hid_t refType = H5Tvlen_create(H5T_STD_REF_OBJ);
    hsize_t listDims[1] = {1};
    hid_t listSpace = H5Screate_simple(1, listDims, NULL);
    hid_t attr = H5Acreate2(dataset, "DIMENSION_LIST", refType, listSpace, H5P_DEFAULT, H5P_DEFAULT);
    hobj_ref_t ref;
    CHECK(H5Rcreate(&ref, file, scalePath, H5R_OBJECT, -1));
    hvl_t list[1] = {{1, &ref}};
    CHECK(H5Awrite(attr, refType, list));
    H5Aclose(attr);
    H5Sclose(listSpace);
    H5Tclose(refType);
}

static void make_axes(void)
{
    hid_t file = create_file("axes.h5", false);
    hsize_t dims[1] = {40};
    double values[40];
    for (int i = 0; i < 40; i++)
        values[i] = cos(i * 0.3);

    // 1. A sibling "time" dataset.
    {
        hid_t group = H5Gcreate2(file, "named_time", H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
        double time[40];
        for (int i = 0; i < 40; i++)
            time[i] = 1000.0 + i * 0.001;
        write_dataset(group, "time", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, H5P_DEFAULT, time);
        write_dataset(group, "signal", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, H5P_DEFAULT, values);
        // Also 2-D data against the same axis.
        hsize_t d2[2] = {40, 3};
        double v2[120];
        for (int i = 0; i < 120; i++)
            v2[i] = i;
        write_dataset(group, "matrix", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 2, d2, H5P_DEFAULT, v2);
        H5Gclose(group);
    }

    // 2. An integer time dataset, and one shorter than the data.
    {
        hid_t group = H5Gcreate2(file, "int_time", H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
        int64_t time[40];
        for (int i = 0; i < 40; i++)
            time[i] = 1700000000000LL + i * 250;
        write_dataset(group, "time", H5T_STD_I64LE, H5T_NATIVE_INT64, 1, dims, H5P_DEFAULT, time);
        write_dataset(group, "signal", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, H5P_DEFAULT, values);
        H5Gclose(group);

        hid_t shortGroup = H5Gcreate2(file, "short_time", H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
        hsize_t shortDims[1] = {10};
        write_dataset(shortGroup, "time", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, shortDims, H5P_DEFAULT, values);
        write_dataset(shortGroup, "signal", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, H5P_DEFAULT, values);
        attr_f64(shortGroup, "sampling_rate", 4.0);
        H5Gclose(shortGroup);
    }

    // 3. Attribute time axes: on the dataset, on the group, as strings and ints.
    {
        hid_t group = H5Gcreate2(file, "attr_time", H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
        attr_f64(group, "start_time", 1717080000.123456);
        hid_t dataset = make_dataset(group, "on_dataset", H5T_IEEE_F64LE, 1, dims, NULL, H5P_DEFAULT);
        CHECK(H5Dwrite(dataset, H5T_NATIVE_DOUBLE, H5S_ALL, H5S_ALL, H5P_DEFAULT, values));
        attr_f64(dataset, "sampling_rate", 3.0);
        H5Dclose(dataset);

        hid_t ds2 = make_dataset(group, "string_rate", H5T_IEEE_F64LE, 1, dims, NULL, H5P_DEFAULT);
        CHECK(H5Dwrite(ds2, H5T_NATIVE_DOUBLE, H5S_ALL, H5S_ALL, H5P_DEFAULT, values));
        attr_fixed_string(ds2, "sampling_rate", " 250.5 Hz", 16, H5T_STR_NULLTERM);
        attr_vlen_string(ds2, "start_time", "-12.5s", H5T_CSET_ASCII);
        H5Dclose(ds2);

        hid_t ds3 = make_dataset(group, "int_rate", H5T_IEEE_F64LE, 1, dims, NULL, H5P_DEFAULT);
        CHECK(H5Dwrite(ds3, H5T_NATIVE_DOUBLE, H5S_ALL, H5S_ALL, H5P_DEFAULT, values));
        uint16_t rate = 1000;
        attr_scalar(ds3, "sampling_rate", H5T_STD_U16LE, H5T_NATIVE_UINT16, &rate);
        int8_t start = -3;
        attr_scalar(ds3, "start_time", H5T_STD_I8LE, H5T_NATIVE_INT8, &start);
        H5Dclose(ds3);

        hid_t ds4 = make_dataset(group, "bad_rate", H5T_IEEE_F64LE, 1, dims, NULL, H5P_DEFAULT);
        CHECK(H5Dwrite(ds4, H5T_NATIVE_DOUBLE, H5S_ALL, H5S_ALL, H5P_DEFAULT, values));
        attr_f64(ds4, "sampling_rate", -5.0);
        H5Dclose(ds4);

        hid_t ds5 = make_dataset(group, "array_rate", H5T_IEEE_F64LE, 1, dims, NULL, H5P_DEFAULT);
        CHECK(H5Dwrite(ds5, H5T_NATIVE_DOUBLE, H5S_ALL, H5S_ALL, H5P_DEFAULT, values));
        double one[1] = {8.0};
        hsize_t d1[1] = {1};
        attr_array(ds5, "sampling_rate", H5T_IEEE_F32LE, H5T_NATIVE_DOUBLE, 1, d1, one);
        H5Dclose(ds5);

        H5Gclose(group);
    }

    // 4. Dimension scales, attached by hand as the H5DS API would.
    {
        hid_t group = H5Gcreate2(file, "scales", H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
        double axis[40];
        for (int i = 0; i < 40; i++)
            axis[i] = 0.5 * i - 3.0;
        hid_t scale = make_dataset(group, "x", H5T_IEEE_F32LE, 1, dims, NULL, H5P_DEFAULT);
        CHECK(H5Dwrite(scale, H5T_NATIVE_DOUBLE, H5S_ALL, H5S_ALL, H5P_DEFAULT, axis));
        attr_fixed_string(scale, "CLASS", "DIMENSION_SCALE", 16, H5T_STR_NULLTERM);
        attr_fixed_string(scale, "NAME", "position (mm)", 14, H5T_STR_NULLTERM);
        H5Dclose(scale);

        hid_t unnamed = make_dataset(group, "unnamed_axis", H5T_STD_U32LE, 1, dims, NULL, H5P_DEFAULT);
        uint32_t counts[40];
        for (int i = 0; i < 40; i++)
            counts[i] = (uint32_t)(i * 5);
        CHECK(H5Dwrite(unnamed, H5T_NATIVE_UINT32, H5S_ALL, H5S_ALL, H5P_DEFAULT, counts));
        attr_fixed_string(unnamed, "CLASS", "DIMENSION_SCALE", 16, H5T_STR_NULLTERM);
        H5Dclose(unnamed);

        hid_t dataset = make_dataset(group, "measured", H5T_IEEE_F64LE, 1, dims, NULL, H5P_DEFAULT);
        CHECK(H5Dwrite(dataset, H5T_NATIVE_DOUBLE, H5S_ALL, H5S_ALL, H5P_DEFAULT, values));
        attach_dimension_scale(file, dataset, "/scales/x");
        H5Dclose(dataset);

        hid_t other = make_dataset(group, "counted", H5T_IEEE_F64LE, 1, dims, NULL, H5P_DEFAULT);
        CHECK(H5Dwrite(other, H5T_NATIVE_DOUBLE, H5S_ALL, H5S_ALL, H5P_DEFAULT, values));
        attach_dimension_scale(file, other, "/scales/unnamed_axis");
        H5Dclose(other);
        H5Gclose(group);
    }

    // 5. A string-typed time axis (formatted, but given precision 0).
    {
        hid_t group = H5Gcreate2(file, "string_time", H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
        hid_t type = H5Tcopy(H5T_C_S1);
        H5Tset_size(type, 6);
        char labels[40][6];
        for (int i = 0; i < 40; i++)
            snprintf(labels[i], 6, "t%02d", i);
        write_dataset(group, "time", type, type, 1, dims, H5P_DEFAULT, labels);
        write_dataset(group, "signal", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, H5P_DEFAULT, values);
        H5Tclose(type);
        H5Gclose(group);
    }

    H5Fclose(file);
}

// --- images.h5 ---------------------------------------------------------------

static void make_images(void)
{
    hid_t file = create_file("images.h5", false);

    {
        hsize_t dims[2] = {120, 200};
        uint8_t *pixels = malloc(120 * 200);
        for (int y = 0; y < 120; y++)
            for (int x = 0; x < 200; x++)
                pixels[y * 200 + x] = (uint8_t)((x + 2 * y) & 0xff);
        hsize_t chunk[2] = {32, 32};
        hid_t dcpl = chunked_dcpl(2, chunk, true, 4);
        write_dataset(file, "gray_u8", H5T_STD_U8LE, H5T_NATIVE_UINT8, 2, dims, dcpl, pixels);
        H5Pclose(dcpl);
        free(pixels);
    }
    {
        hsize_t dims[3] = {48, 64, 3};
        uint8_t *pixels = malloc(48 * 64 * 3);
        for (int y = 0; y < 48; y++)
            for (int x = 0; x < 64; x++) {
                pixels[(y * 64 + x) * 3 + 0] = (uint8_t)(x * 4);
                pixels[(y * 64 + x) * 3 + 1] = (uint8_t)(y * 5);
                pixels[(y * 64 + x) * 3 + 2] = (uint8_t)((x ^ y) * 3);
            }
        write_dataset(file, "rgb_u8", H5T_STD_U8LE, H5T_NATIVE_UINT8, 3, dims, H5P_DEFAULT, pixels);
        free(pixels);
    }
    {
        hsize_t dims[3] = {32, 32, 4};
        uint8_t *pixels = malloc(32 * 32 * 4);
        for (int i = 0; i < 32 * 32; i++) {
            pixels[i * 4 + 0] = (uint8_t)(i & 0xff);
            pixels[i * 4 + 1] = (uint8_t)((i * 3) & 0xff);
            pixels[i * 4 + 2] = (uint8_t)((i * 7) & 0xff);
            pixels[i * 4 + 3] = (uint8_t)((i * 11) & 0xff);
        }
        hsize_t chunk[3] = {16, 16, 4};
        hid_t dcpl = chunked_dcpl(3, chunk, false, 2);
        write_dataset(file, "rgba_u8", H5T_STD_U8LE, H5T_NATIVE_UINT8, 3, dims, dcpl, pixels);
        H5Pclose(dcpl);
        free(pixels);
    }
    {
        hsize_t dims[3] = {10, 12, 2};
        uint8_t pixels[10 * 12 * 2];
        for (int i = 0; i < 240; i++)
            pixels[i] = (uint8_t)(i * 13);
        write_dataset(file, "gray_alpha_u8", H5T_STD_U8LE, H5T_NATIVE_UINT8, 3, dims, H5P_DEFAULT, pixels);
    }
    {
        hsize_t dims[2] = {50, 70};
        float *pixels = malloc(sizeof(float) * 50 * 70);
        for (int i = 0; i < 3500; i++)
            pixels[i] = (float)sin(i * 0.01) * 3.5f + 0.25f;
        pixels[17] = NAN;
        write_dataset(file, "float_nan", H5T_IEEE_F32LE, H5T_NATIVE_FLOAT, 2, dims, H5P_DEFAULT, pixels);
        free(pixels);
    }
    {
        hsize_t dims[2] = {30, 30};
        int16_t pixels[900];
        for (int i = 0; i < 900; i++)
            pixels[i] = (int16_t)(i * 37 - 16000);
        write_dataset(file, "i16", H5T_STD_I16BE, H5T_NATIVE_INT16, 2, dims, H5P_DEFAULT, pixels);
    }
    {
        hsize_t dims[3] = {8, 9, 4};
        double pixels[8 * 9 * 4];
        for (int i = 0; i < 288; i++)
            pixels[i] = (i % 4 == 3) ? 1e6 : i * 0.123456789;
        write_dataset(file, "rgba_f64", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 3, dims, H5P_DEFAULT, pixels);
    }
    {
        hsize_t dims[2] = {20, 20};
        double pixels[400];
        for (int i = 0; i < 400; i++)
            pixels[i] = 42.0;
        write_dataset(file, "constant_f64", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 2, dims, H5P_DEFAULT, pixels);
    }
    {
        // Large enough to downsample at the default 2048 cap.
        hsize_t dims[2] = {5000, 300};
        uint16_t *pixels = malloc(sizeof(uint16_t) * 5000 * 300);
        for (int i = 0; i < 5000 * 300; i++)
            pixels[i] = (uint16_t)((i * 7919) % 65536);
        hsize_t chunk[2] = {256, 300};
        hid_t dcpl = chunked_dcpl(2, chunk, true, 1);
        write_dataset(file, "tall_u16", H5T_STD_U16LE, H5T_NATIVE_UINT16, 2, dims, dcpl, pixels);
        H5Pclose(dcpl);
        free(pixels);
    }
    {
        hsize_t dims[3] = {4, 4, 5};
        uint8_t pixels[80] = {0};
        write_dataset(file, "five_channels", H5T_STD_U8LE, H5T_NATIVE_UINT8, 3, dims, H5P_DEFAULT, pixels);
        hsize_t d1[1] = {10};
        write_dataset(file, "one_d", H5T_STD_U8LE, H5T_NATIVE_UINT8, 1, d1, H5P_DEFAULT, pixels);
        hsize_t d0[2] = {0, 5};
        write_dataset(file, "empty_2d", H5T_STD_U8LE, H5T_NATIVE_UINT8, 2, d0, H5P_DEFAULT, NULL);
        hid_t type = H5Tcopy(H5T_C_S1);
        H5Tset_size(type, 4);
        char strings[4][4] = {"a", "b", "c", "d"};
        hsize_t d2[2] = {2, 2};
        write_dataset(file, "strings_2d", type, type, 2, d2, H5P_DEFAULT, strings);
        H5Tclose(type);
        int8_t signedPixels[16];
        for (int i = 0; i < 16; i++)
            signedPixels[i] = (int8_t)(i * 16 - 128);
        hsize_t d4[2] = {4, 4};
        write_dataset(file, "i8", H5T_STD_I8LE, H5T_NATIVE_INT8, 2, d4, H5P_DEFAULT, signedPixels);
    }

    H5Fclose(file);
}

// --- inuse.h5: a v3-superblock file whose writer exited without closing -------

static void make_in_use(void)
{
    fflush(stdout);
    pid_t pid = fork();
    if (pid == 0) {
        hid_t file = create_file("inuse.h5", true);
        hsize_t dims[1] = {3};
        double values[3] = {1, 2, 3};
        write_dataset(file, "values", H5T_IEEE_F64LE, H5T_NATIVE_DOUBLE, 1, dims, H5P_DEFAULT, values);
        H5Fflush(file, H5F_SCOPE_GLOBAL);
        _exit(0);  // leaves the superblock's write-access status flags set
    }
    int status = 0;
    waitpid(pid, &status, 0);
}

int main(int argc, char **argv)
{
    if (argc != 2) {
        fprintf(stderr, "usage: make-corpus <output-dir>\n");
        return 2;
    }
    snprintf(outputDir, sizeof(outputDir), "%s", argv[1]);
    H5Eset_auto2(H5E_DEFAULT, NULL, NULL);

    make_layouts();
    make_types();
    make_links();
    make_filters();
    make_dense();
    make_storage();
    make_indexes_v114();
    make_axes();
    make_images();
    make_in_use();
    printf("corpus written to %s\n", outputDir);
    return 0;
}
