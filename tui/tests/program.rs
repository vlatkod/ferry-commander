// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Runs `freight pull`, `push` and `import` as a script does: as a program of its own, with
//! virtual phones, real signals and real pipes.

#![expect(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a test may panic, also in its helpers"
)]

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Output, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value, json};
use tempfile::TempDir;

/// The example with the same name. Run all tests of this package, not only this file with
/// `--test program`: that would use the example as it was built before.
fn program() -> PathBuf {
    let this = std::env::current_exe().unwrap();
    let mut places = this
        .ancestors()
        .map(|folder| folder.join("examples/ferry-with-virtual-phone"));
    places
        .find(|path| path.is_file())
        .expect("run `cargo test -p ferry-cli`, which also builds the examples")
}

#[test]
fn a_program_built_for_tests_refuses_to_look_at_usb() {
    // The real program, but asked for something that needs no phone, in case it doesn't refuse.
    let mut ferry = Command::new(env!("CARGO_BIN_EXE_freight"));
    let output = ferry.arg("--version").output().unwrap();
    assert_eq!(output.status.code(), Some(101));
    let err = String::from_utf8(output.stderr).unwrap();
    assert!(err.contains("this build is for tests"), "{err}");
}

/// A phone called "Pixel" and a folder on the Mac, both empty.
struct Setup {
    phone: TempDir,
    card: TempDir,
    mac: TempDir,
    /// Instead of "Application Support" of whoever runs the tests, for the import history.
    support: TempDir,
    capacity: u64,
    can_rename: bool,
    has_twin: bool,
    /// Files that the phone can't describe, as paths on the storage.
    undescribable: &'static [&'static str],
    /// A second phone, called "Tablet".
    tablet: Option<TempDir>,
    /// "Pixel" is only connected after a line on the standard input.
    is_late: bool,
}

const MIB: u64 = 1024 * 1024;

fn setup() -> Setup {
    let [phone, card, mac, support] = [(); 4].map(|()| tempfile::tempdir().unwrap());
    Setup {
        phone,
        card,
        mac,
        support,
        capacity: 1024 * MIB,
        can_rename: true,
        has_twin: false,
        undescribable: &[],
        tablet: None,
        is_late: false,
    }
}

impl Setup {
    fn phone(&self, name: &str) -> PathBuf {
        self.phone.path().join(name)
    }

    fn mac(&self, name: &str) -> PathBuf {
        self.mac.path().join(name)
    }

    /// Runs in the folder on the Mac.
    fn command<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>) -> Command {
        let phone = |serial: &str| {
            json!({
                "name": "Pixel",
                "serial": serial,
                "can_rename": self.can_rename,
                "undescribable": self.undescribable,
                "late": self.is_late,
                "storages": [
                    { "name": "Internal", "folder": self.phone.path(), "capacity": self.capacity },
                    { "name": "SD card", "folder": self.card.path(), "capacity": self.capacity },
                ],
            })
        };
        let mut phones = vec![phone("one")];
        if self.has_twin {
            phones.push(phone("two"));
        }
        if let Some(folder) = &self.tablet {
            phones.push(json!({
                "name": "Tablet",
                "serial": "tablet",
                "can_rename": true,
                "storages": [{ "name": "Internal", "folder": folder.path(), "capacity": MIB }],
            }));
        }
        let mut command = Command::new(program());
        command
            .args(args)
            .current_dir(self.mac.path())
            .env("FERRY_TEST_PHONES", Value::from(phones).to_string())
            .env("FERRY_TEST_SUPPORT", self.support.path())
            // Nothing of the user's, even if the program looked for it.
            .env("HOME", self.support.path())
            .env("TERM", "xterm")
            .stdin(Stdio::null());
        command
    }

    fn run<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>) -> Ran {
        Ran::new(self.command(args).output().unwrap())
    }

    /// Starts a copy, which stops in the middle of the first file.
    fn hold(&self, args: &[&str]) -> Held {
        let mut command = self.command(args);
        command
            .env("FERRY_TEST_HOLD", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let mut held = Held {
            err: BufReader::new(child.stderr.take().unwrap()),
            child,
        };
        held.wait_for("holding");
        held
    }
}

#[derive(Debug)]
struct Ran {
    code: Option<i32>,
    out: String,
    err: String,
}

impl Ran {
    fn new(output: Output) -> Self {
        let ran = Self {
            code: output.status.code(),
            out: String::from_utf8(output.stdout).unwrap(),
            err: String::from_utf8(output.stderr).unwrap(),
        };
        // True for everything that these tests run.
        for text in [&ran.out, &ran.err] {
            let raw = text.chars().find(|c| c.is_control() && *c != '\n');
            assert_eq!(raw, None, "{ran:?}");
        }
        ran
    }

    /// Fails with everything that was said.
    fn expect(self, code: i32) -> Self {
        assert_eq!(self.code, Some(code), "{self:#?}");
        self
    }

