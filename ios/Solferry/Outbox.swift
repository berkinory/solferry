import CoreTransferable
import Darwin
import Foundation
import UniformTypeIdentifiers

/// Turns what the user picked into open files the core can read after the picker's access ends.
enum Outbox {
    private static let directory = URL.temporaryDirectory.appending(path: "Outbox", directoryHint: .isDirectory)

    /// The core takes ownership of the descriptor and closes it when the transfer ends.
    nonisolated static func open(_ url: URL) -> SharedFile? {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        var descriptor: Int32 = -1
        var failure: NSError?
        NSFileCoordinator().coordinate(readingItemAt: url, options: .withoutChanges, error: &failure) { readable in
            descriptor = Darwin.open(readable.path, O_RDONLY)
        }
        guard descriptor >= 0 else { return nil }
        return SharedFile(name: url.lastPathComponent, fd: descriptor)
    }

    /// iOS starts an app at a few hundred open files, and a send holds one for each file.
    static func allowManyFiles() {
        var limit = rlimit()
        guard getrlimit(RLIMIT_NOFILE, &limit) == 0 else { return }
        limit.rlim_cur = min(rlim_t(OPEN_MAX), limit.rlim_max)
        setrlimit(RLIMIT_NOFILE, &limit)
    }

    /// Every file, or nil if one can't be opened, so nothing is sent with files missing.
    nonisolated static func openAll(_ urls: [URL]) -> [SharedFile]? {
        var files: [SharedFile] = []
        for url in urls {
            guard let file = open(url) else {
                files.forEach { _ = close($0.fd) }
                return nil
            }
            files.append(file)
        }
        return files
    }

    /// Open descriptors keep the bytes of a temporary copy alive after its name is gone.
    nonisolated static func discard(_ urls: [URL]) {
        for url in urls where url.path.hasPrefix(directory.path) {
            try? FileManager.default.removeItem(at: url.deletingLastPathComponent())
        }
    }

    /// Takes over the copies the share extension left in the app group for `solferry://send?batch=`,
    /// so they're discarded like any other temporary copy.
    static func shared(_ link: URL) -> [URL] {
        let batch = URLComponents(url: link, resolvingAgainstBaseURL: false)?
            .queryItems?.first { $0.name == "batch" }?.value
        // Any app can open the link, so the batch has to name a folder of ours and nothing else.
        guard link.host() == "send", let batch, UUID(uuidString: batch) != nil,
              let shared = FileManager.default
                  .containerURL(forSecurityApplicationGroupIdentifier: "group.app.solferry")?
                  .appending(path: "Shared/\(batch)", directoryHint: .isDirectory)
        else { return [] }
        let files = FileManager.default
        defer { try? files.removeItem(at: shared) }
        let items = (try? files.contentsOfDirectory(atPath: shared.path)) ?? []
        return items.sorted { Int($0) ?? 0 < Int($1) ?? 0 }.compactMap { item in
            let folder = directory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
            let source = shared.appending(path: item, directoryHint: .isDirectory)
            guard let name = try? files.contentsOfDirectory(atPath: source.path).first,
                  (try? files.createDirectory(at: directory, withIntermediateDirectories: true)) != nil,
                  (try? files.moveItem(at: source, to: folder)) != nil
            else { return nil }
            return folder.appending(path: name)
        }
    }

    /// A folder of its own for one file, so the file keeps its name and `discard` can remove both.
    nonisolated static func freshFolder() throws -> URL {
        let folder = directory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return folder
    }

    static func temporaryCopy(of source: URL) throws -> URL {
        let copy = try freshFolder().appending(path: source.lastPathComponent)
        try FileManager.default.copyItem(at: source, to: copy)
        return copy
    }
}

/// A photo or video from the picker, copied somewhere it can be read for as long as sending takes.
struct PickedMedia: Transferable {
    let url: URL

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .item) { received in
            PickedMedia(url: try Outbox.temporaryCopy(of: received.file))
        }
    }
}
