// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::num::NonZeroU16;

use super::*;

const FOLDER: Folder = Folder {
    storage: 1,
    folder: Some(2),
};
const TOP: Folder = Folder {
    storage: 1,
    folder: None,
};
const FILE: Object = Object {
    storage: 1,
    object: 3,
};

fn name(name: &str) -> Name {
    Name::new(name).unwrap()
}

fn part(length: u32) -> Part {
    Part::new(length).unwrap()
}

fn piece(length: usize) -> Piece {
    Piece::new(vec![7; length]).unwrap()
}

fn page(items: Vec<Item>, more: Option<u32>) -> Answer {
    Answer::Items {
        items,
        more,
        has_changed: false,
        unreadable: 0,
        has_hidden: false,
    }
}

fn date() -> Option<Date> {
    Date::new(1_767_225_600, -90)
}

fn item() -> Item {
    Item {
        object: 3,
        name: name("a.jpg"),
        kind: ItemKind::File {
            size: 5,
            revision: 6,
        },
        modified: date(),
    }
}

/// One of every request, with all choices.
#[expect(clippy::too_many_lines, reason = "one of each kind")]
fn requests() -> Vec<Request> {
    let progress = Progress {
        direction: Direction::ToPhone,
        name: Some(name("a.jpg")),
        files_done: 1,
        files: 2,
        bytes_done: 3,
        bytes: 4,
        speed: Some(5),
        is_complete: false,
    };
    let unnamed = Progress {
        direction: Direction::ToMac,
        name: None,
        speed: None,
        is_complete: true,
        ..progress.clone()
    };
    vec![
        Request::Describe,
        Request::Storages,
        Request::List { folder: TOP },
        Request::Child {
            folder: FOLDER,
            object: 3,
        },
        Request::Read {
            file: FILE,
            from: 4,
            length: part(5),
        },
        Request::Thumbnail {
            file: FILE,
            edge: NonZeroU16::new(256).unwrap(),
        },
        Request::More { list: 7 },
        Request::CloseList { list: 7 },
        Request::Digest {
            file: FILE,
            from: 4,
            to: 5,
        },
        Request::CreateFolder {
            folder: TOP,
            name: name("New"),
        },
        Request::Rename {
            item: FILE,
            name: name("b.jpg"),
            revision: None,
        },
        Request::Move {
            item: FILE,
            to: None,
            revision: Some(6),
        },
        Request::Move {
            item: FILE,
            to: Some(2),
            revision: Some(6),
        },
        Request::Delete {
            item: FILE,
            revision: None,
            goes_on: false,
        },
        Request::Delete {
            item: FILE,
            revision: None,
            goes_on: true,
        },
        Request::Delete {
            item: FILE,
            revision: Some(6),
            goes_on: false,
        },
        Request::DeleteEmpty { item: FILE },
        Request::Send {
            folder: FOLDER,
            name: name("a.jpg"),
            size: 5,
            modified: date(),
        },
        Request::Resume {
            file: FILE,
            revision: 6,
            from: 2,
            size: 5,
            modified: None,
        },
        Request::Write { length: part(5) },
        Request::Finish,
        Request::Cancel { keep: false },
        Request::Cancel { keep: true },
        Request::Data { bytes: piece(2) },
        Request::Ping,
        Request::Progress { progress: None },
        Request::Progress {
            progress: Some(progress),
        },
        Request::Progress {
            progress: Some(unnamed),
        },
        Request::Goodbye {
            reason: Farewell::Stopped,
        },
        Request::Goodbye {
            reason: Farewell::Removed,
        },
        Request::Goodbye {
            reason: Farewell::Ended,
        },
    ]
}

