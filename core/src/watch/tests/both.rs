// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One phone with a cable and over Wi-Fi.

use super::*;
use crate::fake::Wireless;

/// Both connections of a phone, as two phones that count for themselves.
struct Both {
    cable: FakePhone,
    wifi: FakePhone,
    test: Test,
}

impl Both {
    fn new(are_the_same: bool) -> Self {
        let (cable, wifi) = (FakePhone::default(), FakePhone::default());
        cable.state().unplugged = true;
        wifi.state().unplugged = true;
        let transports: Vec<Box<dyn crate::transport::Transport>> = vec![
            Box::new(vec![cable.clone()]),
            Box::new(Wireless(vec![wifi.clone()])),
        ];
        let manager = Arc::new(DeviceManager::with_transports(transports));
        if are_the_same {
            assert!(manager.treat_as_one(&Wireless::id(), &FakePhone::id()));
        }
        let watcher = Watcher::new(Arc::clone(&manager), Box::new(|_| true));
        let test = Test {
            manager,
            watcher,
            checks: 0,
        };
        Self { cable, wifi, test }
    }

    /// The only device at this time.
    fn at(&mut self, seconds: u64) -> WatchedDevice {
        let mut devices = self.test.at(seconds);
        assert_eq!(devices.len(), 1, "it must appear once");
        devices.remove(0)
    }

    fn connections(&self) -> (usize, usize) {
        (self.cable.state().connected, self.wifi.state().connected)
    }
}

/// Ready with a cable or over Wi-Fi, or another state.
fn seen(device: &WatchedDevice) -> Result<ConnectedBy, DeviceStatus> {
    if is_ready(&device.device.status) {
        Ok(device.connected_by)
    } else {
        Err(device.device.status.clone())
    }
}

#[test]
fn every_order_of_plugging_in_and_connecting_shows_one_phone() {
    // Each bit of the number is a step that changes the cable or the Wi-Fi connection.
    for (steps, pause) in (0..64_u32).flat_map(|steps| [(steps, 1), (steps, 20)]) {
        let mut both = Both::new(true);
        let mut now = 0;
        both.at(now);
        let (mut has_cable, mut has_wifi) = (false, false);
        for step in 0..6_u32 {
            let is_cable = steps & (1 << step) != 0;
            let (phone, is_there) = if is_cable {
                (&both.cable, &mut has_cable)
            } else {
                (&both.wifi, &mut has_wifi)
            };
            *is_there = !*is_there;
            if *is_there {
                phone.plug_in();
            } else {
                phone.unplug();
            }
            now += pause;
            let expected = match (has_cable, has_wifi) {
                (true, _) => Ok(ConnectedBy::Cable),
                (false, true) => Ok(ConnectedBy::Wifi),
                (false, false) => Err(DeviceStatus::Away),
            };
            let device = both.at(now);
            assert_eq!(seen(&device), expected, "{steps:b} {step} {pause}");
            assert_eq!(device.device.id, FakePhone::id());
            assert_eq!(device.location.is_some(), has_cable);
        }
    }
}

#[test]
fn every_order_shows_two_phones_until_somebody_says_that_it_is_one() {
    for steps in 0..64_u32 {
        let mut both = Both::new(false);
        let (mut has_cable, mut has_wifi) = (false, false);
        for step in 0..6_u32 {
            let is_cable = steps & (1 << step) != 0;
            let (phone, is_there) = if is_cable {
                (&both.cable, &mut has_cable)
            } else {
                (&both.wifi, &mut has_wifi)
            };
            *is_there = !*is_there;
            if *is_there {
                phone.plug_in();
            } else {
                phone.unplug();
            }
            let devices = both.test.at(u64::from(step) * 5);
            let find = |id| devices.iter().find(|found| found.device.id == id);
            let cable = find(FakePhone::id()).map(seen);
            assert_eq!(cable, has_cable.then_some(Ok(ConnectedBy::Cable)));
            let wifi = if has_wifi {
                Ok(ConnectedBy::Wifi)
            } else {
                Err(DeviceStatus::Away)
            };
            assert_eq!(find(Wireless::id()).map(seen), Some(wifi));
        }
    }
}

