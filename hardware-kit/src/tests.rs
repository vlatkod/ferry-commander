// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tests themselves. [`catalogue`](crate::catalogue) says what each one is for.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use ferry_core::{DevicePath, EntryKind, Storage};
use futures_executor::block_on;

use crate::catalogue::Q;
use crate::code::Code;
use crate::kit::{End, Kit, list};
use crate::phone::{Copying, Found, Reader};
use crate::stats::{megabytes, seconds, speed, speeds};
use crate::store::{BIG, CHANGES, MOVED, SAMPLES, SMALL};
use crate::verdict::{Outcome, Sign, Verdict, mostly, slowdown, told_apart, waiting, within};
use crate::world::{Action, Ask, Reply, Rival, Typed};

/// The largest file that a phone can describe without the additions for large files.
const FOUR_GIB: u64 = 1 << 32;

/// Lets a copy run undisturbed.
fn alone(_: &mut dyn crate::world::World, _: f64) -> bool {
    false
}

// Tests 0 and 1

pub fn basics(kit: &mut Kit) -> Result<(), End> {
    let result = basics_measured(kit);
    conclude_inside(kit);
    result
}

/// For when the phone couldn't even be opened. That is a result, unless a person could
/// have solved it.
pub fn not_opened(kit: &mut Kit, code: &Code) {
    if code.needs_a_person() {
        return;
    }
    let reason = format!("the phone couldn't be opened: {code}");
    kit.report.conclude(Q::Lists, Verdict::failed(&reason));
    kit.report.conclude(Q::Copies, Verdict::not_decided(reason));
    conclude_inside(kit);
}

fn conclude_inside(kit: &mut Kit) {
    let sandboxed = kit.report.facts.sandboxed;
    // Test 1 asks the same, but only the sandboxed build can answer it.
    for (question, inside) in [(Q::Lists, Q::SandboxLists), (Q::Copies, Q::SandboxCopies)] {
        let verdict = match sandboxed {
            Some(true) => match kit.report.answer(question) {
                Some(verdict) => verdict,
                None => continue,
            },
            Some(false) => Verdict::not_tested("this wasn't the sandboxed build"),
            None => Verdict::not_decided("it isn't clear whether the sandbox was on"),
        };
        kit.report.conclude(inside, verdict);
    }
}

fn basics_measured(kit: &mut Kit) -> Result<(), End> {
    let rounds = kit.plan.rounds;
    let session = kit.connect()?;
    let storage = crate::kit::internal(&session)?.id;
    let time_folder = |path: &DevicePath| -> Result<(usize, Duration), Code> {
        let start = Instant::now();
        let mut listing = block_on(session.list(storage, path))?;
        let mut count = 0;
        while let Some(page) = block_on(listing.next_page())? {
            count += page.len();
        }
        Ok((count + listing.unreadable(), start.elapsed()))
    };

    let top = DevicePath::new("/")?;
    let mut results = Vec::new();
    let mut times = Vec::new();
    for _ in 0..rounds {
        kit.check()?;
        let result = time_folder(&top);
        times.extend(result.as_ref().ok().map(|(_, time)| *time));
        results.push(result.map(|_| ()));
    }
    kit.report
        .measure(0, "Reading the top folder", seconds(&times));
    kit.report
        .conclude(Q::Lists, Verdict::every_time(&results, rounds));

    let text = "May the tool count the files in DCIM/Camera, Download and Pictures, and measure how \
                long that takes? It reads no files, and the report has only numbers.";
    if kit.world.ask(Ask::MayCount, text) == Reply::Yes {
        for (name, path) in [
            ("DCIM/Camera", "/DCIM/Camera"),
            ("Download", "/Download"),
            ("Pictures", "/Pictures"),
        ] {
            let path = DevicePath::new(path)?;
            let mut count = 0;
            let mut times = Vec::new();
            let mut problem = None;
            for _ in 0..rounds {
                kit.check()?;
                match time_folder(&path) {
                    Ok((items, time)) => {
                        count = items;
                        times.push(time);
                    }
                    Err(code) => problem = Some(code),
                }
            }
            let value = match problem {
                None => format!("{count} items, {}", seconds(&times)),
                Some(Code::NotFound) => "the phone doesn't have it".into(),
                Some(code) => code.to_string(),
            };
            kit.report
                .measure(0, format!("Reading the folder {name}"), value);
        }
    }
    kit.check()?;

    kit.folder()?;
    let mut results = Vec::new();
    for _ in 0..rounds {
        kit.check()?;
        let result = small_copy(kit);
        // Ctrl+C isn't a failure of the phone.
        kit.check()?;
        results.push(match result {
            Ok(()) => Ok(()),
            Err(End::Broken(code)) => Err(code),
            Err(end) => return Err(end),
        });
    }
    kit.report
        .conclude(Q::Copies, Verdict::every_time(&results, rounds));
    Ok(())
}

fn small_copy(kit: &mut Kit) -> Result<(), End> {
    let size = kit.plan.small;
    kit.delete(SMALL)?;
    kit.create(SMALL, size)?;
    kit.push(SMALL, &mut alone)?.result?;
    std::fs::remove_file(kit.work()?.join(SMALL))?;
    kit.pull(SMALL, &mut alone)?.result?;
    let is_same = kit.check_and_remove(SMALL, size)?;
    kit.delete(SMALL)?;
    if is_same {
        Ok(())
    } else {
        Err(Code::Other("the copy was different".into()).into())
    }
}

// Test 2

/// One failed try to connect.
struct Refused {
    code: Code,
    /// Who held the phone, by the name for the report. `None` if nothing did.
    holder: Option<String>,
}

const NOTHING_HELD_IT: &str = "nothing held the phone when the tool tried to connect";

/// Whether the core said "in use" whenever something held the phone.
fn held_recognised(refused: &[Refused]) -> Verdict {
    let held = || refused.iter().filter(|refused| refused.holder.is_some());
    // The same answer without a holder has another reason.
    let is_general = |code: &Code| {
        refused
            .iter()
            .any(|other| other.code == *code && other.holder.is_none())
    };
    match held().find(|refused| refused.code != Code::InUse) {
        Some(Refused { code, .. }) if is_general(code) => Verdict::not_decided(format!(
            "the phone gave \"{code}\" also when nothing held it"
        )),
        Some(Refused { code, .. }) => Verdict::failed(format!("a held phone gave \"{code}\"")),
        None if held().count() == 0 => Verdict::not_decided(NOTHING_HELD_IT),
        None => Verdict::passed(format!("all {} tries said \"in use\"", held().count())),
    }
}