/// One of every answer, with all choices.
#[expect(clippy::too_many_lines, reason = "one of each kind")]
fn answers() -> Vec<Answer> {
    let storage = StorageInfo {
        id: 1,
        name: Text::new("SD"),
        removable: true,
        capacity: 9,
        free: 8,
        abilities: Abilities::default(),
    };
    let folder = Item {
        kind: ItemKind::Folder,
        modified: None,
        ..item()
    };
    let mut answers = vec![
        Answer::Phone {
            manufacturer: Text::new("Fake"),
            model: Text::default(),
        },
        Answer::Items {
            items: vec![item(), folder],
            more: Some(7),
            has_changed: false,
            unreadable: 0,
            has_hidden: false,
        },
        Answer::Items {
            items: vec![],
            more: None,
            has_changed: true,
            unreadable: 8,
            has_hidden: true,
        },
        Answer::Child { item: None },
        Answer::Child { item: Some(item()) },
        Answer::Reading {
            size: 5,
            modified: date(),
            revision: 6,
            just_changed: true,
        },
        Answer::Picture {
            bytes: Picture::new(vec![1, 2]).unwrap(),
        },
        Answer::NoPicture,
        Answer::Digest {
            revision: 6,
            to: 5,
            sha256: [7; 32],
        },
        Answer::Renamed { revision: Some(6) },
        Answer::Renamed { revision: None },
        Answer::Deleting { is_any_gone: true },
        Answer::Deleting { is_any_gone: false },
        Answer::Done,
        Answer::Created { object: 3 },
        Answer::Canceled { left: None },
        Answer::NotSent {
            problem: Problem::Full,
            left: Some(3),
        },
        Answer::Data { bytes: piece(1) },
        Answer::Working,
        Answer::Changed,
        Answer::Called {
            name: Text::new("Pixel"),
        },
    ];
    let accesses = [
        Access::Nothing,
        Access::AllFiles,
        Access::Photos,
        Access::ChosenPhotos,
    ];
    // One for each ability, so that none can trade places with another.
    let storages: Vec<_> = (0..5)
        .map(|number| StorageInfo {
            abilities: Abilities {
                send: number == 0,
                create_folder: number == 1,
                rename: number == 2,
                move_items: number == 3,
                delete: number == 4,
            },
            ..storage.clone()
        })
        .collect();
    answers.extend(accesses.map(|access| Answer::Storages {
        access,
        storages: storages.clone(),
    }));
    let reasons = [Farewell::Stopped, Farewell::Removed, Farewell::Ended];
    answers.extend(reasons.map(|reason| Answer::Goodbye { reason }));
    let problems = [
        Problem::NotFound,
        Problem::WrongKind,
        Problem::NotShared,
        Problem::Denied,
        Problem::Changed,
        Problem::Taken,
        Problem::BadName,
        Problem::Full,
        Problem::FileTooLarge,
        Problem::StorageGone,
        Problem::Unsupported,
        Problem::NotEmpty,
        Problem::PartlyDeleted,
        Problem::Busy,
        Problem::Other,
    ];
    answers.extend(problems.map(|problem| Answer::Failed { problem }));
    answers
}

/// All messages as bytes, without their length.
fn bodies() -> Vec<(bool, Vec<u8>)> {
    let requests = requests().into_iter().map(|r| (true, r.encode().unwrap()));
    let answers = answers().into_iter().map(|a| (false, a.encode().unwrap()));
    let messages = requests.chain(answers);
    messages
        .map(|(is_request, bytes)| (is_request, bytes[HEADER..].to_vec()))
        .collect()
}

/// Whatever can be read must be written in the same way again.
fn check(is_request: bool, body: &[u8]) -> bool {
    let again = if is_request {
        Request::decode(body).map(|message| message.encode())
    } else {
        Answer::decode(body).map(|message| message.encode())
    };
    let Ok(again) = again else {
        return false;
    };
    assert_eq!(&again.unwrap()[HEADER..], body);
    true
}

#[test]
fn every_message_arrives_as_it_was_sent() {
    for request in requests() {
        let bytes = request.encode().unwrap();
        let mut frames = Frames::new(MAX_BODY);
        frames.push(&bytes);
        assert_eq!(
            Request::decode(frames.next().unwrap().unwrap()),
            Ok(request)
        );
        assert_eq!(frames.next(), Ok(None));
        assert!(!frames.is_inside());
    }
    for answer in answers() {
        let bytes = answer.encode().unwrap();
        assert_eq!(Answer::decode(&bytes[HEADER..]), Ok(answer));
    }
}