#[test]
fn saying_that_it_is_the_same_phone_can_be_taken_back() {
    let mut both = Both::new(false);
    both.cable.plug_in();
    both.wifi.plug_in();
    assert_eq!(both.test.at(0).len(), 2);
    assert_eq!(both.connections(), (1, 1));

    assert!(
        both.test
            .manager
            .treat_as_one(&Wireless::id(), &FakePhone::id())
    );
    both.test.checks += 1;
    assert_eq!(seen(&both.at(1)), Ok(ConnectedBy::Cable));
    assert_eq!(both.connections(), (1, 0));

    both.test.manager.treat_as_two(&Wireless::id());
    both.test.checks += 1;
    let devices = both.test.at(2);
    assert!(devices.len() == 2 && devices.iter().all(|found| is_ready(&found.device.status)));
    assert_eq!(both.connections(), (1, 1));
}

#[test]
fn only_a_paired_phone_and_a_phone_with_a_serial_number_can_be_the_same() {
    let manager = DeviceManager::with_transports(Vec::new());
    let (cable, paired) = (FakePhone::id(), Wireless::id());
    for (first, second) in [
        (&cable, &paired),
        (&cable, &cable),
        (&paired, &paired),
        (&paired, &DeviceId::at_port(1)),
    ] {
        assert!(!manager.treat_as_one(first, second));
    }
    assert!(manager.treat_as_one(&paired, &cable));
}

#[test]
fn a_copy_over_wifi_ends_there_before_the_cable_is_used() {
    let mut both = Both::new(true);
    both.wifi.plug_in();
    assert_eq!(seen(&both.at(0)), Ok(ConnectedBy::Wifi));
    let manager = Arc::clone(&both.test.manager);
    let (session, opens) = block_on(manager.for_copy(&FakePhone::id()));
    let session = session.unwrap();
    let copy = session.session().busy();

    both.cable.plug_in();
    for second in [1, 6, 60] {
        assert_eq!(seen(&both.at(second)), Ok(ConnectedBy::Wifi));
        // No other copy starts.
        assert!(block_on(manager.for_copy(&FakePhone::id())).0.is_none());
    }
    // Without the cable, it goes on over Wi-Fi.
    both.cable.unplug();
    both.at(61);
    assert!(block_on(manager.for_copy(&FakePhone::id())).0.is_some());
    both.cable.plug_in();
    both.at(62);

    drop(copy);
    // Even between two requests, what has begun isn't cut off.
    assert_eq!(seen(&both.at(65)), Ok(ConnectedBy::Wifi));
    let old = Arc::clone(session.session());
    drop(session);
    assert_eq!(seen(&both.at(70)), Ok(ConnectedBy::Cable));
    assert_eq!(both.connections(), (1, 0));
    let (new, now_opens) = block_on(manager.for_copy(&FakePhone::id()));
    assert!(new.is_some() && now_opens > opens);
    assert!(!old.is_open());
}

#[test]
fn pulling_the_cable_goes_on_over_wifi() {
    let mut both = Both::new(true);
    both.cable.plug_in();
    both.wifi.plug_in();
    let before = both.at(0);
    let manager = Arc::clone(&both.test.manager);
    let session = block_on(manager.for_copy(&FakePhone::id())).0.unwrap();
    let _copy = session.session().busy();
    both.cable.unplug();
    let after = both.at(1);
    assert_eq!(seen(&after), Ok(ConnectedBy::Wifi));
    assert!(after.connections > before.connections);
}

#[test]
fn an_absent_phone_says_why_and_is_not_asked() {
    let mut both = Both::new(true);
    for (error, status) in [
        (Error::Away, DeviceStatus::Away),
        (Error::Reconnecting, DeviceStatus::Reconnecting),
        (Error::NotPaired, DeviceStatus::NotPaired),
        (Error::NetworkBlocked, DeviceStatus::NetworkBlocked),
    ] {
        both.wifi.state().absent = Some(error.clone());
        both.test.checks += 1;
        let device = both.at(both.test.checks);
        assert_eq!(seen(&device), Err(status.clone()));
        // This answers "Try Again" at once.
        assert_eq!(device.checks, both.test.checks);
        let manager = &both.test.manager;
        assert_eq!(block_on(manager.devices()).unwrap()[0].status, status);
        assert_eq!(block_on(manager.discover()), Ok(Vec::new()));
        assert_eq!(block_on(manager.open(&FakePhone::id())).err(), Some(error));
    }
    assert_eq!(both.wifi.state().connects, 0);
}

