// SPDX-FileCopyrightText: 2026 Twarge LLC
// SPDX-License-Identifier: Apache-2.0
//
// Writes the hdf5-pure spike's benchmark file: /signal, a 2 GiB (uncompressed)
// 1-D float64 noisy sine, chunked 65536 elements with shuffle and deflate 4,
// and /many, a group of 1000 small datasets for the listing benchmark.
//
// Usage: make-bench <output.h5>

#include <hdf5.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#define CHECK(expression)                                                                  \
    do {                                                                                   \
        if ((expression) < 0) {                                                            \
            fprintf(stderr, "make-bench: %s failed at line %d\n", #expression, __LINE__); \
            exit(1);                                                                       \
        }                                                                                  \
    } while (0)

enum {
    TOTAL_ELEMENTS = 1 << 28,  // 2 GiB of float64
    CHUNK_ELEMENTS = 1 << 16,
    SLAB_ELEMENTS = 1 << 24,
    SMALL_DATASETS = 1000,
};

int main(int argc, char **argv)
{
    if (argc != 2) {
        fprintf(stderr, "usage: make-bench <output.h5>\n");
        return 2;
    }

    hid_t file = H5Fcreate(argv[1], H5F_ACC_TRUNC, H5P_DEFAULT, H5P_DEFAULT);
    CHECK(file);

    hsize_t dims[1] = {TOTAL_ELEMENTS};
    hsize_t chunk[1] = {CHUNK_ELEMENTS};
    hid_t space = H5Screate_simple(1, dims, NULL);
    hid_t dcpl = H5Pcreate(H5P_DATASET_CREATE);
    CHECK(H5Pset_chunk(dcpl, 1, chunk));
    CHECK(H5Pset_shuffle(dcpl));
    CHECK(H5Pset_deflate(dcpl, 4));
    hid_t dataset = H5Dcreate2(file, "signal", H5T_IEEE_F64LE, space, H5P_DEFAULT, dcpl, H5P_DEFAULT);
    CHECK(dataset);

    double *slab = malloc(sizeof(double) * SLAB_ELEMENTS);
    if (slab == NULL)
        return 1;
    uint64_t state = 0x9e3779b97f4a7c15u;
    hsize_t slabDims[1] = {SLAB_ELEMENTS};
    hid_t memory = H5Screate_simple(1, slabDims, NULL);
    for (hsize_t offset = 0; offset < TOTAL_ELEMENTS; offset += SLAB_ELEMENTS) {
        for (size_t i = 0; i < SLAB_ELEMENTS; i++) {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            double noise = (double)(state >> 11) / 9007199254740992.0 - 0.5;
            double t = (double)(offset + i);
            slab[i] = sin(t * 2.0 * M_PI / 100000.0) + 0.2 * noise;
        }
        hsize_t start[1] = {offset};
        CHECK(H5Sselect_hyperslab(space, H5S_SELECT_SET, start, NULL, slabDims, NULL));
        CHECK(H5Dwrite(dataset, H5T_NATIVE_DOUBLE, memory, space, H5P_DEFAULT, slab));
        fprintf(stderr, "\rwrote %llu of %u elements", (unsigned long long)(offset + SLAB_ELEMENTS),
                (unsigned)TOTAL_ELEMENTS);
    }
    fprintf(stderr, "\n");
    free(slab);
    H5Sclose(memory);
    H5Dclose(dataset);
    H5Pclose(dcpl);
    H5Sclose(space);

    hid_t group = H5Gcreate2(file, "many", H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
    CHECK(group);
    hsize_t smallDims[1] = {16};
    hid_t smallSpace = H5Screate_simple(1, smallDims, NULL);
    double values[16];
    for (int i = 0; i < SMALL_DATASETS; i++) {
        char name[32];
        snprintf(name, sizeof(name), "d%04d", i);
        for (int j = 0; j < 16; j++)
            values[j] = i + j / 16.0;
        hid_t small = H5Dcreate2(group, name, H5T_IEEE_F64LE, smallSpace, H5P_DEFAULT, H5P_DEFAULT, H5P_DEFAULT);
        CHECK(small);
        CHECK(H5Dwrite(small, H5T_NATIVE_DOUBLE, H5S_ALL, H5S_ALL, H5P_DEFAULT, values));
        H5Dclose(small);
    }
    H5Sclose(smallSpace);
    H5Gclose(group);
    H5Fclose(file);
    return 0;
}