/// If this fails, the format has changed, and released versions can't read it. Add a new
/// version instead.
#[test]
fn version_1_stays_as_it_is() {
    let mut text = String::new();
    for (is_request, body) in bodies() {
        let side = if is_request { "Mac" } else { "phone" };
        let hex = body.iter().fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        });
        let _ = writeln!(text, "{side} {hex}");
    }
    let hello = Hello::new(1, 1).unwrap();
    for hello in [hello, hello.to_pair()] {
        let _ = writeln!(text, "hello {:02x?}", hello.encode());
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/version-1.txt");
    if std::env::var_os("WRITE_VERSION_1").is_some() {
        std::fs::write(path, &text).unwrap();
    }
    assert_eq!(std::fs::read_to_string(path).unwrap(), text);
}

#[test]
fn every_message_is_described() {
    let text = include_str!("../../docs/wifi-messages.md");
    let (from_mac, from_phone) = text.split_once("## What the phone says").unwrap();
    for (kinds, text) in [(Request::KINDS, from_mac), (Answer::KINDS, from_phone)] {
        for (kind, name) in kinds {
            let row = format!("| `{kind:02x}` | `{name}` |");
            assert_eq!(text.matches(&row).count(), 1, "{row}");
        }
        assert_eq!(text.matches("\n| `").count(), kinds.len());
    }
    let (_, numbers) = from_phone.split_once("## Numbers with a meaning").unwrap();
    for choices in [
        Access::CHOICES,
        Direction::CHOICES,
        Farewell::CHOICES,
        Problem::CHOICES,
    ] {
        let rows = choices
            .iter()
            .map(|(kind, name)| format!("| {kind} | `{name}`: "));
        let (first, last) = (
            rows.clone().next().unwrap(),
            rows.clone().next_back().unwrap(),
        );
        let table = &numbers[numbers.find(&first).unwrap()..];
        let table = table.split("\n\n").next().unwrap();
        assert!(
            table
                .lines()
                .zip(rows)
                .all(|(line, row)| line.starts_with(&row))
        );
        assert_eq!(table.lines().count(), choices.len(), "{last}");
    }
    assert_eq!(PAGE_AFTER.as_millis(), 500);
    assert!(text.contains("after half a second at the latest"));
    for time in [BUSY_FOR, WORKING_EVERY, PING_EVERY, LOST_AFTER] {
        assert!(text.contains(&format!("| {} seconds", time.as_secs())));
    }
    assert!(text.contains(&format!("| {} minutes", LONGEST_ANSWER.as_secs() / 60)));
    assert!(text.contains(&format!("keeps up to {MAX_LISTS} lists")));
    // The tests above really have all of them.
    let mut seen: Vec<_> = bodies().iter().map(|(_, body)| body[0]).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), Request::KINDS.len() + Answer::KINDS.len());
}

#[test]
fn a_message_that_is_cut_off_or_too_long_is_refused() {
    for (is_request, body) in bodies() {
        // The last field of these is as long as the message.
        let is_open = [0x3f, 0x96, 0xbf].contains(&body[0]);
        for end in 0..body.len() {
            assert!(!check(is_request, &body[..end]) || (is_open && end > 1));
        }
        let longer = [&*body, &[0]].concat();
        assert!(!check(is_request, &longer) || is_open);
        assert!(!check(!is_request, &body), "both sides have {body:?}");
    }
    assert_eq!(Request::decode(&[0x77]), Err(FormatError::Unknown));
    assert_eq!(Answer::decode(&[]), Err(FormatError::Invalid));
}

