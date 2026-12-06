// SPDX-FileCopyrightText: 2026 Twarge LLC
// SPDX-License-Identifier: Apache-2.0
//
// Times one shim operation on the benchmark file from make-bench.c. Linked
// against either the C shim or the Rust shim. Prints the time the operation
// took inside the process (open included) and a digest of its result, so the
// two builds can be checked for doing the same work. Run it under
// /usr/bin/time -l for wall time and peak RSS.
//
// Usage: bench <bench.h5> plot|plot1024|window|children

#include "HiDeFHDF5.h"

#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

static double now_seconds(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec + (double)ts.tv_nsec / 1e9;
}

static uint64_t fnv1a(const char *text)
{
    uint64_t hash = 1469598103934665603u;
    for (const char *p = text == NULL ? "" : text; *p != '\0'; p++) {
        hash ^= (unsigned char)*p;
        hash *= 1099511628211u;
    }
    return hash;
}

static void print_preview(const HDHDFDatasetPreview *preview)
{
    printf("error=%s\nsummary=%s\nrows=%llu stride=%llu start=%llu total=%llu\n",
           preview->errorMessage == NULL ? "(null)" : preview->errorMessage,
           preview->summary == NULL ? "(null)" : preview->summary,
           (unsigned long long)preview->rowCount, (unsigned long long)preview->rowStride,
           (unsigned long long)preview->startRow, (unsigned long long)preview->totalRowCount);
    printf("text bytes=%zu fnv=%016llx\n", preview->text == NULL ? 0 : strlen(preview->text),
           (unsigned long long)fnv1a(preview->text));
    printf("x axis bytes=%zu fnv=%016llx\n", preview->xAxisValues == NULL ? 0 : strlen(preview->xAxisValues),
           (unsigned long long)fnv1a(preview->xAxisValues));
}

int main(int argc, char **argv)
{
    if (argc != 3) {
        fprintf(stderr, "usage: bench <bench.h5> plot|plot1024|window|children\n");
        return 2;
    }
    const char *mode = argv[2];
    double start = now_seconds();

    char *error = NULL;
    HDHDFFile *file = HDHDFOpenFile(argv[1], &error);
    if (file == NULL) {
        fprintf(stderr, "open failed: %s\n", error == NULL ? "(null)" : error);
        return 1;
    }

    if (strcmp(mode, "plot") == 0 || strcmp(mode, "plot1024") == 0) {
        // The app's widest request: 4096 rows, 16 columns.
        uint64_t targetRows = strcmp(mode, "plot") == 0 ? 4096 : 1024;
        HDHDFDatasetPreview preview = HDHDFCopyDatasetPlotPreview(file, "/signal", targetRows, 16, targetRows * 16);
        print_preview(&preview);
        HDHDFFreeDatasetPreview(&preview);
    } else if (strcmp(mode, "window") == 0) {
        uint64_t middle = (UINT64_C(1) << 28) / 2;
        HDHDFDatasetPreview preview = HDHDFCopyDatasetPreviewWindow(file, "/signal", middle, 1000, 64, 1000 * 64);
        print_preview(&preview);
        HDHDFFreeDatasetPreview(&preview);
    } else if (strcmp(mode, "children") == 0) {
        HDHDFObjectInfo root = HDHDFCopyRootObjectInfo(file, &error);
        printf("root children=%llu\n", (unsigned long long)root.childCount);
        HDHDFFreeObjectInfo(&root);
        HDHDFObjectList top = HDHDFCopyChildren(file, "/");
        printf("/ count=%zu error=%s\n", top.count, top.errorMessage == NULL ? "(null)" : top.errorMessage);
        for (size_t i = 0; i < top.count; i++)
            printf("  %s storage=%llu\n", top.items[i].name, (unsigned long long)top.items[i].storageSize);
        HDHDFFreeObjectList(&top);
        HDHDFObjectList many = HDHDFCopyChildren(file, "/many");
        uint64_t digest = 0;
        for (size_t i = 0; i < many.count; i++)
            digest ^= fnv1a(many.items[i].name) + many.items[i].storageSize;
        printf("/many count=%zu digest=%016llx error=%s\n", many.count, (unsigned long long)digest,
               many.errorMessage == NULL ? "(null)" : many.errorMessage);
        HDHDFFreeObjectList(&many);
    } else {
        fprintf(stderr, "unknown mode %s\n", mode);
        return 2;
    }

    HDHDFCloseFile(file);
    fprintf(stderr, "operation: %.3f s\n", now_seconds() - start);
    return 0;
}
