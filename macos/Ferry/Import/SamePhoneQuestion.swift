// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// Asks whether a phone that is connected over Wi-Fi is one that was used with a cable.
struct SamePhoneQuestion: View {
    /// The name of the phone over Wi-Fi.
    let name: String
    let phones: [KnownPhone]
    /// Which one it is, if there are several.
    @Binding var picked: KnownPhone.Key?
    let isSaving: Bool
    /// Closes the question without an answer. Without this, “Not Sure” does the same.
    var cancel: (() -> Void)?
    let answer: (SamePhone) -> Void

    private var choice: KnownPhone? {
        phones.count == 1 ? phones[0] : phones.first { $0.key == picked }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 8) {
                Text(verbatim: SamePhoneWording.title)
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                Text(verbatim: SamePhoneWording.body(name: name, phones: phones))
                if phones.count > 1 { list }
                Text("Android doesn’t let Freight Commander check over Wi‑Fi. If it’s the same phone, the photos you already have won’t be offered again.", bundle: #bundle, comment: "In the question whether a phone is the same as one with a cable. “Freight Commander” is the app’s name.")
                Text("You can change your answer in Settings.", bundle: #bundle, comment: "In the question whether a phone is the same as one with a cable.")
                    .foregroundStyle(.secondary)
            }
            .fixedSize(horizontal: false, vertical: true)
            buttons
        }
        .disabled(isSaving)
    }

    private var list: some View {
        Picker(selection: $picked) {
            ForEach(phones, id: \.key) { phone in
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: SafeText.shown(DeviceWording.name(phone.name)))
                    if let when = SamePhoneWording.when(phone) {
                        Text(verbatim: when).font(.callout).foregroundStyle(.secondary)
                    }
                }
                .tag(KnownPhone.Key?.some(phone.key))
            }
        } label: {
            Text("Phone", bundle: #bundle, comment: "Label of a list of phones, spoken by VoiceOver.")
        }
        .pickerStyle(.radioGroup)
        .labelsHidden()
    }

    private var buttons: some View {
        HStack {
            Button { answer(.open) } label: {
                Text("Not Sure", bundle: #bundle, comment: "Answer to “Is this the same phone?”. The app asks again another time.")
            }
            .keyboardShortcut(cancel == nil ? .cancelAction : nil)
            Spacer()
            if let cancel {
                Button(action: cancel) {
                    Text("Cancel", bundle: #bundle, comment: "Button that closes a dialog without doing anything.")
                }
                .keyboardShortcut(.cancelAction)
            }
            Button { answer(.different) } label: {
                Text("Different Phone", bundle: #bundle, comment: "Answer to “Is this the same phone?”.")
            }
            // Nothing is preselected for Return: a wrong “Same Phone” could hide a photo.
            Button {
                if let choice { answer(.same(phone: choice.id, name: choice.name)) }
            } label: {
                Text("Same Phone", bundle: #bundle, comment: "Answer to “Is this the same phone?”.")
            }
            .dimmed(choice == nil, because: choice == nil ? SamePhoneWording.chooseFirst : nil)
        }
    }
}

/// The same question in Settings, where the answer can be changed (SAME-5).
struct SamePhoneSheet: View {
    let name: String
    let phones: [KnownPhone]
    let say: (SamePhone) async throws -> Void
    let close: () -> Void
    @State var picked: KnownPhone.Key?
    @State private var isSaving = false
    @State private var problem: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SamePhoneQuestion(name: name, phones: phones, picked: $picked, isSaving: isSaving, cancel: close) { answer in
                isSaving = true
                problem = nil
                Task {
                    defer { isSaving = false }
                    do {
                        try await say(answer)
                        close()
                    } catch {
                        problem = ImportWording.problem(error, name: name)
                    }
                }
            }
            if let problem {
                Label {
                    Text(verbatim: problem).fixedSize(horizontal: false, vertical: true)
                } icon: {
                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange).accessibilityHidden(true)
                }
            }
        }
        .padding(20)
        .frame(width: 500)
        .interactiveDismissDisabled(isSaving)
        // It appears below the buttons, where VoiceOver isn't.
        .onChange(of: problem) { if let problem { AccessibilityNotification.Announcement(problem).post() } }
    }
}

/// The words for it.
@MainActor
enum SamePhoneWording {
    static var title: String {
        String(localized: "Is this the same phone?", bundle: #bundle, comment: "Title of a question at the first import over Wi-Fi.")
    }

    /// Why “Same Phone” is dimmed.
    static var chooseFirst: String {
        String(localized: "Choose one of the phones first.", bundle: #bundle, comment: "Why the button “Same Phone” is dimmed, as a tooltip and spoken by VoiceOver. The phones are in a list above it.")
    }

    static func body(name: String, phones: [KnownPhone]) -> String {
        guard phones.count == 1, let phone = phones.first else {
            return String(
                localized: "You’ve imported photos by cable from these phones. Is \(SafeText.quoted(name)) one of them?",
                bundle: #bundle, comment: "Below “Is this the same phone?”, above a list of phones. The variable is the name of the phone that is connected over Wi-Fi."
            )
        }
        let known = SafeText.quoted(DeviceWording.name(phone.name))
        if let date = date(phone) {
            return String(
                localized: "You’ve imported photos by cable from \(known), last on \(date).", bundle: #bundle,
                comment: "Below “Is this the same phone?”. The first variable is the name of a phone, the second one a date."
            )
        }
        if let date = newest(phone) {
            return String(
                localized: "You’ve imported photos by cable from \(known). The newest one was taken on \(date).", bundle: #bundle,
                comment: "Below “Is this the same phone?”. The first variable is the name of a phone, the second one a date."
            )
        }
        return String(
            localized: "You’ve imported photos by cable from \(known).", bundle: #bundle,
            comment: "Below “Is this the same phone?”. The variable is the name of a phone."
        )
    }

    /// So that phones with the same name can be told apart (SAME-7).
    static func when(_ phone: KnownPhone) -> String? {
        if let date = date(phone) {
            return String(localized: "Last import on \(date)", bundle: #bundle, comment: "Below the name of a phone. The variable is a date.")
        }
        return newest(phone).map {
            String(localized: "Newest photo from \($0)", bundle: #bundle, comment: "Below the name of a phone, if nobody knows when photos were imported. The variable is the date of a photo.")
        }
    }

    private static func date(_ phone: KnownPhone) -> String? {
        phone.lastImport.map {
            Date(timeIntervalSince1970: TimeInterval($0)).formatted(date: .long, time: .omitted)
        }
    }

    private static func newest(_ phone: KnownPhone) -> String? {
        phone.newestPhoto.flatMap { ItemFormat().day($0) }
    }

    /// For the list in Settings. `nil` if nobody has answered.
    static func setting(_ answer: SamePhone?) -> String? {
        switch answer {
        case .same: String(localized: "Shares its import history with the cable", bundle: #bundle, comment: "In Settings, below a phone that is the same as one with a cable.")
        case .different: String(localized: "Import history separate from the cable", bundle: #bundle, comment: "In Settings, below a phone that isn’t one of those with a cable.")
        case .open, nil: nil
        }
    }
}
