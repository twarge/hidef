// SPDX-FileCopyrightText: 2026 Twarge LLC
// SPDX-License-Identifier: Apache-2.0
//
// Walks an HDF5 file through the HiDeFHDF5.h API and prints every field the
// API returns, one per line, so two builds of the API can be diffed.
//
//   dump <file.h5>
//
// compare.sh links this once against Sources/HDF5Shim/HiDeFHDF5.c + libhdf5 and
// once against the Rust staticlib in Sources/HDF5Rust, and diffs the outputs.

#include "HiDeFHDF5.h"

#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void put_escaped(const char *s)
{
    if (s == NULL) {
        fputs("(null)", stdout);
        return;
    }
    putchar('"');
    for (const unsigned char *c = (const unsigned char *)s; *c != '\0'; c++) {
        switch (*c) {
        case '\t': fputs("\\t", stdout); break;
        case '\n': fputs("\\n", stdout); break;
        case '\r': fputs("\\r", stdout); break;
        case '\\': fputs("\\\\", stdout); break;
        case '"': fputs("\\\"", stdout); break;
        default:
            if (*c < 0x20 || *c == 0x7f)
                printf("\\x%02x", *c);
            else
                putchar(*c);
        }
    }
    putchar('"');
}

static void field_str(const char *indent, const char *name, const char *value)
{
    printf("%s%s=", indent, name);
    put_escaped(value);
    putchar('\n');
}

static const char *kind_name(HDHDFObjectKind kind)
{
    switch (kind) {
    case HDHDFObjectKindGroup: return "group";
    case HDHDFObjectKindDataset: return "dataset";
    case HDHDFObjectKindNamedDatatype: return "named-datatype";
    case HDHDFObjectKindLink: return "link";
    default: return "unknown";
    }
}

static const char *link_name(HDHDFLinkKind kind)
{
    switch (kind) {
    case HDHDFLinkKindHard: return "hard";
    case HDHDFLinkKindSoft: return "soft";
    case HDHDFLinkKindExternal: return "external";
    case HDHDFLinkKindUserDefined: return "user-defined";
    default: return "unknown";
    }
}

static void print_info(const char *indent, const HDHDFObjectInfo *info)
{
    field_str(indent, "name", info->name);
    field_str(indent, "path", info->path);
    printf("%skind=%s\n", indent, kind_name(info->kind));
    printf("%slinkKind=%s\n", indent, link_name(info->linkKind));
    printf("%schildCount=%" PRIu64 "\n", indent, info->childCount);
    printf("%sattributeCount=%" PRIu64 "\n", indent, info->attributeCount);
    printf("%sstorageSize=%" PRIu64 "\n", indent, info->storageSize);
    field_str(indent, "typeDescription", info->typeDescription);
    field_str(indent, "shapeDescription", info->shapeDescription);
    field_str(indent, "linkTarget", info->linkTarget);
}

static void print_attributes(HDHDFFile *file, const char *path, size_t limit)
{
    HDHDFAttributeList list = HDHDFCopyAttributes(file, path, limit);
    printf("  attributes(limit=%zu): count=%zu\n", limit, list.count);
    field_str("    ", "errorMessage", list.errorMessage);
    for (size_t i = 0; i < list.count; i++) {
        const HDHDFAttributeInfo *a = &list.items[i];
        printf("    [%zu]\n", i);
        field_str("      ", "name", a->name);
        field_str("      ", "typeDescription", a->typeDescription);
        field_str("      ", "shapeDescription", a->shapeDescription);
        field_str("      ", "valuePreview", a->valuePreview);
        printf("      isValueTruncated=%d\n", a->isValueTruncated ? 1 : 0);
    }
    HDHDFFreeAttributeList(&list);
}

static void print_preview(const char *label, HDHDFDatasetPreview *p)
{
    printf("  %s\n", label);
    field_str("    ", "errorMessage", p->errorMessage);
    field_str("    ", "summary", p->summary);
    field_str("    ", "text", p->text);
    field_str("    ", "columnLabels", p->columnLabels);
    field_str("    ", "columnDisplayPrecisions", p->columnDisplayPrecisions);
    field_str("    ", "xAxisLabel", p->xAxisLabel);
    field_str("    ", "xAxisValues", p->xAxisValues);
    field_str("    ", "xAxisSource", p->xAxisSource);
    printf("    xAxisDisplayPrecision=%d\n", p->xAxisDisplayPrecision);
    printf("    startRow=%" PRIu64 " rowStride=%" PRIu64 " rowCount=%" PRIu64 " columnCount=%" PRIu64 "\n",
           p->startRow, p->rowStride, p->rowCount, p->columnCount);
    printf("    totalRowCount=%" PRIu64 " totalColumnCount=%" PRIu64 " isTruncated=%d\n",
           p->totalRowCount, p->totalColumnCount, p->isTruncated ? 1 : 0);
    HDHDFFreeDatasetPreview(p);
}