pub fn held(kit: &mut Kit) -> Result<(), End> {
    kit.report.conclude(
        Q::FixConnection,
        Verdict::not_tested("this tool never stops a program"),
    );
    let mut refused = Vec::new();
    // Whether the steps helped, each time they were needed.
    let mut steps = Vec::new();
    let result = held_measured(kit, &mut refused, &mut steps);

    let held: Vec<_> = refused
        .iter()
        .filter(|refused| refused.holder.is_some())
        .collect();
    // Without a holder, "in use" is right too, but there is nothing to compare it with.
    let nameless = refused
        .iter()
        .filter(|refused| refused.code == Code::InUse && refused.holder.is_none())
        .count();
    kit.report
        .conclude(Q::HeldRecognised, held_recognised(&refused));
    kit.report.conclude(
        Q::HeldNamed,
        if nameless > 0 {
            Verdict::failed(format!(
                "macOS named nothing at {nameless} tries that said \"in use\""
            ))
        } else if held.is_empty() {
            Verdict::not_decided(NOTHING_HELD_IT)
        } else {
            Verdict::passed(format!("at all {} tries", held.len()))
        },
    );
    let worked = steps.iter().filter(|worked| **worked).count();
    kit.report.conclude(
        Q::StepsWork,
        if let (true, Err(End::NotOpened(code))) = (steps.is_empty(), &result) {
            Verdict::not_decided(format!(
                "the phone couldn't be opened, but the last reason was not \"in use\": {code}"
            ))
        } else if steps.is_empty() {
            Verdict::not_decided("the phone never stayed in use, so no steps were needed")
        } else if worked == steps.len() {
            Verdict::passed(format!("they helped each of {worked} times"))
        } else {
            Verdict::failed(format!("they helped {worked} of {} times", steps.len()))
        },
    );
    result
}

fn held_measured(
    kit: &mut Kit,
    refused: &mut Vec<Refused>,
    steps: &mut Vec<bool>,
) -> Result<(), End> {
    for (situation, action) in [
        ("Photos and Image Capture closed", Action::CloseApps),
        ("Photos open", Action::OpenPhotos),
        ("Image Capture open", Action::OpenImageCapture),
    ] {
        kit.world.act(action);
        kit.wait_until(|kit| {
            let photos = kit.world.is_open("Photos")?;
            let capture = kit.world.is_open("Image Capture")?;
            Some(
                photos == (action == Action::OpenPhotos)
                    && capture == (action == Action::OpenImageCapture),
            )
        })?;
        for _ in 0..kit.plan.hand_rounds {
            let mut story = Vec::new();
            let result = held_round(kit, refused, steps, &mut story);
            if !story.is_empty() {
                let what = format!("With {situation}");
                kit.report.measure(2, what, story.join(", "));
            }
            result?;
        }
    }
    Ok(())
}

/// Plugs the phone in once, and notes what happens.
fn held_round(
    kit: &mut Kit,
    refused: &mut Vec<Refused>,
    steps: &mut Vec<bool>,
    story: &mut Vec<String>,
) -> Result<(), End> {
    block_on(kit.manager.close(&kit.phone.id));
    kit.world.act(Action::Unplug);
    kit.wait_until(|kit| Some(!kit.is_listed()?))?;
    kit.world.act(Action::PlugIn);
    kit.wait_until(Kit::is_listed)?;

    // Only looks. Connecting could change who gets the phone.
    let mut last = None;
    let step = Duration::from_millis(500);
    let looks = kit.plan.look_for.as_millis() / step.as_millis();
    for look in 0..looks {
        let view = kit.world.usb(&kit.phone);
        let name = |holder: Option<crate::usb_view::Holder>| holder.map(|holder| holder.public);
        let held = (name(view.holder.clone()), name(view.holds_device));
        if last.as_ref() != Some(&held) {
            let at = Duration::from_millis(u64::try_from(look * step.as_millis()).unwrap_or(0));
            let text = match &held {
                (Some(holder), _) => format!("held by {holder}"),
                (None, Some(device)) => {
                    format!("free, although {device} holds the phone as a whole")
                }
                (None, None) => "held by nothing".into(),
            };
            if let Some(holder) = &view.holder {
                kit.world
                    .say(&format!("The phone is held by {}.", holder.name));
            }
            story.push(format!("after {:.1} s {text}", at.as_secs_f64()));
            last = Some(held);
        }
        kit.check()?;
        kit.world.pause(step);
    }

    let tries = kit.plan.tries;
    let mut is_free = try_until_free(kit, tries, refused, story)?;
    if !is_free {
        let hint = kit.in_use_hint();
        kit.world.say(&hint);
        for action in [Action::QuitApps, Action::PlugInAgain] {
            kit.world.act(action);
            is_free = try_until_free(kit, tries, refused, story)?;
            if is_free {
                story.push(match action {
                    Action::QuitApps => "quitting the other apps freed it".into(),
                    _ => "plugging it in again freed it".into(),
                });
                break;
            }
        }
        steps.push(is_free);
    }
    Ok(())
}

/// Tries to connect once a second. Returns whether it worked before the tries ran out.
/// Tries before the phone offers its files don't count, because that needs a person.
///
/// If the last try failed for another reason than "in use", that is an error: the steps
/// that free a phone are not meant for it.
fn try_until_free(
    kit: &mut Kit,
    tries: usize,
    refused: &mut Vec<Refused>,
    story: &mut Vec<String>,
) -> Result<bool, End> {
    let mut told = false;
    let mut count = 0;
    let mut first_answer = None;
    let mut last = Code::InUse;
    while count < tries {
        // Before trying, because afterwards the holder could be this tool.
        let holder = kit.world.usb(&kit.phone).holder.map(|holder| holder.public);
        let Err(code) = kit.try_open() else {
            let since = first_answer.map_or(Duration::ZERO, |first: Instant| first.elapsed());
            story.push(format!(
                "connected at try {}, {:.1} s after the first one",
                count + 1,
                since.as_secs_f64()
            ));
            return Ok(true);
        };
        last = code.clone();
        if matches!(code, Code::Gone | Code::NotReady) && holder.is_none() {
            if !told {
                kit.world.say(
                    "Unlock the phone and choose \"File transfer\" on it. (Or type s and Return to skip.)",
                );
                told = true;
            }
            if kit.is_hopeless() {
                return Err(End::NotOpened(last));
            }
        } else {
            first_answer.get_or_insert_with(Instant::now);
            count += 1;
            if count == 1 {
                story.push(format!("the first try gave \"{code}\""));
            }
            refused.push(Refused { code, holder });
        }
        kit.check()?;
        if kit.world.typed() == Some(Typed::Skip) {
            return Err(End::NotOpened(last));
        }
        kit.world.pause(Duration::from_secs(1));
    }
    story.push(format!("still not connected after {tries} tries"));
    if last == Code::InUse {
        Ok(false)
    } else {
        Err(End::NotOpened(last))
    }
}