#[test]
fn a_phone_that_shares_nothing_works_once_it_is_allowed() {
    let mut both = Both::new(true);
    both.wifi.plug_in();
    assert!(is_ready(&both.at(0).device.status));
    both.wifi.state().storages_error = Some(Error::NotAllowed);
    assert_eq!(seen(&both.at(5)), Err(DeviceStatus::NotAllowed));
    both.wifi.state().storages_error = None;
    let device = both.at(7);
    assert!(is_ready(&device.device.status));
    assert_eq!(device.connections, 1);
}

#[test]
fn a_phone_that_reconnects_at_once_gets_a_new_session() {
    let mut both = Both::new(true);
    both.wifi.plug_in();
    both.at(0);
    both.wifi.unplug();
    both.wifi.plug_in();
    let device = both.at(1);
    assert_eq!(
        (seen(&device), device.connections),
        (Ok(ConnectedBy::Wifi), 2)
    );
}

#[test]
fn an_ejected_phone_stays_closed_until_it_is_connected_again() {
    let mut both = Both::new(true);
    both.cable.plug_in();
    both.wifi.plug_in();
    both.at(0);
    // Some phones disappear for a moment when they are released.
    block_on(both.test.manager.close(&FakePhone::id()));
    both.cable.unplug();
    assert_eq!(seen(&both.at(1)), Err(DeviceStatus::Closed));
    both.cable.plug_in();
    assert_eq!(seen(&both.at(2)), Err(DeviceStatus::Closed));
    assert_eq!(seen(&both.at(40)), Err(DeviceStatus::Closed));
    assert_eq!(both.connections(), (0, 0));
    // Now it is really unplugged, and works over Wi-Fi.
    both.cable.unplug();
    both.at(41);
    both.at(45);
    assert_eq!(seen(&both.at(46)), Ok(ConnectedBy::Wifi));
    // Ejecting it there works too.
    block_on(both.test.manager.close(&FakePhone::id()));
    for second in [47, 80, 120] {
        assert_eq!(seen(&both.at(second)), Err(DeviceStatus::Closed));
    }
    both.wifi.unplug();
    both.at(121);
    both.at(125);
    both.wifi.plug_in();
    assert_eq!(seen(&both.at(126)), Ok(ConnectedBy::Wifi));
}

#[test]
fn a_look_for_cables_that_fails_does_not_touch_wifi() {
    let mut both = Both::new(false);
    both.cable.plug_in();
    both.wifi.plug_in();
    assert_eq!(both.test.at(0).len(), 2);
    let now = Duration::from_secs(1);
    let wifi = block_on(both.test.manager.locate());
    let wifi = wifi
        .devices
        .into_iter()
        .filter(|f| f.address.port().is_none());
    let error = Error::Discovery {
        detail: String::new(),
    };
    let mut look = Look {
        devices: wifi.collect(),
        failed: vec![(ConnectedBy::Cable, error.clone())],
        ..Look::default()
    };
    look.devices[0].absent = Some(Error::Reconnecting);
    both.test.watcher.update(now, look);
    let snapshot = both.test.watcher.snapshot().unwrap();
    assert_eq!(snapshot.error, Some(error));
    let seen: Vec<_> = snapshot.devices.iter().map(seen).collect();
    let expected = [Ok(ConnectedBy::Cable), Err(DeviceStatus::Reconnecting)];
    assert_eq!(seen, expected);
}

#[test]
fn a_copy_that_waited_for_the_cable_goes_on_if_it_is_pulled() {
    let mut both = Both::new(true);
    both.wifi.plug_in();
    both.at(0);
    let manager = Arc::clone(&both.test.manager);
    let copy = block_on(manager.for_copy(&FakePhone::id())).0.unwrap();
    both.cable.plug_in();
    both.at(1);
    let (none, opens) = block_on(manager.for_copy(&FakePhone::id()));
    assert!(none.is_none());
    both.cable.unplug();
    // The queue waits for a higher number than the one that it was told.
    assert!(both.at(2).connections > opens);
    assert!(block_on(manager.for_copy(&FakePhone::id())).0.is_some());
    assert!(copy.session().is_open());
}

