// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the [`App`] does with phones over Wi-Fi: adding and removing them, and the question whether
//! one of them was used with a cable before.

use std::time::{Duration, Instant};

use crossterm::event::KeyCode;
use ferry_core::{DeviceId, KnownPhone, PairingNews, SamePhone, TransferId};

use super::{App, Effect, Import, Overlay, Phone, Search, Status, Tone, top};
use crate::screen::pane::Place;
use crate::screen::words;

/// A phone that was added over Wi-Fi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    pub number: [u8; 16],
    /// The ID that it has over Wi-Fi.
    pub id: DeviceId,
    /// The ID in the list of phones. It is that of the cable if both are the same phone.
    pub device: DeviceId,
    /// To show, without control characters.
    pub name: String,
    /// As the phone gives it.
    pub model: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wireless {
    pub phones: Vec<Paired>,
    /// Why they can't connect, as text to show.
    pub problem: Option<String>,
}

/// Adding a phone, step by step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pairing {
    Starting {
        with_code: bool,
    },
    Offered(Offer),
    Asked {
        attempt: u64,
        digits: String,
        /// It comes by itself, so a key that was meant for something else could answer it.
        since: Instant,
    },
    Saving {
        attempt: u64,
    },
    /// The names of the phone, and of this Mac on the phone.
    Added {
        name: String,
        mac: String,
    },
    /// Text to show.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub attempt: u64,
    /// The rows of the drawing. `None` if the address is shown instead.
    pub code: Option<Vec<String>>,
    pub address: String,
    pub until: Instant,
    /// What the phone calls this Mac.
    pub mac: String,
}

/// A phone is about to have another ID, because its owner has said whether it is another one.
#[derive(Debug)]
pub struct Renamed {
    paired: DeviceId,
    old: DeviceId,
    new: DeviceId,
    is_saved: bool,
}

/// Whether a phone over Wi-Fi is one of these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Same {
    /// The ID over Wi-Fi.
    pub paired: DeviceId,
    pub name: String,
    pub known: Vec<KnownPhone>,
    /// What was said before.
    pub answer: Option<SamePhone>,
    /// It can come by itself.
    pub since: Instant,
    /// The ID that the phone has now.
    pub device: DeviceId,
    /// Goes on afterwards.
    pub import: Option<Box<Import>>,
}

impl App {
    pub(super) fn show_wifi(&mut self) {
        if self.wireless.phones.is_empty() {
            self.pair(true);
        } else {
            let first = self.wireless.phones.first().map(|phone| phone.number);
            self.overlay = Some(Overlay::Wifi(first));
        }
    }

    pub(super) fn wireless_changed(&mut self, wireless: Wireless) {
        let old = std::mem::replace(&mut self.wireless, wireless);
        if let Some(Overlay::Wifi(selected)) = &mut self.overlay {
            let row = |phones: &[Paired]| phones.iter().position(|p| Some(p.number) == *selected);
            if row(&self.wireless.phones).is_none() {
                let row = row(&old.phones).unwrap_or(0);
                let phones = &self.wireless.phones;
                *selected = phones.get(row).or(phones.last()).map(|p| p.number);
            }
        }
    }

    /// The phone in the list of all phones.
    pub fn phone_of(&self, paired: &Paired) -> Option<&Phone> {
        self.phone(&paired.device)
    }

    pub(super) fn wifi_key(&mut self, code: KeyCode) {
        let Some(Overlay::Wifi(selected)) = self.overlay else {
            return;
        };
        let phones = &self.wireless.phones;
        let row = phones
            .iter()
            .position(|phone| Some(phone.number) == selected);
        let row = row.unwrap_or(0);
        let paired = phones.get(row).cloned();
        let go = |row: usize| {
            let phone = phones.get(row).or(phones.last());
            Some(Overlay::Wifi(phone.map(|phone| phone.number)))
        };
        match (code, paired) {
            (KeyCode::Up, _) => self.overlay = go(row.saturating_sub(1)),
            (KeyCode::Down, _) => self.overlay = go(row + 1),
            (KeyCode::Char('a'), _) => self.pair(true),
            (KeyCode::Esc | KeyCode::Char('w' | 'q'), _) => self.overlay = None,
            (KeyCode::Char('x'), Some(paired)) => self.overlay = Some(Overlay::Unpair(paired)),
            (KeyCode::Char('s'), Some(paired)) => self.effects.push(Effect::AskSame(paired)),
            (KeyCode::Enter, Some(paired)) => {
                self.overlay = None;
                let place = Place::Phone {
                    device: paired.device,
                    storage: None,
                    path: top(),
                };
                self.open(self.active, place, None);
            }
            _ => {}
        }
    }