// Test 3

pub fn big_files(kit: &mut Kit) -> Result<(), End> {
    kit.check_space()?;
    let size = kit.plan.big;
    let rounds = kit.plan.hand_rounds;
    let (mut to_phone, mut to_mac) = (Vec::new(), Vec::new());
    let (mut up, mut down) = (Vec::new(), Vec::new());
    let mut different = 0;
    let result = (|| {
        for _ in 0..rounds {
            kit.check()?;
            kit.delete(BIG)?;
            kit.world.say("Sending a large file to the phone.");
            let sent = kit.push_big(&mut alone)?;
            kit.check()?;
            to_phone.push(sent.result.clone());
            if sent.result.is_err() {
                continue;
            }
            up.push(speed(size, sent.time));
            kit.world.say("Copying it back to the Mac.");
            let got = kit.pull(BIG, &mut alone)?;
            kit.check()?;
            let mut result = got.result;
            if result.is_ok() {
                down.push(speed(size, got.time));
                if !kit.check_and_remove(BIG, size)? {
                    different += 1;
                    result = Err(Code::Other("the copy was different".into()));
                }
            }
            to_mac.push(result);
        }
        Ok(())
    })();

    let report = &mut kit.report;
    report.measure(3, "Size of the file", format!("{size} bytes"));
    report.measure(3, "Speed to the phone", speeds(&up));
    report.measure(3, "Speed to the Mac", speeds(&down));
    let small = || {
        Verdict::not_decided(
            "it worked, but the file was smaller than 4 GiB, so this proves nothing",
        )
    };
    let judge = |results: &[Result<(), Code>]| match Verdict::every_time(results, rounds) {
        verdict if verdict.outcome == Outcome::Passed && size <= FOUR_GIB => small(),
        verdict => verdict,
    };
    // An interrupted round says nothing about the phone.
    if !to_phone.is_empty() {
        let verdict = judge(&to_phone);
        let is_unclear = different > 0 && to_phone.iter().all(Result::is_ok);
        report.conclude(
            Q::BigToPhone,
            if is_unclear {
                Verdict::not_decided(
                    "a file came back different, which can be the fault of either direction",
                )
            } else {
                verdict
            },
        );
    }
    if to_mac.is_empty() && !to_phone.is_empty() {
        let reason = Verdict::not_decided("no file could be sent to the phone first");
        report.conclude(Q::BigToMac, reason);
    } else if !to_mac.is_empty() {
        report.conclude(Q::BigToMac, judge(&to_mac));
    }
    result
}

// Tests 4, 5 and 9

/// What the phone looks like right after a copy ended or while it goes on.
fn sign(kit: &mut Kit, copy: Option<Code>) -> Sign {
    let next = kit.try_open().err();
    let listed = kit.is_listed();
    Sign { copy, next, listed }
}

/// Which way a copy goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    ToMac,
    ToPhone,
}

/// Copies the large file while the person unplugs the phone. `None` if the copy was
/// complete before that. The phone is still unplugged afterwards.
fn unplugged_copy(kit: &mut Kit, way: Way) -> Result<Option<crate::kit::Moved>, End> {
    let at = kit.plan.unplug_at;
    kit.world.say(&format!(
        "A copy begins. When it is {:.0}% done, this tool asks you to unplug the phone.",
        at * 100.0
    ));
    let (mut told, mut skipped) = (false, false);
    let mut during = |world: &mut dyn crate::world::World, part: f64| {
        if !told && part >= at {
            world.act(Action::Unplug);
            told = true;
        }
        skipped |= world.typed() == Some(Typed::Skip);
        skipped
    };
    let moved = match way {
        Way::ToMac => kit.pull(BIG, &mut during)?,
        Way::ToPhone => kit.push_big(&mut during)?,
    };
    kit.check()?;
    if skipped {
        return Err(End::Skipped);
    }
    match &moved.result {
        Ok(()) => Ok(None),
        Err(code) if !told => Err(code.clone().into()),
        Err(code) => {
            let sign = sign(kit, Some(code.clone()));
            kit.unplugged.push(sign);
            Ok(Some(moved))
        }
    }
}

const TOO_LATE: &str = "the copy was complete before the phone was unplugged";

pub fn continuing(kit: &mut Kit) -> Result<(), End> {
    kit.need_big()?;
    let reader = kit.reader()?;
    let has_partial_reads = reader.has_partial_reads();
    reader.close();
    let size = kit.plan.big;
    let rounds = kit.plan.hand_rounds;
    let (mut continued, mut intact) = (Vec::new(), Vec::new());
    let result = (|| {
        for _ in 0..rounds {
            let Some(first) = unplugged_copy(kit, Way::ToMac)? else {
                kit.plug_in()?;
                kit.check_and_remove(BIG, size)?;
                kit.report.measure(4, "Interrupted copy", TOO_LATE);
                continue;
            };
            let kept = kept_on_mac(kit)?;
            kit.plug_in()?;
            let second = kit.pull(BIG, &mut alone)?;
            kit.check()?;
            // The first report comes after the first new bytes, so it is a little later
            // than where the copy went on. A copy from the start begins far below.
            let goes_on = kept > 0 && second.begun_at >= kept / 2;
            kit.report.measure(
                4,
                "Interrupted copy",
                format!(
                    "stopped at {:.1} MB, {:.1} MB were kept, the next copy was first seen at {:.1} MB and took {:.1} s",
                    megabytes(first.reached),
                    megabytes(kept),
                    megabytes(second.begun_at),
                    second.time.as_secs_f64()
                ),
            );
            let is_complete = second.result.is_ok();
            continued.push(match second.result {
                Err(code) => Err(code),
                Ok(()) if goes_on => Ok(()),
                Ok(()) if !has_partial_reads => Err(Code::Unsupported),
                Ok(()) => Err(Code::Other("it started again".into())),
            });
            if is_complete {
                let is_same = kit.check_and_remove(BIG, size)?;
                intact.push(
                    is_same
                        .then_some(())
                        .ok_or_else(|| Code::Other("the result was different".into())),
                );
            }
        }
        Ok(())
    })();
    if continued.is_empty() && result.is_ok() {
        kit.report
            .conclude(Q::Continues, Verdict::not_decided(TOO_LATE));
    }
    if !continued.is_empty() {
        let verdict = Verdict::every_time(&continued, rounds);
        kit.report.conclude(Q::Continues, verdict);
        kit.report.conclude(
            Q::ContinuedIntact,
            if intact.is_empty() {
                Verdict::not_decided("no interrupted copy was completed")
            } else {
                Verdict::every_time(&intact, rounds)
            },
        );
    } else if result.is_ok() {
        kit.report
            .conclude(Q::ContinuedIntact, Verdict::not_decided(TOO_LATE));
    }
    result
}

