// SPDX-FileCopyrightText: 2026 Twarge LLC
// SPDX-License-Identifier: Apache-2.0

import SwiftUI
#if os(macOS)
import AppKit
#endif

/// Launch arguments that put HighDeF in a known state for screenshots, as
/// `Scripts/screenshots.sh` passes them. With none of them nothing changes.
///
///     -ScreenshotMode YES          saved view state is neither read nor written
///     -ScreenshotDemo YES          (iOS) opens the bundled demo document at launch
///     -ScreenshotSelect /sine      the object selected as a document opens
///     -ScreenshotView plot         table | plot | image, for the selected dataset
///     -ScreenshotXSpan 1           a line plot shows this much of its x axis,
///                                  from the start of the data
///     -ScreenshotWindow 1180x760   (macOS) the window's size, in points
///     -ScreenshotAppearance dark   (macOS) light | dark, whatever the system's
///
/// iOS takes its appearance from the simulator, with the app's own theme
/// setting pinned to follow it (`-HDFThemePreference system`).
///
/// Each is a launch argument, so it lasts for that run only and is never
/// saved: the argument domain sits above the app's own settings.
enum ScreenshotMode {
    private static var defaults: UserDefaults { .standard }

    static var isOn: Bool { defaults.bool(forKey: "ScreenshotMode") }

    /// Whether the bundled demo document opens by itself at launch.
    static var opensDemo: Bool { isOn && defaults.bool(forKey: "ScreenshotDemo") }

    /// The HDF5 path of the object to select, such as `/sine`.
    static var selection: String? { isOn ? defaults.string(forKey: "ScreenshotSelect") : nil }

    /// The dataset view to show: `table`, `plot` or `image`.
    static var detailMode: String? { isOn ? defaults.string(forKey: "ScreenshotView") : nil }

    /// How much of a line plot's x axis to show, from the start of its data.
    static var xSpan: Double? {
        guard isOn, let text = defaults.string(forKey: "ScreenshotXSpan"),
              let span = Double(text), span.isFinite, span > 0 else { return nil }
        return span
    }

    /// Called once, as the app starts.
    @MainActor
    static func start() {
        guard isOn else { return }
        #if os(macOS)
        let name: NSAppearance.Name
        switch defaults.string(forKey: "ScreenshotAppearance") {
        case "dark": name = .darkAqua
        case "light": name = .aqua
        default: return
        }
        // The app's init runs before SwiftUI has made NSApp.
        if let app = NSApp {
            app.appearance = NSAppearance(named: name)
        } else {
            NotificationCenter.default.addObserver(
                forName: NSApplication.willFinishLaunchingNotification, object: nil, queue: .main
            ) { _ in
                MainActor.assumeIsolated {
                    NSApp.appearance = NSAppearance(named: name)
                }
            }
        }
        #endif
    }

    #if os(macOS)
    /// The window size the screenshot wants, from `-ScreenshotWindow WxH`.
    static var windowSize: CGSize? {
        guard isOn, let text = defaults.string(forKey: "ScreenshotWindow") else { return nil }
        let parts = text.lowercased().split(separator: "x").compactMap { Double($0) }
        guard parts.count == 2 else { return nil }
        return CGSize(width: parts[0], height: parts[1])
    }
    #endif
}

extension View {
    /// Sizes and places the window for a screenshot, and brings the app to
    /// the front so the window draws as the active one. Nothing otherwise.
    @ViewBuilder
    func screenshotWindow() -> some View {
        #if os(macOS)
        if let size = ScreenshotMode.windowSize {
            background(ScreenshotWindowSizer(size: size))
        } else {
            self
        }
        #else
        self
        #endif
    }
}

#if os(macOS)
private struct ScreenshotWindowSizer: NSViewRepresentable {
    let size: CGSize

    func makeNSView(context: Context) -> NSView { SizingView(size: size) }
    func updateNSView(_ nsView: NSView, context: Context) {}

    final class SizingView: NSView {
        let size: CGSize

        init(size: CGSize) {
            self.size = size
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError() }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            // After SwiftUI has given the window its own size.
            DispatchQueue.main.async { [size] in
                let visible = window.screen?.visibleFrame ?? .zero
                window.isRestorable = false
                window.setFrame(
                    NSRect(x: visible.minX + 40, y: visible.maxY - size.height - 40,
                           width: size.width, height: size.height),
                    display: true
                )
                NSApp.activate()
                window.makeKeyAndOrderFront(nil)
            }
        }
    }
}
#endif
