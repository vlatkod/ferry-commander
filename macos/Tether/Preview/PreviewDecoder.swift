// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AVFoundation
import CoreGraphics
import ImageIO
import QuickLookThumbnailing
import UniformTypeIdentifiers

/// Turns bytes and files into small pictures, and reads what they say about themselves.
///
/// Whatever comes from a phone is untrusted. So nothing large is decoded, never on the main
/// thread, and whole files only by the process of macOS that is made for it.
enum PreviewDecoder {
    /// The longer side of a picture, enough for a wide inspector on a Retina display.
    static let side = 1024
    /// More than any camera makes. A small file can claim to be larger, and would take all
    /// memory.
    static let mostPixels = 400_000_000

    /// A picture that the phone made, or the start of a photo with a small one in it.
    static func picture(from bytes: Data, isWhole: Bool) async -> CGImage? {
        await offMain {
            guard let source = CGImageSourceCreateWithData(bytes as CFData, nil), isReasonable(source) else { return nil }
            let whole: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true]
            // From an incomplete photo, only the small picture in it is any good. The rest would be grey.
            let inside: [CFString: Any] = [
                kCGImageSourceCreateThumbnailFromImageAlways: false,
                kCGImageSourceCreateThumbnailFromImageIfAbsent: false,
            ]
            let options = (isWhole ? whole : inside).merging([
                kCGImageSourceThumbnailMaxPixelSize: side,
                kCGImageSourceCreateThumbnailWithTransform: true,
            ]) { first, _ in first }
            return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
        }
    }

    /// What macOS shows for a file, such as the first page of a document. `nil` if it can't.
    static func picture(of file: URL) async -> CGImage? {
        // Only the generator uses it, which can be canceled from any thread.
        nonisolated(unsafe) let request = QLThumbnailGenerator.Request(
            fileAt: file, size: CGSize(width: side / 2, height: side / 2), scale: 2, representationTypes: .thumbnail
        )
        // A canceled task ends the loop at once.
        for await picture in pictures(for: request) { return picture }
        QLThumbnailGenerator.shared.cancel(request)
        return nil
    }

    /// One picture, or `nil`.
    private static func pictures(for request: QLThumbnailGenerator.Request) -> AsyncStream<CGImage?> {
        let (results, continuation) = AsyncStream<CGImage?>.makeStream()
        QLThumbnailGenerator.shared.generateBestRepresentation(for: request) { result, _ in
            continuation.yield(result?.cgImage)
            continuation.finish()
        }
        return results
    }

    // MARK: Details

    /// The start of a photo is enough for most of them.
    static func details(in bytes: Data) async -> MediaDetails {
        await offMain {
            guard let source = CGImageSourceCreateWithData(bytes as CFData, nil) else { return MediaDetails() }
            return details(source)
        }
    }

    @MainActor private static var last: Task<MediaDetails, Never>?

    /// For files anywhere on the Mac, one after another: if a drive doesn't answer, only one
    /// thread waits for it.
    @MainActor
    static func detailsInTurn(of file: URL, _ type: UTType) async -> MediaDetails {
        let before = last
        let task = Task {
            _ = await before?.value
            // Reading a file that is only in iCloud would download it.
            guard !Task.isCancelled, await offMain({ isHere(file) }) else { return MediaDetails() }
            return await details(of: file, type)
        }
        last = task
        return await withTaskCancellationHandler { await task.value } onCancel: { task.cancel() }
    }

    private static func isHere(_ file: URL) -> Bool {
        let values = try? file.resourceValues(forKeys: [.isUbiquitousItemKey, .ubiquitousItemDownloadingStatusKey])
        return values?.isUbiquitousItem != true || values?.ubiquitousItemDownloadingStatus != .notDownloaded
    }

    static func details(of file: URL, _ type: UTType) async -> MediaDetails {
        if type.conforms(to: .image) {
            return await offMain {
                guard let source = CGImageSourceCreateWithURL(file as CFURL, nil) else { return MediaDetails() }
                return details(source)
            }
        }
        guard type.conforms(to: .audiovisualContent) else { return MediaDetails() }
        return await details(of: AVURLAsset(url: file))
    }

    static func details(of asset: AVURLAsset) async -> MediaDetails {
        var details = MediaDetails()
        if let duration = try? await asset.load(.duration), duration.isNumeric, duration.seconds > 0 {
            details.duration = max(duration.seconds.rounded(), 1)
        }
        if let track = try? await asset.loadTracks(withMediaType: .video).first,
           let (size, transform) = try? await track.load(.naturalSize, .preferredTransform) {
            let shown = size.applying(transform)
            details.setSize(width: Double(abs(shown.width)), height: Double(abs(shown.height)))
        }
        return details
    }

    private static func isReasonable(_ source: CGImageSource) -> Bool {
        guard let size = size(properties(source)) else { return true }
        let (pixels, overflows) = size.width.multipliedReportingOverflow(by: size.height)
        return !overflows && pixels <= mostPixels
    }

    private static func properties(_ source: CGImageSource) -> [CFString: Any] {
        CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any] ?? [:]
    }

    private static func size(_ properties: [CFString: Any]) -> (width: Int, height: Int)? {
        guard let width = properties[kCGImagePropertyPixelWidth] as? Int, width > 0,
              let height = properties[kCGImagePropertyPixelHeight] as? Int, height > 0
        else { return nil }
        return (width, height)
    }

    private static func details(_ source: CGImageSource) -> MediaDetails {
        let properties = properties(source)
        var details = MediaDetails()
        if let size = size(properties) {
            // 5 to 8 lie on their side.
            let isTurned = (5...8).contains(properties[kCGImagePropertyOrientation] as? Int ?? 1)
            details.width = isTurned ? size.height : size.width
            details.height = isTurned ? size.width : size.height
        }
        let camera = properties[kCGImagePropertyTIFFDictionary] as? [CFString: Any] ?? [:]
        details.setCamera(
            maker: camera[kCGImagePropertyTIFFMake] as? String, model: camera[kCGImagePropertyTIFFModel] as? String
        )
        let photo = properties[kCGImagePropertyExifDictionary] as? [CFString: Any] ?? [:]
        func number(_ key: CFString) -> Double? {
            (photo[key] as? Double).flatMap { $0.isFinite && $0 > 0 ? $0 : nil }
        }
        details.exposure = number(kCGImagePropertyExifExposureTime)
        details.aperture = number(kCGImagePropertyExifFNumber)
        details.sensitivity = (photo[kCGImagePropertyExifISOSpeedRatings] as? [Int])?.first.flatMap { $0 > 0 ? $0 : nil }
        return details
    }
}