/// The size of the unfinished copy in the Mac's folder.
fn kept_on_mac(kit: &Kit) -> Result<u64, End> {
    let mut size = 0;
    for entry in std::fs::read_dir(kit.work()?)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().ends_with(".partial") {
            size += entry.metadata()?.len();
        }
    }
    Ok(size)
}

pub fn interrupted_push(kit: &mut Kit) -> Result<(), End> {
    kit.report.conclude(
        Q::UploadContinues,
        Verdict::not_tested(
            "Freight Commander starts such a file again, so there is nothing to test",
        ),
    );
    kit.check_space()?;
    let rounds = kit.plan.hand_rounds;
    let mut results = Vec::new();
    let result = (|| {
        for _ in 0..rounds {
            kit.delete(BIG)?;
            if unplugged_copy(kit, Way::ToPhone)?.is_none() {
                kit.plug_in()?;
                kit.report.measure(5, "Interrupted copy", TOO_LATE);
                continue;
            }
            kit.plug_in()?;
            let (left, looks_complete) = left_by_push(kit)?;
            let second = if looks_complete {
                None
            } else {
                Some(kit.push_big(&mut alone)?)
            };
            kit.check()?;
            let sent_again = match &second {
                Some(second) => match &second.result {
                    Ok(()) => format!("copying again took {:.1} s", second.time.as_secs_f64()),
                    Err(code) => format!("copying again failed: {code}"),
                },
                None => "not copied again".into(),
            };
            kit.report
                .measure(5, "Interrupted copy", format!("{left}, {sent_again}"));
            results.push(match second.map(|second| second.result) {
                None => Err(Code::Other("an incomplete file had its final name".into())),
                Some(Err(code)) => Err(code),
                Some(Ok(())) => {
                    let (reader, file) = big_file(kit)?;
                    let is_same = reader.is_test_file(file, &kit.interrupt);
                    reader.close();
                    kit.check()?;
                    match is_same {
                        Ok(true) => Ok(()),
                        Ok(false) => Err(Code::Other("the copy was different".into())),
                        Err(code) => Err(code),
                    }
                }
            });
        }
        Ok(())
    })();
    if !results.is_empty() {
        let verdict = Verdict::every_time(&results, rounds);
        kit.report.conclude(Q::RestartsCleanly, verdict);
    } else if result.is_ok() {
        kit.report
            .conclude(Q::RestartsCleanly, Verdict::not_decided(TOO_LATE));
    }
    result
}

/// What an interrupted copy left in the kit's folder on the phone, and whether an
/// incomplete file has the final name. Removes what is left.
fn left_by_push(kit: &mut Kit) -> Result<(String, bool), End> {
    let session = kit.connect()?;
    let storage = crate::kit::internal(&session)?.id;
    let folder = kit.folder()?;
    let mut left = Vec::new();
    let mut looks_complete = false;
    for entry in block_on(list(&session, storage, &folder))? {
        let EntryKind::File { size } = entry.kind else {
            continue;
        };
        if entry.name == BIG {
            // A complete one can be there, if only the last answer was lost.
            looks_complete = size != kit.plan.big;
            left.push(format!("{:.1} MB with the final name", megabytes(size)));
            kit.delete(BIG)?;
        } else if entry.name.starts_with(".ferry-") || entry.name.starts_with(".mtp-rs-") {
            left.push(format!("{:.1} MB with a temporary name", megabytes(size)));
            kit.delete(&entry.name)?;
        }
    }
    let left = if left.is_empty() {
        "nothing was left on the phone".into()
    } else {
        format!("left on the phone: {}", left.join(" and "))
    };
    Ok((left, looks_complete))
}

pub fn locking(kit: &mut Kit) -> Result<(), End> {
    kit.need_big()?;
    let mut locked = Vec::new();
    let result = (|| {
        for _ in 0..kit.plan.hand_rounds {
            match locked_copy(kit)? {
                Some(sign) => {
                    kit.report.measure(9, "Locked", sign.to_string());
                    locked.push(sign);
                }
                None => kit.report.measure(
                    9,
                    "Locked",
                    "the copy was complete before the phone was locked long enough",
                ),
            }
        }
        if kit.unplugged.is_empty() {
            for _ in 0..kit.plan.hand_rounds {
                let seen = unplugged_copy(kit, Way::ToMac)?;
                kit.plug_in()?;
                if seen.is_none() {
                    kit.check_and_remove(BIG, kit.plan.big)?;
                }
            }
        }
        Ok(())
    })();
    for sign in &kit.unplugged {
        kit.report.measure(9, "Unplugged", sign.to_string());
    }
    // Skipping one of them leaves the question open.
    if result.is_ok() || !locked.is_empty() {
        kit.report
            .conclude(Q::LockApart, told_apart(&locked, &kit.unplugged));
    }
    result
}

/// Copies the large file while the person locks the phone. `None` if the copy was
/// complete before that. The phone is unlocked again afterwards.
fn locked_copy(kit: &mut Kit) -> Result<Option<Sign>, End> {
    let (at, long) = (kit.plan.lock_at, kit.plan.lock_for);
    kit.world
        .say("A copy begins, and soon this tool asks you to lock the phone.");
    let (mut told, mut skipped) = (false, false);
    let mut locked: Option<Instant> = None;
    let mut during = |world: &mut dyn crate::world::World, part: f64| {
        if !told && part >= at {
            world.act(Action::Lock);
            told = true;
        }
        match world.typed() {
            Some(Typed::Skip) => skipped = true,
            Some(Typed::Return) if told && locked.is_none() => {
                world.say("Leave it locked for now.");
                locked = Some(Instant::now());
            }
            _ => {}
        }
        skipped || locked.is_some_and(|since| since.elapsed() >= long)
    };
    let moved = kit.pull(BIG, &mut during)?;
    let locked = locked.map(|since| since.elapsed());
    kit.check()?;
    // A copy that ended with an error did so because of something.
    let is_too_short = moved.result.is_ok() && locked < Some(kit.plan.lock_at_least);
    let seen = if locked.is_some() && !is_too_short {
        let copy = match &moved.result {
            // It went on until the end, or until this tool stopped it.
            Ok(()) | Err(Code::Stopped) => None,
            Err(code) => Some(code.clone()),
        };
        Some(sign(kit, copy))
    } else if !skipped && !told {
        moved.result.clone()?;
        None
    } else if let (false, Err(code)) = (skipped, &moved.result) {
        // Locked, and the connection broke before Return was pressed.
        kit.world
            .say("Press Return if the phone is locked now. Type s if it isn't.");
        let code = code.clone();
        kit.wait_until(|_| None)?;
        Some(sign(kit, Some(code)))
    } else {
        None
    };
    if told {
        kit.world.act(Action::Unlock);
    }
    kit.connect()?;
    if moved.result.is_ok() {
        kit.check_and_remove(BIG, kit.plan.big)?;
    }
    if skipped {
        return Err(End::Skipped);
    }
    Ok(seen)
}