static uint64_t fnv1a(const uint8_t *bytes, size_t length)
{
    uint64_t hash = 1469598103934665603ULL;
    for (size_t i = 0; i < length; i++) {
        hash ^= bytes[i];
        hash *= 1099511628211ULL;
    }
    return hash;
}

static void print_image(HDHDFFile *file, const char *path, uint32_t maxDimension)
{
    HDHDFDatasetImage image = HDHDFCopyDatasetImage(file, path, maxDimension);
    printf("  image(maxDimension=%u)\n", maxDimension);
    field_str("    ", "errorMessage", image.errorMessage);
    printf("    width=%u height=%u channels=%u sourceWidth=%" PRIu64 " sourceHeight=%" PRIu64 "\n",
           image.width, image.height, image.channels, image.sourceWidth, image.sourceHeight);
    printf("    isDownsampled=%d isNormalized=%d minValue=%.17g maxValue=%.17g\n",
           image.isDownsampled ? 1 : 0, image.isNormalized ? 1 : 0, image.minValue, image.maxValue);
    if (image.rgba == NULL) {
        printf("    rgba=(null)\n");
    } else {
        size_t length = (size_t)image.width * image.height * 4;
        printf("    rgba.fnv1a=%016" PRIx64 " first=", fnv1a(image.rgba, length));
        for (size_t i = 0; i < length && i < 8; i++)
            printf("%02x", image.rgba[i]);
        putchar('\n');
    }
    HDHDFFreeDatasetImage(&image);
}

static void dump_dataset(HDHDFFile *file, const char *path)
{
    HDHDFDatasetPreview first = HDHDFCopyDatasetPreview(file, path, 5, 4, 0);
    uint64_t total = first.totalRowCount;
    print_preview("preview(5,4,0)", &first);

    HDHDFDatasetPreview p;
    p = HDHDFCopyDatasetPreview(file, path, 0, 0, 0);
    print_preview("preview(0,0,0)", &p);
    p = HDHDFCopyDatasetPreview(file, path, 3, 2, 5);
    print_preview("preview(3,2,5)", &p);

    char label[256];
    snprintf(label, sizeof(label), "window(start=%" PRIu64 ",7,3,100)", total / 2);
    p = HDHDFCopyDatasetPreviewWindow(file, path, total / 2, 7, 3, 100);
    print_preview(label, &p);
    snprintf(label, sizeof(label), "window(start=%" PRIu64 ",5,5,0)", total);
    p = HDHDFCopyDatasetPreviewWindow(file, path, total, 5, 5, 0);
    print_preview(label, &p);

    uint64_t slices[2] = {1, 99};
    p = HDHDFCopyDatasetPreviewWindowSliced(file, path, 1, 4, 3, 50, slices, 2);
    print_preview("sliced(1,4,3,50,{1,99})", &p);
    uint64_t oneSlice[1] = {2};
    p = HDHDFCopyDatasetPreviewWindowSliced(file, path, 0, 3, 2, 0, oneSlice, 1);
    print_preview("sliced(0,3,2,0,{2})", &p);

    p = HDHDFCopyDatasetPlotPreview(file, path, 16, 4, 64);
    print_preview("plot(16,4,64)", &p);
    p = HDHDFCopyDatasetPlotPreview(file, path, 0, 0, 0);
    print_preview("plot(0,0,0)", &p);
    p = HDHDFCopyDatasetPlotPreview(file, path, 3, 16, 48);
    print_preview("plot(3,16,48)", &p);
    p = HDHDFCopyDatasetPlotPreviewWindow(file, path, 3, 100, 10, 4, 64);
    print_preview("plotWindow(3,100,10,4,64)", &p);
    snprintf(label, sizeof(label), "plotWindow(start=%" PRIu64 ",0,7,0,0)", total / 3);
    p = HDHDFCopyDatasetPlotPreviewWindow(file, path, total / 3, 0, 7, 0, 0);
    print_preview(label, &p);

    print_image(file, path, 0);
    print_image(file, path, 16);
    print_image(file, path, 3);
}

static int visitedCount = 0;