    // Removing

    /// Unfinished transfers that nothing can go on with once the phone is removed.
    pub fn waiting_for(&self, paired: &Paired) -> Vec<TransferId> {
        // With another ID, they can go on with the cable.
        let own = self.jobs.iter().filter(|job| job.device == paired.id);
        let unfinished = own.filter(|job| !job.state.is_finished());
        unfinished.map(|job| job.id).collect()
    }

    pub(super) fn unpair_key(&mut self, code: KeyCode) {
        let Some(Overlay::Unpair(paired)) = &self.overlay else {
            return;
        };
        let paired = paired.clone();
        match code {
            KeyCode::Char('y' | 'Y') => {
                self.removing = Some(paired.device.clone());
                self.effects.push(Effect::Unpair(paired));
                self.overlay = None;
            }
            KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                self.overlay = Some(Overlay::Wifi(Some(paired.number)));
            }
            _ => {}
        }
    }

    /// The phone was removed, or that hasn't worked.
    pub(super) fn unpaired(&mut self, paired: &Paired, is_gone: bool) {
        if !is_gone {
            self.removing = None;
            self.say(Tone::Bad, words::unpaired(&paired.name, false));
            return;
        }
        // Only now nothing can go on with them.
        let waiting = self.waiting_for(paired);
        if !waiting.is_empty() {
            self.effects.push(Effect::Cancel(waiting));
        }
        self.say(Tone::Plain, words::unpaired(&paired.name, true));
    }

    // Adding

    fn pair(&mut self, with_code: bool) {
        self.effects.push(Effect::Pair { with_code });
        self.overlay = Some(Overlay::Pairing(Pairing::Starting { with_code }));
    }

    fn end_pairing(&mut self) {
        self.effects.push(Effect::EndPairing);
        self.overlay = None;
    }

    pub(super) fn offered(&mut self, offer: Result<Offer, String>) {
        if let Some(Overlay::Pairing(pairing)) = &mut self.overlay
            && matches!(pairing, Pairing::Starting { .. } | Pairing::Offered(_))
        {
            *pairing = offer.map_or_else(Pairing::Failed, Pairing::Offered);
        }
    }

    pub(super) fn pairing_news(&mut self, about: u64, news: PairingNews) {
        let Some(Overlay::Pairing(pairing)) = &mut self.overlay else {
            return;
        };
        let (attempt, had_code) = match pairing {
            Pairing::Offered(offer) => (offer.attempt, offer.code.is_some()),
            Pairing::Asked { attempt, .. } | Pairing::Saving { attempt } => (*attempt, true),
            _ => return,
        };
        if attempt != about {
            return;
        }
        *pairing = match news {
            PairingNews::Question(digits) => Pairing::Asked {
                attempt,
                digits: digits.to_string(),
                since: Instant::now(),
            },
            PairingNews::Added(phone) => Pairing::Added {
                name: words::phone_name(phone.name.as_deref()),
                mac: self.mac_name.clone(),
            },
            PairingNews::Failed(reason) => {
                // Nobody can be added any more, so nothing has to listen for that.
                self.effects.push(Effect::EndPairing);
                Pairing::Failed(words::not_added(reason))
            }
            // The old code is of no use in another network.
            PairingNews::Moved => return self.pair(had_code),
        };
    }

    /// A code only works for a while.
    pub(super) fn end_old_offer(&mut self) {
        if let Some(Overlay::Pairing(pairing)) = &mut self.overlay
            && let Pairing::Offered(offer) = pairing
            && offer.until <= Instant::now()
        {
            *pairing = Pairing::Failed(words::not_added(ferry_core::PairingFailure::TooLate));
            self.effects.push(Effect::EndPairing);
        }
    }

    /// The Mac was asleep. Whoever has seen the code meanwhile must not use it.
    pub(super) fn slept(&mut self) {
        if let Some(Overlay::Pairing(pairing)) = &mut self.overlay
            && !matches!(pairing, Pairing::Added { .. } | Pairing::Failed(_))
        {
            *pairing = Pairing::Failed(words::not_added(ferry_core::PairingFailure::TooLate));
        }
    }

    pub(super) fn pairing_key(&mut self, code: KeyCode) {
        let Some(Overlay::Pairing(pairing)) = &mut self.overlay else {
            return;
        };
        match (pairing, code) {
            (Pairing::Offered(offer), KeyCode::Char('n')) => {
                let with_code = offer.code.is_some();
                self.pair(with_code);
            }
            (Pairing::Offered(offer), KeyCode::Char('c')) if offer.code.is_some() => {
                self.pair(false);
            }
            (Pairing::Offered(offer), KeyCode::Char('b')) if offer.code.is_none() => {
                self.pair(true);
            }
            (Pairing::Failed(_), KeyCode::Char('n')) => self.pair(true),
            (Pairing::Asked { attempt, since, .. }, _) => {
                let attempt = *attempt;
                if since.elapsed() < self.reading_time {
                    return;
                }
                match code {
                    KeyCode::Char('y' | 'Y') => {
                        self.effects.push(Effect::AnswerPairing(attempt, true));
                        self.overlay = Some(Overlay::Pairing(Pairing::Saving { attempt }));
                    }
                    KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                        self.effects.push(Effect::AnswerPairing(attempt, false));
                        self.end_pairing();
                        self.say(Tone::Plain, words::NOT_PAIRED);
                    }
                    _ => {}
                }
            }
            (Pairing::Added { .. }, KeyCode::Enter)
            | (
                Pairing::Starting { .. }
                | Pairing::Saving { .. }
                | Pairing::Offered(_)
                | Pairing::Failed(_)
                | Pairing::Added { .. },
                KeyCode::Esc | KeyCode::Char('q'),
            ) => {
                self.end_pairing();
            }
            _ => {}
        }
    }

    // The same phone

    /// What is known about a phone that the user has asked about.
    pub(super) fn known(
        &mut self,
        paired: Paired,
        result: Result<(Vec<KnownPhone>, Option<SamePhone>), String>,
    ) {
        if !matches!(self.overlay, Some(Overlay::Wifi(_))) {
            return;
        }
        match result {
            Err(reason) => self.say(Tone::Bad, reason),
            Ok((known, _)) if known.is_empty() => {
                self.say(Tone::Plain, words::nothing_to_compare(&paired.name));
            }
            Ok((known, answer)) => {
                self.overlay = Some(Overlay::Same(Same {
                    device: paired.device,
                    paired: paired.id,
                    name: paired.name,
                    known,
                    answer,
                    // The user has asked for it.
                    since: Instant::now()
                        .checked_sub(self.reading_time)
                        .unwrap_or_else(Instant::now),
                    import: None,
                }));
            }
        }
    }

    /// Asks before an import if the photos could have come with a cable already (SAME-1).
    pub(super) fn ask_before_import(&mut self) {
        let Some(Overlay::Import(import)) = &self.overlay else {
            return;
        };
        let Search::Found(found) = &import.search else {
            return;
        };
        if found.could_be.is_empty() || import.is_unsure {
            return;
        }
        // The question only comes while the phone still has the ID that it has over Wi-Fi.
        self.overlay = Some(Overlay::Same(Same {
            device: import.device.clone(),
            paired: import.device.clone(),
            name: self.name(&import.device),
            known: found.could_be.clone(),
            answer: None,
            since: Instant::now(),
            import: Some(Box::new(import.clone())),
        }));
    }

    pub(super) fn same_key(&mut self, code: KeyCode) {
        let Some(Overlay::Same(same)) = &self.overlay else {
            return;
        };
        if same.since.elapsed() < self.reading_time {
            return;
        }
        let same = same.clone();
        let yes = |phone: &KnownPhone| SamePhone::Yes {
            cable: phone.id.clone(),
            model: phone.model.clone(),
        };
        let answer = match (code, same.known.as_slice()) {
            (KeyCode::Char('y' | 'Y'), [phone]) => yes(phone),
            (KeyCode::Char(digit @ '1'..='9'), known @ [_, _, ..]) => {
                let index = digit.to_digit(10).unwrap_or(1) as usize - 1;
                let Some(phone) = known.get(index) else {
                    return;
                };
                yes(phone)
            }
            (KeyCode::Char('n' | 'N'), _) => SamePhone::No,
            (KeyCode::Esc, _) => {
                self.overlay = same.import.map(|import| {
                    Overlay::Import(Import {
                        is_unsure: true,
                        // The number of photos is on the screen again.
                        since: Some(Instant::now()),
                        ..*import
                    })
                });
                return;
            }
            _ => return,
        };
        if self.renamed.iter().any(|renamed| !renamed.is_saved) {
            // One after the other, or an older answer could be the last one.
            self.say(Tone::Bad, words::STILL_SAVING);
            return;
        }
        let new = match &answer {
            SamePhone::Yes { cable, .. } => cable.clone(),
            _ => same.paired.clone(),
        };
        self.renamed.retain(|renamed| renamed.paired != same.paired);
        self.renamed.push(Renamed {
            paired: same.paired.clone(),
            old: same.device,
            new,
            is_saved: false,
        });
        self.effects.push(Effect::SaySame {
            paired: same.paired.clone(),
            answer,
        });
        self.overlay = same.import.map(|import| {
            Overlay::Import(Import {
                search: Search::Running,
                request: 0,
                compared: Some(same.paired),
                ..*import
            })
        });
    }

    /// The answer was saved, and `device` is the ID that the phone has now.
    pub(super) fn said_same(&mut self, paired: &DeviceId, result: Result<DeviceId, String>) {
        if result.is_ok() {
            for renamed in &mut self.renamed {
                renamed.is_saved |= renamed.paired == *paired;
            }
        } else {
            self.renamed.retain(|renamed| renamed.paired != *paired);
        }
        let import = self.import_mut();
        let import = import.filter(|import| import.compared.as_ref() == Some(paired));
        match (result, import) {
            (Ok(device), Some(import)) => {
                import.device = device;
                import.search = Search::Running;
                import.compared = None;
                import.is_awaited = true;
                self.search_again();
            }
            (Ok(_), None) => self.say(Tone::Good, words::REMEMBERED),
            (Err(reason), Some(import)) => {
                import.search = Search::Failed(reason);
                import.compared = None;
            }
            (Err(reason), None) => self.say(Tone::Bad, reason),
        }
    }

    /// Panes go on with a phone that has another ID now. Returns the IDs that are gone for this
    /// reason.
    pub(super) fn follow_renamed(&mut self) -> Vec<DeviceId> {
        let mut gone = Vec::new();
        for renamed in std::mem::take(&mut self.renamed) {
            let (has_old, has_new) = (
                self.phone(&renamed.old).is_some(),
                self.phone(&renamed.new).is_some(),
            );
            if renamed.old == renamed.new && renamed.is_saved {
                continue;
            }
            if has_old || !has_new {
                // Two different phones can both be here for good.
                let is_other = renamed.new == renamed.paired;
                if !(has_old && has_new && is_other && renamed.is_saved) {
                    self.renamed.push(renamed);
                }
                continue;
            }
            for pane in &mut self.panes {
                if let Place::Phone { device, .. } = &mut pane.place
                    && *device == renamed.old
                {
                    device.clone_from(&renamed.new);
                }
            }
            if let Some(usage) = &mut self.usage
                && usage.device == renamed.old
            {
                usage.now_is(renamed.new);
            }
            gone.push(renamed.old);
        }
        gone
    }

    /// Looks for photos again after an answer, as soon as the phone is there with its ID.
    pub(super) fn search_again(&mut self) {
        let Some(import) = self.import_mut().filter(|import| import.is_awaited) else {
            return;
        };
        let (device, by_day) = (import.device.clone(), import.by_day);
        let is_ready = |phone: &Phone| matches!(phone.status, Status::Ready(_));
        if self.phone(&device).is_some_and(is_ready) {
            self.search(device, by_day);
        }
    }

    /// The answer was saved, but the phone isn't there under its ID yet.
    pub fn is_waiting_for_import(&self, import: &Import) -> bool {
        let phone = self.phone(&import.device);
        let is_ready = phone.is_some_and(|phone| matches!(phone.status, Status::Ready(_)));
        import.is_awaited && !is_ready
    }

    // Phones that share only photos

    /// Why nothing can be changed in this place, if that is so.
    pub(super) fn why_read_only(&self, place: &Place) -> Option<String> {
        let Place::Phone {
            device,
            storage: Some(storage),
            ..
        } = place
        else {
            return None;
        };
        let is_open = storage.shares == ferry_core::Shares::AllFiles;
        (!is_open).then(|| words::only_photos(&self.name(device)))
    }
}

/// How long an offer still works, for people.
pub fn time_left(until: Instant) -> String {
    let left = until.saturating_duration_since(Instant::now()) + Duration::from_millis(999);
    format!("{}:{:02}", left.as_secs() / 60, left.as_secs() % 60)
}

#[cfg(test)]
#[path = "wireless_tests.rs"]
pub mod tests;
