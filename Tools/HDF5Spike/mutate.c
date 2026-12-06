// SPDX-FileCopyrightText: 2026 Twarge LLC
// SPDX-License-Identifier: Apache-2.0
//
// Writes a damaged copy of an HDF5 file for the spike's robustness check:
// odd seeds flip a few random bytes, even seeds truncate the file.
//
// Usage: mutate <input> <output> <seed>

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static uint64_t next(uint64_t *state)
{
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    return *state;
}

int main(int argc, char **argv)
{
    if (argc != 4) {
        fprintf(stderr, "usage: mutate <input> <output> <seed>\n");
        return 2;
    }
    FILE *in = fopen(argv[1], "rb");
    if (in == NULL)
        return 1;
    fseek(in, 0, SEEK_END);
    long size = ftell(in);
    fseek(in, 0, SEEK_SET);
    unsigned char *bytes = malloc(size > 0 ? (size_t)size : 1);
    if (bytes == NULL || fread(bytes, 1, (size_t)size, in) != (size_t)size)
        return 1;
    fclose(in);

    uint64_t seed = strtoull(argv[3], NULL, 10);
    uint64_t state = seed * 0x9e3779b97f4a7c15u + 1;
    long keep = size;
    if (seed % 2 == 0) {
        keep = (long)(next(&state) % (uint64_t)(size > 0 ? size : 1));
    } else {
        int flips = 1 + (int)(next(&state) % 8);
        for (int i = 0; i < flips && size > 0; i++) {
            uint64_t offset = next(&state) % (uint64_t)size;
            bytes[offset] ^= (unsigned char)(1 + next(&state) % 255);
        }
    }

    FILE *out = fopen(argv[2], "wb");
    if (out == NULL || fwrite(bytes, 1, (size_t)keep, out) != (size_t)keep)
        return 1;
    fclose(out);
    free(bytes);
    return 0;
}