// Tests 6, 10 and 11

/// Connects for reading only and finds the large file.
fn big_file(kit: &mut Kit) -> Result<(Reader, Found), End> {
    let folder = kit.folder_name()?;
    let reader = kit.reader()?;
    let files = reader.files(&[&folder])?;
    let file = files.into_iter().find(|(name, _)| name == BIG);
    Ok((reader, file.ok_or(Code::NotFound)?.1))
}

/// Sorts the speeds of copies by whether they were disturbed, and compares them.
fn compare(copies: &[(bool, f64)]) -> (Vec<f64>, Vec<f64>, Verdict) {
    let speeds = |wanted: bool| -> Vec<f64> {
        let copies = copies.iter().filter(|(disturbed, _)| *disturbed == wanted);
        copies.map(|(_, speed)| *speed).collect()
    };
    let (without, with) = (speeds(false), speeds(true));
    let verdict = slowdown(&without, &with);
    (without, with, verdict)
}

pub fn browsing(kit: &mut Kit) -> Result<(), End> {
    kit.need_big()?;
    send_samples(kit)?;
    let folder = kit.folder_name()?;
    let (reader, big) = big_file(kit)?;
    let samples: Vec<_> = reader
        .files(&[&folder])?
        .into_iter()
        .filter(|(name, _)| SAMPLES.contains(&name.as_str()))
        .collect();
    if samples.is_empty() {
        reader.close();
        return Err(Code::NotFound.into());
    }
    let rounds = kit.plan.rounds;
    let (mut previews, mut folders, mut empty) = (Vec::new(), Vec::new(), 0);
    let mut copies = Vec::new();
    let mut error = None;
    kit.world
        .say("Reading the large file several times. This takes a few minutes.");
    for round in 0..rounds * 2 {
        // Alternating, so that a phone that gets slower over time affects both.
        let is_disturbed = round % 2 == 1;
        let (plan, interrupt) = (kit.plan.clone(), kit.interrupt.clone());
        let world = &mut *kit.world;
        let (copy, result) = reader.copy_while(big, plan.copy_for, &interrupt, || {
            let start = Instant::now();
            // At least one of each, and then as many as fit.
            let mut asked = 0;
            while is_disturbed
                && !interrupt.is_set()
                && (asked < 2 || start.elapsed() < plan.copy_for)
            {
                let (_, sample) = &samples[asked / 2 % samples.len()];
                let start = Instant::now();
                if asked % 2 == 0 {
                    match reader.thumbnail(*sample)? {
                        Some(_) => previews.push(start.elapsed()),
                        None => empty += 1,
                    }
                } else {
                    reader.files(&[&folder])?;
                    folders.push(start.elapsed());
                }
                asked += 1;
                world.pause(plan.ask_every);
            }
            Ok::<_, Code>(())
        });
        kit.check()?;
        error = result.err().or(copy.error);
        if error.is_some() {
            break;
        }
        copies.push((is_disturbed, speed(copy.bytes, copy.time)));
    }
    reader.close();
    let (without, with, verdict) = compare(&copies);

    let limit = Duration::from_secs(2);
    let report = &mut kit.report;
    report.measure(6, "Speed without requests", speeds(&without));
    report.measure(6, "Speed with requests", speeds(&with));
    report.measure(6, "Time for a preview", seconds(&previews));
    report.measure(6, "Time to read a folder", seconds(&folders));
    if previews.is_empty() && empty > 0 {
        let reason = "the phone returned no preview for the test files";
        report.conclude(Q::PreviewTime, Verdict::new(Outcome::NotSupported, reason));
    }
    if let Some(code) = error {
        return Err(code.into());
    }
    report.conclude(Q::PreviewTime, within(&previews, limit));
    report.conclude(Q::BrowseTime, within(&folders, limit));
    report.conclude(
        Q::CopySpeed,
        if report.is_virtual {
            Verdict::not_tested("a virtual phone has no speed of its own")
        } else {
            verdict
        },
    );
    Ok(())
}

/// What a player would have got.
#[derive(Default)]
struct Playing {
    starts: Vec<Duration>,
    waits: Vec<Duration>,
    jumps: Vec<Duration>,
}

/// Reads what a player would read, once.
fn play(
    reader: &Reader,
    file: Found,
    second: u64,
    round: usize,
    kit_stopped: &dyn Fn() -> bool,
    playing: &mut Playing,
) -> Result<(), Code> {
    // Four reads for each second of the video.
    let piece = second / 4;
    let read = |from: u64, length: u64| match reader.read(file, from, length)? {
        _ if kit_stopped() => Err(Code::Stopped),
        true => Ok(()),
        false => Err(Code::Other("wrong bytes".into())),
    };
    let start = Instant::now();
    // The list of all pictures can be at either end.
    read(0, piece)?;
    read(file.size.saturating_sub(piece), piece)?;
    let mut arrivals = Vec::new();
    // Each round plays another part, so that nothing comes from the phone's memory.
    let first = file.size / 10 * (round as u64 % 5);
    for number in 0..30 * 4 {
        read(first + number * piece, piece)?;
        arrivals.push(start.elapsed());
    }
    let to_start = 2 * 4;
    playing.starts.push(arrivals[to_start - 1]);
    playing
        .waits
        .push(waiting(&arrivals, to_start, Duration::from_millis(250)));
    for jump in 0..5 {
        let start = Instant::now();
        // Forward each time, to places that weren't read before.
        let place = file.size / 100 * (52 + jump * 9 + round as u64);
        for number in 0..4 {
            read(place + number * piece, piece)?;
        }
        playing.jumps.push(start.elapsed());
    }
    Ok(())
}

