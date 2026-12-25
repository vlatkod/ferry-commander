// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// The part of a pane without a list, for example when a folder is empty. Like a list, it
/// can have the keyboard, so Tab always gets to the other pane, and files can be dropped on it.
struct PaneArea<Content: View>: NSViewRepresentable {
    /// Spoken by VoiceOver.
    let label: String
    let focus: ListFocus
    let actions: FileActions
    /// What Return and Space do: the same as the button.
    let act: (() -> Void)?
    let content: Content

    func makeNSView(context _: Context) -> PaneAreaView {
        let view = PaneAreaView()
        view.focus = focus
        focus.newest = view
        return view
    }

    func updateNSView(_ view: PaneAreaView, context: Context) {
        view.setAccessibilityLabel(label)
        view.actions = actions
        view.act = act
        view.show(AnyView(content
            .disabled(!context.environment.isEnabled)
            .environment(\.layoutDirection, context.environment.layoutDirection)))
    }
}

final class PaneAreaView: NSView {
    weak var focus: ListFocus?
    var actions: FileActions?
    var act: (() -> Void)?
    private let host = NSHostingView(rootView: AnyView(EmptyView()))

    init() {
        super.init(frame: .zero)
        // The pane decides about the size.
        host.sizingOptions = []
        host.safeAreaRegions = []
        host.autoresizingMask = [.width, .height]
        addSubview(host)
        registerForDraggedTypes(FileDrop.types)
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) {
        fatalError("not used")
    }

    func show(_ content: AnyView) {
        host.rootView = content
    }

    // MARK: Keyboard

    override var acceptsFirstResponder: Bool { true }

    override func becomeFirstResponder() -> Bool {
        focus?.gained()
        return super.becomeFirstResponder()
    }

    override func mouseDown(with _: NSEvent) {
        window?.makeFirstResponder(self)
    }

    override func keyDown(with event: NSEvent) {
        if focus?.handles(event, in: self) == true { return }
        let isPlain = event.modifierFlags.isDisjoint(with: [.command, .option, .control, .shift])
        if let act, isPlain, !event.isARepeat, event.characters == "\r" || event.characters == " " {
            act()
        } else {
            super.keyDown(with: event)
        }
    }

    override func viewWillMove(toWindow new: NSWindow?) {
        focus?.leaving(self, for: new)
        super.viewWillMove(toWindow: new)
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        focus?.arrived(self)
    }

    // MARK: Dropping

    override func draggingEntered(_ info: any NSDraggingInfo) -> NSDragOperation {
        FileDrop(info, for: actions) == nil ? [] : .copy
    }

    override func draggingUpdated(_ info: any NSDraggingInfo) -> NSDragOperation {
        draggingEntered(info)
    }

    override func performDragOperation(_ info: any NSDraggingInfo) -> Bool {
        guard let drop = FileDrop(info, for: actions) else { return false }
        return drop.copy(with: actions, into: nil)
    }
}
