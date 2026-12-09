# HighDeF

<p style="text-align:center;">
  <a href="https://apps.apple.com/us/app/highdef/id6781456671?mt=12">
    <img class="appstore-badge" alt="Download HighDeF on the App Store" src="https://twarge.com/img/app-store-badge.svg">
  </a>
</p>

HighDeF views HDF5 files on the Mac, iPad and iPhone. Browse a file's groups and datasets in the sidebar, and read any dataset as a table, a plot or an image. It reads only the part of a dataset on screen, so even multi-gigabyte files open at once. It is free, open source, built on the [HDF5 library](https://www.hdfgroup.org/solutions/hdf5/), and needs macOS, iOS or iPadOS 27.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/HighDeF-macOS-Plot-dark.avif">
  <img src="docs/screenshots/HighDeF-macOS-Plot.avif" alt="HighDeF on macOS: the sine and cosine columns of a table plotted against time">
</picture>

## Plots

- One- and two-column data, and tables with an x axis, are drawn as lines; wider numeric grids become a heatmap.
- Tick columns in the sidebar to choose what is drawn, and right-click or long-press one to make it the x axis. Otherwise the x axis is a `time` or `sample_number` column, a `time` dataset beside the table, or a `sampling_rate` attribute.
- Scroll or pinch to pan and zoom, drag across a region on the Mac to zoom into it, and reset either axis with the buttons in the corner. HighDeF resamples to the view's resolution, so millions of samples stay smooth.

## Tables

Rows load as you scroll, so a table appears at once however long it is. For datasets with more than two dimensions, a control steps through the extra ones a slice at a time.

## Images

Wide two-dimensional grids, and grids of RGB or RGBA pixels, can be shown as an image. Colour images open that way.

## Attributes and CSV

The ⓘ beside each object shows its kind, path, size and attributes. Numeric one- and two-dimensional datasets export as CSV: File ▸ Export CSV… on the Mac, the share button on iPad and iPhone.

## Live data

HighDeF reloads when the file changes on disk, so you can watch a data logger fill it. It keeps your place, the selected dataset, view and zoom, even after the file is closed and reopened.

## iPad and iPhone

The same viewer runs on iPad and iPhone: tap through the hierarchy, and pinch to zoom a plot. To try HighDeF without a file of your own, open its demo: Open Demo Document on iPad and iPhone, File ▸ Open Demo File on the Mac.

<div style="display:flex; flex-wrap:wrap; gap:1em; justify-content:center; align-items:flex-end; margin:1.5em 0;">
  <div style="flex:1.57 1 14em; max-width:22em;">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/HighDeF-iPad-dark.avif">
      <img src="docs/screenshots/HighDeF-iPad.avif" alt="HighDeF on iPad: the file's groups and datasets beside a plot of its sine table">
    </picture>
  </div>
  <div style="flex:1 1 9em; max-width:14em;">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/HighDeF-iPhone-dark.avif">
      <img src="docs/screenshots/HighDeF-iPhone.avif" alt="HighDeF on iPhone: the file's groups and datasets, with the columns of its sine table">
    </picture>
  </div>
</div>

## Support

Please discuss and register issues on [GitHub](https://github.com/twarge/hidef/issues). To build HighDeF or work on it, see [docs/development.md](https://github.com/twarge/hidef/blob/main/docs/development.md).