pub fn video(kit: &mut Kit) -> Result<(), End> {
    kit.report.conclude(
        Q::PlayForReal,
        Verdict::not_tested("the tool plays nothing"),
    );
    kit.need_big()?;
    let (reader, file) = big_file(kit)?;
    if !reader.has_partial_reads() {
        reader.close();
        return Err(Code::Unsupported.into());
    }
    let (rounds, second) = (kit.plan.rounds, kit.plan.video_second);
    let interrupt = kit.interrupt.clone();
    let is_stopped = || interrupt.is_set();
    kit.world.say("Reading the large file like a video player.");
    let mut quiet = Playing::default();
    let mut result: Result<(), Code> = (0..rounds)
        .try_for_each(|round| play(&reader, file, second, round, &is_stopped, &mut quiet));
    let mut busy = Playing::default();
    let mut copies = Vec::new();
    if result.is_ok() {
        kit.world.say("The same during a copy.");
        for round in 0..rounds {
            let (copy, played) = reader.copy_while(file, Duration::ZERO, &interrupt, || {
                play(&reader, file, second, round, &is_stopped, &mut busy)
            });
            copies.push(speed(copy.bytes, copy.time));
            result = played.and(copy.error.map_or(Ok(()), Err));
            if result.is_err() {
                break;
            }
        }
    }
    reader.close();
    kit.check()?;

    let limit = Duration::from_secs(3);
    let report = &mut kit.report;
    let mut note = |when: &str, playing: &Playing| {
        report.measure(10, format!("Time to start{when}"), seconds(&playing.starts));
        report.measure(
            10,
            format!("Waiting while 30 seconds play{when}"),
            seconds(&playing.waits),
        );
        report.measure(
            10,
            format!("Time after a jump{when}"),
            seconds(&playing.jumps),
        );
    };
    note("", &quiet);
    note(", during a copy", &busy);
    report.measure(10, "Speed of that copy", speeds(&copies));

    let smooth = |playing: &Playing, limit: Duration| {
        let rounds = std::iter::zip(&playing.starts, &playing.waits);
        let good = rounds.filter(|(start, wait)| **start <= limit && wait.is_zero());
        mostly(good.count(), playing.starts.len())
    };
    // What was measured alone counts, even if the connection broke later.
    if quiet.jumps.len() == rounds * 5 {
        report.conclude(Q::PlayStart, within(&quiet.starts, limit));
        report.conclude(Q::PlaySteady, smooth(&quiet, Duration::MAX));
        report.conclude(Q::PlayJump, within(&quiet.jumps, limit));
    }
    result?;
    report.conclude(Q::PlayDuringCopy, smooth(&busy, limit));
    Ok(())
}

/// One try of the second app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Try {
    /// `None` if it said something else than "in use" or connected.
    connected: Option<bool>,
    named: bool,
}

/// Reads what [`second_app`](crate::second_app) prints.
fn read_tries(text: &str) -> Option<Vec<Try>> {
    let text: Vec<char> = text.trim().to_lowercase().chars().collect();
    let tries: Option<Vec<_>> = text
        .chunks(2)
        .map(|pair| {
            let [result, named] = pair else { return None };
            Some(Try {
                connected: match result {
                    '1' => Some(false),
                    '2' => Some(true),
                    '3' => None,
                    _ => return None,
                },
                named: match named {
                    'y' => true,
                    'n' => false,
                    _ => return None,
                },
            })
        })
        .collect();
    tries.filter(|tries| !tries.is_empty())
}

pub fn two_apps(kit: &mut Kit) -> Result<(), End> {
    kit.need_big()?;
    let (reader, file) = big_file(kit)?;
    let interrupt = kit.interrupt.clone();
    let rivals = kit.world.rivals();
    let mut all = Vec::new();
    let mut copies: Vec<Copying> = Vec::new();
    for rival in rivals {
        kit.world.say(&format!("Trying {}.", rival.text()));
        let world = RefCell::new(&mut *kit.world);
        let (copy, answer) = reader.copy_while(file, Duration::ZERO, &interrupt, || {
            let mut world = world.borrow_mut();
            if rival != Rival::ByHand {
                return world.run_rival(rival);
            }
            let text = "A copy is running. Open a second Terminal window, go to the same folder, and \
                        run this:\n\n    hardware-kit/start.sh second-app\n\nWhat is the last line that \
                        it prints there?";
            match world.ask(Ask::SecondApp, text) {
                Reply::Text(text) => Some(text),
                _ => None,
            }
        });
        if interrupt.is_set() {
            break;
        }
        let tries = answer.as_deref().and_then(read_tries);
        let value = match &tries {
            Some(tries) => tries
                .iter()
                .map(|one| match one.connected {
                    Some(true) => "connected",
                    Some(false) if one.named => "in use, and named the first app",
                    Some(false) => "in use, without a name",
                    None => "another error",
                })
                .collect::<Vec<_>>()
                .join("; "),
            None => "it couldn't be started, or its answer wasn't clear".into(),
        };
        let speed = speed(copy.bytes, copy.time);
        kit.report
            .measure(11, format!("With {}", rival.text()), value);
        kit.report
            .measure(11, "Speed of the first app meanwhile", speeds(&[speed]));
        // Without a second app, the copy proves nothing.
        if let Some(tries) = tries {
            all.extend(tries);
            copies.push(copy);
        }
    }
    reader.close();
    kit.check()?;

    if all.is_empty() {
        return Err(End::Because(Verdict::not_decided(
            "no second app could be tried",
        )));
    }
    let count = |wanted: fn(&Try) -> bool| all.iter().filter(|one| wanted(one)).count();
    let in_use = count(|one| one.connected == Some(false));
    let named = count(|one| one.connected == Some(false) && one.named);
    let of = |good: usize| format!("{good} of {} tries", all.len());
    kit.report.conclude(
        Q::SecondStops,
        if in_use == all.len() {
            Verdict::passed(of(in_use))
        } else {
            Verdict::failed(of(in_use))
        },
    );
    let bad = copies
        .iter()
        .find(|copy| copy.error.is_some() || !copy.is_intact);
    kit.report.conclude(
        Q::FirstUndisturbed,
        match bad {
            Some(Copying {
                error: Some(code), ..
            }) => Verdict::failed(format!("the copy ended with \"{code}\"")),
            Some(_) => Verdict::failed("wrong bytes arrived"),
            None => Verdict::passed("no error and no wrong byte"),
        },
    );
    kit.report.conclude(
        Q::SecondNamesFirst,
        if in_use == 0 {
            Verdict::not_decided("it never said \"in use\"")
        } else if named == in_use {
            Verdict::passed(of(named))
        } else {
            Verdict::failed(of(named))
        },
    );
    Ok(())
}