static void visit(HDHDFFile *file, const char *path, int depth)
{
    if (depth > 8 || visitedCount > 5000)
        return;
    visitedCount++;

    printf("\n== object %s\n", path);
    char *error = NULL;
    HDHDFObjectInfo info = HDHDFCopyObjectInfo(file, path, &error);
    field_str("  ", "error", error);
    HDHDFFreeString(error);
    print_info("  ", &info);
    HDHDFObjectKind kind = info.kind;
    HDHDFFreeObjectInfo(&info);

    print_attributes(file, path, 0);
    print_attributes(file, path, 1024);

    if (kind == HDHDFObjectKindDataset) {
        dump_dataset(file, path);
        return;
    }
    if (kind != HDHDFObjectKindGroup)
        return;

    HDHDFObjectList list = HDHDFCopyChildren(file, path);
    printf("  children: count=%zu\n", list.count);
    field_str("    ", "errorMessage", list.errorMessage);
    for (size_t i = 0; i < list.count; i++) {
        printf("    [%zu]\n", i);
        print_info("      ", &list.items[i]);
    }

    size_t count = list.count;
    char **paths = calloc(count + 1, sizeof(char *));
    bool *descend = calloc(count + 1, sizeof(bool));
    for (size_t i = 0; i < count; i++) {
        paths[i] = strdup(list.items[i].path == NULL ? "" : list.items[i].path);
        descend[i] = list.items[i].linkKind == HDHDFLinkKindHard;
    }
    HDHDFFreeObjectList(&list);

    for (size_t i = 0; i < count; i++) {
        if (descend[i]) {
            visit(file, paths[i], depth + 1);
        } else {
            // A soft, external or user-defined link: show what the API reports
            // when the path is followed.
            printf("\n== link %s\n", paths[i]);
            char *linkError = NULL;
            HDHDFObjectInfo target = HDHDFCopyObjectInfo(file, paths[i], &linkError);
            field_str("  ", "error", linkError);
            HDHDFFreeString(linkError);
            print_info("  ", &target);
            HDHDFFreeObjectInfo(&target);
        }
        free(paths[i]);
    }
    free(paths);
    free(descend);
}

// Paths named on the command line: resolved by path alone, so link targets are
// inspected even when a group listing leaves the link out.
static void probe_path(HDHDFFile *file, const char *path)
{
    printf("\n== path %s\n", path);
    char *error = NULL;
    HDHDFObjectInfo info = HDHDFCopyObjectInfo(file, path, &error);
    field_str("  ", "error", error);
    HDHDFFreeString(error);
    print_info("  ", &info);
    HDHDFFreeObjectInfo(&info);

    HDHDFAttributeList attrs = HDHDFCopyAttributes(file, path, 1024);
    printf("  attributes: count=%zu\n", attrs.count);
    field_str("    ", "errorMessage", attrs.errorMessage);
    HDHDFFreeAttributeList(&attrs);

    HDHDFObjectList list = HDHDFCopyChildren(file, path);
    printf("  children: count=%zu\n", list.count);
    field_str("    ", "errorMessage", list.errorMessage);
    for (size_t i = 0; i < list.count; i++)
        field_str("    ", "name", list.items[i].name);
    HDHDFFreeObjectList(&list);

    HDHDFDatasetPreview preview = HDHDFCopyDatasetPreview(file, path, 5, 4, 0);
    printf("  preview(5,4,0)\n");
    field_str("    ", "errorMessage", preview.errorMessage);
    field_str("    ", "summary", preview.summary);
    field_str("    ", "text", preview.text);
    HDHDFFreeDatasetPreview(&preview);
}