    fn lines(&self) -> Vec<Value> {
        let lines = self.out.lines();
        lines
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

/// A program that is in the middle of a file.
struct Held {
    child: Child,
    err: BufReader<ChildStderr>,
}

impl Held {
    fn wait_for(&mut self, text: &str) {
        let mut all = String::new();
        while !all.contains(text) {
            let more = self.err.read_line(&mut all).unwrap();
            assert_ne!(more, 0, "ended without “{text}”: {all}");
        }
    }

    fn say(&mut self, text: &str) {
        let input = self.child.stdin.as_mut().unwrap();
        writeln!(input, "{text}").unwrap();
    }

    fn press_control_c(&self) {
        kill_process(Pid::from_child(&self.child), Signal::INT).unwrap();
    }

    fn finish(mut self) -> Ran {
        drop(self.child.stdin.take());
        let mut err = String::new();
        self.err.read_to_string(&mut err).unwrap();
        let mut output = self.child.wait_with_output().unwrap();
        output.stderr = err.into_bytes();
        Ran::new(output)
    }
}

fn write(path: &Path, contents: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

/// Large enough to be stopped in the middle.
fn video() -> &'static [u8] {
    static VIDEO: LazyLock<Vec<u8>> =
        LazyLock::new(|| (0..1_500_000_u32).flat_map(u32::to_le_bytes).collect());
    &VIDEO
}

/// Everything about the files in a folder that a copy could change.
fn tree(folder: &Path) -> BTreeMap<PathBuf, (u32, i64, i64, Vec<u8>)> {
    let mut found = BTreeMap::new();
    let mut waiting = vec![folder.to_owned()];
    while let Some(path) = waiting.pop() {
        let metadata = fs::symlink_metadata(&path).unwrap();
        let mut contents = Vec::new();
        if metadata.is_dir() {
            waiting.extend(
                fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        } else if metadata.is_file() {
            contents = fs::read(&path).unwrap();
        }
        let state = (
            metadata.mode(),
            metadata.mtime(),
            metadata.mtime_nsec(),
            contents,
        );
        found.insert(path, state);
    }
    found
}

fn names(folder: &Path) -> Vec<String> {
    let names = fs::read_dir(folder).unwrap();
    let names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.collect();
    names.sort();
    names
}

fn partials(folder: &Path) -> usize {
    let names = names(folder);
    names.iter().filter(|name| name.contains(".ferry-")).count()
}

#[test]
fn pull_copies_a_folder_and_says_so_for_each_file() {
    let setup = setup();
    write(&setup.phone("DCIM/Trip/one.jpg"), "one");
    write(&setup.phone("DCIM/two words.jpg"), "two");
    let before = tree(setup.phone.path());

    let ran = setup.run(["pull", "Pixel:/DCIM/", "."]).expect(0);
    let mut lines: Vec<_> = ran.out.lines().collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        [
            "copied  /DCIM/Trip/one.jpg -> ./DCIM/Trip/one.jpg",
            "copied  /DCIM/two words.jpg -> ./DCIM/two words.jpg",
        ]
    );
    assert_eq!(ran.err, "2 copied (6B).\n");
    assert_eq!(fs::read(setup.mac("DCIM/Trip/one.jpg")).unwrap(), b"one");
    assert_eq!(tree(setup.phone.path()), before);

    let ran = setup.run(["pull", "Pixel:/DCIM", "."]).expect(0);
    assert!(ran.out.lines().all(|line| line.starts_with("skipped  ")));
    assert_eq!(
        ran.err,
        "0 copied (0B), 2 skipped because the name is taken.\n"
    );
}

#[test]
fn push_copies_files_and_folders_and_leaves_links_out() {
    let setup = setup();
    fs::create_dir(setup.phone("Music")).unwrap();
    write(&setup.mac("Album/one.mp3"), "one");
    write(&setup.mac("Album/.DS_Store"), "mac");
    write(&setup.mac("two.mp3"), "two");
    symlink("/etc/hosts", setup.mac("Album/link")).unwrap();
    let before = tree(setup.mac.path());

    let args = ["push", "Album/", "./two.mp3", "Pixel:/Music"];
    let ran = setup.run(args).expect(0);
    assert_eq!(
        ran.out,
        "left out  Album/link: it is a link, and links aren't followed\n\
         copied  Album/one.mp3 -> /Music/Album/one.mp3\n\
         copied  ./two.mp3 -> /Music/two.mp3\n"
    );
    assert_eq!(ran.err, "2 copied (6B), 1 left out.\n");
    assert_eq!(names(&setup.phone("Music/Album")), ["one.mp3"]);
    assert_eq!(tree(setup.mac.path()), before);

    // But a link that was asked for is missing afterwards.
    let ran = setup.run(["push", "Album/link", "Pixel:/Music"]).expect(1);
    assert!(ran.err.contains("Album/link: it is a link"), "{ran:?}");
}

#[test]
fn json_has_the_documented_fields_and_exact_names() {
    let setup = setup();
    let name = "-a\u{1b}[2J\n\u{202e}\"\\ 写真.jpg";
    write(&setup.phone(&format!("Down\u{7}load/{name}")), "new");
    write(&setup.phone("Down\u{7}load/b.jpg"), "new");
    write(&setup.mac("Down\u{7}load/b.jpg"), "old");

    let source = "Pixel:/Down\u{7}load";
    let text = setup.run(["pull", "--dry-run", source, "."]).expect(0);
    assert!(
        text.out.contains("-a␛[2J␊\u{fffd}\"\\ 写真.jpg"),
        "{text:?}"
    );

    let ran = setup.run(["pull", "--json", source, "."]).expect(0);
    let mut lines = ran.lines();
    let summary = lines.pop().unwrap();
    lines.sort_by_key(|line| line["name"].to_string());
    assert_eq!(
        lines,
        [
            json!({
                "name": name, "type": "file", "bytes": 3, "result": "copied",
                "source": format!("/Down\u{7}load/{name}"),
                "target": format!("./Down\u{7}load/{name}"),
                "reason": null, "message": null,
            }),
            json!({
                "name": "b.jpg", "type": "file", "bytes": null, "result": "skipped",
                "source": "/Down\u{7}load/b.jpg",
                "target": "./Down\u{7}load/b.jpg",
                "reason": "name_taken", "message": "the name is taken",
            }),
        ]
    );
    assert_eq!(
        summary,
        json!({
            "type": "summary", "dry_run": false, "copied": 1, "skipped": 1, "left_out": 0,
            "failed": 0, "bytes": 3, "needed": null, "free": null,
        })
    );
    // The same words as for `ls`, and nothing else in between.
    assert_eq!(ran.err, "");
    let listed = setup.run(["ls", "--json", source]).expect(0).lines();
    let listed = listed.iter().find(|line| line["name"] == name).unwrap();
    for field in ["name", "type", "bytes"] {
        assert_eq!(listed[field], lines[0][field]);
    }
}

#[test]
fn error_messages_have_no_terminal_commands_either() {
    let setup = setup();
    let bad = "\u{1b}]0;x\u{7}\u{9b}2J";
    write(&setup.phone("a"), "a");
    // `Ran` checks the output.
    for (args, code) in [
        (vec!["pull", bad], 2),
        (vec!["pull", "Pixel:/a", ".", &format!("--{bad}")], 2),
        (vec!["pull", "Pixel:/a", ".", "--on-conflict", bad], 2),
        (vec!["pull", bad, "."], 2),
        (vec!["pull", &format!("{bad}:/a"), "."], 3),
        (vec!["pull", &format!("Pixel/{bad}:/a"), "."], 1),
        (vec!["pull", &format!("Pixel:/{bad}"), "."], 1),
        (vec!["pull", "Pixel:/a", bad], 1),
        (vec!["push", bad, "Pixel:/"], 1),
        (vec!["push", "/etc/hosts", &format!("Pixel:/{bad}")], 1),
    ] {
        setup.run(args).expect(code);
    }
}

#[test]
fn a_taken_name_is_only_replaced_if_asked_to() {
    for (choice, copied, a) in [
        ("skip", 0, "old"),
        ("keep-both", 1, "old"),
        ("replace", 1, "new"),
    ] {
        let setup = setup();
        write(&setup.phone("P/a.txt"), "new");
        write(&setup.mac("P/a.txt"), "old");
        fs::create_dir_all(setup.mac("Q")).unwrap();
        write(&setup.mac("Q/a.txt"), "new");
        write(&setup.phone("Q/a.txt"), "old");
        for (args, target) in [
            (["pull", "Pixel:/P/a.txt", "P"], setup.mac("P")),
            (["push", "Q/a.txt", "Pixel:/Q"], setup.phone("Q")),
        ] {
            let mut args = args.to_vec();
            if choice != "skip" {
                args.extend(["--on-conflict", choice]);
            }
            let ran = setup.run(args).expect(0);
            assert!(ran.err.starts_with(&format!("{copied} copied")), "{ran:?}");
            assert_eq!(fs::read_to_string(target.join("a.txt")).unwrap(), a);
            let count = if choice == "keep-both" { 2 } else { 1 };
            assert_eq!(names(&target).len(), count);
        }
    }
}

#[test]
fn sources_with_equal_names_are_refused_before_anything_is_copied() {
    let setup = setup();
    write(&setup.phone("A/x.jpg"), "a");
    write(&setup.phone("B/X.jpg"), "b");
    write(&setup.mac("A/x.jpg"), "a");
    write(&setup.mac("B/X.jpg"), "b");
    fs::create_dir(setup.mac("to")).unwrap();
    fs::create_dir(setup.phone("to")).unwrap();
    let pull = ["pull", "Pixel:/A/x.jpg", "Pixel:/B/X.jpg", "to"];
    let push = ["push", "A/x.jpg", "B/X.jpg", "Pixel:/to"];
    for (args, target) in [(pull, setup.mac("to")), (push, setup.phone("to"))] {
        for choice in ["skip", "replace"] {
            let ran = setup.run([&args[..], &["--on-conflict", choice]].concat());
            assert!(ran.expect(2).err.contains("called “X.jpg”"));
            assert_eq!(names(&target), [""; 0]);
        }
        setup
            .run([&args[..], &["--on-conflict", "keep-both"]].concat())
            .expect(0);
        assert_eq!(names(&target).len(), 2);
    }
    // The contents of the storage could have the name of the other source.
    let args = ["pull", "Pixel:/", "Pixel:/A/x.jpg", "to"];
    assert!(setup.run(args).expect(2).err.contains("whole storage"));
}

#[test]
fn a_dry_run_changes_nothing_and_foretells_the_problems() {
    let setup = setup();
    write(&setup.phone("P/new.txt"), "new");
    write(&setup.phone("P/taken.txt"), "new");
    write(&setup.mac("P/taken.txt"), "old");
    write(&setup.mac("Q/a:b.txt"), "new");
    write(&setup.mac("Q/new.txt"), "new");
    let before = || (tree(setup.phone.path()), tree(setup.mac.path()));
    let state = before();

    let ran = setup
        .run(["pull", "--dry-run", "--json", "Pixel:/P", "."])
        .expect(0);
    let results = |ran: &Ran| {
        let lines = ran.lines().into_iter();
        let lines = lines.map(|line| (line["name"].to_string(), line["result"].to_string()));
        lines.collect::<BTreeMap<_, _>>()
    };
    let expected = |lines: &[(&str, &str)]| {
        let quoted = |text: &str| Value::from(text).to_string();
        let lines = lines.iter().map(|(a, b)| (quoted(a), quoted(b)));
        let summary = ("null".to_owned(), "null".to_owned());
        lines.chain([summary]).collect::<BTreeMap<_, _>>()
    };
    let files = [("new.txt", "would_copy"), ("taken.txt", "would_skip")];
    assert_eq!(results(&ran), expected(&files));
    let summary = ran.lines().pop().unwrap();
    assert_eq!(
        (&summary["dry_run"], &summary["needed"]),
        (&json!(true), &json!(3))
    );
    assert!(summary["free"].as_u64().unwrap() > 0);

    let choice = "--on-conflict=replace";
    let ran = setup
        .run(["pull", "--dry-run", choice, "Pixel:/P", "."])
        .expect(0);
    assert!(
        ran.out
            .contains("would replace  /P/taken.txt -> ./P/taken.txt\n")
    );

    let ran = setup
        .run(["push", "--dry-run", "--json", "Q", "gone", "Pixel:/"])
        .expect(1);
    let files = [
        ("a:b.txt", "would_fail"),
        ("new.txt", "would_copy"),
        ("gone", "would_fail"),
    ];
    assert_eq!(results(&ran), expected(&files));
    assert_eq!(before(), state);
}

#[test]
fn too_little_space_is_noticed_before_anything_is_copied() {
    let setup = Setup {
        capacity: 1000,
        ..setup()
    };
    write(&setup.mac("a"), [0; 600]);
    write(&setup.mac("b"), [0; 600]);
    for extra in [&[][..], &["--dry-run"]] {
        let args = [&["push", "a", "b", "Pixel:/"][..], extra].concat();
        let ran = setup.run(args).expect(1);
        assert!(
            ran.err.contains("not enough space: 1.2K needed, 1.0K free"),
            "{ran:?}"
        );
        assert_eq!(names(setup.phone.path()), [""; 0]);
    }
    let ran = setup.run(["push", "--json", "a", "Pixel:/"]).expect(0);
    assert_eq!(ran.lines().len(), 2);
    let ran = setup.run(["push", "--json", "b", "Pixel:/"]).expect(1);
    assert_eq!(ran.lines()[0]["reason"], "not_enough_space");
}

/// The video on its way, in both directions: the arguments, the original and the copy.
fn on_the_way(setup: &Setup) -> [(&'static [&'static str], PathBuf, PathBuf); 2] {
    write(&setup.phone("Movies/pull.mp4"), video());
    write(&setup.mac("push.mp4"), video());
    fs::create_dir_all(setup.mac("to")).unwrap();
    [
        (
            &["pull", "Pixel:/Movies", "to"],
            setup.phone("Movies/pull.mp4"),
            setup.mac("to/Movies/pull.mp4"),
        ),
        (
            &["push", "push.mp4", "Pixel:/Movies"],
            setup.mac("push.mp4"),
            setup.phone("Movies/push.mp4"),
        ),
    ]
}

#[test]
fn control_c_ends_a_copy_safely_and_the_same_command_continues() {
    let setup = setup();
    for (args, original, copy) in on_the_way(&setup) {
        let mut held = setup.hold(args);
        held.press_control_c();
        held.wait_for("Press Control-C again");
        held.say("go");
        let ran = held.finish().expect(130);
        assert!(
            ran.err.contains("Stopped. Run the same command again"),
            "{ran:?}"
        );
        assert!(!copy.exists());
        assert_eq!(fs::read(&original).unwrap(), video());
        // On the Mac it can be continued. On the phone it would only be in the way.
        let left = usize::from(args[0] == "pull");
        assert_eq!(partials(copy.parent().unwrap()), left);

        setup.run(args).expect(0);
        assert_eq!(fs::read(&copy).unwrap(), video());
        assert_eq!(partials(copy.parent().unwrap()), 0);
    }
}

#[test]
fn a_second_control_c_leaves_at_once() {
    let setup = setup();
    for (args, original, copy) in on_the_way(&setup) {
        let mut held = setup.hold(args);
        held.press_control_c();
        held.wait_for("Press Control-C again");
        // The copy is still held, so nothing else could end the program.
        held.press_control_c();
        held.wait_for("photo.ferry-old.jpg");
        assert_eq!(held.child.wait().unwrap().code(), Some(130));
        assert!(!copy.exists());
        assert_eq!(fs::read(&original).unwrap(), video());
        setup.run(args).expect(0);
        assert_eq!(fs::read(&copy).unwrap(), video());
    }
}

#[test]
fn control_c_works_even_if_nobody_reads_the_messages() {
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};