// Test 7

const PICTURES: [&[u8]; 4] = [
    include_bytes!("../samples/sample.jpg"),
    include_bytes!("../samples/sample.heic"),
    include_bytes!("../samples/sample.png"),
    include_bytes!("../samples/sample.mp4"),
];

/// Sends the test pictures and the test video, unless they are there.
fn send_samples(kit: &mut Kit) -> Result<(), End> {
    let session = kit.connect()?;
    let storage = crate::kit::internal(&session)?.id;
    let folder = kit.folder()?;
    let there = block_on(list(&session, storage, &folder))?;
    for (name, bytes) in std::iter::zip(SAMPLES, PICTURES) {
        if there.iter().any(|entry| entry.name == name) {
            continue;
        }
        let original = kit.work()?.join(name);
        std::fs::write(&original, bytes)?;
        kit.push(name, &mut alone)?.result?;
        std::fs::remove_file(original)?;
    }
    Ok(())
}

/// Whether these are the first bytes of a picture that macOS can show.
fn is_picture(bytes: &[u8]) -> bool {
    let at = |start: usize, text: &[u8]| bytes.get(start..).is_some_and(|b| b.starts_with(text));
    at(0, b"\xff\xd8\xff") || at(0, b"\x89PNG") || at(4, b"ftyp") || at(8, b"WEBP") || at(0, b"BM")
}

pub fn thumbnails(kit: &mut Kit) -> Result<(), End> {
    send_samples(kit)?;
    let folder = kit.folder_name()?;
    let reader = kit.reader()?;
    let kinds = [
        (Q::ThumbJpeg, "JPEG", &["jpg", "jpeg"][..]),
        (Q::ThumbHeic, "HEIC", &["heic", "heif"]),
        (Q::ThumbPng, "PNG", &["png"]),
        (Q::ThumbMp4, "MP4", &["mp4"]),
    ];
    if !reader.has_thumbnails() {
        reader.close();
        return Err(Code::Unsupported.into());
    }
    let files = reader.files(&[&folder])?;
    let mut result = Ok(());
    for ((question, kind, _), name) in std::iter::zip(&kinds, SAMPLES) {
        let Some((_, file)) = files.iter().find(|(other, _)| other == name) else {
            result = Err(Code::NotFound);
            break;
        };
        let (mut times, mut sizes, mut wrong, mut none) = (Vec::new(), Vec::new(), 0, 0);
        for _ in 0..kit.plan.rounds {
            kit.check()?;
            let start = Instant::now();
            match reader.thumbnail(*file) {
                Ok(Some(bytes)) => {
                    times.push(start.elapsed());
                    wrong += usize::from(!is_picture(&bytes));
                    sizes.push(bytes.len());
                }
                Ok(None) => none += 1,
                Err(code) => result = Err(code),
            }
        }
        let size = sizes
            .last()
            .map_or(String::new(), |size| format!(", {size} bytes"));
        let value = if times.is_empty() {
            "none returned".into()
        } else {
            seconds(&times) + &size
        };
        kit.report
            .measure(7, format!("Preview of the {kind} test file"), value);
        if result.is_err() {
            break;
        }
        let verdict = if wrong > 0 {
            Verdict::failed("the phone returned something that isn't a picture")
        } else if none == 0 {
            Verdict::passed(format!("returned {} times", times.len()))
        } else if times.is_empty() {
            Verdict::new(
                Outcome::NotSupported,
                format!("none returned at {none} tries"),
            )
        } else {
            Verdict::not_decided(format!(
                "returned {} times, but not {none} times",
                times.len()
            ))
        };
        kit.report.conclude(*question, verdict);
    }
    let text = "May the tool also ask the phone for the small previews of your newest photos and \
                videos, up to 5 of each kind? It counts them and measures the time. It keeps no \
                picture and no name.";
    if result.is_ok() && kit.world.ask(Ask::MayPreview, text) == Reply::Yes {
        let own = match reader.files(&["DCIM", "Camera"]) {
            Err(Code::NotFound) => Vec::new(),
            own => own?,
        };
        for (_, kind, endings) in &kinds {
            let ending = |name: &str| name.rsplit_once('.').map(|(_, e)| e.to_lowercase());
            let own = own.iter().filter(|(name, _)| {
                ending(name).is_some_and(|ending| endings.contains(&ending.as_str()))
            });
            let (mut tried, mut times) = (0, Vec::new());
            for (_, file) in own.take(5) {
                kit.check()?;
                let start = Instant::now();
                tried += 1;
                if reader.thumbnail(*file)?.is_some() {
                    times.push(start.elapsed());
                }
            }
            let value = if tried == 0 {
                "there are none".into()
            } else {
                format!("{} of {tried} returned, {}", times.len(), seconds(&times))
            };
            kit.report
                .measure(7, format!("Previews of your own {kind} files"), value);
        }
    }
    reader.close();
    Ok(result?)
}

// Test 8

pub fn changes(kit: &mut Kit) -> Result<(), End> {
    kit.folder()?;
    let session = kit.connect()?;
    let storages = block_on(session.storages())?;
    let internal = Storage::internal(&storages).ok_or(Code::NotReady)?.clone();
    changes_on(
        kit,
        &internal,
        "internal storage",
        [Q::ChangeInternal, Q::SeenInternal],
    )?;

    let questions = [Q::ChangeCard, Q::SeenCard];
    let Some(card) = storages.iter().find(|storage| storage.id != internal.id) else {
        for question in questions {
            let reason = "the phone shows no second storage";
            kit.report.conclude(question, Verdict::not_tested(reason));
        }
        return Ok(());
    };
    // Some phones also show parts of the internal storage as a second one.
    kit.report.measure(
        8,
        "The phone says that the second storage can be taken out",
        if card.removable { "yes" } else { "no" },
    );
    let text = "The phone has an SD card or another second storage. May the tool do the same there, in \
                a new folder of its own?";
    if kit.world.ask(Ask::MayUseCard, text) != Reply::Yes {
        return Err(End::Skipped);
    }
    let name = kit.folder_name()?;
    if let Err(error) = block_on(session.create_folder(card.id, &DevicePath::new("/")?, &name)) {
        let results = [Err(Code::from(error))];
        kit.report
            .conclude(Q::ChangeCard, Verdict::every_time(&results, 1));
        return Ok(());
    }
    changes_on(kit, card, "SD card or second storage", questions)
}

