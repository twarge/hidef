# Developing HighDeF

HighDeF is a native, document-based HDF5 viewer for Apple devices. Its main job is to let you inspect long time series without reading every sample into memory. Image support covers wide two-dimensional grids and RGB or RGBA pixels.

## Building

The app targets macOS, iOS and visionOS 27.0. CI uses Xcode 27.1.

Run `make` to build the app or `make run` to build and launch it on the Mac. Both use `xcodebuild` with the shared Xcode scheme.

The first build compiles HDF5 into `Vendor/Build/HDF5.xcframework`. The Git submodule at `Vendor/hdf5` pins HDF5 to release `2.1.0`.

To build in Xcode, run `Scripts/build-hdf5-xcframework.sh` once, then open `HiDeF.xcodeproj` and choose **Build & Run**.

## Screenshots

The HighDeF page on twarge.com uses `README.md` and the images in `docs/screenshots/`.

Give the app running the script Screen Recording permission on the Mac. Each Mac capture brings HighDeF to the front for a few seconds.

Run `make screenshots` to capture the bundled demo in light and dark mode on Mac, iPhone and iPad. The target runs `Scripts/screenshots.sh --install`, which builds HighDeF and writes only changed images as AVIF files. For other options, run `Scripts/screenshots.sh --help`.

The launch arguments in `Sources/HiDeF/ScreenshotMode.swift` take effect only with `-ScreenshotMode YES`. The iPhone and iPad captures use portrait orientation because the script can’t rotate the simulators to landscape.

## Design notes

### Opening and browsing a file

SwiftUI’s `DocumentGroup` opens each file in place through `HDFDocument`, a read-only `ReadableDocument`. On iOS, the document browser on the launch screen handles file selection. The Mac and iOS apps share the SwiftUI viewer, its adaptive sidebar and the HDF5 access layer.

Opening a document calls `H5Fopen` and retains the file handle and a small amount of metadata. The cost of listing a group comes when you expand it. At that point, `H5Literate2` enumerates just that group. The sidebar shows soft and external links without following them.

Selecting an object loads its attributes. HighDeF limits each value preview to 8 KB.

### Reading datasets

The initial preview reads a hyperslab starting at the origin, with limits on both rows and columns. As you scroll, the table requests windows of rows covering the visible range.

Plots sample the data to limit how much the viewer has to draw. One-dimensional data, two-column data and wider tables with an x axis produce line plots. Other wide numeric slices produce heatmaps.

### Exporting CSV

The exporter accepts one- and two-dimensional integer and floating-point datasets. It rejects datasets above 50 million values (rows × columns) before writing a partial file.

- A one-dimensional dataset produces `index,value`.
- A two-dimensional dataset produces `index,c0,c1,...`, with one row per outer index.

The exporter reads through the same `datasetTableWindow` API as the table, targeting 262,144 values per read. It writes each window before requesting the next, so memory use stays bounded even near the export limit.

Choose **File ▸ Export CSV…** on macOS or use the share button on iOS.