/// Changes messages at random. `messages/fuzz` does it for longer, and looks at which code
/// was reached.
#[test]
fn changed_messages_are_read_or_refused() {
    let mut random = Random(1);
    let bodies = bodies();
    let mut readable = 0;
    for _ in 0..200_000 {
        let (is_request, mut body) = bodies[random.below(bodies.len())].clone();
        for _ in 0..=random.below(3) {
            let place = random.below(body.len());
            match random.below(4) {
                0 => body[place] ^= 1 << random.below(8),
                1 => body[place] = [0, 1, 0x7f, 0x80, 0xff][random.below(5)],
                2 => body.insert(place, body[random.below(place + 1)]),
                _ if body.len() > 1 => drop(body.remove(place)),
                _ => {}
            }
        }
        readable += u32::from(check(is_request, &body));
    }
    assert!(readable > 10_000, "{readable}");
}

struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % end as u64).unwrap()
    }
}

#[test]
fn names_cannot_lead_anywhere() {
    for wrong in ["", ".", "..", "a/b", "/", "a\0"] {
        assert_eq!(Name::new(wrong), None, "{wrong:?}");
        let mut body = vec![0x21];
        body.extend([0; 16]);
        body.extend(u16::try_from(wrong.len()).unwrap().to_be_bytes());
        body.extend(wrong.as_bytes());
        assert_eq!(Request::decode(&body), Err(FormatError::Invalid));
    }
    assert_eq!(Name::new("a".repeat(Name::MAX + 1)), None);
    for odd in ["...", "a\nb", "\u{202e}gpj.exe", &"ß".repeat(Name::MAX / 2)] {
        assert_eq!(name(odd).as_str(), odd);
    }
}

#[test]
fn texts_dates_and_parts_have_limits() {
    let text = Text::new(&"ß".repeat(Text::MAX));
    assert_eq!(text.as_str().chars().count(), Text::MAX / 2);
    assert_eq!(
        Text::new(&format!("a{}", text.as_str())).as_str().len(),
        Text::MAX - 1
    );

    for (seconds, offset) in [(i64::MAX, 0), (i64::MIN, 0), (0, 1_081), (0, i16::MIN)] {
        assert_eq!(Date::new(seconds, offset), None);
    }
    assert_eq!((Part::new(0), Part::new(MAX_PART + 1)), (None, None));
    assert_eq!(part(MAX_PART).get(), MAX_PART);
    assert_eq!(Piece::new(vec![]), None);
    assert_eq!(Piece::new(vec![0; Piece::MAX + 1]), None);
    assert_eq!(Picture::new(vec![0; Picture::MAX + 1]), None);
}

#[test]
fn the_largest_messages_fit() {
    let bytes = Piece::new(vec![1; Piece::MAX]).unwrap();
    assert!(Answer::Data { bytes }.encode().is_ok());
    let bytes = Picture::new(vec![1; Picture::MAX]).unwrap();
    assert!(Answer::Picture { bytes }.encode().is_ok());

    let long = Item {
        name: name(&"a".repeat(255)),
        ..item()
    };
    let items = |count| page(vec![long.clone(); count], None);
    assert!(items(MAX_ITEMS).encode().is_ok());
    assert_eq!(items(MAX_ITEMS + 1).encode(), Err(FormatError::TooLarge));
    let long = Item {
        name: name(&"a".repeat(Name::MAX)),
        ..item()
    };
    let items = vec![long; MAX_ITEMS];
    assert_eq!(
        page(items.clone(), None).encode(),
        Err(FormatError::TooLarge)
    );
    // So the phone takes as many as fit.
    let mut left = VecDeque::from(items);
    let mut count = 0;
    while !left.is_empty() {
        let items = take_page(&mut left);
        count += items.len();
        assert!(items.len() > 400 || left.is_empty());
        assert!(page(items, Some(u32::MAX)).encode().is_ok());
    }
    assert_eq!(count, MAX_ITEMS);
    let mut many = VecDeque::from(vec![item(); MAX_ITEMS + 1]);
    assert_eq!(take_page(&mut many).len(), MAX_ITEMS);
    assert_eq!(many.len(), 1);
}