#[test]
fn a_session_is_seen_while_the_device_is_being_opened() {
    let mut both = Both::new(true);
    both.wifi.plug_in();
    both.at(0);
    let manager = Arc::clone(&both.test.manager);
    let copy = block_on(manager.for_copy(&FakePhone::id())).0.unwrap();
    both.cable.plug_in();
    let id = FakePhone::id();
    let opening = manager.hold_opening(&id);
    let look = block_on(manager.locate());
    assert_eq!(look.devices[0].address.way(), ConnectedBy::Wifi);
    drop(copy);
    let look = block_on(manager.locate());
    assert_eq!(look.devices[0].address.way(), ConnectedBy::Cable);
    // The old one ends even now.
    both.test.watcher.update(Duration::from_secs(1), look);
    assert_eq!(both.wifi.state().connected, 0);
    drop(opening);
    assert_eq!(seen(&both.at(2)), Ok(ConnectedBy::Cable));
}

#[test]
fn a_running_copy_is_finished_before_two_phones_become_one() {
    for has_cable in [false, true] {
        let mut both = Both::new(false);
        both.wifi.plug_in();
        if has_cable {
            both.cable.plug_in();
        }
        both.test.at(0);
        let manager = Arc::clone(&both.test.manager);
        let copy = block_on(manager.for_copy(&Wireless::id())).0.unwrap();
        assert!(manager.treat_as_one(&Wireless::id(), &FakePhone::id()));
        for second in [1, 6, 60] {
            both.test.checks += 1;
            let devices = both.test.at(second);
            let old = devices.iter().find(|d| d.device.id == Wireless::id());
            assert_eq!(old.map(seen), Some(Ok(ConnectedBy::Wifi)));
            assert!(copy.session().is_open());
            assert!(
                block_on(manager.for_copy(&Wireless::id())).0.is_none(),
                "the next one uses the new ID"
            );
        }
        drop(copy);
        both.test.checks += 1;
        let device = both.at(61);
        assert_eq!(device.device.id, FakePhone::id());
        let way = if has_cable {
            ConnectedBy::Cable
        } else {
            ConnectedBy::Wifi
        };
        assert_eq!(seen(&device), Ok(way));
        let connections = (usize::from(has_cable), usize::from(!has_cable));
        assert_eq!(both.connections(), connections);
    }
}

#[test]
fn a_running_copy_is_finished_before_one_phone_becomes_two() {
    let mut both = Both::new(true);
    both.wifi.plug_in();
    both.at(0);
    let manager = Arc::clone(&both.test.manager);
    let copy = block_on(manager.for_copy(&FakePhone::id())).0.unwrap();
    manager.treat_as_two(&Wireless::id());
    both.test.checks += 1;
    let device = both.at(1);
    assert_eq!(device.device.id, FakePhone::id());
    assert_eq!(seen(&device), Ok(ConnectedBy::Wifi));
    assert!(copy.session().is_open());
    drop(copy);
    both.test.checks += 1;
    let device = both.at(2);
    assert_eq!(device.device.id, Wireless::id());
    assert_eq!(seen(&device), Ok(ConnectedBy::Wifi));
    assert_eq!(both.connections(), (0, 1));
}

#[test]
fn ejecting_during_a_copy_over_wifi_closes_the_cable_too() {
    let mut both = Both::new(true);
    both.wifi.plug_in();
    both.at(0);
    let manager = Arc::clone(&both.test.manager);
    let copy = block_on(manager.for_copy(&FakePhone::id())).0.unwrap();
    both.cable.plug_in();
    both.at(1);
    block_on(manager.close(&FakePhone::id()));
    drop(copy);
    for second in [2, 6, 40, 80] {
        assert_eq!(seen(&both.at(second)), Err(DeviceStatus::Closed));
    }
    assert_eq!(both.connections(), (0, 0));
    // Plugged in again, it can be used.
    both.cable.unplug();
    both.at(81);
    both.at(85);
    both.cable.plug_in();
    assert_eq!(seen(&both.at(86)), Ok(ConnectedBy::Cable));
}

