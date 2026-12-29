// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import UserNotifications

/// Shows notices as notifications. Create it before the app has finished launching, because a
/// click on a notification can also open the app.
@MainActor
final class UserNotifications: NSObject, NotificationSystem {
    /// The user has clicked on one.
    var onOpen: (@MainActor () -> Void)?

    override init() {
        super.init()
        UNUserNotificationCenter.current().delegate = self
    }

    func askForPermission() {
        Task { _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert]) }
    }

    func show(_ notice: Notice) async -> Bool {
        let center = UNUserNotificationCenter.current()
        switch await center.notificationSettings().authorizationStatus {
        case .authorized, .provisional: break
        default: return false
        }
        let content = UNMutableNotificationContent()
        content.title = notice.title
        content.body = notice.text
        return (try? await center.add(UNNotificationRequest(identifier: Self.name(notice.id), content: content, trigger: nil))) != nil
    }

    func withdraw(_ id: UInt64) {
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [Self.name(id)])
    }

    private static func name(_ id: UInt64) -> String { "transfers-\(id)" }
}

extension UserNotifications: UNUserNotificationCenterDelegate {
    /// Also while Freight Commander is in front. Without this, macOS would keep it to itself.
    nonisolated func userNotificationCenter(
        _: UNUserNotificationCenter, willPresent _: UNNotification,
        withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        done([.banner, .list])
    }

    nonisolated func userNotificationCenter(
        _: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
        withCompletionHandler done: @escaping () -> Void
    ) {
        let isClick = response.actionIdentifier == UNNotificationDefaultActionIdentifier
        Task { @MainActor in if isClick { onOpen?() } }
        done()
    }
}