#[test]
fn a_list_that_only_claims_to_be_long_is_refused() {
    assert_eq!(
        Answer::decode(&[0x92, 0xff, 0xff]),
        Err(FormatError::TooLarge)
    );
    assert_eq!(Answer::decode(&[0x92, 3, 0xe8]), Err(FormatError::Invalid));
}

#[test]
fn messages_are_put_together_from_any_portions() {
    let sent = requests();
    let bytes: Vec<u8> = sent.iter().flat_map(|r| r.encode().unwrap()).collect();
    for size in [1, 2, 3, 5, 100, bytes.len()] {
        let mut frames = Frames::new(1_000);
        let mut received = Vec::new();
        for portion in bytes.chunks(size) {
            frames.push(portion);
            while let Some(body) = frames.next().unwrap() {
                received.push(Request::decode(body).unwrap());
            }
        }
        assert_eq!(received, sent);
        assert!(!frames.is_inside());
        frames.push(&[0, 0]);
        assert_eq!(frames.next(), Ok(None));
        assert!(frames.is_inside());
    }
}

#[test]
fn a_message_that_is_too_large_ends_the_reading() {
    for (length, most, error) in [
        (0, 10, FormatError::Invalid),
        (11, 10, FormatError::TooLarge),
        (u32::MAX, usize::MAX, FormatError::TooLarge),
    ] {
        let mut frames = Frames::new(most);
        frames.push(&length.to_be_bytes());
        assert_eq!(frames.next(), Err(error));
        // Even if the rest could be read.
        frames.push(&Request::Ping.encode().unwrap());
        assert_eq!(frames.next(), Err(FormatError::Invalid));
    }
    let mut frames = Frames::new(Hello::MAX);
    frames.push(&Hello::OURS.encode());
    assert!(frames.next().unwrap().is_some());
    frames.set_most(MAX_BODY);
    frames.push(&Request::Data { bytes: piece(100) }.encode().unwrap());
    assert!(frames.next().unwrap().is_some());
}

#[test]
fn both_sides_agree_on_a_version() {
    use Agreement::{UpdateOther, UpdateThis, Version};
    for (ours, theirs, expected) in [
        ((1, 1), (1, 1), Version(1)),
        // A newer app that still understands the older one.
        ((1, 1), (1, 4), Version(1)),
        ((2, 3), (1, 5), Version(3)),
        // And one that doesn't.
        ((1, 1), (2, 4), UpdateThis),
        ((3, 7), (1, 2), UpdateOther),
    ] {
        let hello = |(oldest, newest)| Hello::new(oldest, newest).unwrap();
        let (ours, theirs) = (hello(ours), hello(theirs));
        assert_eq!(ours.agree(theirs), expected);
        let other = match expected {
            UpdateThis => UpdateOther,
            UpdateOther => UpdateThis,
            same @ Version(_) => same,
        };
        assert_eq!(theirs.agree(ours), other);
    }
    assert_eq!((Hello::new(0, 1), Hello::new(2, 1)), (None, None));
}

#[test]
fn the_hello_of_a_later_version_can_be_read() {
    let bytes = Hello::new(1, 2).unwrap().encode();
    let mut body = bytes[HEADER..].to_vec();
    body.extend(b"something new");
    assert_eq!(Hello::decode(&body), Ok(Hello::new(1, 2).unwrap()));
    let to_pair = Hello::OURS.to_pair().encode();
    assert!(Hello::decode(&to_pair[HEADER..]).unwrap().wants_to_pair());
    assert_ne!(Hello::decode(&to_pair[HEADER..]), Ok(Hello::OURS));

    body.resize(Hello::MAX + 1, 0);
    assert_eq!(Hello::decode(&body), Err(FormatError::TooLarge));
    assert_eq!(Hello::decode(b"HTTP/1.1"), Err(FormatError::Unknown));
    assert_eq!(
        Hello::decode(b"Frgt\0\0\0\x01\0"),
        Err(FormatError::Invalid)
    );
    assert_eq!(Hello::decode(&bytes[HEADER..10]), Err(FormatError::Invalid));
}