#[test]
fn plugging_in_a_phone_that_was_ejected_over_wifi_opens_it() {
    let mut both = Both::new(true);
    both.wifi.plug_in();
    both.at(0);
    block_on(both.test.manager.close(&FakePhone::id()));
    assert_eq!(seen(&both.at(1)), Err(DeviceStatus::Closed));
    both.cable.plug_in();
    assert_eq!(seen(&both.at(2)), Ok(ConnectedBy::Cable));
}

#[test]
fn an_unwanted_phone_is_never_opened_in_another_way() {
    let mut both = Both::new(true);
    both.test.watcher.wants = Box::new(|_| false);
    both.wifi.plug_in();
    assert_eq!(seen(&both.at(0)), Err(DeviceStatus::Closed));
    both.cable.plug_in();
    for second in [1, 5, 40] {
        assert_eq!(seen(&both.at(second)), Err(DeviceStatus::Closed));
    }
    both.cable.unplug();
    for second in [41, 45, 80] {
        assert_eq!(seen(&both.at(second)), Err(DeviceStatus::Closed));
    }
    let connects = (both.cable.state().connects, both.wifi.state().connects);
    assert_eq!(connects, (0, 0));
}

#[test]
fn a_look_that_fails_does_not_count_as_unplugging() {
    let mut both = Both::new(true);
    both.cable.plug_in();
    both.at(0);
    let manager = Arc::clone(&both.test.manager);
    block_on(manager.close(&FakePhone::id()));
    // It disappears for a moment, and the look after that fails.
    both.test
        .watcher
        .update(Duration::from_secs(1), Look::default());
    let error = Error::Discovery {
        detail: String::new(),
    };
    let failed = Look {
        failed: vec![(ConnectedBy::Cable, error)],
        ..Look::default()
    };
    both.test.watcher.update(Duration::from_secs(10), failed);
    both.test.checks += 1;
    assert_eq!(seen(&both.at(11)), Err(DeviceStatus::Closed));
    assert_eq!(seen(&both.at(60)), Err(DeviceStatus::Closed));
}

#[test]
fn a_look_that_fails_does_not_begin_to_count_either() {
    let mut both = Both::new(true);
    both.cable.plug_in();
    both.at(0);
    block_on(both.test.manager.close(&FakePhone::id()));
    let error = Error::Discovery {
        detail: String::new(),
    };
    let failed = Look {
        failed: vec![(ConnectedBy::Cable, error)],
        ..Look::default()
    };
    both.test.watcher.update(Duration::from_secs(1), failed);
    // Missing for a moment only.
    both.cable.unplug();
    both.test.checks += 1;
    both.at(5);
    both.cable.plug_in();
    for second in [6, 10, 60] {
        assert_eq!(seen(&both.at(second)), Err(DeviceStatus::Closed));
    }
}

#[test]
fn a_phone_without_a_cable_is_back_as_soon_as_it_connects_again() {
    for seconds in [0, 1] {
        let mut both = Both::new(false);
        both.wifi.plug_in();
        both.at(0);
        // The person disconnects it on the Mac, and taps the Mac on the phone right after.
        let id = Wireless::id();
        block_on(both.test.manager.close(&id));
        both.wifi.unplug();
        both.test.manager.has_disconnected(&id);
        if seconds > 0 {
            let device = &both.test.at(seconds)[0];
            assert_ne!(device.device.status, DeviceStatus::Closed);
        }
        both.wifi.plug_in();
        assert_eq!(seen(&both.test.at(seconds + 2)[0]), Ok(ConnectedBy::Wifi));
    }
}

#[test]
fn a_cable_that_was_pulled_long_ago_does_not_undo_ejecting() {
    let mut both = Both::new(true);
    both.wifi.plug_in();
    both.at(0);
    let manager = Arc::clone(&both.test.manager);
    let copy = block_on(manager.for_copy(&FakePhone::id())).0.unwrap();
    // The copy keeps the connection over Wi-Fi all the time.
    both.cable.plug_in();
    both.at(1);
    both.cable.unplug();
    for second in [2, 10, 60] {
        assert_eq!(seen(&both.at(second)), Ok(ConnectedBy::Wifi));
    }
    drop(copy);
    block_on(manager.close(&FakePhone::id()));
    for second in [61, 65, 70, 120] {
        assert_eq!(seen(&both.at(second)), Err(DeviceStatus::Closed));
    }
}
