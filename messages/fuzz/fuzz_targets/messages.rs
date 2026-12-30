// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Everything that reads what the other side has sent. The first byte chooses the side and in
//! which portions the rest arrives.

#![no_main]

use ferry_messages::{Answer, Answers, Frames, HEADER, Hello, MAX_BODY, Request, Requests};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let Some((first, bytes)) = input.split_first() else {
        return;
    };
    let is_phone = first & 1 == 0;
    let portion = usize::from(first >> 1) + 1;
    let mut frames = Frames::new(MAX_BODY);
    let mut requests = Requests::default();
    let mut answers: Option<Answers> = None;
    let mut whole = Vec::new();
    for bytes in bytes.chunks(portion) {
        frames.push(bytes);
        while let Ok(Some(body)) = frames.next() {
            whole.push(body.to_vec());
            let _ = Hello::decode(body).map(|hello| hello.agree(Hello::OURS));
            // Requests and answers have different numbers, so one input can have both.
            if let Ok(request) = Request::decode(body) {
                assert_eq!(&request.encode().unwrap()[HEADER..], body);
                let is_fine = requests.accept(&request).is_ok();
                if is_fine && !requests.waits_for_data() {
                    answers = Some(Answers::to(&request));
                }
                if is_phone && !is_fine {
                    return;
                }
            }
            if let Ok(answer) = Answer::decode(body) {
                assert_eq!(&answer.encode().unwrap()[HEADER..], body);
                if let Some(answers) = &mut answers {
                    let _ = answers.accept(&answer);
                }
                if matches!(answer, Answer::NotSent { .. }) && !requests.waits_for_data() {
                    requests.not_sent();
                }
            }
        }
    }
    // The portions make no difference.
    let mut frames = Frames::new(MAX_BODY);
    frames.push(bytes);
    let mut at_once = Vec::new();
    while let Ok(Some(body)) = frames.next() {
        at_once.push(body.to_vec());
    }
    assert_eq!(at_once, whole);
});