    let setup = setup();
    write(&setup.phone("a.mp4"), video());
    let (messages, mut other_end) = std::io::pipe().unwrap();
    let mut command = setup.command(["pull", "Pixel:/a.mp4", "."]);
    command
        .env("FERRY_TEST_HOLD", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(other_end.try_clone().unwrap());
    let mut child = command.spawn().unwrap();
    let mut messages = BufReader::new(messages);
    messages.read_line(&mut String::new()).unwrap();

    // The program is held now. From here on, everything that it writes has to wait.
    let flags = fcntl_getfl(&other_end).unwrap();
    fcntl_setfl(&other_end, flags | OFlags::NONBLOCK).unwrap();
    for size in [1024, 1] {
        while other_end.write(&vec![b'x'; size]).is_ok() {}
    }
    fcntl_setfl(&other_end, flags).unwrap();

    let start = Instant::now();
    let code = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code();
        }
        if start.elapsed() > Duration::from_secs(30) {
            child.kill().unwrap();
            child.wait().unwrap();
            break None;
        }
        // Again and again, because two that come together can count as one.
        kill_process(Pid::from_child(&child), Signal::INT).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(code, Some(130));
    assert!(!setup.mac("a.mp4").exists());
}

#[test]
fn a_dry_run_notices_that_two_sources_want_the_same_name() {
    if !cfg!(target_vendor = "apple") {
        // It expects a usual Mac disk. CI also runs on Linux, where "x.jpg" and "X.JPG" differ.
        return;
    }
    let setup = setup();
    let files = [
        "A/x.jpg", "B/X.JPG", "A/Trip/1", "B/Trip/1", "B/Trip/2", "C/Trip",
    ];
    for file in files {
        write(&setup.phone(file), file);
        write(&setup.mac(file), file);
    }
    for folder in [setup.mac("to"), setup.phone("to")] {
        fs::create_dir(folder).unwrap();
    }
    let sources = ["A/x.jpg", "B/X.JPG", "A/Trip", "B/Trip", "C/Trip"];
    let on_phone = sources.map(|source| format!("Pixel:/{source}"));
    let options = ["--json", "--on-conflict", "keep-both"];
    let pull = [
        &["pull"],
        &on_phone.each_ref().map(String::as_str)[..],
        &["to"],
    ]
    .concat();
    let push = [&["push"], &sources[..], &["Pixel:/to"]].concat();
    for (args, target) in [(pull, "to"), (push, "/to")] {
        let args = [&args[..], &options].concat();
        // The originals and the results, in the same words for both.
        let results = |ran: &Ran| {
            let mut results: Vec<_> = ran
                .lines()
                .into_iter()
                .map(|line| {
                    let result = line["result"].as_str().unwrap_or("summary").to_owned();
                    let name = line["target"].as_str().map(|path| path.replace(target, ""));
                    let is_numbered = name.as_ref().is_some_and(|name| name.contains(" 2"));
                    match result.as_str() {
                        "would_copy" => ("copied".to_owned(), line["source"].clone(), name),
                        "would_keep_both" => ("numbered".to_owned(), line["source"].clone(), name),
                        "copied" if is_numbered => {
                            ("numbered".to_owned(), line["source"].clone(), None)
                        }
                        _ => (result, line["source"].clone(), name),
                    }
                })
                .collect();
            results.sort_by_key(|(_, source, _)| source.to_string());
            results
        };
        let foretold = setup.run([&args[..], &["--dry-run"]].concat()).expect(0);
        let copied = setup.run(&args).expect(0);
        assert_eq!(results(&foretold), results(&copied));
        assert_eq!(foretold.out.matches(r#""would_keep_both""#).count(), 3);
        assert_eq!(foretold.out.matches(r#""target":null"#).count(), 3);
    }
}

#[test]
fn there_can_be_more_sources_than_open_files() {
    let setup = setup();
    let names: Vec<_> = (0..300).map(|number| format!("{number}.jpg")).collect();
    for name in &names {
        write(&setup.mac(name), "");
    }
    let args = names.iter().map(String::as_str);
    let args: Vec<_> = ["push", "--dry-run"]
        .into_iter()
        .chain(args)
        .chain(["Pixel:/"])
        .collect();
    let command = setup.command(args);
    // As many open files as in a new terminal window, or fewer.
    let mut limited = Command::new("/bin/sh");
    limited
        .args(["-c", r#"ulimit -n 100 && exec "$0" "$@""#])
        .arg(command.get_program())
        .args(command.get_args())
        .current_dir(setup.mac.path())
        .stdin(Stdio::null());
    for (name, value) in command.get_envs() {
        limited.env(name, value.unwrap());
    }
    let ran = Ran::new(limited.output().unwrap()).expect(0);
    assert!(ran.err.contains(" 300 to copy (0B)."), "{}", ran.err);
}

#[test]
fn unplugging_ends_a_copy_with_code_3_and_loses_nothing() {
    let setup = setup();
    for (args, original, copy) in on_the_way(&setup) {
        for choice in ["skip", "replace"] {
            let _ = fs::remove_file(&copy);
            if choice == "replace" {
                write(&copy, "old");
            }
            let args = [args, &["--on-conflict", choice]].concat();
            let mut held = setup.hold(&args);
            held.say("unplug");
            held.say("go");
            let ran = held.finish().expect(3);
            assert!(ran.err.contains("Pixel was disconnected"), "{ran:?}");
            assert!(ran.err.contains("Run the same command again"), "{ran:?}");
            match choice {
                "replace" => assert_eq!(fs::read(&copy).unwrap(), b"old"),
                _ => assert!(!copy.exists()),
            }
            assert_eq!(fs::read(&original).unwrap(), video());

            setup.run(&args).expect(0);
            assert_eq!(fs::read(&copy).unwrap(), video());
        }
    }
}

#[test]
fn after_unplugging_every_source_still_has_a_result() {
    let setup = setup();
    write(&setup.phone("a.mp4"), video());
    write(&setup.phone("b.mp4"), "b");
    let mut held = setup.hold(&["pull", "--json", "Pixel:/a.mp4", "Pixel:/b.mp4", "."]);
    held.say("unplug");
    held.say("go");
    let lines = held.finish().expect(3).lines();
    let results: Vec<_> = lines
        .iter()
        .map(|line| (line["source"].as_str(), line["reason"].as_str()))
        .collect();
    assert_eq!(
        results,
        [
            (Some("/a.mp4"), Some("disconnected")),
            (Some("/b.mp4"), Some("disconnected")),
            (None, None),
        ]
    );
    assert_eq!(lines[2]["failed"], 2);
}

#[test]
fn every_exit_code_is_the_documented_one() {
    let setup = setup();
    write(&setup.phone("a.txt"), "a");
    let code = |args: &[&str], refusal: &str| {
        let mut command = setup.command(args);
        command.env("FERRY_TEST_REFUSAL", refusal);
        Ran::new(command.output().unwrap()).code.unwrap()
    };
    let pull = ["pull", "Pixel:/a.txt", "."];
    let push = ["push", "a.txt", "Pixel:/"];
    // 6, 7 and 130 have tests of their own.
    assert_eq!(code(&pull, ""), 0);
    assert_eq!(code(&push, ""), 0);
    assert_eq!(code(&["pull", "Pixel:/gone.txt", "."], ""), 1);
    assert_eq!(code(&["push", "gone.txt", "Pixel:/"], ""), 1);
    assert_eq!(code(&["pull", "--move", "Pixel:/a.txt", "."], ""), 2);
    assert_eq!(code(&["pull", "a.txt", "."], ""), 2);
    assert_eq!(
        code(&["push", "a.txt", "--on-conflict", "ask", "Pixel:/"], ""),
        2
    );
    assert_eq!(code(&["pull", "Nokia:/a.txt", "."], ""), 3);
    assert_eq!(code(&["push", "a.txt", "Nokia:/"], ""), 3);
    for args in [pull, push] {
        assert_eq!(code(&args, "not ready"), 4);
        assert_eq!(code(&args, "in use"), 5);
    }
}

#[test]
fn the_documentation_names_every_result_and_reason() {
    let document = include_str!("../../docs/cli.md");
    for file in [
        "src/reason.rs",
        "src/report.rs",
        "src/push.rs",
        "src/copy.rs",
        "src/import.rs",
    ] {
        let source = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        // These are the words for scripts. The other files have some for people too.
        for (at, _) in source.match_indices('"') {
            let word: String = source[at + 1..]
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || *c == '_')
                .collect();
            let is_whole = source[at + 1 + word.len()..].starts_with('"');
            if is_whole && (word.contains('_') || file == "src/reason.rs" && !word.is_empty()) {
                assert!(
                    document.contains(&format!("`{word}`")),
                    "{word} isn't explained"
                );
            }
        }
    }
}

#[test]
fn a_reader_that_goes_away_does_not_stop_the_copy() {
    let setup = setup();
    for name in 0..50 {
        write(&setup.phone(&format!("P/{name}")), "x");
    }
    let mut command = setup.command(["pull", "Pixel:/P", "."]);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    drop(child.stderr.take());
    assert_eq!(child.wait().unwrap().code(), Some(0));
    assert_eq!(names(&setup.mac("P")).len(), 50);
}

#[test]
fn paths_mean_what_they_say() {
    let mut setup = setup();
    write(&setup.phone("-x"), "x");
    write(&setup.phone("P/a b"), "a b");
    write(&setup.card.path().join("Movies/m"), "m");
    fs::create_dir(setup.mac("-to")).unwrap();

    // Several sources, from two storages.
    let args = [
        "pull",
        "Pixel:/-x",
        "Pixel:/P/a b",
        "Pixel/SD card:/Movies",
        "--",
        "-to",
    ];
    setup.run(args).expect(0);
    assert_eq!(names(&setup.mac("-to")), ["-x", "Movies", "a b"]);
    // Everything on a storage.
    fs::create_dir(setup.mac("all")).unwrap();
    setup.run(["pull", "Pixel:/", "all"]).expect(0);
    assert_eq!(names(&setup.mac("all")), ["-x", "P"]);

    write(&setup.mac("-y"), "y");
    setup
        .run(["push", "--", "-y", "Pixel/SD card:/Movies/"])
        .expect(0);
    assert_eq!(names(&setup.card.path().join("Movies")), ["-y", "m"]);
    // The current folder has a name too.
    let mut command = setup.command(["push", ".", "Pixel:/P"]);
    let output = command.current_dir(setup.mac("all")).output().unwrap();
    Ran::new(output).expect(0);
    assert_eq!(names(&setup.phone("P")), ["a b", "all"]);

    for (args, code, text) in [
        (["pull", "Pixel:/-x", "new"], 1, "Create the folder first"),
        (["pull", "Pixel:/-x", "-y"], 2, "unexpected argument"),
        (["pull", "Pixel:/-x", "./-y"], 1, "it isn't a folder"),
        (
            ["push", "all", "Pixel:/new"],
            1,
            "“/new” doesn't exist on Pixel",
        ),
        (
            ["push", "all", "Pixel:/-x"],
            1,
            "“/-x” on Pixel is not a folder",
        ),
        (["push", "/", "Pixel:/"], 1, "a whole disk can't be copied"),
        (["push", "", "Pixel:/"], 2, "a value is required"),
        (["pull", "Pixel:/../etc", "."], 2, "not a phone path"),
        (
            ["pull", "Pixel/USB:/x", "."],
            1,
            "It has: Internal, SD card.",
        ),
    ] {
        let before = (tree(setup.phone.path()), tree(setup.mac.path()));
        let ran = setup.run(args).expect(code);
        assert!(ran.err.contains(text), "{args:?}: {ran:?}");
        assert_eq!((tree(setup.phone.path()), tree(setup.mac.path())), before);
    }

    let not_text = OsString::from_vec(b"bad\xff".to_vec());
    let args: [&OsStr; 3] = ["push".as_ref(), &not_text, "Pixel:/".as_ref()];
    setup.run(args).expect(1);

    setup.has_twin = true;
    let ran = setup.run(["pull", "Pixel:/-x", "all"]).expect(2);
    assert!(ran.err.contains("Use the ID"), "{ran:?}");
    let devices = setup.run(["devices", "--json"]).expect(0).lines();
    let twins = devices.iter().filter(|line| line["name"] == "Pixel");
    let ids: Vec<_> = twins
        .map(|line| format!("{}:/-x", line["id"].as_str().unwrap()))
        .collect();
    setup.run(["pull", &ids[1], "all"]).expect(0);
    let ran = setup.run(["pull", &ids[0], &ids[1], "all"]).expect(2);
    assert!(ran.err.contains("different phones"), "{ran:?}");
}

#[test]
fn a_link_in_the_target_is_not_followed() {
    let setup = setup();
    let elsewhere = tempfile::tempdir().unwrap();
    write(&setup.phone("P/a.txt"), "a");
    symlink(elsewhere.path(), setup.mac("P")).unwrap();
    let ran = setup
        .run(["pull", "--on-conflict", "replace", "Pixel:/P", "."])
        .expect(1);
    assert!(
        ran.err.contains("/P/a.txt: something else has its name"),
        "{ran:?}"
    );
    assert_eq!(names(elsewhere.path()), [""; 0]);
    // The target itself can be one, because the user has named it.
    setup.run(["pull", "Pixel:/P/a.txt", "P"]).expect(0);
    assert_eq!(names(elsewhere.path()), ["a.txt"]);
}

#[test]
fn a_phone_that_cannot_rename_gets_no_files() {
    let setup = Setup {
        can_rename: false,
        ..setup()
    };
    write(&setup.mac("a"), "a");
    let ran = setup.run(["push", "--json", "a", "Pixel:/"]).expect(1);
    assert_eq!(ran.lines()[0]["reason"], "unsupported");
    assert_eq!(names(setup.phone.path()), [""; 0]);
}

/// Runs a copy whose error output is a terminal, and returns what appears there.
fn in_a_terminal(setup: &Setup, args: &[&str], term: &str) -> (Output, String) {
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};

    const END: &str = "the end";
    let terminal = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&terminal).unwrap();
    unlockpt(&terminal).unwrap();
    let path = ptsname(&terminal, Vec::new()).unwrap();
    let mut other_end = fs::File::options()
        .read(true)
        .write(true)
        .open(path.to_str().unwrap())
        .unwrap();
    let mut command = setup.command(args);
    command
        .env("TERM", term)
        .stderr(other_end.try_clone().unwrap());
    let output = command.output().unwrap();
    // It stays open until everything is read, or macOS could throw some of it away.
    write!(other_end, "{END}").unwrap();
    let mut shown = Vec::new();
    let mut terminal = fs::File::from(terminal);
    while !shown.ends_with(END.as_bytes()) {
        let mut more = [0; 1024];
        let count = terminal.read(&mut more).unwrap();
        shown.extend_from_slice(&more[..count]);
    }
    let shown = String::from_utf8(shown).unwrap();
    (output, shown.trim_end_matches(END).to_owned())
}

#[test]
fn progress_appears_only_in_a_terminal() {
    let setup = setup();
    write(&setup.phone("a.mp4"), vec![0; 3_000_000]);
    let args = [
        "pull",
        "--on-conflict=replace",
        "--json",
        "Pixel:/a.mp4",
        ".",
    ];
    let (output, shown) = in_a_terminal(&setup, &args, "xterm");
    assert!(
        shown.contains("100%  3.0M of 3.0M  1 of 1 files"),
        "{shown:?}"
    );
    // It is removed at the end.
    assert!(shown.ends_with("\r\u{1b}[K"), "{shown:?}");
    // The results are the same as always.
    assert_eq!(Ran::new(output).expect(0).lines().len(), 2);

    let (_, shown) = in_a_terminal(&setup, &args, "dumb");
    assert_eq!(shown, "");
    let ran = setup.run(args).expect(0);
    assert_eq!(ran.err, "");
}

/// Noon on the given day of July 2026, so that the day is the same in every time zone.
fn july(day: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_782_907_200 + (day - 1) * 86_400)
}

fn photo(path: &Path, contents: impl AsRef<[u8]>, day: u64) {
    write(path, contents);
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(july(day)).unwrap();
}

/// The lines of an import without the summary, ordered by the source, and the summary.
fn imported(ran: &Ran) -> (Vec<Value>, Value) {
    let mut lines = ran.lines();
    let summary = lines.pop().unwrap();
    assert_eq!(summary["type"], "summary", "{ran:?}");
    lines.sort_by_key(|line| line["source"].to_string());
    (lines, summary)
}

fn history(setup: &Setup) -> PathBuf {
    let folder = "cc.alwayscompile.ferrycommander-import-history";
    setup.support.path().join(folder).join("imported.jsonl")
}

#[test]
fn import_copies_what_is_new_and_nothing_the_second_time() {
    let setup = setup();
    photo(&setup.phone("DCIM/Camera/IMG_1.jpg"), "one", 1);
    photo(&setup.phone("DCIM/Camera/IMG_1.xmp"), "x", 1);
    photo(&setup.phone("DCIM/Camera/VID_2.mp4"), "video", 2);
    photo(&setup.phone("DCIM/Camera/notes.txt"), "no", 2);
    photo(&setup.phone("Download/other.jpg"), "no", 2);
    photo(&setup.card.path().join("DCIM/card.jpg"), "card", 3);
    fs::create_dir(setup.mac("to")).unwrap();
    let before = || (tree(setup.phone.path()), tree(setup.card.path()));
    let on_phone = before();

    let args = ["import", "--to", "to", "--by-day"];
    let ran = setup.run(args).expect(0);
    let mut lines: Vec<_> = ran.out.lines().collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        [
            "copied  /DCIM/Camera/IMG_1.jpg -> to/2026-07-01/IMG_1.jpg",
            "copied  /DCIM/Camera/IMG_1.xmp -> to/2026-07-01/IMG_1.xmp",
            "copied  /DCIM/Camera/VID_2.mp4 -> to/2026-07-02/VID_2.mp4",
            "copied  /DCIM/card.jpg -> to/2026-07-03/card.jpg",
        ]
    );
    assert_eq!(ran.err, "4 new items (13B) on Pixel.\n4 copied (13B).\n");
    assert!(history(&setup).is_file());
    assert_eq!(before(), on_phone);

    let on_mac = tree(setup.mac.path());
    let ran = setup.run(args).expect(0);
    assert_eq!(ran.out, "");
    assert_eq!(ran.err, "Nothing new since the last import.\n");
    let ran = setup.run([&args[..], &["--json"]].concat()).expect(0);
    assert_eq!(
        ran.lines(),
        [json!({
            "type": "summary", "dry_run": false, "copied": 0, "skipped": 0, "left_out": 0,
            "failed": 0, "bytes": 0, "needed": null, "free": null, "photos": 0, "videos": 0,
            "already_imported": 4, "other_files": 1, "history_damaged": false,
        })]
    );
    assert_eq!(tree(setup.mac.path()), on_mac);
}

#[test]
fn a_dry_run_of_an_import_writes_nothing() {
    let setup = setup();
    let name = "a\u{1b}[2J\u{202e}.jpg";
    photo(&setup.phone(&format!("DCIM/{name}")), "new", 1);
    photo(&setup.phone("DCIM/A/same.jpg"), "a", 1);
    photo(&setup.phone("DCIM/B/same.jpg"), "bb", 1);
    photo(&setup.phone("DCIM/taken.jpg"), "new", 1);
    write(&setup.mac("to/taken.jpg"), "old");
    let before = || (tree(setup.phone.path()), tree(setup.mac.path()));
    let state = before();

    let args = ["import", "--to", "to", "--dry-run"];
    let ran = setup.run(args).expect(0);
    assert!(
        ran.out
            .contains("would copy  /DCIM/a␛[2J\u{fffd}.jpg -> to/")
    );
    assert!(ran.out.contains("would keep both  /DCIM/taken.jpg\n"));
    assert!(
        ran.err.starts_with("4 new items (9B) on Pixel.\n"),
        "{ran:?}"
    );
    assert!(
        ran.err
            .contains("Dry run, nothing was changed. 4 to copy (9B). 9B needed, ")
    );

    let ran = setup.run([&args[..], &["--json"]].concat()).expect(0);
    let (lines, summary) = imported(&ran);
    assert_eq!(ran.err, "");
    let results: Vec<_> = lines.iter().map(|line| &line["result"]).collect();
    assert_eq!(
        results,
        [
            "would_copy",
            "would_keep_both",
            "would_copy",
            "would_keep_both"
        ]
    );
    assert_eq!(lines[2]["name"], name);
    assert!(lines.iter().all(|line| line.get("remembered").is_none()));
    assert_eq!(
        (&summary["dry_run"], &summary["needed"], &summary["photos"]),
        (&json!(true), &json!(9), &json!(4))
    );
    assert_eq!(before(), state);
    assert_eq!(names(setup.support.path()), [""; 0]);
}

/// The key test of the import.
#[test]
fn a_file_that_fails_is_the_only_one_offered_again() {
    for is_link in [false, true] {
        let setup = setup();
        for day in 1..=10 {
            photo(&setup.phone(&format!("DCIM/{day:02}.jpg")), "photo", day);
        }
        // Something that has the name of the folder for the fifth day.
        let blocker = setup.mac("to/2026-07-05");
        if is_link {
            fs::create_dir_all(setup.mac("elsewhere")).unwrap();
            fs::create_dir(setup.mac("to")).unwrap();
            symlink(setup.mac("elsewhere"), &blocker).unwrap();
        } else {
            write(&blocker, "in the way");
        }

        let args = ["import", "--to", "to", "--by-day", "--json"];
        let dry = [&args[..], &["--dry-run"]].concat();
        let (lines, summary) = imported(&setup.run(&dry).expect(1));
        assert_eq!(
            (&summary["copied"], &summary["failed"]),
            (&json!(9), &json!(1))
        );
        assert_eq!(
            (
                &lines[4]["result"],
                &lines[4]["reason"],
                &lines[4]["target"]
            ),
            (&json!("would_fail"), &json!("name_taken"), &Value::Null)
        );

        let ran = setup.run(args).expect(1);
        let (lines, summary) = imported(&ran);
        assert_eq!(
            (&summary["copied"], &summary["failed"]),
            (&json!(9), &json!(1))
        );
        assert_eq!(
            (
                &lines[4]["result"],
                &lines[4]["remembered"],
                &lines[4]["target"]
            ),
            (&json!("failed"), &json!(false), &Value::Null)
        );
        assert_eq!(
            lines[3],
            json!({
                "name": "04.jpg", "type": "file", "bytes": 5, "source": "/DCIM/04.jpg",
                "target": "to/2026-07-04/04.jpg", "result": "copied", "reason": null,
                "message": null, "remembered": true,
            })
        );
        assert!(ran.err.starts_with("error: /DCIM/05.jpg: "), "{ran:?}");
        if is_link {
            assert_eq!(names(&setup.mac("elsewhere")), [""; 0]);
        }

        fs::remove_file(&blocker).unwrap();
        for (extra, result) in [(&dry[..], "would_copy"), (&args[..], "copied")] {
            let (lines, summary) = imported(&setup.run(extra).expect(0));
            assert_eq!(lines.len(), 1);
            assert_eq!(
                (&lines[0]["source"], &lines[0]["result"]),
                (&json!("/DCIM/05.jpg"), &json!(result))
            );
            assert_eq!(summary["already_imported"], 9);
        }
    }
}

#[test]
fn a_stopped_or_unplugged_import_offers_the_rest_again() {
    for (unplug, code, reason) in [(false, 130, "stopped"), (true, 3, "disconnected")] {
        let setup = setup();
        photo(&setup.phone("DCIM/a.mp4"), video(), 1);
        photo(&setup.phone("DCIM/b.jpg"), "later", 2);
        fs::create_dir(setup.mac("to")).unwrap();
        let args = ["import", "--to", "to", "--json"];

        let mut held = setup.hold(&args);
        if unplug {
            held.say("unplug");
        } else {
            held.press_control_c();
            held.wait_for("Press Control-C again");
        }
        held.say("go");
        let ran = held.finish().expect(code);
        let (lines, summary) = imported(&ran);
        assert_eq!(summary["failed"], 2, "{ran:?}");
        for line in &lines {
            assert_eq!(
                (&line["reason"], &line["remembered"]),
                (&json!(reason), &json!(false))
            );
        }
        assert!(ran.err.contains("Run the same command again"), "{ran:?}");
        assert!(!setup.mac("to/a.mp4").exists());
        assert!(!setup.mac("to/b.jpg").exists());

        let (_, summary) = imported(&setup.run(args).expect(0));
        assert_eq!(summary["copied"], 2);
        assert_eq!(fs::read(setup.mac("to/a.mp4")).unwrap(), video());
    }
}

#[test]
fn import_stops_before_copying_if_it_cannot_work() {
    let mut small = Setup {
        capacity: 1000,
        ..setup()
    };
    photo(&small.phone("DCIM/a.jpg"), [0; 600], 1);
    fs::create_dir(small.mac("to")).unwrap();
    let args = ["import", "--to", "to"];

    let ran = small.run(["import", "--to", "gone"]).expect(1);
    assert!(ran.err.contains("Create the folder first"), "{ran:?}");
    small.run(["import"]).expect(2);

    // The folder of the history can't be made.
    write(history(&small).parent().unwrap(), "in the way");
    let ran = small.run(args).expect(1);
    assert!(
        ran.err.contains("the import history can't be used"),
        "{ran:?}"
    );
    fs::remove_file(history(&small).parent().unwrap()).unwrap();

    small.has_twin = true;
    let ran = small.run(args).expect(2);
    assert!(ran.err.contains("more than one phone"), "{ran:?}");
    assert_eq!(names(&small.mac("to")), [""; 0]);
}

#[test]
fn import_says_if_the_history_is_damaged() {
    let setup = setup();
    photo(&setup.phone("DCIM/a.jpg"), "a", 1);
    fs::create_dir(setup.mac("to")).unwrap();
    write(&history(&setup), "not a line\nnor this\n");

    let ran = setup.run(["import", "--to", "to"]).expect(0);
    assert!(
        ran.err
            .starts_with("note: parts of the import history are damaged.")
    );
    assert_eq!(names(&setup.mac("to")), ["a.jpg"]);
}

#[test]
fn an_import_never_says_that_it_got_everything_from_a_folder_it_could_not_read() {
    let setup = Setup {
        undescribable: &["DCIM/bad.jpg"],
        ..setup()
    };
    photo(&setup.phone("DCIM/bad.jpg"), "a", 1);
    photo(&setup.phone("DCIM/good.jpg"), "b", 1);
    fs::create_dir(setup.mac("to")).unwrap();
    for extra in [&["--dry-run"][..], &[]] {
        let args = [&["import", "--to", "to"][..], extra].concat();
        let ran = setup.run(args).expect(1);
        let problem = if extra.is_empty() { &ran.err } else { &ran.out };
        assert!(problem.contains("/DCIM: the phone"), "{ran:?}");
        assert!(!ran.err.contains("Nothing new"), "{ran:?}");
    }
    assert_eq!(names(&setup.mac("to")), ["good.jpg"]);

    // Also if nothing is new in what could be read.
    let ran = setup.run(["import", "--to", "to"]).expect(1);
    assert!(!ran.err.contains("Nothing new"), "{ran:?}");
}

#[test]
fn import_takes_the_phone_that_is_named_if_several_are_connected() {
    let tablet = tempfile::tempdir().unwrap();
    photo(&tablet.path().join("DCIM/tablet.jpg"), "tablet", 1);
    let setup = Setup {
        tablet: Some(tablet),
        ..setup()
    };
    photo(&setup.phone("DCIM/pixel.jpg"), "pixel", 1);
    fs::create_dir(setup.mac("to")).unwrap();
    let import = |phone: &str| setup.run(["import", "--to", "to", "--phone", phone]);

    let ran = setup.run(["import", "--to", "to"]).expect(2);
    assert!(ran.err.contains("Add --phone"), "{ran:?}");
    let ran = import("Nokia").expect(3);
    assert!(ran.err.contains("“Nokia” is not connected"), "{ran:?}");
    assert_eq!(names(&setup.mac("to")), [""; 0]);

    import("Tablet").expect(0);
    assert_eq!(names(&setup.mac("to")), ["tablet.jpg"]);
    let devices = setup.run(["devices", "--json"]).expect(0).lines();
    let pixel = devices.iter().find(|line| line["name"] == "Pixel").unwrap();
    import(pixel["id"].as_str().unwrap()).expect(0);
    assert_eq!(names(&setup.mac("to")), ["pixel.jpg", "tablet.jpg"]);

    // Two phones with the same name.
    let twins = Setup {
        has_twin: true,
        ..self::setup()
    };
    fs::create_dir(twins.mac("to")).unwrap();
    let ran = twins.run(["import", "--to", "to", "--phone", "Pixel"]);
    assert!(ran.expect(2).err.contains("Use the ID"));
}

#[test]
fn import_waits_for_a_phone_and_goes_on_once_it_is_connected() {
    for named in [false, true] {
        let tablet = tempfile::tempdir().unwrap();
        photo(&tablet.path().join("DCIM/tablet.jpg"), "tablet", 1);
        let setup = Setup {
            is_late: true,
            // It is there all along, and isn't the one that is meant.
            tablet: named.then_some(tablet),
            ..setup()
        };
        photo(&setup.phone("DCIM/pixel.jpg"), "pixel", 1);
        fs::create_dir(setup.mac("to")).unwrap();
        let mut args = vec!["import", "--to", "to", "--wait"];
        if named {
            args.extend(["--phone", "Pixel"]);
        }

        let mut command = setup.command(args);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let mut waiting = Held {
            err: BufReader::new(child.stderr.take().unwrap()),
            child,
        };
        waiting.wait_for("Waiting for a phone");
        waiting.say("connect");
        waiting.finish().expect(0);
        assert_eq!(names(&setup.mac("to")), ["pixel.jpg"]);
    }
}

/// The full-screen interface in a terminal of 100 by 30.
struct Screen {
    child: Child,
    /// The side of the user.
    terminal: fs::File,
    /// The side of the program. Kept open, so that nothing that was written gets lost.
    other_end: fs::File,
    before: rustix::termios::Termios,
    shown: std::sync::mpsc::Receiver<Vec<u8>>,
    /// Everything since the last key.
    all: String,
    picture: Picture,
}

fn screen(setup: &Setup, change: impl FnOnce(&mut Command)) -> Screen {
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    use rustix::termios::{Winsize, tcgetattr, tcsetwinsize};

    let terminal = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&terminal).unwrap();
    unlockpt(&terminal).unwrap();
    let path = ptsname(&terminal, Vec::new()).unwrap();
    let mut options = fs::File::options();
    let options = options.read(true).write(true);
    let other_end = options.open(path.to_str().unwrap()).unwrap();
    let size = Winsize {
        ws_row: 30,
        ws_col: 100,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    tcsetwinsize(&other_end, size).unwrap();
    let before = tcgetattr(&other_end).unwrap();
    let mut command = setup.command::<&str>([]);
    command
        .stdin(other_end.try_clone().unwrap())
        .stdout(other_end.try_clone().unwrap())
        .stderr(other_end.try_clone().unwrap());
    change(&mut command);
    let child = command.spawn().unwrap();
    let terminal = fs::File::from(terminal);
    let mut reader = terminal.try_clone().unwrap();
    let (send, shown) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut more = [0; 4096];
        while let Ok(count @ 1..) = reader.read(&mut more) {
            if send.send(more[..count].to_vec()).is_err() {
                return;
            }
        }
    });
    Screen {
        child,
        terminal,
        other_end,
        before,
        shown,
        all: String::new(),
        picture: Picture::default(),
    }
}