fn goodbye() -> Request {
    Request::Goodbye {
        reason: Farewell::Ended,
    }
}

fn send(size: u64) -> Request {
    Request::Send {
        folder: TOP,
        name: name("a"),
        size,
        modified: None,
    }
}

fn data(length: usize) -> Request {
    Request::Data {
        bytes: piece(length),
    }
}

fn write(length: u32) -> Request {
    Request::Write {
        length: part(length),
    }
}

/// Feeds requests, and returns the number of the first one that is refused.
fn first_refused(requests: &[Request]) -> Option<usize> {
    let mut order = Requests::default();
    requests
        .iter()
        .position(|request| order.accept(request).is_err())
}

#[test]
fn a_file_is_sent_in_the_right_order() {
    let resume = |from| Request::Resume {
        file: FILE,
        revision: 6,
        from,
        size: 5,
        modified: None,
    };
    let list = Request::List { folder: TOP };
    // Others can come between the parts.
    let fine = [
        send(5),
        list.clone(),
        write(3),
        data(1),
        data(2),
        list.clone(),
        write(2),
        data(2),
        Request::Finish,
        send(0),
        Request::Finish,
        resume(5),
        Request::Finish,
        resume(3),
        Request::Cancel { keep: true },
        list.clone(),
        send(5),
        write(3),
        // The Mac can always go, also in the middle of a part.
        goodbye(),
    ];
    assert_eq!(first_refused(&fine), None);

    for (wrong, at) in [
        (vec![data(1)], 0),
        (vec![write(1)], 0),
        (vec![Request::Finish], 0),
        (vec![Request::Cancel { keep: true }], 0),
        (vec![resume(6)], 0),
        (vec![send(5), send(5)], 1),
        (vec![send(5), resume(0)], 1),
        (vec![send(5), write(6)], 1),
        (vec![send(5), write(3), data(4)], 2),
        (vec![send(5), write(3), data(2), list.clone()], 3),
        (
            vec![send(5), write(3), data(2), Request::Cancel { keep: true }],
            3,
        ),
        (vec![send(5), write(3), data(3), Request::Finish], 3),
        (vec![goodbye(), list], 1),
    ] {
        assert_eq!(first_refused(&wrong), Some(at), "{wrong:?}");
    }
}

#[test]
fn after_a_failed_part_another_file_can_be_sent() {
    let mut order = Requests::default();
    for request in [send(5), write(3), data(3)] {
        assert!(!order.waits_for_data());
        order.accept(&request).unwrap();
        order
            .waits_for_data()
            .then(|| order.accept(&data(3)).unwrap());
        if !matches!(request, Request::Send { .. }) {
            break;
        }
    }
    order.not_sent();
    assert_eq!(order.accept(&write(2)), Err(FormatError::OutOfOrder));
    assert_eq!(order.accept(&send(1)), Ok(()));
}

#[test]
fn only_a_folder_can_be_deleted_in_parts() {
    let deleting = Answer::Deleting { is_any_gone: true };
    let accepts = |request: &Request| Answers::to(request).accept(&deleting).is_ok();
    let go_on = |revision, goes_on| Request::Delete {
        item: FILE,
        revision,
        goes_on,
    };
    let delete = |revision| go_on(revision, false);
    let request = |revision, goes_on| Requests::default().accept(&go_on(revision, goes_on));
    assert_eq!(request(None, true), Ok(()));
    assert_eq!(request(Some(1), false), Ok(()));
    assert_eq!(request(Some(1), true), Err(FormatError::Invalid));
    assert!(accepts(&delete(None)));
    assert!(!accepts(&delete(Some(1))) && !accepts(&Request::Ping));
    for revision in [None, Some(1)] {
        let mut order = Answers::to(&delete(revision));
        assert_eq!(order.accept(&Answer::Done), Ok(()));
        assert!(order.is_complete());
    }
    let mut order = Answers::to(&delete(None));
    order.accept(&deleting).unwrap();
    assert!(order.is_complete());
}

