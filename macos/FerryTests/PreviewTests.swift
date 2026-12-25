// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import ImageIO
import Quartz
import Testing
import UniformTypeIdentifiers

/// The inspector and Quick Look, with a stand-in for the phone. No panel is ever opened.
@MainActor
@Suite(.timeLimit(.minutes(1)))
struct PreviewTests {
    let core = StandInCore()
    let files: TemporaryFolder

    init() throws { files = try TemporaryFolder() }

    // MARK: Making files

    private func jpeg(width: Int = 60, height: Int = 40, _ properties: [CFString: Any] = [:]) throws -> Data {
        let context = try #require(CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
        ))
        context.setFillColor(.init(red: 1, green: 0, blue: 0, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        let data = NSMutableData()
        let type = UTType.jpeg.identifier as CFString
        let target = try #require(CGImageDestinationCreateWithData(data, type, 1, nil))
        CGImageDestinationAddImage(target, try #require(context.makeImage()), properties as CFDictionary)
        #expect(CGImageDestinationFinalize(target))
        return data as Data
    }

    private func contents(_ entries: [FolderEntry]) async throws -> FolderContents {
        core.set(folder("/"), .init(pages: [entries]))
        let contents = FolderContents(folder: folder("/"), core: core, sort: ItemSort(), filter: ItemFilter())
        contents.read()
        try await waitUntil { contents.isSettled }
        return contents
    }

    private func item(_ name: String, in contents: FolderContents) throws -> FileItem {
        try #require(contents.shown.first { $0.entry.name == name })
    }

    private func snapshot(_ content: PreviewContent? = nil, _ state: PreviewState) -> PreviewSnapshot {
        PreviewSnapshot(preview: content, state: state)
    }

    // MARK: On a phone

    @Test("Going through many files asks the phone only about the last one")
    func holdingAnArrowKey() async throws {
        let names = (0..<300).map { "\($0).jpg" }
        let contents = try await contents(names.map { file($0) })
        let preview = FilePreview(core: core, patience: .milliseconds(100))
        for item in contents.shown { preview.show(item, in: contents) }
        let last = try #require(contents.shown.last)
        core.heldPreviews = [last.entry.name]
        try await waitUntil { !core.previews.isEmpty }
        #expect(core.previews == ["\(last.entry.name) best"])
        // The same file again changes nothing, and another one ends it.
        preview.show(last, in: contents)
        #expect(core.endedPreviews.isEmpty)
        preview.clear()
        try await waitUntil { core.endedPreviews == [last.entry.name] }
        #expect(core.previews.count == 1 && preview.stage == .nothing)
    }

    @Test("A preview gets better, and a failure leaves what is there")
    func stages() async throws {
        let contents = try await contents(["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.zip"].map { file($0) })
        let preview = FilePreview(core: core, patience: .zero)
        let small = PreviewContent.thumbnail(bytes: try jpeg())

        core.previewSnapshots["a.jpg"] = [snapshot(nil, .loading(waitsForCopy: true))]
        core.heldPreviews = ["a.jpg", "c.jpg"]
        preview.show(try item("a.jpg", in: contents), in: contents)
        #expect(preview.stage == .loading(waitsForCopy: false))
        try await waitUntil { preview.stage == .loading(waitsForCopy: true) }

        core.previewSnapshots["b.jpg"] = [
            snapshot(small, .loading(waitsForCopy: false)), snapshot(small, .failed(reason: .Device(reason: .Changed))),
        ]
        preview.show(try item("b.jpg", in: contents), in: contents)
        #expect(preview.picture == nil)
        try await waitUntil { preview.canTryAgain }
        #expect(preview.picture?.width == 60 && preview.stage == .failed(PreviewWording.text(DeviceError.Changed)))
        core.previewSnapshots["b.jpg"] = [snapshot(small, .ready)]
        preview.tryAgain()
        try await waitUntil { preview.stage == .ready }

        core.previewSnapshots["c.jpg"] = [snapshot(small, .unavailable(reason: .tooLarge(limit: 25_000_000)))]
        core.heldPreviews = []
        preview.show(try item("c.jpg", in: contents), in: contents)
        try await waitUntil { preview.canLoadFile }
        let copy = "\(files.path)/copy.jpg"
        try jpeg(width: 90).write(to: URL(filePath: copy))
        core.previewSnapshots["c.jpg"] = [snapshot(nil, .unavailable(reason: .tooLarge(limit: 1)))]
        preview.loadFile()
        try await waitUntil { preview.stage.isOver }
        // It doesn't fit into the cache either, so there is nothing more to offer.
        #expect(!preview.canLoadFile && core.previews.last == "c.jpg file")

        core.previewErrors["d.jpg"] = DeviceError.Disconnected
        preview.show(try item("d.jpg", in: contents), in: contents)
        try await waitUntil { preview.canTryAgain }

        // Nothing that arrives can be shown.
        core.previewSnapshots["e.zip"] = [snapshot(.thumbnail(bytes: Data("junk".utf8)), .ready)]
        preview.show(try item("e.zip", in: contents), in: contents)
        try await waitUntil { preview.stage == .unavailable(.nothing) }
        #expect(core.previews.last == "e.zip thumbnail" && preview.picture == nil)
    }

    @Test("The app never waits forever if a preview ends without a result")
    func endsWithoutResult() async throws {
        let contents = try await contents([file("a.jpg"), directory("sub")])
        let preview = FilePreview(core: core, patience: .zero)
        preview.show(try item("a.jpg", in: contents), in: contents)
        try await waitUntil { preview.canTryAgain }
        preview.show(try item("sub", in: contents), in: contents)
        #expect(preview.stage == .nothing && core.previews.count == 1)
    }

    // MARK: Decoding

    @Test("Photos tell their size and camera, also when they lie on their side")
    func photoDetails() async throws {
        let bytes = try jpeg(width: 60, height: 40, [
            kCGImagePropertyOrientation: 6,
            kCGImagePropertyTIFFDictionary: [kCGImagePropertyTIFFMake: "Google", kCGImagePropertyTIFFModel: "Pixel 9\u{202E}"],
            kCGImagePropertyExifDictionary: [
                kCGImagePropertyExifExposureTime: 1.0 / 120, kCGImagePropertyExifFNumber: 1.8,
                kCGImagePropertyExifISOSpeedRatings: [50],
            ],
        ])
        let details = await PreviewDecoder.details(in: bytes)
        #expect(details.width == 40 && details.height == 60)
        #expect(details.camera?.hasPrefix("Google Pixel 9") == true && details.camera?.contains("\u{202E}") == false)
        let format = ItemFormat(locale: Locale(identifier: "en_US"))
        let rows = PreviewWording.media(details, format: format)
        #expect(rows.first?.value == "40 × 60" && rows.last?.value == "1/120 s · f/1.8 · ISO 50")
        var same = MediaDetails()
        same.setCamera(maker: nil, model: String(repeating: "x", count: 200_000))
        #expect(same.camera?.count == 80)
        same.setCamera(maker: "Canon", model: "Canon EOS R5")
        #expect(same.camera == "Canon EOS R5")
    }

    @Test("Pictures are never larger than needed, and junk is no picture")
    func pictures() async throws {
        let large = try jpeg(width: 3000, height: 1500)
        let picture = await PreviewDecoder.picture(from: large, isWhole: true)
        #expect(picture?.width == PreviewDecoder.side)
        // The start of a photo without a small one in it.
        #expect(await PreviewDecoder.picture(from: large.prefix(2000), isWhole: false) == nil)
        #expect(await PreviewDecoder.picture(from: Data("junk".utf8), isWhole: true) == nil)
        #expect(await PreviewDecoder.details(in: Data()) == MediaDetails())
    }

    @Test("Whole files are only loaded if macOS can show them")
    func wanted() {
        for name in ["a.jpg", "a.heic", "a.mp4", "a.pdf", "a.txt", "a.docx", "a.mp3"] {
            #expect(FilePreview.wanted(for: ItemKind.of(file(name)).type) == .best, "\(name)")
        }
        for name in ["a.mkv", "a.zip", "a.apk", "a", "a.webm"] {
            #expect(FilePreview.wanted(for: ItemKind.of(file(name)).type) == .thumbnail, "\(name)")
        }
    }

    // MARK: Several items

    @Test("Several items are counted together")
    func several() {
        let format = ItemFormat(locale: Locale(identifier: "en_US"))
        let files = items([file("a.jpg", size: 1000), file("b.jpg", size: 2000), file("c.mp4", size: 3000)])
        #expect(PreviewWording.size(files, format: format) == format.bytes(6000))
        #expect(PreviewWording.kinds(files).map(\.value) == ["2", "1"])
        let mixed = files + items([directory("d")])
        #expect(PreviewWording.size(mixed, format: format).contains(format.bytes(6000) + " "))
        #expect(PreviewWording.size(items([directory("d")])) == ItemFormat.nothing)
        #expect(PreviewWording.kinds(mixed, atMost: 2).last?.value == "2")
        let huge = items([file("a", size: .max), file("b", size: .max)])
        #expect(!PreviewWording.size(huge).isEmpty)
    }

    // MARK: On the Mac

    private func macContents() async throws -> (FolderContents, BrowserModel) {
        try files.makeFolder("Photos/Album")
        try jpeg(width: 64, height: 32).write(to: URL(filePath: "\(files.path)/Photos/a.jpg"))
        try jpeg().write(to: URL(filePath: "\(files.path)/Photos/b.jpg"))
        let chooser = FakeChooser()
        chooser.answers = ["\(files.path)/Photos"]
        let browser = BrowserModel(core: core, defaults: files.defaults, chooser: chooser) { _ in }
        try await browser.access.chooseFolder()
        browser.showsTwoPanes = true
        browser.activate(.leading)
        try await waitUntil { browser.pane.contents?.isSettled == true }
        return (try #require(browser.pane.contents), browser)
    }

    @Test("A file on the Mac is shown without a phone")
    func onMac() async throws {
        let (contents, browser) = try await macContents()
        let preview = FilePreview(core: core, patience: .zero)
        preview.show(try item("a.jpg", in: contents), in: contents)
        try await waitUntil { preview.stage.isOver }
        #expect(preview.stage == .ready && preview.picture != nil)
        // These come later, because a slow drive must not keep the picture waiting.
        try await waitUntil { preview.details.width == 64 }
        #expect(preview.file?.url.lastPathComponent == "a.jpg" && core.previews.isEmpty)
        withExtendedLifetime(browser) {}
    }

    // MARK: Quick Look

    @Test("Quick Look follows the selection, and stays when nothing is selected")
    func quickLook() async throws {
        let (contents, browser) = try await macContents()
        #expect(!browser.quickLook.canShow && !browser.quickLook.toggle())
        contents.select([try item("a.jpg", in: contents).id])
        browser.quickLook.update()
        #expect(browser.quickLook.urls.map { $0?.lastPathComponent } == ["a.jpg"])
        contents.select([])
        browser.quickLook.update()
        #expect(browser.quickLook.urls.count == 1)
        contents.select(Set(contents.shown.map(\.id)))
        browser.quickLook.update()
        #expect(browser.quickLook.urls.count == 3)
    }

    @Test("A closed inspector loads nothing, and closing it ends what was loading")
    func closedInspector() async throws {
        let (contents, browser) = try await macContents()
        let item = try item("a.jpg", in: contents)
        contents.select([item.id])
        browser.preferences.showsInspector = false
        browser.updatePreview()
        #expect(browser.preview.item == nil)
        browser.preferences.showsInspector = true
        browser.updatePreview()
        #expect(browser.preview.stage == .loading(waitsForCopy: false))
        browser.preferences.showsInspector = false
        browser.updatePreview()
        #expect(browser.preview.item == nil && browser.preview.stage == .nothing)
    }

    @Test("Coming back to a folder shows the selected file once the folder was read")
    func comingBack() async throws {
        let (contents, _) = try await macContents()
        let item = try item("a.jpg", in: contents)
        contents.select([item.id])
        contents.stop()
        let preview = FilePreview(core: core, patience: .zero)
        let quickLook = QuickLook(core: core, contents: { contents }, list: { nil }, announce: { _ in })
        preview.show(item, in: contents)
        quickLook.update()
        #expect(preview.stage == .nothing && quickLook.urls.isEmpty)
        contents.read()
        try await waitUntil { contents.isSettled }
        let read = try self.item("a.jpg", in: contents)
        preview.show(read, in: contents)
        quickLook.update()
        try await waitUntil { preview.stage == .ready }
        #expect(quickLook.urls.map { $0?.lastPathComponent } == ["a.jpg"])
    }

    @Test("A file on the Mac isn't replaced by what a phone answers late")
    func fromPhoneToMac() async throws {
        let (mac, browser) = try await macContents()
        let phone = try await contents([file("x.jpg")])
        core.previewSnapshots["x.jpg"] = [snapshot(nil, .loading(waitsForCopy: false))]
        core.heldPreviews = ["x.jpg"]
        let active = Active(phone)
        var spoken: [String] = []
        let quickLook = QuickLook(core: core, contents: { active.contents }, list: { nil }, announce: { spoken.append($0) })
        phone.select([try item("x.jpg", in: phone).id])
        quickLook.update()
        try await waitUntil { !core.previews.isEmpty }
        active.contents = mac
        // Nothing is selected there yet, so the panel stays as it is.
        quickLook.update()
        #expect(quickLook.urls == [nil])
        mac.select([try item("a.jpg", in: mac).id])
        quickLook.update()
        try await waitUntil { core.endedPreviews == ["x.jpg"] }
        try await Task.sleep(for: .milliseconds(50))
        #expect(quickLook.urls.map { $0?.lastPathComponent } == ["a.jpg"] && spoken.isEmpty)
        withExtendedLifetime(browser) {}
    }

    @Test("Space opens Quick Look, but not in the middle of a name")
    func space() throws {
        let focus = ListFocus()
        var opened = 0
        focus.quickLook = { opened += 1; return true }
        func press(_ characters: String, at time: TimeInterval) throws -> Bool {
            let event = try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: time, windowNumber: 0, context: nil,
                characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: 0
            ))
            return focus.handles(event, in: NSView())
        }
        #expect(try press(" ", at: 10) && opened == 1)
        #expect(try !press("m", at: 11) && !press("y", at: 11.2) && !press(" ", at: 11.4) && opened == 1)
        #expect(try press(" ", at: 13) && opened == 2)
        // An arrow key ends the typing.
        #expect(try !press("m", at: 20) && !press("\u{F701}", at: 20.1) && press(" ", at: 20.2) && opened == 3)
    }

    @Test("Quick Look says why a file on the phone can't be shown, instead of loading forever")
    func quickLookCard() async throws {
        var spoken: [String] = []
        let contents = try await contents([file("a.jpg"), file("b.jpg")])
        let quickLook = QuickLook(core: core, contents: { contents }, list: { nil }, announce: { spoken.append($0) })
        core.previewSnapshots["a.jpg"] = [snapshot(nil, .unavailable(reason: .tooLarge(limit: 25_000_000)))]
        contents.select([try item("a.jpg", in: contents).id])
        quickLook.update()
        #expect(quickLook.urls == [nil])
        try await waitUntil { quickLook.urls.first != .some(nil) }
        let card = try #require(quickLook.urls.first ?? nil)
        #expect(NSImage(contentsOf: card)?.isValid == true && spoken.count == 1)

        core.previewSnapshots["b.jpg"] = [snapshot(.thumbnail(bytes: try jpeg()), .ready)]
        contents.select([try item("b.jpg", in: contents).id])
        quickLook.update()
        try await waitUntil { quickLook.urls.first != .some(nil) }
        // What was made for the panel goes with it.
        let panel = try #require(QLPreviewPanel.shared())
        quickLook.end(panel)
        #expect(quickLook.urls.isEmpty && !FileManager.default.fileExists(atPath: card.path(percentEncoded: false)))
    }
}

/// The folder of the active pane.
@MainActor
private final class Active {
    var contents: FolderContents
    init(_ contents: FolderContents) { self.contents = contents }
}
