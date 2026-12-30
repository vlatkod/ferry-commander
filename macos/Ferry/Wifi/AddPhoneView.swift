// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// Adds a phone over Wi-Fi: a code to scan or an address to type, and then a question. No button
/// that lets a phone in reacts to the Return key.
struct AddPhoneView: View {
    let list: WifiPhoneList
    let showFiles: (DeviceId) -> Void
    let close: () -> Void
    @State private var asksToStartOver = false
    @AccessibilityFocusState private var isOnHeading: Bool

    static let size = NSSize(width: 720, height: 540)

    private var adding: PhoneAdding { list.adding }

    var body: some View {
        ScrollView {
            VStack(spacing: 16) { content }
                .padding(24)
                .frame(maxWidth: .infinity)
        }
        .frame(width: Self.size.width, height: Self.size.height)
        // VoiceOver would say nothing about the new page.
        .onChange(of: page) { Task { isOnHeading = true } }
    }

    /// Changes with everything that replaces the page.
    private var page: Int {
        switch adding.stage {
        case .closed, .preparing: 0
        case .waiting: adding.hasCode ? 1 : 2
        case .expired: 3
        case .question: 4
        case .connecting: 5
        case .done: 6
        case .failed: 7
        }
    }

    @ViewBuilder
    private var content: some View {
        switch adding.stage {
        case .closed, .preparing:
            heading(WifiText.title)
            ProgressView().accessibilityHidden(true)
        case .waiting(let code?, _, let end):
            heading(WifiText.title)
            // Next to each other, so that everything can be seen at once.
            HStack(alignment: .top, spacing: 32) {
                VStack(alignment: .leading, spacing: 16) {
                    VStack(alignment: .leading, spacing: 12) {
                        ConnectStep(number: 1, text: Text("Get the free Freight Commander app on your phone.", bundle: #bundle, comment: "Step 1 of 3 for connecting a phone over Wi-Fi. “Freight Commander” is the app’s name."))
                        ConnectStep(number: 2, text: Text("Open it and tap Scan a Mac.", bundle: #bundle, comment: "Step 2 of 3 for connecting a phone over Wi-Fi. “It” is the app on the phone, and “Scan a Mac” a button there."))
                        ConnectStep(number: 3, text: Text("Point the camera at this code.", bundle: #bundle, comment: "Step 3 of 3 for connecting a phone over Wi-Fi. The code is below."))
                    }
                    hint(.leading)
                    trouble
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                VStack(spacing: 12) {
                    CodeView(squares: code)
                    Countdown(end: end)
                    Button { adding.begin(withCode: false) } label: {
                        Text("Can’t Scan?", bundle: #bundle, comment: "Button below a code for the camera of the phone. It shows an address to type instead.")
                    }
                }
            }
        case .waiting(nil, let addresses, let end):
            heading(String(localized: "Type this address on your phone", bundle: #bundle, comment: "Title of a page for connecting a phone over Wi-Fi. The address is below."))
            text(Text("In Freight Commander for Android, tap Scan a Mac, then Can’t scan?", bundle: #bundle, comment: "How to get to the page of the phone where the address is typed. “Scan a Mac” and “Can’t scan?” are buttons there."))
            ForEach(Array(addresses.enumerated()), id: \.element) { index, address in
                Text(verbatim: address)
                    .font(index == 0 ? .title.monospaced().weight(.semibold) : .title3.monospaced())
                    .foregroundStyle(index == 0 ? .primary : .secondary)
                    .textSelection(.enabled)
                    // Also in languages that run from right to left.
                    .environment(\.layoutDirection, .leftToRight)
            }
            if addresses.count > 1 {
                text(Text("If the first address doesn’t work, try the next one.", bundle: #bundle, comment: "Below several addresses of this Mac in the network."))
            }
            HStack(spacing: 8) {
                ProgressView().controlSize(.small).accessibilityHidden(true)
                Text("Waiting for your phone…", bundle: #bundle, comment: "While the user types the address of this Mac on the phone.")
            }
            Countdown(end: end)
            Button { adding.begin() } label: { WifiText.showCode }
            hint(.center)
            trouble
        case .expired:
            symbol("clock.badge.exclamationmark")
            heading(WifiText.expired)
            Button { adding.begin(withCode: adding.hasCode) } label: { WifiText.newCode }
                .keyboardShortcut(.defaultAction)
        case .question(let digits, let hasCode):
            question(digits, hasCode: hasCode)
        case .connecting:
            // The title, because VoiceOver reads that first and the phone is waiting.
            heading(String(localized: "Finish on your phone.", bundle: #bundle, comment: "After the user has agreed on the Mac. The phone asks too."))
            ProgressView().accessibilityHidden(true)
        case .done(let phone):
            symbol("checkmark.circle")
            heading(WifiText.added(DeviceWording.name(phone.name)))
            text(Text("Next time, open Freight Commander on the phone and tap this Mac’s name.", bundle: #bundle, comment: "After a phone was added over Wi-Fi. “Freight Commander” is the app’s name."))
            HStack {
                Button(action: close) { WifiText.done }
                if let id = pairedId(number: phone.number) {
                    Button { showFiles(id) } label: {
                        Text("Show Files", bundle: #bundle, comment: "Button after a phone was added over Wi-Fi. It shows the files of the phone.")
                    }
                    .keyboardShortcut(.defaultAction)
                }
            }
        case .failed(let problem):
            failed(problem)
        }
    }

    // MARK: The question

    @ViewBuilder
    private func question(_ digits: String, hasCode: Bool) -> some View {
        heading(WifiText.question(hasCode: hasCode))
        Text(verbatim: digits)
            .font(.system(size: 44, weight: .semibold, design: .monospaced))
            .environment(\.layoutDirection, .leftToRight)
            // One by one, because they are compared one by one.
            .speechSpellsOutCharacters()
        text(hasCode
            ? Text("Allow it only if your phone shows the same number. You can remove the phone anytime in Settings.", bundle: #bundle, comment: "Below a six-digit number and above the buttons Don’t Allow and Allow.")
            : Text("If the numbers are different, another device may be trying to connect.", bundle: #bundle, comment: "Below a six-digit number and above the buttons They’re Different and They Match."))
        HStack {
            Button { adding.answer(false) } label: {
                hasCode
                    ? Text("Don’t Allow", bundle: #bundle, comment: "Button that refuses a phone that wants to connect.")
                    : Text("They’re Different", bundle: #bundle, comment: "Button that refuses a phone, because it shows another number than the Mac.")
            }
            Button { adding.answer(true) } label: {
                hasCode
                    ? Text("Allow", bundle: #bundle, comment: "Button that lets a phone connect to this Mac.")
                    : Text("They Match", bundle: #bundle, comment: "Button that lets a phone connect, because it shows the same number as the Mac.")
            }
        }
        .controlSize(.large)
    }

    // MARK: Problems

    private func hint(_ alignment: TextAlignment) -> some View {
        Text("Your phone and this Mac need to be on the same Wi‑Fi. If macOS asks about devices on your local network, choose Allow.", bundle: #bundle, comment: "Below the code or address for connecting a phone. Use Apple’s wording for “local network” and “Allow”.")
            .multilineTextAlignment(alignment)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: 400, alignment: alignment == .leading ? .leading : .center)
            .foregroundStyle(.secondary)
    }

    @ViewBuilder
    private var trouble: some View {
        if list.isDenied {
            LocalNetworkDenied()
        } else if adding.showsTips {
            NetworkTips()
        }
    }

    @ViewBuilder
    private func failed(_ problem: AddingProblem) -> some View {
        let message = WifiText.message(problem)
        symbol("exclamationmark.triangle")
        heading(message.title)
        if let body = message.text { text(Text(verbatim: body)) }
        switch problem {
        case .noNetwork, .pairing(.lost), .pairing(.tooLate): NetworkTips()
        default: EmptyView()
        }
        if problem == .keyDamaged {
            Button { asksToStartOver = true } label: { WifiText.startOver }
                .confirmationDialog(Text(verbatim: WifiText.askToStartOver), isPresented: $asksToStartOver) {
                    Button(role: .destructive) { Task { await list.startOver() } } label: { WifiText.startOver }
                } message: {
                    Text("Every phone you added over Wi‑Fi has to be added again. Your files stay as they are.", bundle: #bundle, comment: "Below the question whether to start over with the phones over Wi-Fi.")
                }
        } else {
            Button { adding.begin(withCode: adding.hasCode) } label: {
                if case .pairing = problem { WifiText.newCode } else { TryAgainLabel() }
            }
            .keyboardShortcut(.defaultAction)
        }
    }

    // MARK: Parts

    private func heading(_ title: String) -> some View {
        Text(verbatim: title)
            .font(.title.weight(.semibold))
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityAddTraits(.isHeader)
            .accessibilityFocused($isOnHeading)
    }

    private func text(_ text: Text) -> some View {
        text
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: 400)
    }

    private func symbol(_ name: String) -> some View {
        Image(systemName: name)
            .font(.system(size: 40, weight: .light))
            .foregroundStyle(.secondary)
            .accessibilityHidden(true)
    }
}

/// Always black on white, with the border that scanners need (PAIR-2).
struct CodeView: View {
    let squares: [[Bool]]
    static let border = 4

    var body: some View {
        Canvas(rendersAsynchronously: false) { context, size in
            context.fill(Path(CGRect(origin: .zero, size: size)), with: .color(.white))
            // Whole points, so that no line between two squares is seen.
            let side = (size.width / CGFloat(squares.count + 2 * Self.border)).rounded(.down)
            let start = ((size.width - side * CGFloat(squares.count)) / 2).rounded(.down)
            var path = Path()
            for (y, line) in squares.enumerated() {
                for (x, isBlack) in line.enumerated() where isBlack {
                    path.addRect(CGRect(x: start + CGFloat(x) * side, y: start + CGFloat(y) * side, width: side, height: side))
                }
            }
            context.fill(path, with: .color(.black))
        }
        .frame(width: 260, height: 260)
        .clipShape(.rect(cornerRadius: 8))
        // Never mirrored, also in Arabic.
        .environment(\.layoutDirection, .leftToRight)
        .accessibilityElement()
        .accessibilityAddTraits(.isImage)
        .accessibilityLabel(Text("Pairing code for this Mac", bundle: #bundle, comment: "Spoken by VoiceOver for the code that the phone scans."))
    }
}

private struct Countdown: View {
    let end: Date

    var body: some View {
        TimelineView(.periodic(from: end, by: 1)) { context in
            let left = max(0, end.timeIntervalSince(context.date).rounded(.up))
            let time = Duration.seconds(left).formatted(.time(pattern: .minuteSecond))
            Text("Expires in \(time)", bundle: #bundle, comment: "Below the code or address for connecting a phone. The variable is a time such as “1:30”.")
                .monospacedDigit()
                .foregroundStyle(.secondary)
        }
        // Not every second again.
        .accessibilityAddTraits(.updatesFrequently)
    }
}

/// What helps if the phone can't reach this Mac (PAIR-6).
private struct NetworkTips: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("If your phone can’t reach this Mac:", bundle: #bundle, comment: "Heading above some tips, while a phone is being connected over Wi-Fi.")
                .fontWeight(.semibold)
            tip(Text(verbatim: WifiText.firstTip))
            tip(Text("Or connect both to another Wi‑Fi network. Guest, hotel and some office networks keep devices apart on purpose.", bundle: #bundle, comment: "Tip if a phone can’t be connected over Wi-Fi."))
            tip(Text("If you use a VPN or the Mac’s firewall, check that Freight Commander is allowed.", bundle: #bundle, comment: "Tip if a phone can’t be connected over Wi-Fi. “Freight Commander” is the app’s name."))
        }
        .frame(maxWidth: 400, alignment: .leading)
        .padding(12)
        .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: 8))
    }

    private func tip(_ text: Text) -> some View {
        Label { text.fixedSize(horizontal: false, vertical: true) } icon: {
            Image(systemName: "lightbulb").accessibilityHidden(true)
        }
    }
}

/// macOS asks once whether the app may use the local network, and the answer was no.
struct LocalNetworkDenied: View {
    private static let settings = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork")
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label {
                Text(verbatim: WifiText.isDenied)
                    .fixedSize(horizontal: false, vertical: true)
            } icon: {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange).accessibilityHidden(true)
            }
            if let settings = Self.settings {
                Button { openURL(settings) } label: {
                    Text("Open System Settings…", bundle: #bundle, comment: "Button that opens the list of login items in the System Settings of macOS.")
                }
            }
        }
        .frame(maxWidth: 400, alignment: .leading)
    }
}

enum WifiText {
    static var title: String {
        String(localized: "Connect without a cable", bundle: #bundle, comment: "Title of the window for connecting a phone over Wi-Fi.")
    }
    static var expired: String {
        String(localized: "This code has expired", bundle: #bundle, comment: "In the window for connecting a phone over Wi-Fi, after two minutes.")
    }

    static var isDenied: String {
        String(localized: "macOS keeps Freight Commander out of your local network, so phones can’t find this Mac. Turn it on under Local Network in System Settings.", bundle: #bundle, comment: "“Local Network” is a page under Privacy & Security in the System Settings: use Apple’s wording. “Freight Commander” is the app’s name.")
    }
    static var firstTip: String {
        String(localized: "Use a cable. It always works.", bundle: #bundle, comment: "Tip if a phone can’t be connected over Wi-Fi.")
    }

    static func question(hasCode: Bool) -> String {
        hasCode
            ? String(localized: "Allow this phone to connect to this Mac?", bundle: #bundle, comment: "Question after a phone has scanned the code. The buttons are Don’t Allow and Allow.")
            : String(localized: "Does your phone show the same number?", bundle: #bundle, comment: "Question above a six-digit number. The buttons are They’re Different and They Match.")
    }

    static func added(_ name: String) -> String {
        String(localized: "\(SafeText.quoted(name)) was added", bundle: #bundle, comment: "After a phone was connected over Wi-Fi for the first time. The variable is its name.")
    }

    static func removed(_ name: String) -> String {
        String(localized: "\(SafeText.quoted(name)) was removed", bundle: #bundle, comment: "Spoken by VoiceOver after a phone was taken off the list in Settings. The variable is its name.")
    }

    static var askToStartOver: String {
        String(localized: "Start over with Wi‑Fi phones?", bundle: #bundle, comment: "Title of a question. Every phone that was added over Wi-Fi is forgotten then.")
    }

    static var showCode: Text { Text("Show Code", bundle: #bundle, comment: "Button that shows the code for connecting a phone over Wi-Fi.") }
    static var newCode: Text { Text("New Code", bundle: #bundle, comment: "Button that shows a new code for connecting a phone over Wi-Fi.") }
    static var startOver: Text { Text("Start Over…", bundle: #bundle, comment: "Button that forgets every phone that was added over Wi-Fi.") }
    static var done: Text { Text("Done", bundle: #bundle, comment: "Button that closes a window.") }
    static var add: Text { Text("Add over Wi‑Fi…", bundle: #bundle, comment: "Button and menu command that open the window for connecting a phone over Wi-Fi.") }
    static var viaWifi: String { String(localized: "Connected over Wi‑Fi", bundle: #bundle, comment: "Below the name of a phone.") }
    static var openToConnect: String {
        String(localized: "Open Freight Commander on it to connect", bundle: #bundle, comment: "Below the name of a phone that isn’t connected. “It” is the phone, and “Freight Commander” the app’s name.")
    }

    static func message(_ problem: AddingProblem) -> (title: String, text: String?) {
        let title = switch problem {
        case .noNetwork:
            String(localized: "This Mac isn’t connected to a network", bundle: #bundle, comment: "Why a phone can’t be connected over Wi-Fi.")
        case .keyLocked, .keyDamaged, .other:
            String(localized: "Phones can’t connect over Wi‑Fi right now", bundle: #bundle, comment: "Title of a message.")
        case .pairing:
            String(localized: "The phone wasn’t added", bundle: #bundle, comment: "Title of a message after a phone couldn’t be connected over Wi-Fi.")
        }
        let text: String? = switch problem {
        case .noNetwork:
            String(localized: "Turn on Wi‑Fi, or connect a network cable. Your phone needs to be in the same network.", bundle: #bundle, comment: "Below “This Mac isn’t connected to a network”.")
        case .keyLocked:
            String(localized: "Freight Commander couldn’t read its key from the Keychain. If macOS asks, allow it. If that doesn’t help, restart your Mac.", bundle: #bundle, comment: "Below “Phones can’t connect over Wi‑Fi right now”. “Freight Commander” is the app’s name. Use Apple’s wording for “Keychain”.")
        case .keyDamaged:
            String(localized: "The key by which your phones recognize this Mac can’t be used, for example because everything was moved from another Mac. Restart your Mac first. If that doesn’t help, start over.", bundle: #bundle, comment: "Below “Phones can’t connect over Wi‑Fi right now”. “Start over” is a button.")
        case .other:
            String(localized: "Quit Freight Commander, open it again, and try once more.", bundle: #bundle, comment: "Below “Phones can’t connect over Wi‑Fi right now”. “Freight Commander” is the app’s name.")
        case .pairing(.declined):
            nil
        case .pairing(.declinedOnPhone):
            String(localized: "It was refused on the phone.", bundle: #bundle, comment: "Below “The phone wasn’t added”.")
        case .pairing(.codeSeen):
            String(localized: "A second device used the same code. Make sure that nobody else can see your screen, then try a new code.", bundle: #bundle, comment: "Below “The phone wasn’t added”.")
        case .pairing(.notPrivate):
            String(localized: "The connection didn’t look safe, so it was ended. Try again, or use a network that you trust.", bundle: #bundle, comment: "Below “The phone wasn’t added”.")
        case .pairing(.tooLate):
            String(localized: "It took too long. Try a new code.", bundle: #bundle, comment: "Below “The phone wasn’t added”.")
        case .pairing(.notSaved):
            String(localized: "The Mac or the phone couldn’t save the other one. Check that both have free space.", bundle: #bundle, comment: "Below “The phone wasn’t added”.")
        case .pairing(.lost):
            String(localized: "The connection to the phone was lost.", bundle: #bundle, comment: "Below “The phone wasn’t added”.")
        }
        return (title, text)
    }
}
