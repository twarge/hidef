# HighDeF

<p style="text-align:center;">
  <a href="https://apps.apple.com/us/app/highdef/id6781456671?mt=12">
    <img class="appstore-badge" alt="Download HighDeF on the App Store" src="https://twarge.com/img/app-store-badge.svg">
  </a>
</p>

HighDeF is a free, open-source HDF5 viewer for Mac, iPad and iPhone. Browse groups in the sidebar and select a dataset to see its values as a table, plot or image. You can start exploring a multi-gigabyte file without waiting for the whole dataset to load.

To try the bundled demo, choose **File ▸ Open Demo File** on the Mac or tap **Open Demo Document** on iPad or iPhone.

HighDeF uses the [HDF5 library](https://www.hdfgroup.org/solutions/hdf5/) and requires macOS, iOS or iPadOS 27.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/HighDeF-macOS-Plot-dark.avif">
  <img src="docs/screenshots/HighDeF-macOS-Plot.avif" alt="HighDeF on macOS: the sine and cosine columns of a table plotted against time">
</picture>

## Plots

HighDeF draws line plots for one or two columns and for wider tables with an x axis. It shows other wide numeric grids as heatmaps.

Tick the columns you want to plot in the sidebar. To use a column as the x axis, right-click it on the Mac or long-press it on iPad or iPhone. HighDeF can also pick up the x axis from a `time` or `sample_number` column, a sibling `time` dataset or a `sampling_rate` attribute.

Scroll or pinch to pan and zoom. On the Mac, drag across a region to zoom in. The buttons in the corner reset each axis independently. HighDeF resamples the data to match the plot’s resolution so you can pan through millions of samples.

## Tables

HighDeF loads rows as you scroll. If a dataset has more than two dimensions, use the slice control to step through the extra dimensions.

## Images

You can view wide two-dimensional grids as images. HighDeF opens RGB and RGBA pixel grids in the image view by default.

## Attributes and CSV

Select ⓘ beside an object to see its kind, path, size and attributes.

You can export a one- or two-dimensional numeric dataset with up to 50 million values. Choose **File ▸ Export CSV…** on the Mac or tap the share button on iPad or iPhone.

## Live data

HighDeF reloads the file when it changes on disk, so you can watch a data logger append samples. When you reopen the file, HighDeF restores your selected dataset, view and zoom.

## iPad and iPhone

Tap through groups to reach a dataset, then pinch to zoom in on its plot.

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

[Report a bug or discuss an issue on GitHub](https://github.com/twarge/hidef/issues). For build instructions and design notes, see [docs/development.md](https://github.com/twarge/hidef/blob/main/docs/development.md).