/// What a photo or video says about itself. Text in it is untrusted.
struct MediaDetails: Equatable, Sendable {
    var width: Int?
    var height: Int?
    /// In seconds.
    var duration: Double?
    private(set) var camera: String?
    /// In seconds.
    var exposure: Double?
    var aperture: Double?
    var sensitivity: Int?

    mutating func setSize(width: Double, height: Double) {
        guard width >= 1, height >= 1, let width = Int(exactly: width.rounded()), let height = Int(exactly: height.rounded())
        else { return }
        self.width = width
        self.height = height
    }

    /// Many models begin with the name of the maker already.
    mutating func setCamera(maker: String?, model: String?) {
        let parts = [maker, model].map { String(($0 ?? "").prefix(80)).trimmingCharacters(in: .whitespacesAndNewlines) }
        let isRepeated = parts[1].lowercased().hasPrefix(parts[0].lowercased())
        let text = (isRepeated ? [parts[1]] : parts).filter { !$0.isEmpty }.joined(separator: " ")
        camera = text.isEmpty ? nil : SafeText.shown(text)
    }

    /// Those that were known before stay.
    mutating func add(_ more: MediaDetails) {
        width = more.width ?? width
        height = more.height ?? height
        duration = more.duration ?? duration
        camera = more.camera ?? camera
        exposure = more.exposure ?? exposure
        aperture = more.aperture ?? aperture
        sensitivity = more.sensitivity ?? sensitivity
    }
}
