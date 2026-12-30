// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// Lists the phones that were added over Wi-Fi. Each can be removed (SEC-4).
struct WifiPhoneSection: View {
    @Bindable var list: WifiPhoneList
    let samePhones: SamePhones
    let add: () -> Void
    @State private var asked: SavedPhone?
    @State private var question: Question?
    /// Why the answer couldn't be changed.
    @State private var notChanged: String?

    /// Whether a phone is the same as one with a cable.
    private struct Question: Identifiable {
        let phone: SavedPhone
        let device: DeviceId
        let phones: [KnownPhone]
        var id: Data { phone.id }
    }

    var body: some View {
        Section {
            if list.phones.isEmpty, list.problem == nil {
                Text("No phones added yet", bundle: #bundle, comment: "Shown in Settings instead of the list of phones that may connect over Wi-Fi.")
                    .foregroundStyle(.secondary)
            }
            ForEach(list.phones) { phone in
                HStack(spacing: 12) {
                    Image(systemName: "smartphone").foregroundStyle(.secondary).accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: list.name(of: phone)).lineLimit(1).truncationMode(.middle)
                        Text("Added on \(phone.added.formatted(date: .long, time: .omitted))", bundle: #bundle, comment: "Below the name of a phone in Settings. The variable is a date.")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                        if let answer = answer(about: phone) {
                            Text(verbatim: answer).font(.callout).foregroundStyle(.secondary)
                        }
                    }
                    .accessibilityElement(children: .combine)
                    Spacer()
                    if answer(about: phone) != nil {
                        Button { Task { await ask(about: phone) } } label: {
                            Text("Change…", bundle: #bundle, comment: "Button in Settings that asks again whether a phone is the same as one with a cable.")
                        }
                        .accessibilityLabel(Text("Change the import history of \(SafeText.quoted(list.name(of: phone)))", bundle: #bundle, comment: "Spoken by VoiceOver for the button “Change…”. The variable is the name of a phone."))
                    }
                    Button { asked = phone } label: {
                        Text("Remove", bundle: #bundle, comment: "Button that takes a folder off the list. The folder itself stays.")
                    }
                    .accessibilityLabel(Text("Remove \(SafeText.quoted(list.name(of: phone)))", bundle: #bundle, comment: "Spoken by VoiceOver for the button “Remove”. The variable is the name of a phone."))
                }
            }
            Button(action: add) { WifiText.add }
            if list.isDenied, !list.phones.isEmpty { LocalNetworkDenied() }
            if let problem = list.problem {
                let message = WifiText.message(problem)
                Label {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: message.title)
                        if let text = message.text { Text(verbatim: text).font(.callout).foregroundStyle(.secondary) }
                    }
                    .fixedSize(horizontal: false, vertical: true)
                } icon: {
                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange).accessibilityHidden(true)
                }
            }
        } header: {
            Text("Wi‑Fi phones", bundle: #bundle, comment: "Heading in Settings above the phones that may connect over Wi-Fi.")
        } footer: {
            Text("These phones can connect to this Mac when they are in the same network. Everything is encrypted, and nothing is uploaded.", bundle: #bundle, comment: "Note in Settings below the phones that may connect over Wi-Fi.")
                .foregroundStyle(.secondary)
        }
        .task { await samePhones.load() }
        .sheet(item: $question) { question in
            SamePhoneSheet(
                name: list.name(of: question.phone), phones: question.phones,
                say: { try await samePhones.say($0, about: question.device) }, close: { self.question = nil },
                picked: samePhones.answers[question.device]?.key
            )
        }
        .alert(
            Text("The answer wasn’t changed", bundle: #bundle, comment: "Title of a message in Settings, after the button “Change…” for a phone. The answer is to “Is this the same phone?”."),
            isPresented: Binding(get: { notChanged != nil }, set: { if !$0 { notChanged = nil } })
        ) {
            // The system adds “OK”.
        } message: {
            Text(verbatim: notChanged ?? "")
        }
        .confirmationDialog(
            Text("Remove \(SafeText.quoted(asked.map(list.name) ?? ""))?", bundle: #bundle, comment: "Title of a question. The variable is the name of a phone that was added over Wi-Fi."),
            isPresented: Binding(get: { asked != nil }, set: { if !$0 { asked = nil } }), presenting: asked
        ) { phone in
            Button(role: .destructive) { Task { await list.remove(phone) } } label: {
                Text("Remove", bundle: #bundle, comment: "Button that takes a folder off the list. The folder itself stays.")
            }
        } message: { _ in
            Text("It can’t connect over Wi‑Fi until you scan a new code. Your files stay as they are. If you add it again, imports also offer photos that you already have.", bundle: #bundle, comment: "Below the question whether to remove a phone.")
        }
        .alert(
            Text("\(SafeText.quoted(list.notRemoved ?? "")) may come back", bundle: #bundle, comment: "Title of a message after a phone couldn’t be removed for good. The variable is its name."),
            isPresented: Binding(get: { list.notRemoved != nil }, set: { if !$0 { list.notRemoved = nil } })
        ) {
            // The system adds “OK”.
        } message: {
            Text("The phone was disconnected, but the change couldn’t be saved. Check that your Mac has free space, then open Freight Commander again and remove the phone once more.", bundle: #bundle, comment: "Below “… may come back”. “Freight Commander” is the app’s name.")
        }
    }

    /// `nil` before the first import over Wi-Fi, which asks.
    private func answer(about phone: SavedPhone) -> String? {
        SamePhoneWording.setting(phone.device.flatMap { samePhones.answers[$0] })
    }

    private func ask(about phone: SavedPhone) async {
        guard let device = phone.device else { return }
        do {
            let phones = try await samePhones.choices(for: device, name: phone.name)
            if !phones.isEmpty { question = Question(phone: phone, device: device, phones: phones) }
        } catch {
            notChanged = ImportWording.problem(error, name: list.name(of: phone))
        }
    }
}