#[test]
fn only_answers_that_fit_are_accepted() {
    let items = |count, more| page(vec![item(); count], more);
    let reading = Answer::Reading {
        size: 9,
        modified: None,
        revision: 0,
        just_changed: false,
    };
    let data = |length| Answer::Data {
        bytes: piece(length),
    };
    let failed = Answer::Failed {
        problem: Problem::Changed,
    };
    let not_sent = Answer::NotSent {
        problem: Problem::Full,
        left: None,
    };
    let digest = Request::Digest {
        file: FILE,
        from: 4,
        to: 9,
    };
    let digest_to = |to| Answer::Digest {
        revision: 0,
        to,
        sha256: [0; 32],
    };
    let list = Request::List { folder: TOP };
    let read_from = |from| Request::Read {
        file: FILE,
        from,
        length: part(4),
    };
    let read = read_from(0);
    let bye = Answer::Goodbye {
        reason: Farewell::Ended,
    };
    for (request, answers) in [
        (&list, vec![Answer::Working, items(2, Some(1))]),
        (&Request::More { list: 1 }, vec![items(0, None)]),
        (&list, vec![items(0, Some(1))]),
        (&list, vec![failed.clone()]),
        (&read, vec![reading.clone(), data(1), data(3), Answer::Done]),
        // The file ends before the part does, or before it begins.
        (&read_from(8), vec![reading.clone(), data(1), Answer::Done]),
        (&read_from(9), vec![reading.clone(), Answer::Done]),
        (&read_from(u64::MAX), vec![reading.clone(), Answer::Done]),
        (
            &read,
            vec![reading.clone(), data(1), Answer::Changed, failed.clone()],
        ),
        (&read, vec![failed.clone()]),
        (&digest, vec![digest_to(5)]),
        (&digest, vec![digest_to(9)]),
        (&digest, vec![failed.clone()]),
        (&write(1), vec![Answer::Done]),
        (&write(1), vec![not_sent.clone()]),
        (&Request::Finish, vec![Answer::Created { object: 1 }]),
        (&Request::Ping, vec![Answer::Done]),
    ] {
        let mut order = Answers::to(request);
        for answer in answers {
            assert!(!order.is_complete());
            assert_eq!(order.accept(&answer), Ok(()), "{request:?} {answer:?}");
        }
        assert!(order.is_complete());
        assert_eq!(order.accept(&Answer::Changed), Ok(()));
        assert_eq!(order.accept(&Answer::Done), Err(FormatError::OutOfOrder));
    }
    for (request, answers) in [
        (&list, vec![Answer::Done]),
        (&list, vec![items(1, None), items(1, None)]),
        (&read, vec![data(1)]),
        // Bytes are missing.
        (&read, vec![reading.clone(), Answer::Done]),
        (&read, vec![reading.clone(), data(3), Answer::Done]),
        (&read_from(8), vec![reading.clone(), data(2)]),
        (&read_from(9), vec![reading.clone(), data(1)]),
        // Nothing comes after the farewell.
        (&list, vec![bye.clone(), items(1, None)]),
        (&list, vec![bye, Answer::Working]),
        (&read, vec![reading.clone(), data(5)]),
        (&read, vec![reading.clone(), reading]),
        // Without a single byte, the Mac would ask again for ever.
        (&digest, vec![digest_to(4)]),
        (&digest, vec![digest_to(10)]),
        (&write(1), vec![failed]),
        (&Request::Finish, vec![Answer::Done]),
        (&Request::Storages, vec![Answer::Child { item: None }]),
        (&Request::Ping, vec![not_sent]),
        (&goodbye(), vec![Answer::Done]),
    ] {
        let mut order = Answers::to(request);
        let (wrong, before) = answers.split_last().unwrap();
        for answer in before {
            order.accept(answer).unwrap();
        }
        assert!(order.accept(wrong).is_err(), "{request:?} {wrong:?}");
    }
}