/// A failed test must not leave its program running.
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Leaves out spaces and commands such as those that move the cursor or set colors.
fn without_commands(shown: &str) -> String {
    let mut text = String::new();
    let mut rest = shown.chars();
    while let Some(c) = rest.next() {
        match c {
            '\u{1b}' if rest.next() == Some('[') => {
                rest.find(|c| matches!(c, '@'..='~'));
            }
            '\u{1b}' | ' ' => {}
            _ => text.push(c),
        }
    }
    text
}

/// What the full-screen interface shows now. It draws only the characters that change. If one of a
/// new text was there already, the text never comes as a whole.
///
/// It knows only the commands that the program sends: `2J`, and `H` with a row and a column.
#[derive(Default)]
struct Picture {
    /// The beginning of a character or command.
    rest: Vec<u8>,
    /// By row and column. Each with whether it was drawn since the last key.
    cells: std::collections::BTreeMap<(usize, usize), (char, bool)>,
    cursor: (usize, usize),
    /// Nothing is half drawn. Each time ends with the command that shows or hides the cursor.
    is_whole: bool,
}

impl Picture {
    fn draw(&mut self, more: &[u8]) {
        self.rest.extend(more);
        let bytes = std::mem::take(&mut self.rest);
        let length = std::str::from_utf8(&bytes).map_or_else(|error| error.valid_up_to(), str::len);
        let mut text = std::str::from_utf8(&bytes[..length]).unwrap();
        while let Some(c) = text.chars().next() {
            let Some(command) = text.strip_prefix('\u{1b}') else {
                match c {
                    '\r' => self.cursor.1 = 1,
                    '\n' => self.cursor.0 += 1,
                    _ => {
                        self.is_whole = false;
                        self.cells.insert(self.cursor, (c, true));
                        self.cursor.1 += 1;
                    }
                }
                text = &text[c.len_utf8()..];
                continue;
            };
            let Some(command) = command.strip_prefix('[') else {
                if command.is_empty() {
                    break;
                }
                text = &command[command.chars().next().unwrap().len_utf8()..];
                continue;
            };
            let Some(end) = command.find(|c| matches!(c, '@'..='~')) else {
                break;
            };
            let numbers = &command[..end];
            match &command[end..=end] {
                "H" => {
                    let (row, column) = numbers.split_once(';').unwrap_or(("1", "1"));
                    self.cursor = (row.parse().unwrap(), column.parse().unwrap());
                }
                "J" => self.cells.clear(),
                "h" | "l" if numbers == "?25" => self.is_whole = true,
                _ => {}
            }
            text = &command[end + 1..];
        }
        self.rest = [text.as_bytes(), &bytes[length..]].concat();
    }

