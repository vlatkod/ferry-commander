// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// What a question before deleting is about, as the user saw it when it was opened.
@MainActor
protocol Seen {
    /// Each knows its folder. All are on the same phone, or on the Mac.
    var items: [FileItem] { get }
    /// Whether it is still the same phone and card.
    var isSamePlace: Bool { get }
    /// Whether the user would still see the same.
    var areCurrent: Bool { get }
    var whyReadOnly: String? { get }
    /// These don't exist any more.
    func deleted(_ items: [FileItem])
    /// Where an item is, if the user can't know that anyway.
    func folder(of item: FileItem) -> String?
}

extension Seen {
    var device: DeviceId? { items.first?.id.place.phone?.device }
    func folder(of _: FileItem) -> String? { nil }
}

/// Items of a folder.
@MainActor
struct SeenItems: Seen {
    let pane: PaneModel
    let contents: FolderContents
    let items: [FileItem]
    private let forgotten: Int

    init(pane: PaneModel, contents: FolderContents, items: [FileItem]) {
        self.pane = pane
        self.contents = contents
        self.items = items
        forgotten = contents.timesForgotten
    }

    var place: FolderPlace { contents.place }
    var whyReadOnly: String? { pane.whyReadOnly }
    /// The folder is read again anyway.
    func deleted(_: [FileItem]) {}

    /// Whether the pane still shows the same folder of the same phone and card.
    var isSamePlace: Bool {
        pane.contents === contents && contents.timesForgotten == forgotten && pane.placeForCopies != nil
    }

    /// Whether these items are also still in it. A new reading that found them unchanged is
    /// fine.
    var areCurrent: Bool {
        guard pane.whyReadOnly == nil && isSamePlace else { return false }
        return items.allSatisfy { item in
            guard let row = contents.rows[item.id] else { return false }
            return contents.shown[row].entry == item.entry
        }
    }
}

/// Asks for a name, for a new folder or a new one for an item (SCR-6). Stays open with the
/// reason when the name is refused.
@MainActor
@Observable
final class NameDialog {
    /// `nil` for a new folder.
    let item: FileItem?
    let seen: SeenItems
    var text: String { didSet { if text != oldValue { problem = nil } } }
    fileprivate(set) var problem: String?
    fileprivate(set) var isWorking = false

    fileprivate init(renaming item: FileItem?, seen: SeenItems, text: String) {
        self.item = item
        self.seen = seen
        self.text = text
    }

    /// Without the ending of a file, because that says which app opens it.
    var selectedAtFirst: Range<String.Index> {
        guard let item, !item.isFolder, let dot = text.lastIndex(of: "."), dot > text.startIndex
        else { return text.startIndex..<text.endIndex }
        return text.startIndex..<dot
    }
}

/// Asks before items are deleted (SCR-7).
@MainActor
@Observable
final class DeleteDialog {
    let seen: any Seen
    /// The names of the phone and the storage. `nil` on the Mac, where items go to the Trash.
    let source: (device: String, storage: String)?
    fileprivate(set) var isWorking = false
    fileprivate(set) var done = 0
    /// The user doesn't want the rest to be deleted.
    private(set) var isStopping = false
    /// Over Wi-Fi, this works in the middle of a folder too.
    @ObservationIgnored fileprivate let stop = CoreStop()

    var items: [FileItem] { seen.items }
    var isForever: Bool { source != nil }

    fileprivate init(seen: any Seen, source: (device: String, storage: String)?) {
        self.seen = seen
        self.source = source
    }

    fileprivate func end() {
        isStopping = true
        stop.stop()
    }
}

/// Makes folders, and renames and deletes items, on a phone and on the Mac. At most one
/// dialog is open.
@MainActor
@Observable
final class FileChanges {
    enum Dialog: Identifiable {
        case name(NameDialog)
        case delete(DeleteDialog)

        nonisolated var id: ObjectIdentifier {
            switch self {
            case .name(let dialog): ObjectIdentifier(dialog)
            case .delete(let dialog): ObjectIdentifier(dialog)
            }
        }
    }

    private(set) var dialog: Dialog?
    /// What went wrong, if no dialog is open to say it.
    var problem: CopyStarter.Problem? { didSet { if problem != nil { onProblem?() } } }
    /// Told when there is something to show in the window.
    @ObservationIgnored var onProblem: (@MainActor () -> Void)?

    @ObservationIgnored private let core: any PhoneCore
    @ObservationIgnored private let access: FolderAccess
    @ObservationIgnored private let announce: @MainActor (String) -> Void
    /// The phone is being ejected, so nothing may begin on it.
    @ObservationIgnored var isEjecting: @MainActor (DeviceId) -> Bool = { _ in false }
    /// Those who wait until nothing is deleted any more.
    @ObservationIgnored private var waiting: [CheckedContinuation<Void, Never>] = []
    /// Told after something in this folder has changed, or may have.
    @ObservationIgnored var changed: @MainActor (FolderPlace) -> Void = { _ in }

