// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
import Testing

/// Compares the ways to show a folder with 10,000 files, which decided for AppKit. Run it
/// again before changing that:
///
///     TEST_RUNNER_TETHER_BENCHMARK=1 xcodebuild test … \
///       -only-testing:TetherTests/ListBenchmark SWIFT_OPTIMIZATION_LEVEL=-O
///
/// The window never appears. What is measured is the work on the main thread that makes new
/// rows ready, without the drawing. So the numbers are for comparing, not a frame rate.
///
/// SwiftUI's `LazyVGrid` is no candidate for the icon view: it has no selection, no keyboard
/// control and no dragging of several items.
@MainActor
@Suite(.serialized, .enabled(if: ProcessInfo.processInfo.environment["TETHER_BENCHMARK"] != nil))
struct ListBenchmark {
    private static let count = 10_000

    @Test func appKitTable() throws { try measure("NSTableView") { AppKitCandidate(FileTable()) } }
    @Test func appKitGrid() throws { try measure("NSCollectionView") { AppKitCandidate(FileGrid()) } }
    @Test func swiftUITable() throws { try measure("SwiftUI Table") { SwiftUICandidate { CandidateTable(model: $0) } } }

    @Test func sorting() async throws {
        let items = Self.items
        for key in ItemSort.Key.allCases {
            let time = await duration { _ = await Arrangement.make(items, sort: ItemSort(key), filter: ItemFilter()) }
            print("MEASURE sort by \(key): \(milliseconds(time))")
        }
        let filter = await duration { _ = await Arrangement.make(items, sort: nil, filter: ItemFilter(query: "99")) }
        print("MEASURE filter: \(milliseconds(filter))")
    }

    private static let items: [PhoneItem] = cameraItems(count)

    private func measure(_ name: String, _ make: () -> any Candidate) throws {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 700), styleMask: [.titled], backing: .buffered, defer: true
        )
        let candidate = make()
        let first = time {
            window.contentView = candidate.view
            candidate.show(Array(Self.items.prefix(200)))
            update(window)
        }
        let all = time {
            candidate.show(Self.items)
            update(window)
        }
        // One more page, or a change of the order.
        let again = time {
            candidate.show(Self.items.reversed())
            update(window)
        }
        let scrollView = try #require(candidate.view.firstScrollView)
        var steps: [Duration] = []
        for step in 1...200 {
            // Mostly small steps, and a jump now and then.
            let y = Double(step) * (step.isMultiple(of: 10) ? 900 : 60)
            steps.append(time {
                scrollView.contentView.scroll(to: NSPoint(x: 0, y: y))
                scrollView.reflectScrolledClipView(scrollView.contentView)
                update(window)
            })
        }
        #expect(scrollView.contentView.bounds.minY > 10_000)
        steps.sort()
        print("""
        MEASURE \(name): first page \(milliseconds(first)), all \(milliseconds(all)), new order \(milliseconds(again)), \
        scroll step median \(milliseconds(steps[100])), 95% \(milliseconds(steps[190])), worst \(milliseconds(steps[199]))
        """)
    }

    private func update(_ window: NSWindow) {
        // SwiftUI brings itself up to date in the run loop.
        RunLoop.main.run(mode: .default, before: .now)
        window.contentView?.layoutSubtreeIfNeeded()
        CATransaction.flush()
    }

    private func time(_ work: () -> Void) -> Duration {
        let start = ContinuousClock.now
        work()
        return ContinuousClock.now - start
    }

    private func duration(_ work: () async -> Void) async -> Duration {
        let start = ContinuousClock.now
        await work()
        return ContinuousClock.now - start
    }

    private func milliseconds(_ duration: Duration) -> String {
        (duration / .milliseconds(1)).formatted(.number.precision(.fractionLength(1))) + " ms"
    }
}

/// Files as a camera names them, not in order.
func cameraItems(_ count: Int) -> [PhoneItem] {
    items((0..<count).map { index in
        let number = index * 7919 % count
        return file(
            "IMG_2026\(number % 12 + 10)\(number).\(["jpg", "mp4", "heic"][number % 3])", size: UInt64(number) * 12_345,
            modified: DeviceDate(
                year: 2026, month: UInt8(number % 12 + 1), day: UInt8(number % 28 + 1), hour: UInt8(number % 24),
                minute: UInt8(number % 60), second: 0, utcOffsetMinutes: nil
            )
        )
    }, in: folder("/DCIM/Camera"))
}

// MARK: Candidates

@MainActor
private protocol Candidate {
    var view: NSView { get }
    func show(_ items: [PhoneItem])
}

private struct AppKitCandidate: Candidate {
    let controller: FileListController
    var view: NSView { controller.scrollView }

    init(_ controller: FileListController) {
        self.controller = controller
    }

    func show(_ items: [PhoneItem]) {
        controller.setItems(items)
    }
}

@MainActor
@Observable
private final class CandidateModel {
    var items: [PhoneItem] = []
    var selection: Set<ItemID> = []
}

private struct SwiftUICandidate: Candidate {
    let model = CandidateModel()
    let view: NSView

    init(_ make: (CandidateModel) -> some View) {
        view = NSHostingView(rootView: make(model))
    }

    func show(_ items: [PhoneItem]) {
        model.items = items
    }
}

private struct CandidateTable: View {
    @Bindable var model: CandidateModel
    private let format = ItemFormat()

    var body: some View {
        Table(model.items, selection: $model.selection) {
            TableColumn(Text(verbatim: "Name")) { item in
                Label { Text(verbatim: item.shownName) } icon: { Image(nsImage: FileIcons.icon(for: item)) }
            }
            TableColumn(Text(verbatim: "Date")) { Text(verbatim: format.date($0.entry.modified)) }
            TableColumn(Text(verbatim: "Size")) { Text(verbatim: format.size($0.entry.kind)) }
            TableColumn(Text(verbatim: "Kind")) { Text(verbatim: $0.kind.name) }
        }
    }
}

extension NSView {
    var firstScrollView: NSScrollView? {
        (self as? NSScrollView) ?? subviews.lazy.compactMap(\.firstScrollView).first
    }
}