fn changes_on(kit: &mut Kit, storage: &Storage, place: &str, questions: [Q; 2]) -> Result<(), End> {
    let rounds = kit.plan.rounds;
    let folder = kit.folder()?;
    let mut results = Vec::new();
    let mut times = Vec::new();
    for _ in 0..rounds {
        kit.check()?;
        remove_changes(kit, storage, &folder)?;
        let result = change_files(kit, storage, &folder, &mut times);
        kit.check()?;
        match result {
            Err(End::Broken(code)) => results.push(Err(code)),
            Err(end) => return Err(end),
            Ok(()) => results.push(Ok(())),
        }
    }
    kit.report.measure(
        8,
        format!("Time for a change on the {place}"),
        seconds(&times),
    );
    let verdict = Verdict::every_time(&results, rounds);
    let worked = verdict.outcome == Outcome::Passed;
    kit.report.conclude(questions[0], verdict);
    if !worked {
        let reason = Verdict::not_tested("the changes didn't work");
        kit.report.conclude(questions[1], reason);
        return Ok(());
    }

    let [_, renamed, moved, deleted] = CHANGES;
    let text = format!(
        "Open the Files app on the phone and look on the {place} in the folder\n\n    {folder}\n\n\
         Is this true?\n  - There is a file {renamed}\n  - There is a folder {MOVED} with the file {moved} \
         in it\n  - There is no file {deleted}"
    );
    let verdict = match kit.world.ask(Ask::SeesChanges, &text) {
        Reply::Yes => Verdict::passed("you saw the changes on the phone"),
        Reply::No => Verdict::failed("you saw something else on the phone"),
        _ => Verdict::not_tested("you skipped it"),
    };
    kit.report.conclude(questions[1], verdict);
    remove_changes(kit, storage, &folder)
}

fn change_files(
    kit: &mut Kit,
    storage: &Storage,
    folder: &DevicePath,
    times: &mut Vec<Duration>,
) -> Result<(), End> {
    let session = kit.connect()?;
    let [first, renamed, second, third] = CHANGES;
    for name in [first, second, third] {
        std::fs::write(kit.work()?.join(name), "A test file of Freight Commander\n")?;
        kit.push_to(&session, storage.id, folder, name, &mut alone)?
            .result?;
        std::fs::remove_file(kit.work()?.join(name))?;
    }
    let moved = folder.child(MOVED)?;
    block_on(session.create_folder(storage.id, folder, MOVED))?;

    let mut note = |change: Result<(), ferry_core::ChangeError>, start: Instant| {
        times.push(start.elapsed());
        change
    };
    let start = Instant::now();
    note(
        block_on(session.rename(storage.id, &folder.child(first)?, renamed)),
        start,
    )?;
    let start = Instant::now();
    note(
        block_on(session.move_item(storage.id, &folder.child(second)?, &moved)),
        start,
    )?;
    let start = Instant::now();
    note(
        block_on(session.delete(storage.id, &folder.child(third)?)),
        start,
    )?;

    let names = |path: &DevicePath| -> Result<Vec<String>, Code> {
        let entries = block_on(list(&session, storage.id, path))?;
        Ok(entries.into_iter().map(|entry| entry.name).collect())
    };
    let here = names(folder)?;
    let has = |name: &str| here.iter().any(|other| other == name);
    let is_right =
        has(renamed) && !has(first) && !has(second) && !has(third) && names(&moved)? == [second];
    if is_right {
        Ok(())
    } else {
        Err(Code::Other("the folder doesn't show the changes".into()).into())
    }
}

/// Deletes the files of this test one by one, and then their empty folder.
fn remove_changes(kit: &mut Kit, storage: &Storage, folder: &DevicePath) -> Result<(), End> {
    let session = kit.connect()?;
    let moved = folder.child(MOVED)?;
    let delete = |path: &DevicePath| match block_on(session.delete(storage.id, path)) {
        Err(error) => match Code::from(error) {
            Code::NotFound => Ok(()),
            code => Err(code),
        },
        Ok(()) => Ok(()),
    };
    for name in CHANGES {
        delete(&folder.child(name)?)?;
    }
    delete(&moved.child(CHANGES[2])?)?;
    match block_on(list(&session, storage.id, &moved)) {
        Ok(entries) if entries.is_empty() => delete(&moved)?,
        Err(Code::NotFound) => {}
        Ok(_) => return Err(Code::Other("something else is in the test folder".into()).into()),
        Err(code) => return Err(code.into()),
    }
    Ok(())
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn only_a_clear_answer_of_the_second_app_counts() {
        let blocked = Try {
            connected: Some(false),
            named: true,
        };
        assert_eq!(read_tries("1y1Y"), Some(vec![blocked; 2]));
        let other = Try {
            connected: None,
            named: false,
        };
        assert_eq!(read_tries(" 3n\n"), Some(vec![other]));
        for text in ["", "1", "1y1", "4y", "in use"] {
            assert_eq!(read_tries(text), None, "{text}");
        }
    }

    #[test]
    fn a_holder_is_not_blamed_for_what_also_happens_without_one() {
        let refused = |code: Code, is_held: bool| Refused {
            code,
            holder: is_held.then(|| "Photos".into()),
        };
        let cases = [
            (vec![], Outcome::NotDecided),
            (vec![refused(Code::InUse, false)], Outcome::NotDecided),
            (vec![refused(Code::InUse, true)], Outcome::Passed),
            (
                vec![refused(Code::InUse, true), refused(Code::TimedOut, true)],
                Outcome::Failed,
            ),
            (
                vec![
                    refused(Code::TimedOut, false),
                    refused(Code::TimedOut, true),
                ],
                Outcome::NotDecided,
            ),
        ];
        for (number, (refused, outcome)) in cases.into_iter().enumerate() {
            assert_eq!(held_recognised(&refused).outcome, outcome, "{number}");
        }
    }

    #[test]
    fn a_slowdown_is_blamed_on_the_disturbed_copies() {
        let slower = [
            (false, 40.0),
            (true, 20.0),
            (false, 41.0),
            (true, 21.0),
            (false, 40.0),
            (true, 20.0),
        ];
        let (without, with, verdict) = compare(&slower);
        assert_eq!(
            (without, with),
            (vec![40.0, 41.0, 40.0], vec![20.0, 21.0, 20.0])
        );
        assert_eq!(verdict.outcome, Outcome::Failed);
        let faster = slower.map(|(disturbed, speed)| (!disturbed, speed));
        assert_eq!(compare(&faster).2.outcome, Outcome::Passed);
    }

    #[test]
    fn pictures_are_recognised_by_their_first_bytes() {
        assert!(PICTURES.iter().all(|picture| is_picture(picture)));
        assert!(!is_picture(b""));
        assert!(!is_picture(b"<html>"));
    }
}
