// SPDX-FileCopyrightText: 2026 Twarge LLC
// SPDX-License-Identifier: Apache-2.0

import Foundation
import SwiftUI
import UniformTypeIdentifiers

enum HDFDocumentContentTypes {
    static let hdf5 = UTType("org.hdfgroup.hdf5") ?? UTType(filenameExtension: "h5") ?? .data
    static let hdf = UTType("org.hdfgroup.hdf") ?? UTType(filenameExtension: "hdf") ?? .data
    static let supported = [hdf5, hdf]
}

/// An HDF5 file opened for viewing, together with the security scope that keeps
/// it readable (and reopenable for live reload) while the document is on screen.
final class HDFOpenedFile: Sendable {
    let file: HDF5File
    private let scopedURL: URL?

    init(url: URL) throws {
        let didStartSecurityScope = url.startAccessingSecurityScopedResource()
        do {
            file = try HDF5File(url: url)
        } catch {
            if didStartSecurityScope {
                url.stopAccessingSecurityScopedResource()
            }
            throw error
        }
        scopedURL = didStartSecurityScope ? url : nil
    }

    deinit {
        scopedURL?.stopAccessingSecurityScopedResource()
    }
}

/// Opens the file in place by URL, off the main actor. HDF5 files can be far
/// larger than memory, so nothing is loaded here beyond the file handle.
struct HDFDocumentReader: DocumentReader {
    @concurrent
    func read(from source: sending URL, progress: consuming Subprogress) async throws -> sending HDFOpenedFile {
        try HDFOpenedFile(url: source)
    }
}

/// Read-only viewer document: it conforms to `ReadableDocument` alone, so the
/// system never offers saving or shows an "Edited" title state.
@MainActor
@Observable
final class HDFDocument: ReadableDocument {
    enum State {
        case loading
        case opened(HDFOpenedFile)
        case failed(String)
    }

    nonisolated static let readableContentTypes: [UTType] = HDFDocumentContentTypes.supported

    private(set) var state: State = .loading

    @ObservationIgnored private let configuration: URLDocumentConfiguration

    /// Follows the document when it is moved or renamed while open.
    var fileURL: URL? {
        configuration.fileURL
    }

    init(configuration: URLDocumentConfiguration) {
        self.configuration = configuration
    }

    nonisolated func reader(configuration: sending ReadConfiguration) -> sending HDFDocumentReader {
        HDFDocumentReader()
    }

    func apply(snapshot: sending HDFOpenedFile, previous: sending HDFOpenedFile?) async throws {
        state = .opened(snapshot)
    }

    /// Reopens the file after the document moved, so the per-document view state
    /// and the live-reload watcher follow the new location.
    func reopenIfMoved(to fileURL: URL?) async {
        guard let fileURL, case .opened(let opened) = state,
              opened.file.url.standardizedFileURL.path != fileURL.standardizedFileURL.path else {
            return
        }

        do {
            let reopened = try await HDFDocumentReader.open(fileURL)
            guard self.fileURL == fileURL else { return }
            state = .opened(reopened)
        } catch {
            guard self.fileURL == fileURL else { return }
            state = .failed(error.localizedDescription)
        }
    }
}

private extension HDFDocumentReader {
    @concurrent
    static func open(_ url: URL) async throws -> HDFOpenedFile {
        try HDFOpenedFile(url: url)
    }
}

/// A persisted numeric range (one axis of a plot's zoom window).
struct HDFPersistedRange: Codable, Equatable {
    var minimum: Double
    var maximum: Double
}

/// A persisted plot zoom/pan viewport. A nil axis means "fit to data".
struct HDFPersistedViewport: Codable, Equatable {
    var x: HDFPersistedRange?
    var y: HDFPersistedRange?
}

/// Restorable per-document UI state. Persisted by file path so it is reapplied
/// whenever a document is reopened — including after macOS/iOS document restoration.
struct HDFDocumentViewState: Codable {
    var selectedPath: String?
    var expandedPaths: [String]
    var detailMode: String
    var plotColumnSelections: [String: [Int]]
    var plotXAxisColumns: [String: Int]
    // Added later; optional so previously-saved states still decode.
    var sliceSelections: [String: [Int]]?
    var plotViewports: [String: HDFPersistedViewport]?
}

/// A small, bounded UserDefaults-backed store mapping a document's file path to its
/// last view state. Bounded to the most recently used documents to avoid unbounded growth.
enum HDFDocumentViewStateStore {
    private static let defaultsKey = "HDFDocumentViewStates"
    private static let limit = 50

    private struct Entry: Codable {
        var path: String
        var state: HDFDocumentViewState
    }

    private static func loadEntries() -> [Entry] {
        guard let data = UserDefaults.standard.data(forKey: defaultsKey),
              let entries = try? JSONDecoder().decode([Entry].self, from: data) else {
            return []
        }
        return entries
    }

    static func load(forPath path: String) -> HDFDocumentViewState? {
        loadEntries().last(where: { $0.path == path })?.state
    }

    static func save(_ state: HDFDocumentViewState, forPath path: String) {
        var entries = loadEntries().filter { $0.path != path }
        entries.append(Entry(path: path, state: state))
        if entries.count > limit {
            entries.removeFirst(entries.count - limit)
        }
        guard let data = try? JSONEncoder().encode(entries) else { return }
        UserDefaults.standard.set(data, forKey: defaultsKey)
    }
}

struct HDFDocumentSceneView: View {
    let document: HDFDocument

    var body: some View {
        content
            .task(id: document.fileURL) {
                await document.reopenIfMoved(to: document.fileURL)
            }
    }

    @ViewBuilder
    private var content: some View {
        switch document.state {
        case .loading:
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .opened(let opened):
            HDFDocumentSidebarView(file: opened.file)
                .id(opened.file.url)
        case .failed(let message):
            ContentUnavailableView(
                "Could Not Open Document",
                systemImage: "doc.badge.exclamationmark",
                description: Text(message)
            )
        }
    }
}