static void probe_errors(HDHDFFile *file)
{
    printf("\n== error probes\n");
    char *error = NULL;
    HDHDFObjectInfo info = HDHDFCopyObjectInfo(file, "/no/such/object", &error);
    field_str("  ", "objectInfo.error", error);
    printf("  objectInfo.kind=%s\n", kind_name(info.kind));
    HDHDFFreeString(error);
    HDHDFFreeObjectInfo(&info);

    error = NULL;
    info = HDHDFCopyObjectInfo(file, "", &error);
    field_str("  ", "objectInfo(empty).error", error);
    field_str("  ", "objectInfo(empty).path", info.path);
    HDHDFFreeString(error);
    HDHDFFreeObjectInfo(&info);

    HDHDFObjectList list = HDHDFCopyChildren(file, "/no/such/group");
    field_str("  ", "children.error", list.errorMessage);
    printf("  children.count=%zu\n", list.count);
    HDHDFFreeObjectList(&list);

    HDHDFAttributeList attrs = HDHDFCopyAttributes(file, "/no/such/object", 0);
    field_str("  ", "attributes.error", attrs.errorMessage);
    HDHDFFreeAttributeList(&attrs);

    HDHDFDatasetPreview p = HDHDFCopyDatasetPreview(file, "/no/such/dataset", 5, 5, 0);
    field_str("  ", "preview(missing).error", p.errorMessage);
    HDHDFFreeDatasetPreview(&p);
    p = HDHDFCopyDatasetPreview(file, "", 5, 5, 0);
    field_str("  ", "preview(empty).error", p.errorMessage);
    HDHDFFreeDatasetPreview(&p);
    p = HDHDFCopyDatasetPreview(file, "/", 5, 5, 0);
    field_str("  ", "preview(root).error", p.errorMessage);
    HDHDFFreeDatasetPreview(&p);
    p = HDHDFCopyDatasetPlotPreview(file, NULL, 5, 5, 0);
    field_str("  ", "plot(null).error", p.errorMessage);
    HDHDFFreeDatasetPreview(&p);

    HDHDFDatasetImage image = HDHDFCopyDatasetImage(file, "/", 0);
    field_str("  ", "image(root).error", image.errorMessage);
    HDHDFFreeDatasetImage(&image);
    image = HDHDFCopyDatasetImage(file, "/no/such", 0);
    field_str("  ", "image(missing).error", image.errorMessage);
    HDHDFFreeDatasetImage(&image);
    image = HDHDFCopyDatasetImage(file, NULL, 0);
    field_str("  ", "image(null).error", image.errorMessage);
    HDHDFFreeDatasetImage(&image);

    // Calls with no open file.
    error = NULL;
    info = HDHDFCopyRootObjectInfo(NULL, &error);
    field_str("  ", "root(NULL).error", error);
    HDHDFFreeString(error);
    HDHDFFreeObjectInfo(&info);
    list = HDHDFCopyChildren(NULL, "/");
    field_str("  ", "children(NULL).error", list.errorMessage);
    HDHDFFreeObjectList(&list);
    attrs = HDHDFCopyAttributes(NULL, "/", 0);
    field_str("  ", "attributes(NULL).error", attrs.errorMessage);
    HDHDFFreeAttributeList(&attrs);
    p = HDHDFCopyDatasetPreview(NULL, "/x", 1, 1, 1);
    field_str("  ", "preview(NULL).error", p.errorMessage);
    HDHDFFreeDatasetPreview(&p);
    image = HDHDFCopyDatasetImage(NULL, "/x", 0);
    field_str("  ", "image(NULL).error", image.errorMessage);
    HDHDFFreeDatasetImage(&image);

    // Freeing NULL and zeroed structs must be harmless.
    HDHDFFreeString(NULL);
    HDHDFFreeObjectInfo(NULL);
    HDHDFFreeObjectList(NULL);
    HDHDFFreeAttributeList(NULL);
    HDHDFFreeDatasetPreview(NULL);
    HDHDFFreeDatasetImage(NULL);
    HDHDFCloseFile(NULL);
}

int main(int argc, char **argv)
{
    if (argc < 2) {
        fprintf(stderr, "usage: dump <file.h5> [object path ...]\n");
        return 2;
    }

    char *error = NULL;
    HDHDFFile *missing = HDHDFOpenFile("/no/such/file.h5", &error);
    printf("open(missing): handle=%s ", missing == NULL ? "NULL" : "non-NULL");
    put_escaped(error);
    putchar('\n');
    HDHDFFreeString(error);
    HDHDFCloseFile(missing);

    error = NULL;
    HDHDFFile *empty = HDHDFOpenFile("", &error);
    printf("open(empty): handle=%s ", empty == NULL ? "NULL" : "non-NULL");
    put_escaped(error);
    putchar('\n');
    HDHDFFreeString(error);

    // The printed path is the last component, so outputs from two scratch
    // directories still compare equal.
    error = NULL;
    HDHDFFile *file = HDHDFOpenFile(argv[1], &error);
    if (file == NULL) {
        printf("open: failed ");
        const char *slash = error == NULL ? NULL : strrchr(error, '/');
        put_escaped(slash == NULL ? error : slash + 1);
        putchar('\n');
        HDHDFFreeString(error);
        return 0;
    }
    printf("open: ok\n");

    error = NULL;
    HDHDFObjectInfo root = HDHDFCopyRootObjectInfo(file, &error);
    printf("\n== root\n");
    field_str("  ", "error", error);
    HDHDFFreeString(error);
    print_info("  ", &root);
    HDHDFFreeObjectInfo(&root);

    visit(file, "/", 0);
    for (int i = 2; i < argc; i++)
        probe_path(file, argv[i]);
    probe_errors(file);

    HDHDFCloseFile(file);
    return 0;
}
