// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What each test measures, how, how often, and what its results mean.
//!
//! The tool, its reports and `docs/hardware-tests.md` all use this text, so they can't
//! contradict each other.

use std::fmt::Write;

/// A question that a report answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Q {
    Lists,
    Copies,
    SandboxLists,
    SandboxCopies,
    HeldRecognised,
    HeldNamed,
    StepsWork,
    FixConnection,
    BigToPhone,
    BigToMac,
    Continues,
    ContinuedIntact,
    RestartsCleanly,
    UploadContinues,
    PreviewTime,
    BrowseTime,
    CopySpeed,
    ThumbJpeg,
    ThumbHeic,
    ThumbPng,
    ThumbMp4,
    ChangeInternal,
    ChangeCard,
    SeenInternal,
    SeenCard,
    LockApart,
    PlayStart,
    PlaySteady,
    PlayJump,
    PlayDuringCopy,
    PlayForReal,
    SecondStops,
    FirstUndisturbed,
    SecondNamesFirst,
}

pub struct Question {
    pub id: Q,
    pub text: &'static str,
    pub passed: &'static str,
    pub failed: &'static str,
    /// Apart from tests that were skipped or that the phone doesn't support.
    pub not_decided: &'static str,
}

pub struct Test {
    /// As in `docs/requirements.md`. 0 is what the others need.
    pub number: u8,
    pub title: &'static str,
    pub measures: &'static str,
    pub how: &'static str,
    pub times: &'static str,
    /// Somebody has to do something with the phone or the Mac.
    pub needs_hands: bool,
    pub questions: &'static [Question],
}

const TOO_FEW: &str =
    "There were fewer than 3 measurements, or they are on both sides of the limit";

