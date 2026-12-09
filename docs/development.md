# Developing HighDeF

HighDeF is a native document-based HDF5 viewer for Apple devices. The focus is on preview of large timeseries datasets. Limited image display capability exists.

## Building

The app targets macOS, iOS and visionOS 27.0, and CI builds it with Xcode 27.1. HDF5 is vendored as a git submodule at `Vendor/hdf5` and pinned to the `2.1.0` release tag; it is built into `Vendor/Build/HDF5.xcframework` before the app.

Run `make` to build the HDF5 XCFramework (if it isn't already built) and then the app. This drives `xcodebuild` against the shared scheme, so the result is identical to pressing **Build & Run** in Xcode; `make run` also launches the macOS app.

To use Xcode directly, build the dependency once with `Scripts/build-hdf5-xcframework.sh`, then open `HiDeF.xcodeproj`.

## Screenshots

`README.md` is HighDeF's page on twarge.com, and its screenshots live in `docs/screenshots/`. `make screenshots` remakes them, light and dark, on the Mac, iPhone and iPad: it runs `Scripts/screenshots.sh --install`, which builds the app, captures each shot of the bundled demo file, and writes the ones that changed as AVIF. Run `Scripts/screenshots.sh --help` for its options. The Mac shots need Screen Recording permission for whatever runs the script, and they bring the app to the front for a few seconds each.

The shots come from launch arguments that only take effect with `-ScreenshotMode YES`; they are listed in `Sources/HiDeF/ScreenshotMode.swift`. The simulator shots are portrait, because no simulator can be turned to landscape from a script.

## Design notes

- Opening a document calls `H5Fopen` and keeps only the file handle plus lightweight metadata in memory.
- Expanding a group calls `H5Literate2` for that group only; the tree is not recursively loaded.
- Selecting an object loads its attributes with an 8 KB value preview limit.
- Dataset previews use an HDF5 hyperslab at the origin, capped by row and column limits. Large datasets are not loaded wholesale.
- The dataset table requests bounded row windows as rows become visible instead of reading the full dataset.
- Numeric plots are rendered from a bounded preview sample: one-dimensional and two-column samples become line plots, wider numeric slices become heatmaps.
- Soft and external links are represented as links instead of being traversed automatically.
- Numeric 1-D and 2-D datasets can be exported as CSV (File ▸ Export CSV… on macOS, the share button on iOS), streamed through the same bounded row windows as the table and capped at 50 million values.

Both ports open files through SwiftUI's `DocumentGroup` as a read-only `ReadableDocument` (`HDFDocument`), which keeps the HDF5 file open in place; on iOS the launch screen's document browser picks them. Both ports share a SwiftUI sidebar-adaptable document viewer, the same HDF5 access layer, lazy hierarchy rendering, bounded dataset previews, and sampled numeric plots.
