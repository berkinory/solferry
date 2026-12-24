import Foundation
import ImageIO
import UniformTypeIdentifiers

/// Small JPEGs of the first files of a send, for paired devices to see before they accept. The core drops them for anyone else.
enum Previews {
    /// How many of a send's first files get one, which is as many as the other side lists.
    nonisolated static let first = 3
    private nonisolated static let side = 256
    private nonisolated static let maxBytes = 32 * 1024

    /// Previews of the first few of `urls`, in their order.
    nonisolated static func of(_ urls: [URL]) -> [Data?] {
        urls.prefix(first).map { url in autoreleasepool { of(url) } }
    }

    /// `previews[index]`, or nil past the first few.
    nonisolated static func at(_ index: Int, in previews: [Data?]) -> Data? {
        index < previews.count ? previews[index] : nil
    }

    /// A preview of a photo, upright, or nil for anything ImageIO can't read.
    private nonisolated static func of(_ url: URL) -> Data? {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        let options = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: side,
        ] as CFDictionary
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              let picture = CGImageSourceCreateThumbnailAtIndex(source, 0, options)
        else { return nil }
        // Busy photos can pass the size limit at the first quality.
        for quality in [0.8, 0.6, 0.4] {
            let data = NSMutableData()
            guard let destination = CGImageDestinationCreateWithData(data as CFMutableData, UTType.jpeg.identifier as CFString, 1, nil) else {
                return nil
            }
            CGImageDestinationAddImage(destination, picture, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
            if CGImageDestinationFinalize(destination), data.length <= maxBytes { return data as Data }
        }
        return nil
    }
}