pub const TESTS: &[Test] = &[
    Test {
        number: 0,
        title: "Connecting, reading and small copies",
        measures: "Whether the basics work on this phone, which all other tests need, and how fast folders are read.",
        how: "Reads the top folder. If you allow it, also counts what is in the folders DCIM/Camera, Download and Pictures, and measures the time. Copies a 3 MB test file to the phone and back, and compares every byte.",
        times: "3 times",
        needs_hands: false,
        questions: &[
            Question {
                id: Q::Lists,
                text: "Can folders be read?",
                passed: "Every try worked",
                failed: "A try failed, or the phone couldn't be opened for another reason than being locked, unplugged or in use",
                not_decided: "Never",
            },
            Question {
                id: Q::Copies,
                text: "Does a small file arrive in both directions?",
                passed: "Every copy was the same as the original",
                failed: "A copy failed or was different",
                not_decided: "Never",
            },
        ],
    },
    Test {
        number: 1,
        title: "USB access from inside the App Sandbox",
        measures: "Whether macOS lets an app with the permissions of the App Store version use the phone.",
        how: "The same as test 0, but only in the sandboxed build of this tool, which has exactly the permissions of the App Store version. The tool first checks that the sandbox is really on.",
        times: "3 times",
        needs_hands: false,
        questions: &[
            Question {
                id: Q::SandboxLists,
                text: "Can a sandboxed app read folders?",
                passed: "Every try worked inside the sandbox",
                failed: "A try failed inside the sandbox, or the phone couldn't be opened, as in test 0",
                not_decided: "It isn't clear whether the sandbox was on",
            },
            Question {
                id: Q::SandboxCopies,
                text: "Can a sandboxed app copy a file in both directions?",
                passed: "Every copy was the same as the original",
                failed: "A copy failed or was different",
                not_decided: "It isn't clear whether the sandbox was on",
            },
        ],
    },
    Test {
        number: 2,
        title: "When macOS or another app holds the phone",
        measures: "Which program takes the phone after it is plugged in, whether Freight Commander notices, and whether the steps that Freight Commander shows free it again.",
        how: "You plug the phone in with Photos and Image Capture closed, then with Photos open, then with Image Capture open. For 10 seconds the tool only looks at what macOS says about who uses the phone. Then it tries to connect once a second, up to 30 times. If the phone is still in use, you quit the other apps, and if that doesn't help, plug the phone in again. The tool never stops a program.",
        times: "2 times for each of the 3 situations",
        needs_hands: true,
        questions: &[
            Question {
                id: Q::HeldRecognised,
                text: "Is a phone that something else holds reported as \"in use\"?",
                passed: "Every failed try to connect, while something held the phone, said \"in use\"",
                failed: "A try said something else",
                not_decided: "Nothing held the phone while the tool tried to connect",
            },
            Question {
                id: Q::HeldNamed,
                text: "Can the program that holds the phone be named?",
                passed: "macOS named it at every failed try",
                failed: "macOS didn't name it at one or more tries",
                not_decided: "Nothing held the phone while the tool tried to connect",
            },
            Question {
                id: Q::StepsWork,
                text: "Do the steps free the phone (quit the other apps, plug in again)?",
                passed: "They did every time the phone stayed in use",
                failed: "The phone was still in use afterwards",
                not_decided: "The phone never stayed in use for 30 tries",
            },
            Question {
                id: Q::FixConnection,
                text: "Can the Homebrew version free the phone with one click?",
                passed: "-",
                failed: "-",
                not_decided: "Always \"not tested\": this tool never stops a program",
            },
        ],
    },
    Test {
        number: 3,
        title: "Files over 4 GB",
        measures: "Whether a file that is larger than 4 GiB arrives complete, and how fast.",
        how: "Copies a 4.4 GB test file to the phone and back to the Mac. Compares every byte with the original, which is stricter than opening the file.",
        times: "2 times in each direction",
        needs_hands: false,
        questions: &[
            Question {
                id: Q::BigToPhone,
                text: "From the Mac to the phone?",
                passed: "Every copy was complete, and the same when it came back",
                failed: "A copy failed",
                not_decided: "The file that came back was different, which can be the fault of either direction, or the file was smaller than 4 GiB",
            },
            Question {
                id: Q::BigToMac,
                text: "From the phone to the Mac?",
                passed: "Every copy was the same as the original",
                failed: "A copy failed or was different",
                not_decided: "No file could be sent to the phone first, or it was smaller than 4 GiB",
            },
        ],
    },
    Test {
        number: 4,
        title: "Continuing a copy from the phone",
        measures: "Whether a copy that was interrupted by unplugging goes on where it stopped.",
        how: "You unplug the phone when half of the 4.4 GB file has arrived, and plug it in again. The tool copies the file again, notes at which byte it goes on, and compares every byte with the original.",
        times: "2 times",
        needs_hands: true,
        questions: &[
            Question {
                id: Q::Continues,
                text: "Does the copy go on where it stopped?",
                passed: "Every time",
                failed: "It started again, or couldn't be completed",
                not_decided: "The copy was already complete when the phone was unplugged",
            },
            Question {
                id: Q::ContinuedIntact,
                text: "Is the result the same as the original?",
                passed: "Every time",
                failed: "A result was different",
                not_decided: "No interrupted copy was completed",
            },
        ],
    },
    Test {
        number: 5,
        title: "An interrupted copy to the phone",
        measures: "What an interrupted copy leaves on the phone, and whether copying again works.",
        how: "You unplug the phone when half of the 4.4 GB file has been sent, and plug it in again. The tool looks at what is left in its own folder, copies the file again, and reads it back to compare every byte.",
        times: "2 times",
        needs_hands: true,
        questions: &[
            Question {
                id: Q::RestartsCleanly,
                text: "Is there never a file that only looks complete, and does copying again work?",
                passed: "Every time",
                failed: "An incomplete file had its final name, or the second copy failed or was different",
                not_decided: "The copy was already complete when the phone was unplugged",
            },
            Question {
                id: Q::UploadContinues,
                text: "Can the copy go on where it stopped?",
                passed: "-",
                failed: "-",
                not_decided: "Always \"not tested\": Freight Commander starts such a file again",
            },
        ],
    },
    Test {
        number: 6,
        title: "Previews and folders during a copy",
        measures: "How long a preview and a folder take during a copy, and how much they slow it down.",
        how: "Reads the 4.4 GB file for 20 seconds without storing it, alternating between nothing else and a preview or a folder every 2 seconds. The previews are of the test pictures, and the folder is the tool's own.",
        times: "3 rounds with and 3 without, in turn",
        needs_hands: false,
        questions: &[
            Question {
                id: Q::PreviewTime,
                text: "Does a preview arrive within 2 seconds?",
                passed: "All did",
                failed: "More than half took longer",
                not_decided: TOO_FEW,
            },
            Question {
                id: Q::BrowseTime,
                text: "Is a folder read within 2 seconds?",
                passed: "All were",
                failed: "More than half took longer",
                not_decided: TOO_FEW,
            },
            Question {
                id: Q::CopySpeed,
                text: "Does the copy slow down by less than 10%?",
                passed: "The middle speeds differ by less than 10%",
                failed: "They differ by 10% or more, and by more than the rounds without requests differ among themselves",
                not_decided: "The rounds without requests differ by more than 10% among themselves, so the effect can't be told from chance",
            },
        ],
    },
    Test {
        number: 7,
        title: "Previews made by the phone",
        measures: "For which kinds of files the phone returns a small preview, how large it is, and how long it takes.",
        how: "Sends one small test file of each kind and asks for its preview. If you allow it, also asks for the previews of up to 5 of your newest files of each kind in DCIM/Camera. It only counts them, and measures the time.",
        times: "3 times for each test file",
        needs_hands: false,
        questions: &[
            Question {
                id: Q::ThumbJpeg,
                text: "JPEG?",
                passed: "The phone returned a picture every time",
                failed: "The phone returned something that isn't a picture",
                not_decided: "The phone returned one only sometimes, or the connection broke",
            },
            Question {
                id: Q::ThumbHeic,
                text: "HEIC?",
                passed: "As for JPEG",
                failed: "As for JPEG",
                not_decided: "As for JPEG",
            },
            Question {
                id: Q::ThumbPng,
                text: "PNG?",
                passed: "As for JPEG",
                failed: "As for JPEG",
                not_decided: "As for JPEG",
            },
            Question {
                id: Q::ThumbMp4,
                text: "MP4?",
                passed: "As for JPEG",
                failed: "As for JPEG",
                not_decided: "As for JPEG",
            },
        ],
    },
    Test {
        number: 8,
        title: "Renaming, moving and deleting",
        measures: "Whether changes work on the internal storage and on an SD card or another second storage, and whether the phone shows them.",
        how: "Creates 3 small files in the tool's own folder. Renames one, moves one into another folder and deletes one, and then reads the folders again. Then you look at the folder with the phone's Files app.",
        times: "3 times for each storage. You look once for each",
        needs_hands: true,
        questions: &[
            Question {
                id: Q::ChangeInternal,
                text: "Do changes work on the internal storage?",
                passed: "Every change was there when the folder was read again",
                failed: "A change was refused or wasn't there, or the connection broke",
                not_decided: "Not all 3 rounds were done",
            },
            Question {
                id: Q::SeenInternal,
                text: "Does the phone itself show them?",
                passed: "You saw what the tool described",
                failed: "You saw something else",
                not_decided: "Never",
            },
            Question {
                id: Q::ChangeCard,
                text: "Do changes work on the SD card or second storage?",
                passed: "As for the internal storage",
                failed: "As for the internal storage",
                not_decided: "As for the internal storage",
            },
            Question {
                id: Q::SeenCard,
                text: "Does the phone itself show them there?",
                passed: "As for the internal storage",
                failed: "As for the internal storage",
                not_decided: "Never",
            },
        ],
    },
    Test {
        number: 9,
        title: "Locking the phone during a copy",
        measures: "What Freight Commander sees when the phone is locked during a copy, compared with unplugging it.",
        how: "You lock the phone while the 4.4 GB file is copied to the Mac, and unlock it 20 seconds later. A copy that is complete within 10 seconds of locking shows nothing and doesn't count. The tool notes whether the copy goes on, what the phone answers, and whether macOS still lists it. It compares this with what it saw when you unplugged the phone, in tests 4 and 5 or here.",
        times: "2 times each",
        needs_hands: true,
        questions: &[Question {
            id: Q::LockApart,
            text: "Can locking be told apart from unplugging?",
            passed: "What the tool saw was different each time",
            failed: "It once looked the same",
            not_decided: "One of the two was not seen",
        }],
    },
    Test {
        number: 10,
        title: "Playing a large video from the phone",
        measures: "Whether the phone delivers data fast enough to play a 4.4 GB video of 80 Mbit/s, which is more than most phones record in 4K at 60 frames per second.",
        how: "Reads what a player would read: the beginning, the end, then the first 2 seconds of the video, which is the time to start. Then 30 seconds of the video, and works out whether a player would have had to wait. Then 1 second of it at 5 other places. The test file is no real video, so nothing is played.",
        times: "3 times alone, and 3 times during a copy",
        needs_hands: false,
        questions: &[
            Question {
                id: Q::PlayStart,
                text: "Would it start within 3 seconds?",
                passed: "Every time",
                failed: "More than half took longer",
                not_decided: TOO_FEW,
            },
            Question {
                id: Q::PlaySteady,
                text: "Would it play without waiting?",
                passed: "Every time",
                failed: "In more than half of the rounds a player would have had to wait",
                not_decided: "In some rounds, but not in more than half, or there were fewer than 3",
            },
            Question {
                id: Q::PlayJump,
                text: "Would it go on within 3 seconds after jumping ahead?",
                passed: "Every time",
                failed: "More than half took longer",
                not_decided: TOO_FEW,
            },
            Question {
                id: Q::PlayDuringCopy,
                text: "Would it also start in time and play without waiting during a copy? (Not needed to pass)",
                passed: "Every time",
                failed: "In more than half of the rounds it wouldn't",
                not_decided: "In some rounds, but not in more than half, or there were fewer than 3",
            },
            Question {
                id: Q::PlayForReal,
                text: "Does a real video play in Freight Commander?",
                passed: "-",
                failed: "-",
                not_decided: "Always \"not tested\": the tool plays nothing",
            },
        ],
    },
    Test {
        number: 11,
        title: "Two apps and one phone",
        measures: "What happens when a second app tries to connect while the first one is copying.",
        how: "While the 4.4 GB file is read and compared, a second copy of this tool tries to connect. It uses the same code as the terminal app and the Mac app. If the sandboxed build exists, it tries too. In the sandboxed build, you start the second one yourself.",
        times: "3 tries for each kind of second app",
        needs_hands: false,
        questions: &[
            Question {
                id: Q::SecondStops,
                text: "Does the second app say \"in use\"?",
                passed: "At every try",
                failed: "It connected, or said something else",
                not_decided: "It couldn't be started",
            },
            Question {
                id: Q::FirstUndisturbed,
                text: "Does the first app's copy go on undisturbed?",
                passed: "No error, and every byte was right",
                failed: "An error, or a wrong byte",
                not_decided: "There was no second app",
            },
            Question {
                id: Q::SecondNamesFirst,
                text: "Can the second app name the first?",
                passed: "At every try",
                failed: "Not at every try",
                not_decided: "It never said \"in use\"",
            },
        ],
    },
];