/// These can't be made with the types of this crate, so they are written by hand.
#[test]
fn whatever_is_beyond_a_limit_is_refused() {
    let text = |length: usize| {
        let length_field = u16::try_from(length).unwrap().to_be_bytes();
        [&length_field[..], &vec![b'a'; length]].concat()
    };
    let phone = |length| [&[0x90][..], &text(length), &text(1)].concat();
    let create = |length| [&[0x20][..], &[0; 9], &text(length)].concat();
    let storages = |count: u8| {
        let one = [&[0; 8][..], &text(1), &[0; 1 + 8 + 8 + 5]].concat();
        [&[0x91, 0, 0, count][..], &one.repeat(count.into())].concat()
    };
    let items = |count: usize| {
        let one = [&[0; 8][..], &text(1), &[0, 0]].concat();
        let count_field = u16::try_from(count).unwrap().to_be_bytes();
        [&[0x92][..], &count_field, &one.repeat(count), &[0; 7]].concat()
    };
    let read = |length: u32| [&[0x14][..], &[0; 24], &length.to_be_bytes()].concat();
    let write = |length: u32| [&[0x32][..], &length.to_be_bytes()].concat();
    let thumbnail = |edge: u8| [&[0x15][..], &[0; 17], &[edge]].concat();
    let bytes = |kind: u8, length: usize| [&[kind][..], &vec![0; length]].concat();
    let send = |seconds: i64, offset: i16| {
        let date = [&seconds.to_be_bytes()[..], &offset.to_be_bytes()].concat();
        [&[0x30][..], &[0; 9], &text(1), &[0; 8], &[1], &date].concat()
    };
    for (is_request, fits, too_much) in [
        (false, phone(Text::MAX), phone(Text::MAX + 1)),
        (true, create(Name::MAX), create(Name::MAX + 1)),
        (true, create(1), create(0)),
        (false, storages(32), storages(33)),
        (false, items(MAX_ITEMS), items(MAX_ITEMS + 1)),
        (true, read(MAX_PART), read(MAX_PART + 1)),
        (true, read(1), read(0)),
        (true, write(MAX_PART), write(MAX_PART + 1)),
        (true, thumbnail(1), thumbnail(0)),
        (true, bytes(0x3f, Piece::MAX), bytes(0x3f, Piece::MAX + 1)),
        (false, bytes(0xbf, Piece::MAX), bytes(0xbf, Piece::MAX + 1)),
        (false, bytes(0xbf, 1), bytes(0xbf, 0)),
        (
            false,
            bytes(0x96, Picture::MAX),
            bytes(0x96, Picture::MAX + 1),
        ),
        (true, send(0, 18 * 60), send(0, 18 * 60 + 1)),
        (true, send(0, -18 * 60), send(0, -18 * 60 - 1)),
        (true, send(253_370_764_799, 0), send(253_370_764_800, 0)),
        (true, send(-62_135_596_800, 0), send(-62_135_596_801, 0)),
    ] {
        assert!(
            check(is_request, &fits),
            "{:x?}",
            &fits[..20.min(fits.len())]
        );
        assert!(!check(is_request, &too_much), "{:x}", too_much[0]);
    }
}

#[test]
fn the_times_fit_together() {
    // One lost message doesn't end the connection.
    assert!(2 * WORKING_EVERY < LOST_AFTER);
    assert!(2 * PING_EVERY < LOST_AFTER);
    assert!(LOST_AFTER < LONGEST_ANSWER);
}

/// Every request that is answered can also fail, so the phone never has to stay silent.
#[test]
fn every_request_can_fail() {
    for request in requests() {
        let failed = Answer::Failed {
            problem: Problem::Other,
        };
        let not_sent = Answer::NotSent {
            problem: Problem::Other,
            left: None,
        };
        let can_fail = [failed, not_sent]
            .iter()
            .filter(|answer| Answers::to(&request).accept(answer).is_ok())
            .count();
        assert_eq!(can_fail, usize::from(request.is_answered()), "{request:?}");
    }
}
