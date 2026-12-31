// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Phones over Wi-Fi, with a real encrypted connection on this computer.

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use ferry_core::Access;
use ferry_link::Devices;

use super::network::WifiPhone;
use super::*;

const FOLDER: &str = "cc.alwayscompile.ferrycommander-terminal";

/// A phone called "Pixel" that looks for its Mac as long as this exists.
struct Phone {
    app: Arc<WifiPhone>,
    macs: Devices,
    port: PathBuf,
    has_ended: Arc<AtomicBool>,
    looking: Option<JoinHandle<()>>,
}

impl Phone {
    /// Its files are the same ones that the phone with the cable has.
    fn new(setup: &Setup) -> Self {
        Self {
            app: Arc::new(WifiPhone::new(1, setup.phone.path())),
            macs: Devices::default(),
            port: setup.support.path().join("port"),
            has_ended: Arc::default(),
            looking: None,
        }
    }

    fn port(&self) -> u16 {
        let start = Instant::now();
        loop {
            if let Some(port) = port(&self.port) {
                return port;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "nobody listens");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Adds it with `freight pair`. Returns what the terminal has shown.
    fn pair(&self, setup: &Setup) -> String {
        let mut screen = screen(setup, |command| {
            command.args(["pair", "--address"]);
        });
        screen.wait_for("type this address");
        let port = self.port();
        let is_added = self.app.pair(port, "Pixel", &self.macs, |digits| {
            screen.wait_for(&format!("Does it show {digits}?"));
            screen.press("y\n");
        });
        assert!(is_added);
        screen.wait_for("Pixel was added.");
        end(screen, 0)
    }

    /// The app is open from now on.
    fn look(&mut self) {
        let (phone, macs) = (Arc::clone(&self.app), self.macs.clone());
        let (path, has_ended) = (self.port.clone(), Arc::clone(&self.has_ended));
        self.looking = Some(thread::spawn(move || {
            while !has_ended.load(Ordering::SeqCst) {
                if let Some(port) = port(&path) {
                    phone.dial(port, &macs);
                }
                thread::sleep(Duration::from_millis(20));
            }
        }));
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        self.has_ended.store(true, Ordering::SeqCst);
        if let Some(looking) = self.looking.take() {
            let _ = looking.join();
        }
    }
}

fn port(path: &Path) -> Option<u16> {
    fs::read_to_string(path).ok()?.parse().ok()
}

/// Waits for the end of a command, and returns everything that it has shown.
fn end(mut screen: Screen, code: i32) -> String {
    let status = screen.child.wait().unwrap();
    screen.other_end.write_all(b"the end").unwrap();
    screen.wait_for("the end");
    assert_eq!(status.code(), Some(code), "{:?}", screen.all);
    std::mem::take(&mut screen.all)
}

/// Without a phone on a cable.
fn wireless(setup: &Setup, args: &[&str]) -> Ran {
    let mut command = setup.command(args);
    Ran::new(command.env("FERRY_TEST_PHONES", "[]").output().unwrap())
}

#[test]
fn every_command_works_with_a_phone_that_was_added() {
    let setup = setup();
    write(&setup.phone("DCIM/a.jpg"), "photo");
    write(&setup.mac("notes.txt"), "notes");
    let mut phone = Phone::new(&setup);
    phone.pair(&setup);
    let folder = setup.support.path().join(FOLDER);
    for file in ["paired-phones.json", "wifi-key"] {
        let mode = fs::metadata(folder.join(file))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "{file}");
    }

    // Its app isn't open, so it isn't there.
    let away = wireless(&setup, &["devices", "--json"]).expect(3);
    let line = &away.lines()[0];
    assert_eq!(
        (&line["status"], &line["connection"]),
        (&json!("away"), &Value::Null)
    );
    assert_eq!(line["access"], Value::Null);
    assert!(
        away.err.contains("open Freight Commander on it"),
        "{away:?}"
    );

    phone.look();
    let ran = wireless(&setup, &["devices", "--json"]).expect(0);
    let line = &ran.lines()[0];
    assert_eq!(line["name"], "Pixel");
    assert_eq!(
        (&line["status"], &line["connection"]),
        (&json!("ready"), &json!("wifi"))
    );
    assert_eq!(line["access"], "all");
    let id = line["id"].as_str().unwrap();
    wireless(&setup, &["ls", &format!("{id}:/DCIM")]).expect(0);
    wireless(&setup, &["pull", "Pixel:/DCIM", "."]).expect(0);
    assert_eq!(fs::read(setup.mac("DCIM/a.jpg")).unwrap(), b"photo");
    wireless(&setup, &["push", "notes.txt", "Pixel:/DCIM"]).expect(0);
    assert_eq!(fs::read(setup.phone("DCIM/notes.txt")).unwrap(), b"notes");
    // Nothing listens any more.
    assert_eq!(port(&phone.port), None);

    // Only photos: reading works, and changing doesn't.
    phone.app.allow(Access::Photos);
    let ran = wireless(&setup, &["devices", "--json"]).expect(0);
    assert_eq!(ran.lines()[0]["access"], "photos");
    let ran = wireless(&setup, &["push", "notes.txt", "Pixel:/DCIM"]).expect(7);
    assert!(ran.err.contains("shares only photos"), "{ran:?}");
}

/// A phone with a cable never waits for Wi-Fi, and nothing listens then.
#[test]
fn a_cable_is_enough_for_a_command() {
    let setup = setup();
    write(&setup.phone("DCIM/a.jpg"), "photo");
    let phone = Phone::new(&setup);
    phone.pair(&setup);
    let folder = setup.support.path().join(FOLDER);
    // Another one may listen at the same time.
    let lock = fs::File::open(folder.join("wifi-lock")).unwrap();
    lock.lock().unwrap();
    setup.run(["ls", "Pixel:/DCIM"]).expect(0);
    fs::create_dir(setup.mac("to")).unwrap();
    setup.run(["import", "--to", "to"]).expect(0);
    // All are listed, with what is wrong.
    let ran = setup.run(["devices", "--json"]).expect(0);
    let mut found: Vec<_> = ran.lines();
    found.retain(|line| line["name"] == "Pixel");
    let status = |line: &Value| (line["status"].clone(), line["connection"].clone());
    let found: Vec<_> = found.iter().map(status).collect();
    assert_eq!(
        found,
        [
            (json!("ready"), json!("usb")),
            (json!("in_use"), Value::Null)
        ]
    );
    let ran = wireless(&setup, &["ls", "Pixel:/"]).expect(5);
    assert!(
        ran.err.contains("another freight is using Wi-Fi"),
        "{ran:?}"
    );
}

#[test]
fn a_phone_is_only_added_by_a_person_who_agrees() {
    let setup = setup();
    // A script can't agree.
    let ran = setup.run(["pair"]).expect(2);
    assert!(ran.err.contains("needs a terminal"), "{ran:?}");
    for answer in ["n\n", "\n", "\u{4}"] {
        let phone = Phone::new(&setup);
        let mut screen = screen(&setup, |command| {
            command.args(["pair", "--address"]);
        });
        screen.wait_for("type this address");
        // An answer from before the question doesn't count.
        screen.press("y\ny\n");
        let port = phone.port();
        let is_added = phone.app.pair(port, "Pixel", &phone.macs, |digits| {
            screen.wait_for(&format!("Does it show {digits}?"));
            screen.press(answer);
        });
        assert!(!is_added);
        let shown = end(screen, 6);
        assert!(shown.contains("wasn't added"), "{shown}");
        assert!(
            !setup
                .support
                .path()
                .join(FOLDER)
                .join("paired-phones.json")
                .exists()
        );
    }
}

#[test]
fn the_code_is_black_on_white_and_only_shown_if_all_of_it_fits() {
    let setup = setup();
    for (rows, has_code) in [(24, true), (15, false)] {
        let mut screen = screen(&setup, |command| {
            command.arg("pair");
        });
        // It asks for the size at the start, so this is set as early as possible.
        drop(screen.child.kill());
        screen.child.wait().unwrap();
        let size = rustix::termios::Winsize {
            ws_row: rows,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        rustix::termios::tcsetwinsize(&screen.other_end, size).unwrap();
        let mut command = setup.command(["pair"]);
        let end = || screen.other_end.try_clone().unwrap();
        command.stdin(end()).stdout(end()).stderr(end());
        screen.child = command.spawn().unwrap();
        screen.all.clear();
        screen.wait_for("It works for 2 minutes.");
        assert_eq!(screen.all.contains("\u{1b}[38;5;16;48;5;231m"), has_code);
        assert_eq!(screen.all.contains("Scan this code"), has_code);
    }
}

/// SAME-1 to SAME-6
#[test]
fn an_import_never_guesses_whether_it_is_the_same_phone() {
    let setup = setup();
    photo(&setup.phone("DCIM/a.jpg"), "one", 1);
    let to = |name: &str| {
        fs::create_dir(setup.mac(name)).unwrap();
        name.to_owned()
    };
    setup.run(["import", "--to", &to("cable")]).expect(0);
    let mut phone = Phone::new(&setup);
    phone.pair(&setup);
    phone.look();
    let import =
        |to: &str, more: &[&str]| wireless(&setup, &[&["import", "--to", to], more].concat());

    // A script is told what to do, and nothing is copied.
    let target = to("script");
    let ran = import(&target, &[]).expect(2);
    assert!(ran.err.contains("--same-phone yes"), "{ran:?}");
    assert_eq!(names(&setup.mac(&target)), [""; 0]);
    // A dry run changes nothing, so it doesn't need to know.
    let ran = import(&target, &["--dry-run", "--json"]).expect(0);
    assert_eq!(ran.lines().last().unwrap()["copied"], 1);
    assert!(ran.err.contains("it isn't known whether"), "{ran:?}");
    import(&target, &["--dry-run", "--same-phone", "yes"]).expect(2);
    // It is the same, so there is nothing new. The same command can run again.
    for _ in 0..2 {
        let ran = import(&target, &["--same-phone", "yes"]).expect(0);
        assert!(ran.err.contains("Nothing new"), "{ran:?}");
    }
    let ran = import(&target, &[]).expect(0);
    assert!(ran.err.contains("Nothing new"), "{ran:?}");
    // Both are one phone now.
    let ran = setup.run(["devices", "--json"]).expect(0);
    let lines = ran.lines();
    assert_eq!(
        lines.iter().filter(|line| line["name"] == "Pixel").count(),
        1
    );
    // The answer can be taken back.
    import(&target, &["--same-phone", "no"]).expect(0);
    assert_eq!(names(&setup.mac(&target)), ["a.jpg"]);
}

#[test]
fn a_person_is_asked_whether_it_is_the_same_phone() {
    let setup = setup();
    photo(&setup.phone("DCIM/a.jpg"), "one", 1);
    fs::create_dir(setup.mac("to")).unwrap();
    setup.run(["import", "--to", "to"]).expect(0);
    let mut phone = Phone::new(&setup);
    phone.pair(&setup);
    phone.look();
    for (answer, said, copies) in [
        // Not sure: it goes on, and the question comes back.
        ("\n", "can be offered again", 2),
        ("what?\ny\n", "Nothing new", 2),
    ] {
        let mut screen = screen(&setup, |command| {
            command
                .args(["import", "--to", "to"])
                .env("FERRY_TEST_PHONES", "[]");
        });
        screen.wait_for("the same phone?");
        screen.wait_for("not sure:");
        screen.press(answer);
        screen.wait_for(said);
        end(screen, 0);
        assert_eq!(names(&setup.mac("to")).len(), copies);
        // Its photo is remembered as one over Wi-Fi now, so another one is needed to ask again.
        photo(&setup.phone("DCIM/b.jpg"), "two", 2);
        setup.run(["import", "--to", "to"]);
        fs::remove_file(setup.mac("to/b.jpg")).unwrap_or_default();
    }
}

#[test]
fn a_phone_is_added_used_and_removed_in_the_full_screen_interface() {
    let setup = setup();
    write(&setup.phone("DCIM/photo.jpg"), "photo");
    let mut phone = Phone::new(&setup);
    let mut screen = screen(&setup, |command| {
        command.env("FERRY_TEST_PHONES", "[]");
    });
    screen.wait_for("No phone is connected");
    screen.press("w");
    screen.wait_for("Scan this code");
    screen.press("c");
    screen.wait_for("Type this address");
    let is_added = phone
        .app
        .pair(phone.port(), "Pixel", &phone.macs, |digits| {
            screen.wait_for(&digits);
            // A key right after it has come up doesn't count.
            thread::sleep(Duration::from_secs(1));
            screen.press("y");
        });
    assert!(is_added);
    screen.wait_for("Pixel was added.");
    phone.look();
    screen.wait_for("Pixel is ready.");
    screen.press("\r");
    screen.press("w");
    screen.wait_for("[a] add a phone");
    screen.press("\r");
    screen.wait_for("DCIM/");
    screen.press("w");
    screen.press("x");
    screen.wait_for("can't connect to this Mac");
    screen.press("y");
    screen.wait_for("Pixel was removed.");
    screen.press("q");
    assert_eq!(screen.finish(0), "");
    let list = setup.support.path().join(FOLDER).join("paired-phones.json");
    let list: Value = serde_json::from_slice(&fs::read(list).unwrap()).unwrap();
    assert_eq!(list["phones"], json!([]));
}

#[test]
fn a_list_that_cannot_be_used_is_not_taken_for_an_empty_one() {
    let setup = setup();
    write(&setup.phone("DCIM/a.jpg"), "photo");
    let folder = setup.support.path().join(FOLDER);
    fs::create_dir_all(&folder).unwrap();
    let list = folder.join("paired-phones.json");
    fs::write(&list, "{").unwrap();
    fs::set_permissions(&list, fs::Permissions::from_mode(0o600)).unwrap();
    for args in [&["ls", "Pixel:/"][..], &["ls", "Pixel:/", "--wait"]] {
        let ran = wireless(&setup, args).expect(1);
        assert!(ran.err.contains("is damaged"), "{ran:?}");
    }
    let ran = wireless(&setup, &["devices"]);
    assert!(ran.err.contains("is damaged"), "{ran:?}");
    // It doesn't matter for a phone with a cable.
    let ran = setup.run(["ls", "Pixel:/"]).expect(0);
    assert!(!ran.err.contains("is damaged"), "{ran:?}");
}

#[test]
fn waiting_for_any_phone_goes_on_once_another_freight_has_ended() {
    let setup = setup();
    let mut phone = Phone::new(&setup);
    phone.pair(&setup);
    phone.look();
    let folder = setup.support.path().join(FOLDER);
    let lock = fs::File::open(folder.join("wifi-lock")).unwrap();
    lock.lock().unwrap();
    let other = thread::spawn(move || {
        thread::sleep(Duration::from_secs(1));
        drop(lock);
    });
    let ran = wireless(&setup, &["devices", "--wait", "--json"]).expect(0);
    assert_eq!(ran.lines()[0]["status"], "ready");
    other.join().unwrap();
}