/// Everything above as text, for `docs/hardware-tests.md` and the command `explain`.
pub fn markdown() -> String {
    let mut out = String::new();
    for test in TESTS {
        let hands = if test.needs_hands {
            " (needs your hands)"
        } else {
            ""
        };
        let _ = write!(
            out,
            "### {}. {}{hands}\n\n**Measures:** {}\n\n**How:** {}\n\n**How often:** {}.\n\n\
             | Question | Passed | Failed | Not decided |\n|---|---|---|---|\n",
            test.number, test.title, test.measures, test.how, test.times
        );
        for question in test.questions {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} |",
                question.text, question.passed, question.failed, question.not_decided
            );
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_test_of_the_requirements_is_there_and_asks_something() {
        let numbers: Vec<_> = TESTS.iter().map(|test| test.number).collect();
        assert_eq!(numbers, (0..=11).collect::<Vec<_>>());
        let questions = || TESTS.iter().flat_map(|test| test.questions);
        assert!(TESTS.iter().all(|test| !test.questions.is_empty()));
        let ids: HashSet<_> = questions().map(|question| question.id).collect();
        assert_eq!(ids.len(), questions().count());
    }

    /// To update the page, replace that part with the output of
    /// `cargo run -p ferry-hardware-kit -- explain`.
    #[test]
    fn the_page_with_the_results_explains_the_tests_in_the_same_words() {
        let page = include_str!("../../docs/hardware-tests.md");
        assert!(page.contains(markdown().trim_end()));
    }
}