    /// Whether this text without spaces is there, and at least a part of it is new.
    fn has_new(&self, wanted: &str) -> bool {
        let mut rows: Vec<(usize, String, Vec<bool>)> = Vec::new();
        for (&(row, _), &(c, is_new)) in self.cells.iter().filter(|(_, cell)| cell.0 != ' ') {
            if rows.last().is_none_or(|last| last.0 != row) {
                rows.push((row, String::new(), Vec::new()));
            }
            let (_, text, news) = rows.last_mut().unwrap();
            text.push(c);
            // For each byte, as in what is found below.
            news.resize(text.len(), is_new);
        }
        let mut rows = rows.iter();
        self.is_whole
            && rows.any(|(_, text, news)| {
                let mut found = text.match_indices(wanted);
                found.any(|(at, _)| news[at..at + wanted.len()].contains(&true))
            })
    }
}

impl Screen {
    /// Waits for text that is new on the screen. Between words, the cursor may just move, so
    /// spaces don't count.
    fn wait_for(&mut self, text: &str) {
        let start = Instant::now();
        let wanted = text.replace(' ', "");
        let mut bytes = std::mem::take(&mut self.all).into_bytes();
        loop {
            let all = String::from_utf8_lossy(&bytes);
            if without_commands(&all).contains(&wanted) || self.picture.has_new(&wanted) {
                self.all = all.into_owned();
                return;
            }
            // The program draws all the time while the cursor is shown.
            let left = Duration::from_secs(20).saturating_sub(start.elapsed());
            match self.shown.recv_timeout(left) {
                Ok(more) => {
                    self.picture.draw(&more);
                    bytes.extend(more);
                }
                Err(error) => panic!("no “{text}” in {all:?}: {error}"),
            }
        }
    }