    /// Can be replaced for tests, which must not fill the Trash of whoever runs them.
    @ObservationIgnored var trash = MacChange.trash

    init(core: any PhoneCore, access: FolderAccess, announce: @escaping @MainActor (String) -> Void) {
        self.core = core
        self.access = access
        self.announce = announce
    }

    // MARK: Asking

    func askForFolder(in pane: PaneModel) {
        guard dialog == nil, pane.placeForCopies != nil, let contents = pane.contents,
              isChangeable(pane, or: ChangeWording.folderNotCreated)
        else { return }
        dialog = .name(NameDialog(
            renaming: nil, seen: SeenItems(pane: pane, contents: contents, items: []),
            text: ChangeWording.newFolderName(besides: contents.arranged.items.map(\.entry.name))
        ))
    }

    func askForName(of item: FileItem, in pane: PaneModel) {
        guard isChangeable(pane, or: ChangeWording.notRenamed),
              let seen = seen([item], in: pane, or: ChangeWording.notRenamed)
        else { return }
        dialog = .name(NameDialog(renaming: item, seen: seen, text: item.entry.name))
    }

    func askToDelete(_ items: [FileItem], in pane: PaneModel) {
        guard !items.isEmpty, isChangeable(pane, or: ChangeWording.nothingDeleted), let seen = seen(
            items, in: pane, or: pane.isOnMac ? ChangeWording.nothingInTrash : ChangeWording.nothingDeleted
        ) else { return }
        var source: (String, String)?
        if !pane.isOnMac {
            guard let device = pane.deviceName, let storage = pane.storage else { return }
            source = (device, DeviceWording.name(storage))
        }
        dialog = .delete(DeleteDialog(seen: seen, source: source))
    }

    /// For files that are in different folders of a phone.
    func askToDelete(_ seen: any Seen, from source: (device: String, storage: String)) {
        guard dialog == nil, !seen.items.isEmpty else { return }
        guard isUsable(seen) else { return close(ChangeWording.nothingDeleted, seen) }
        dialog = .delete(DeleteDialog(seen: seen, source: source))
    }

    /// Says why if the phone shares only photos. A menu can be open for longer than that is true.
    private func isChangeable(_ pane: PaneModel, or title: String) -> Bool {
        guard let why = pane.whyReadOnly else { return true }
        problem = CopyStarter.Problem(title: title, text: why)
        return false
    }

    /// `nil` if another dialog is open. Says so if the list has changed since the user clicked.
    private func seen(_ items: [FileItem], in pane: PaneModel, or title: String) -> SeenItems? {
        guard dialog == nil, let contents = pane.contents else { return nil }
        let seen = SeenItems(pane: pane, contents: contents, items: items)
        if seen.areCurrent { return seen }
        close(title)
        return nil
    }

    /// Stops deleting on this phone, and returns when that has ended. For ejecting it.
    func letGo(of device: DeviceId) async {
        guard case .delete(let delete) = dialog, delete.isWorking, delete.seen.device == device else { return }
        delete.end()
        await withCheckedContinuation { waiting.append($0) }
    }

    /// Closes the dialog. What has begun already goes on, and tells if it fails.
    func cancel() {
        if case .delete(let delete) = dialog, delete.isWorking {
            // Stays until the phone has stopped. With a cable, it always finishes the folder that
            // it is deleting right now.
            delete.end()
            return
        }
        dialog = nil
    }

    /// Call this when the list may have changed. A dialog about items that aren't there like
    /// that any more is closed.
    func check() {
        switch dialog {
        case .name(let name) where !name.isWorking && !isUsable(name.seen, on: name.seen.place.phone?.device):
            close(name.item == nil ? ChangeWording.folderNotCreated : ChangeWording.notRenamed, name.seen)
        case .delete(let delete) where !delete.isWorking && !isUsable(delete.seen):
            close(delete.isForever ? ChangeWording.nothingDeleted : ChangeWording.nothingInTrash, delete.seen)
        case .name, .delete, nil:
            break
        }
    }

    private func isUsable(_ seen: any Seen, on device: DeviceId? = nil) -> Bool {
        seen.areCurrent && !((device ?? seen.device).map(isEjecting) ?? false)
    }

    private func close(_ title: String, _ seen: (any Seen)? = nil) {
        dialog = nil
        problem = CopyStarter.Problem(title: title, text: seen?.whyReadOnly ?? ChangeWording.listChanged)
    }

    private func isOpen(_ id: ObjectIdentifier) -> Bool { dialog?.id == id }

    // MARK: Names