    fn press(&mut self, keys: &str) {
        self.all.clear();
        self.picture
            .cells
            .values_mut()
            .for_each(|cell| cell.1 = false);
        self.terminal.write_all(keys.as_bytes()).unwrap();
    }

    /// Waits for the end, and checks that the terminal is as before (TUI-9). Returns what was
    /// written after the screen was left.
    fn finish(mut self, code: i32) -> String {
        let start = Instant::now();
        let end = loop {
            if let Some(end) = self.child.try_wait().unwrap() {
                break end;
            }
            if start.elapsed() > Duration::from_secs(30) {
                self.child.kill().unwrap();
                self.all.extend(
                    (self.shown.try_iter()).map(|more| String::from_utf8_lossy(&more).into_owned()),
                );
                panic!("the program doesn't end: {:?}", self.all);
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        self.other_end.write_all(b"the end").unwrap();
        self.wait_for("the end");
        assert_eq!(end.code(), Some(code), "{:?}", self.all);
        let after = rustix::termios::tcgetattr(&self.other_end).unwrap();
        assert_eq!(format!("{after:?}"), format!("{:?}", self.before));
        let (screen, rest) = self.all.rsplit_once("\u{1b}[?1049l").unwrap();
        assert!(screen.contains("\u{1b}[?2004l"), "{screen:?}");
        let rest = rest.strip_suffix("the end").unwrap();
        let rest = rest.strip_prefix("\u{1b}[?25h").unwrap();
        rest.replace("\u{1b}[?25h", "")
    }
}

#[test]
fn a_new_text_is_found_if_some_of_it_was_there_already() {
    let mut picture = Picture::default();
    picture.draw(b"\x1b[2;3Hxxxx a\x1b[3;1Hready.");
    assert!(!picture.has_new("ready."), "half drawn");
    picture.draw(b"\x1b[?25l");
    assert!(picture.has_new("ready."));
    picture.cells.values_mut().for_each(|cell| cell.1 = false);
    assert!(!picture.has_new("ready."));
    // As in pieces from the terminal, even in the middle of a command or character.
    for piece in ["\x1b[2;3H\x1b[38;5;6m[a] ", "\x1b[2", ";9H phone"] {
        assert!(!picture.has_new("[a]aphone"));
        picture.draw(piece.as_bytes());
    }
    assert!(!picture.has_new("[a]aphone"), "half drawn");
    picture.draw(b"\x1b[?25h");
    assert!(picture.has_new("[a]aphone"), "{:?}", picture.cells);
    let (one, two) = "é".as_bytes().split_at(1);
    picture.draw(one);
    picture.draw(two);
    picture.draw(b"\x1b[?25h");
    assert!(picture.has_new("phoneé"));
}

#[test]
fn files_can_be_copied_in_the_full_screen_interface() {
    let setup = setup();
    write(&setup.phone("DCIM/photo.jpg"), "photo");
    write(&setup.mac("notes.txt"), "notes");
    let mut screen = screen(&setup, |_| {});
    screen.wait_for("notes.txt");
    screen.wait_for("DCIM/");
    // To the phone: into the folder that the other pane shows.
    screen.press("\t\r");
    screen.wait_for("photo.jpg");
    screen.press("\t\x1b[Bc");
    screen.wait_for("copied.");
    assert_eq!(fs::read(setup.phone("DCIM/notes.txt")).unwrap(), b"notes");
    // And back. The first row leads up, and the second one has the copy.
    screen.press("\t\x1b[B\x1b[Bc");
    screen.wait_for("copied.");
    assert_eq!(fs::read(setup.mac("photo.jpg")).unwrap(), b"photo");
    screen.press("q");
    assert_eq!(screen.finish(0), "");
}

#[test]
fn the_full_screen_interface_shows_what_fills_a_phone() {
    let setup = setup();
    write(&setup.phone("DCIM/large.mp4"), "v".repeat(3000));
    write(&setup.phone("Download/deep/song.mp3"), "m".repeat(2000));
    write(&setup.phone("Download/note.txt"), "n");
    let mut screen = screen(&setup, |_| {});
    screen.wait_for("DCIM/");
    screen.press("s");
    screen.wait_for("What fills Pixel");
    screen.wait_for("large.mp4");
    // Only music, and that is copied to the folder on the Mac.
    screen.press("3");
    screen.wait_for("1 file (2.0K)");
    screen.press("c");
    screen.wait_for("copied.");
    assert_eq!(
        fs::read_to_string(setup.mac("song.mp3")).unwrap().len(),
        2000
    );
    screen.press("D");
    screen.wait_for("can't be recovered");
    screen.press("y");
    screen.wait_for("Deleted 1 file");
    assert!(!setup.phone("Download/deep/song.mp3").exists());
    assert!(setup.phone("Download/note.txt").exists());
    assert!(setup.phone("DCIM/large.mp4").exists());
    screen.press("q");
    // Closes only the page.
    screen.wait_for("Download/");
    screen.press("q");
    assert_eq!(screen.finish(0), "");
}

#[test]
fn files_can_be_changed_in_the_full_screen_interface() {
    let setup = setup();
    write(&setup.phone("old.txt"), "old");
    write(&setup.mac("notes.txt"), "notes");
    let mut screen = screen(&setup, |_| {});
    screen.wait_for("notes.txt");
    screen.wait_for("old.txt");
    // On the Mac: rename, then to the Trash. In these tests, that is a folder.
    screen.press("\x1b[B\x1b[Br");
    screen.wait_for("New name for");
    screen.press("\x15mine.txt\r");
    screen.wait_for("Renamed to");
    assert_eq!(fs::read(setup.mac("mine.txt")).unwrap(), b"notes");
    screen.press("n");
    screen.wait_for("Create in");
    screen.press("\x15made\r");
    screen.wait_for("Created");
    assert!(setup.mac("made").is_dir());
    // The cursor goes there once the folder was read again. Not “made/”: the first letter
    // can be on the screen already.
    screen.wait_for("ade/");
    screen.press("D");
    screen.wait_for("[y]");
    screen.press("y");
    screen.wait_for("Trash.");
    assert!(!setup.mac("made").exists());
    assert!(setup.support.path().join("Trash/made").is_dir());

    // On the phone.
    screen.press("\tn");
    screen.wait_for("Create in");
    screen.press("\x15there\r");
    screen.wait_for("Created");
    assert!(setup.phone("there").is_dir());
    screen.wait_for("there/");
    screen.press("r");
    screen.wait_for("New name for");
    screen.press("\x15here\r");
    screen.wait_for("Renamed to");
    assert!(setup.phone("here").is_dir());
    screen.wait_for("here/");
    screen.press("D");
    screen.wait_for("recovered.");
    screen.press("y");
    screen.wait_for("Deleted");
    assert!(!setup.phone("here").exists());
    assert!(setup.phone("old.txt").exists());
    screen.press("q");
    assert_eq!(screen.finish(0), "");
}

#[test]
fn a_taken_name_is_asked_about_in_the_full_screen_interface() {
    let setup = setup();
    write(&setup.phone("notes.txt"), "from the phone");
    write(&setup.mac("notes.txt"), "from the Mac");
    let mut screen = screen(&setup, |_| {});
    screen.wait_for("notes.txt");
    screen.wait_for("ready.");
    screen.press("\t\x1b[Bc");
    screen.wait_for("[k] keep both");
    assert_eq!(fs::read(setup.mac("notes.txt")).unwrap(), b"from the Mac");
    // A key right after it has come up doesn't count.
    std::thread::sleep(Duration::from_secs(1));
    screen.press("k");
    screen.wait_for("copied.");
    assert_eq!(fs::read(setup.mac("notes.txt")).unwrap(), b"from the Mac");
    assert_eq!(
        fs::read(setup.mac("notes 2.txt")).unwrap(),
        b"from the phone"
    );
    screen.press("t");
    screen.wait_for("1 done");
    screen.press("tq");
    assert_eq!(screen.finish(0), "");
}

#[test]
fn photos_can_be_imported_in_the_full_screen_interface() {
    let setup = setup();
    photo(&setup.phone("DCIM/Camera/1.jpg"), "one", 1);
    photo(&setup.phone("DCIM/Camera/2.mp4"), "two", 2);
    let into = tempfile::tempdir().unwrap();
    let mut screen = screen(&setup, |_| {});
    screen.wait_for("ready.");
    screen.press("i");
    screen.wait_for("1 photo, 1 video");
    // Never the pictures of whoever runs the tests.
    screen.press("o");
    screen.wait_for("Folder on this Mac");
    screen.press(&format!("\x15{}\r", into.path().to_str().unwrap()));
    screen.wait_for("[Enter] import");
    std::thread::sleep(Duration::from_secs(1));
    screen.press("x\r");
    screen.wait_for("moved.");
    assert_eq!(fs::read(into.path().join("1.jpg")).unwrap(), b"one");
    assert_eq!(fs::read(into.path().join("2.mp4")).unwrap(), b"two");
    assert!(!setup.phone("DCIM/Camera/1.jpg").exists());
    screen.press("i");
    screen.wait_for("New");
    screen.press("q");
    screen.press("q");
    assert_eq!(screen.finish(0), "");
}

#[test]
fn the_terminal_is_restored_after_a_crash() {
    let setup = setup();
    let mut screen = screen(&setup, |command| {
        command.env("FERRY_TEST_CRASH", "1");
    });
    screen.wait_for("ready.");
    screen.press("!");
    let text = screen.finish(1);
    assert!(text.contains("a mistake in the program"), "{text:?}");
    // What the crash says could have names from the phone in it.
    assert!(text.contains("a crash␛[2J for a test"), "{text:?}");
}

#[test]
fn the_terminal_is_restored_when_something_ends_the_program() {
    for signal in [Signal::TERM, Signal::HUP, Signal::INT] {
        let setup = setup();
        let mut screen = screen(&setup, |_| {});
        screen.wait_for("ready.");
        kill_process(Pid::from_child(&screen.child), signal).unwrap();
        assert_eq!(screen.finish(130), "");
    }
    let setup = setup();
    let mut screen = screen(&setup, |_| {});
    screen.wait_for("ready.");
    screen.press("\x03");
    assert_eq!(screen.finish(0), "");
}

#[test]
fn a_second_window_can_look_but_not_copy() {
    let setup = setup();
    write(&setup.mac("notes.txt"), "notes");
    let mut first = screen(&setup, |_| {});
    first.wait_for("ready.");
    let mut second = screen(&setup, |_| {});
    second.wait_for("notes.txt");
    second.wait_for("Another");
    second.press("q");
    second.finish(0);
    first.press("q");
    first.finish(0);
}

#[test]
fn a_pane_explains_why_its_phone_cannot_be_used() {
    for (refusal, text) in [("not ready", "Unlock"), ("in use", "adb")] {
        let setup = setup();
        let mut screen = screen(&setup, |command| {
            command.env("FERRY_TEST_REFUSAL", refusal);
        });
        screen.wait_for(text);
        screen.press("q");
        screen.finish(0);
    }
}

#[test]
fn colors_can_be_turned_off() {
    let has_colors = |value: Option<&str>| {
        let setup = setup();
        let mut screen = screen(&setup, |command| {
            command
                .env_remove("NO_COLOR")
                .envs(value.map(|v| ("NO_COLOR", v)));
        });
        screen.wait_for("ready.");
        // Cyan is number 6 of the terminal's own colors.
        let has_cyan = screen.all.contains("38;5;6") || screen.all.contains("\u{1b}[36");
        screen.press("q");
        screen.finish(0);
        has_cyan
    };
    assert!(has_colors(None) && has_colors(Some("")));
    assert!(!has_colors(Some("1")));
}

#[test]
fn without_a_terminal_or_a_command_there_is_only_help() {
    let setup = setup();
    let ran = setup.run::<&str>([]).expect(2);
    assert_eq!(ran.out, "");
    assert!(ran.err.contains("Usage: freight"), "{ran:?}");
    assert!(ran.err.contains("needs a terminal"), "{ran:?}");
}

#[path = "../../core/tests/network/mod.rs"]
mod network;

#[path = "program/wifi.rs"]
mod wifi;