    func confirm(_ name: NameDialog) async {
        guard isOpen(ObjectIdentifier(name)), !name.isWorking else { return }
        check()
        guard isOpen(ObjectIdentifier(name)) else { return }
        // Nobody sees spaces there, and the phone refuses them at the end.
        let text = name.text.trimmingCharacters(in: .whitespacesAndNewlines)
        if let old = name.item?.entry.name, [text, name.text].contains(where: { ExactText($0) == ExactText(old) }) {
            dialog = nil
            return
        }
        name.problem = nil
        name.isWorking = true
        defer { name.isWorking = false }
        let (contents, place) = (name.seen.contents, name.seen.place)
        do {
            try await change(name.item, to: text, in: place, others: contents.arranged.items)
        } catch {
            let reason = ChangeWording.text(error, name: text)
            if ChangeWording.mayHaveChanged(error) {
                // The folder is read again and says more than the dialog could. Trying the same
                // once more could make a second folder.
                if isOpen(ObjectIdentifier(name)) { dialog = nil }
                problem = CopyStarter.Problem(title: ChangeWording.uncertain, text: reason)
                changed(place)
            } else if isOpen(ObjectIdentifier(name)) {
                name.problem = reason
                announce(reason)
            } else {
                // The user closed the dialog, and thinks that all is well.
                let title = name.item == nil ? ChangeWording.folderNotCreated : ChangeWording.notRenamed
                problem = CopyStarter.Problem(title: title, text: reason)
            }
            return
        }
        if isOpen(ObjectIdentifier(name)) {
            dialog = nil
            contents.selectOnceRead(text)
        }
        announce(name.item == nil ? ChangeWording.created(text) : ChangeWording.renamed(text))
        changed(place)
    }

    private func change(_ item: FileItem?, to name: String, in place: FolderPlace, others: [FileItem]) async throws {
        switch place {
        case .phone(let folder):
            // The core looks again before it changes anything. This answers at once.
            try await checkName(name: name, others: others.filter { $0.id != item?.id }.map(\.entry.name))
            if let item {
                try await core.rename(item.entry.name, in: folder, to: name)
            } else {
                try await core.createFolder(named: name, in: folder)
            }
        case .mac(let folder):
            try MacChange.check(name)
            let parent = try await access.location(of: folder, forWriting: true)
            let new = try await parent.child(name, for: .item)
            if let item {
                let old = try await parent.child(item.entry.name, for: .item)
                try await offMain { () throws(MacChangeError) in try MacChange.rename(old, to: new) }
            } else {
                try await offMain { () throws(MacChangeError) in try MacChange.createFolder(at: new) }
            }
        }
    }

    // MARK: Deleting

    func confirm(_ delete: DeleteDialog) async {
        guard isOpen(ObjectIdentifier(delete)), !delete.isWorking else { return }
        // What was on the screen until now, and nothing else.
        check()
        guard isOpen(ObjectIdentifier(delete)) else { return }
        delete.isWorking = true
        var failures: [(name: String, error: any Error)] = []
        var gone: [FileItem] = []
        var touched: Set<FolderPlace> = []
        var phone: Deleter?
        items: for item in delete.items {
            if delete.isStopping { break }
            do {
                // The items that are gone already may be missing in the list by now. But the phone
                // and the card have to be the same as when the user looked.
                guard delete.seen.isSamePlace else { throw SourceGone() }
                switch item.id.place {
                case .phone(let folder):
                    if phone == nil { phone = try await core.deleter(on: folder.device) }
                    // Getting there can take a while.
                    if delete.isStopping { break items }
                    guard delete.seen.isSamePlace, let phone else { throw SourceGone() }
                    touched.insert(item.id.place)
                    try await phone(item.entry, folder, delete.stop)
                case .mac(let folder):
                    let parent = try await access.location(of: folder, forWriting: true)
                    if delete.isStopping { break items }
                    guard delete.seen.isSamePlace else { throw SourceGone() }
                    touched.insert(item.id.place)
                    let location = try await parent.child(item.entry.name, for: .item)
                    try await offMain { [trash] () throws(MacChangeError) in try MacChange.moveToTrash(location, with: trash) }
                }
                delete.done += 1
                gone.append(item)
            } catch ChangeError.Stopped {
                // Before the phone was asked, so nothing is wrong with this one.
                break
            } catch {
                touched.insert(item.id.place)
                failures.append((item.entry.name, error))
                // The next one would fail too, or nobody knows what happened to this one.
                if ChangeWording.endsAll(error) { break }
            }
        }
        dialog = nil
        waiting.forEach { $0.resume() }
        waiting = []
        delete.seen.deleted(gone)
        touched.forEach(changed)
        // What may have lost something matters most.
        if let worst = failures.first(where: { ChangeWording.mayHaveChanged($0.error) }) ?? failures.first {
            problem = ChangeWording.notDeleted(
                worst.name, worst.error, done: delete.done, of: delete.items.count, isForever: delete.isForever
            )
        } else if delete.done > 0 {
            announce(ChangeWording.deleted(delete.done, isForever: delete.isForever))
        }
    }
}

/// While items were deleted, the phone was unplugged or locked, or its card was taken out.
struct SourceGone: Error {}
