// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Draws the [`App`]. Only the terminal's own colours, and none of them says anything that
//! isn't also there as a word or a sign (TUI-8).

use ferry_core::{TransferId, TransferState};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

use super::app::{App, Job, Overlay, Pairing, Phone, Status, Tone, Typing, time_left};
use super::pane::{Item, Pane, Place, Reading};
use super::words;
use crate::text::{self, printable};

#[path = "draw_usage.rs"]
mod draw_usage;

const MIN_WIDTH: u16 = 80;
const MIN_HEIGHT: u16 = 24;

/// A pane has room for the dates from this width on.
const WIDTH_WITH_DATES: usize = 52;
const DATE_WIDTH: usize = 12;
const SIZE_WIDTH: usize = 5;

/// A window from this height on shows several transfers.
const TALL: u16 = 30;
/// A window from this width on has room for more keys and for bars.
const WIDE: u16 = 110;
const BAR: u64 = 24;

/// Text in a dialog isn't wider than this.
const DIALOG_WIDTH: usize = 66;
/// So many lines tell more about a transfer.
const DETAILS: usize = 5;

const MAX_MESSAGE_LINES: usize = 3;

/// How to draw.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    pub has_colors: bool,
    /// Dates in this year have a time.
    pub year: u16,
}

impl Look {
    fn color(self, color: Color) -> Style {
        if self.has_colors {
            Style::new().fg(color)
        } else {
            Style::new()
        }
    }
}

const BOLD: Style = Style::new().add_modifier(Modifier::BOLD);
const DIM: Style = Style::new().add_modifier(Modifier::DIM);

pub fn draw(frame: &mut Frame, app: &mut App, look: Look) {
    let area = frame.area();
    app.is_visible = area.width >= MIN_WIDTH && area.height >= MIN_HEIGHT;
    if !app.is_visible {
        let lines = words::too_small(area.width, area.height);
        let lines = lines
            .iter()
            .flat_map(|line| wrap(line, area.width.into()))
            .map(Line::from);
        frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()), area);
        return;
    }
    let message = message(app, look, area.width.into());
    let shown = if area.height >= TALL { 3 } else { 1 };
    let [top, panes, strip, bottom, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1 + shown),
        Constraint::Length(u16::try_from(message.len()).unwrap_or(1)),
        Constraint::Length(1),
    ])
    .areas(area);
    draw_top(frame, app, look, top);
    let has_page = app.usage_page().is_some();
    if has_page {
        draw_usage::draw_page(frame, app, look, panes);
    } else {
        let halves: [Rect; 2] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(panes);
        for (side, half) in halves.into_iter().enumerate() {
            draw_pane(frame, app, look, side, half);
        }
    }
    draw_strip(frame, app, strip);
    if app.is_filtering {
        draw_filter(frame, app, bottom);
    } else {
        frame.render_widget(Paragraph::new(message), bottom);
    }
    match app.usage_page() {
        Some(usage) => {
            let shown = words::usage_keys(usage);
            draw_keys(frame, look, keys, &shown, words::USAGE_END_KEY);
        }
        None => draw_keys(frame, look, keys, &words::KEYS, words::QUIT_KEY),
    }
    draw_overlay(frame, app, look);
}

// Lines around the panes

fn draw_top(frame: &mut Frame, app: &App, look: Look, area: Rect) {
    let mut line = Line::from(Span::styled(
        format!("freight {}", env!("CARGO_PKG_VERSION")),
        BOLD,
    ));
    // Those that are away are in the list for `w`.
    let there = |phone: &&Phone| phone.status != Status::Away;
    for phone in app.phones.iter().filter(there) {
        let (sign, style) = match phone.status {
            Status::Ready(_) => ("●", look.color(Color::Green)),
            _ => ("○", look.color(Color::Yellow)),
        };
        line.push_span("   ");
        line.push_span(Span::styled(sign, style));
        let status = words::status(&phone.status);
        let way = if phone.is_wifi { " (Wi-Fi)" } else { "" };
        line.push_span(format!(" {} {status}{way}", fit(&phone.name, 24)));
    }
    let help = "? Help";
    let [left, right] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(8)]).areas(area);
    frame.render_widget(line, left);
    frame.render_widget(Line::from(help).right_aligned(), right);
}

fn message(app: &App, look: Look, width: usize) -> Vec<Line<'static>> {
    let (sign, style) = match app.message.tone {
        Tone::Plain => ("", Style::new()),
        Tone::Good => ("✓ ", look.color(Color::Green)),
        Tone::Bad => ("! ", look.color(Color::Red).patch(BOLD)),
    };
    let mut lines = wrap(&format!("{sign}{}", app.message.text), width);
    if lines.len() > MAX_MESSAGE_LINES {
        lines.truncate(MAX_MESSAGE_LINES);
        if let Some(last) = lines.last_mut() {
            *last = format!("{}…", fit(last, width.saturating_sub(1)));
        }
    }
    if app.is_filtering || lines.is_empty() {
        lines = vec![String::new()];
    }
    let lines = lines.into_iter();
    lines.map(|line| Line::styled(line, style)).collect()
}

fn draw_filter(frame: &mut Frame, app: &App, area: Rect) {
    // The end of a long text matters most while it is typed.
    let filter = end_of(&app.pane().filter, usize::from(area.width) / 2);
    let typed = u16::try_from(filter.width() + 1).unwrap_or(0);
    let line = Line::from(vec![
        Span::raw(format!("/{filter}")),
        Span::styled(format!("   {}", words::FILTER_END), DIM),
    ]);
    frame.render_widget(line, area);
    frame.set_cursor_position(Position::new(area.x + typed, area.y));
}

fn draw_keys(frame: &mut Frame, look: Look, area: Rect, all: &[(&str, &str)], last: (&str, &str)) {
    let (quit, name) = last;
    let width = |key: &str, name: &str| key.width() + name.width() + 3;
    let mut room = usize::from(area.width).saturating_sub(quit.width() + 1 + name.width());
    let fitting = all.iter().take_while(|(key, name)| {
        let is_fitting = width(key, name) <= room;
        room = room.saturating_sub(width(key, name));
        is_fitting
    });
    let mut line = Line::default();
    for (key, name) in fitting.chain([&last]) {
        line.push_span(Span::styled(*key, look.color(Color::Cyan).patch(BOLD)));
        line.push_span(format!(" {name}  "));
    }
    frame.render_widget(line, area);
}

// Transfers

fn draw_strip(frame: &mut Frame, app: &App, area: Rect) {
    let failed = |job: &&Job| job.state == TransferState::Failed;
    let mut title = words::strip_title(
        app.unfinished(),
        app.has_paused_all(),
        app.jobs.iter().filter(failed).count(),
    );
    if app.is_unsaved {
        title = format!("{title} · ! {}", words::NOT_SAVED);
    }
    let width = usize::from(area.width);
    let mut lines = vec![Line::styled(fit_end(&title, width), BOLD)];
    let rows = usize::from(area.height) - 1;
    // What is running comes first, whatever was added before it.
    let mut jobs: Vec<_> = (app.jobs.iter())
        .filter(|job| !job.state.is_finished())
        .collect();
    jobs.sort_by_key(|job| !job.state.is_running());
    let has_more = jobs.len() > rows;
    for (row, job) in jobs.iter().take(rows).enumerate() {
        let more = if has_more && row + 1 == rows {
            format!("  {}", words::more(jobs.len() - rows))
        } else {
            String::new()
        };
        let line = job_line(job, width - more.width());
        lines.push(Line::from(format!("{line}{more}")));
    }
    if jobs.is_empty() {
        let text = app.no_queue.as_deref().unwrap_or(words::IDLE);
        lines.push(Line::styled(fit_end(text, width), DIM));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn job_line(job: &Job, width: usize) -> String {
    let sign = match job.state {
        TransferState::Running | TransferState::Verifying => "›",
        TransferState::Paused
        | TransferState::Interrupted
        | TransferState::Locked
        | TransferState::NotShared => "‖",
        TransferState::Asking | TransferState::EarlierCopyMissing => "?",
        TransferState::Failed => "!",
        TransferState::Done => "✓",
        TransferState::Canceled => "-",
        TransferState::Queued => "·",
    };
    let part = |of: u64| {
        let done = u128::from(job.bytes) * u128::from(of);
        let done = done.checked_div(u128::from(job.total_bytes)).unwrap_or(0);
        u64::try_from(done).unwrap_or(0).min(of)
    };
    let bar = if width >= usize::from(WIDE) {
        let full = usize::try_from(part(BAR)).unwrap_or(0);
        let empty = usize::try_from(BAR).unwrap_or(0) - full;
        format!("[{}{}] ", "#".repeat(full), "-".repeat(empty))
    } else {
        String::new()
    };
    let end = format!(
        "  {bar}{:>3}% of {:>5}  {:<14}",
        part(100),
        text::size(job.total_bytes),
        words::state(job)
    );
    let room = width.saturating_sub(end.width() + 2);
    format!("{sign} {}{end}", pad(&fit(&job.name, room), room))
}

// Panes

fn draw_pane(frame: &mut Frame, app: &mut App, look: Look, side: usize, area: Rect) {
    let is_active = side == app.active;
    let width = usize::from(area.width).saturating_sub(2);
    let is_usable = app.is_usable(side);
    let pane = &app.panes[side];
    let title = {
        let filter = match pane.filter.as_str() {
            "" => String::new(),
            filter => format!(" [/{}]", fit(filter, width / 3)),
        };
        let room = width.saturating_sub(filter.width() + 2);
        // The end of a path says more than its start.
        format!(" {}{filter} ", end_of(&app.place_name(&pane.place), room))
    };
    let mut block = Block::bordered().title(Span::styled(
        title,
        if is_active { BOLD } else { Style::new() },
    ));
    if is_active {
        block = block
            .border_type(BorderType::Thick)
            .border_style(look.color(Color::Cyan));
    }
    if is_usable && !matches!(pane.reading, Reading::Failed(_)) {
        block = block.title_bottom(format!(" {} ", fit_end(&foot(pane), width - 2)));
    }
    let inside = block.inner(area);
    frame.render_widget(block, area);

    if !is_usable {
        let lines = problem(app, side);
        draw_text(frame, &lines, inside);
        return;
    }
    if let Reading::Failed(reason) = &pane.reading {
        let lines = [reason.clone(), words::READ_AGAIN.into()];
        draw_text(frame, &lines, inside);
        return;
    }
    let [head, list] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(inside);
    let pane = &mut app.panes[side];
    pane.height = list.height.into();
    pane.scroll();
    let [first, second, third] = words::COLUMNS;
    let head_line = row(["", first, second, third], width);
    frame.render_widget(Line::styled(head_line, DIM), head);

    let rows = pane.top..pane.rows().min(pane.top + pane.height);
    let mut lines: Vec<Line> = rows
        .map(|index| {
            let item = pane.item(index);
            let mut style = item.map_or(Style::new(), |item| item_style(item, look));
            let is_marked = item.is_some_and(|item| pane.is_marked(item));
            if is_marked {
                style = look.color(Color::Yellow).patch(BOLD);
            }
            if index == pane.cursor {
                let modifier = if is_active {
                    Modifier::REVERSED
                } else {
                    Modifier::UNDERLINED
                };
                style = style.add_modifier(modifier);
            }
            Line::styled(item_row(item, is_marked, width, look), style)
        })
        .collect();
    if pane.count() == 0 {
        let text = if pane.reading == Reading::First {
            words::READING.to_owned()
        } else if !pane.filter.is_empty() {
            words::no_matches(&pane.filter)
        } else if pane.is_empty() {
            words::EMPTY.to_owned()
        } else {
            words::ONLY_HIDDEN.to_owned()
        };
        lines.extend(
            wrap(&text, width)
                .into_iter()
                .map(|line| Line::styled(line, DIM)),
        );
    }
    frame.render_widget(Paragraph::new(lines), list);
}

fn problem(app: &App, side: usize) -> Vec<String> {
    let Some(id) = app.panes[side].place.device() else {
        return words::no_phone(app.has_usb_problem);
    };
    let status = app.phone(id).map(|phone| &phone.status);
    words::problem(&app.name(id), status, app.uses.get(id))
}

/// The first line is a title.
fn draw_text(frame: &mut Frame, lines: &[String], area: Rect) {
    let width = usize::from(area.width).saturating_sub(2);
    let mut shown = vec![Line::default()];
    for (index, line) in lines.iter().enumerate() {
        let style = if index == 0 { BOLD } else { Style::new() };
        for line in wrap(line, width) {
            shown.push(Line::styled(format!(" {line}"), style));
        }
        shown.push(Line::default());
    }
    if shown.len() > usize::from(area.height) {
        // The words matter more than the space between them.
        shown.retain(|line| line.width() > 0);
    }
    frame.render_widget(Paragraph::new(shown), area);
}

fn foot(pane: &Pane) -> String {
    let marked = pane.marked();
    let size = marked
        .iter()
        .fold(0, |sum: u64, item| sum.saturating_add(item.size()));
    let mut text = words::foot(pane.count(), marked.len(), size, pane.free);
    if pane.unreadable > 0 {
        text = format!("{} · {text}", words::unreadable(pane.unreadable));
    }
    if matches!(pane.reading, Reading::First | Reading::Again(_)) {
        text = format!("{} · {text}", words::READING);
    }
    text
}

fn item_style(item: &Item, look: Look) -> Style {
    if item.is_folder() {
        look.color(Color::Blue).patch(BOLD)
    } else {
        Style::new()
    }
}

fn item_row(item: Option<&Item>, is_marked: bool, width: usize, look: Look) -> String {
    let Some(item) = item else {
        return row(["", "..", words::UP, ""], width);
    };
    let mark = if is_marked { "*" } else { "" };
    let mut name = printable(&item.name);
    let size = if item.is_link {
        words::LINK.to_owned()
    } else if item.is_folder() {
        name.push('/');
        words::FOLDER.to_owned()
    } else {
        text::size(item.size())
    };
    let date = item.modified.as_ref();
    let date = date.map_or_else(|| "-".into(), |date| text::date(date, look.year));
    row([mark, &name, &size, &date], width)
}

fn row([mark, name, size, date]: [&str; 4], width: usize) -> String {
    let date = if width >= WIDTH_WITH_DATES {
        format!("  {}", pad(date, DATE_WIDTH))
    } else {
        String::new()
    };
    let end = format!(" {size:>SIZE_WIDTH$}{date}");
    let room = width.saturating_sub(end.width() + 2);
    format!("{} {}{end}", pad(mark, 1), pad(&fit(name, room), room))
}

// Above the panes

fn draw_overlay(frame: &mut Frame, app: &App, look: Look) {
    let area = frame.area();
    match &app.overlay {
        None => {}
        Some(Overlay::Help) => {
            let mut lines: Vec<Line> = (words::HELP.iter())
                .map(|(keys, text)| {
                    Line::from(vec![
                        Span::styled(pad(keys, 16), look.color(Color::Cyan).patch(BOLD)),
                        Span::raw(*text),
                    ])
                })
                .collect();
            lines.push(Line::default());
            lines.extend(words::HELP_END.map(Line::from));
            draw_box(frame, look, words::HELP_TITLE, lines);
        }
        Some(Overlay::Notice(text)) => {
            let mut lines: Vec<Line> = wrap(text, 60).into_iter().map(Line::from).collect();
            lines.push(Line::default());
            lines.push(Line::from(words::CLOSE));
            draw_box(frame, look, words::NOTICE_TITLE, lines);
        }
        Some(Overlay::Info { item, place }) => draw_info(frame, app, look, item, place),
        Some(Overlay::Places { places, selected }) => {
            let height = usize::from(area.height) - 8;
            let width = usize::from(area.width) - 12;
            let start = (selected + 1).saturating_sub(height);
            let spots = places.iter().enumerate().skip(start).take(height);
            let mut lines: Vec<Line> = spots
                .map(|(index, spot)| {
                    let number = match index {
                        0..9 => (index + 1).to_string(),
                        _ => String::new(),
                    };
                    let line = format!(" {number:1}  {} ", fit(&spot.label, width));
                    let is_selected = index == *selected;
                    let modifier = if is_selected {
                        Modifier::REVERSED
                    } else {
                        Modifier::empty()
                    };
                    Line::styled(line, Style::new().add_modifier(modifier))
                })
                .collect();
            lines.push(Line::default());
            lines.push(Line::from(words::PLACES_END));
            draw_box(frame, look, words::PLACES_TITLE, lines);
        }
        Some(Overlay::Typing(typing)) => draw_typing(frame, app, look, typing),
        Some(Overlay::Delete { place, items }) => {
            let is_mac = place.device().is_none();
            let (title, text) = words::delete(items, &app.place_name(place), is_mac);
            let lines = text
                .into_iter()
                .chain([String::new(), words::DELETE_KEYS.into()]);
            draw_dialog(frame, look, &title, lines);
        }
        Some(Overlay::Question(question)) => {
            if let Some(job) = app.asked_job(question) {
                let others = (!question.others.is_empty())
                    .then(|| (app.other_names(question), question.is_for_all));
                let lines = words::question(job, others, &app.target(job));
                draw_dialog(frame, look, words::QUESTION_TITLE, lines);
            }
        }
        Some(Overlay::Import(import)) => {
            let into = app.place_name(&Place::Mac(app.import_folder.clone()));
            let lines = words::import(
                import,
                &app.name(&import.device),
                &into,
                app.can_delete_after_import(&import.device),
                app.is_waiting_for_import(import),
            );
            draw_dialog(frame, look, words::IMPORT_TITLE, lines);
        }
        Some(Overlay::Transfers(selected)) => draw_transfers(frame, app, look, *selected),
        Some(Overlay::Quit(count)) => {
            let [title, text, keys] = words::quit(*count, app.is_changing_files());
            let mut lines: Vec<Line> = wrap(&text, 60).into_iter().map(Line::from).collect();
            lines.push(Line::default());
            lines.push(Line::styled(keys, BOLD));
            draw_box(frame, look, &title, lines);
        }
        Some(overlay) => draw_wireless(frame, app, look, overlay),
    }
}

fn draw_info(frame: &mut Frame, app: &App, look: Look, item: &Item, place: &Place) {
    let area = frame.area();
    let width = usize::from(area.width) - 20;
    let mut lines = Vec::new();
    let info = words::info(item, &app.place_name(place));
    for (name, value) in info {
        for (index, part) in wrap(&value, width).into_iter().enumerate() {
            let name = if index == 0 { name } else { "" };
            lines.push(Line::from(vec![
                Span::styled(pad(name, 10), DIM),
                Span::raw(part),
            ]));
        }
    }
    // A long name could fill the window.
    lines.truncate(usize::from(area.height) - 6);
    lines.push(Line::default());
    lines.push(Line::from(words::CLOSE));
    draw_box(frame, look, words::INFO_TITLE, lines);
}

fn draw_wireless(frame: &mut Frame, app: &App, look: Look, overlay: &Overlay) {
    match overlay {
        Overlay::Wifi(selected) => draw_phones(frame, app, look, *selected),
        Overlay::Pairing(pairing) => draw_pairing(frame, look, pairing),
        Overlay::Unpair(paired) => {
            let lines = words::unpair(&paired.name, app.waiting_for(paired).len());
            draw_dialog(frame, look, words::UNPAIR_TITLE, lines);
        }
        Overlay::DeleteFiles(doomed) => {
            let lines = words::delete_files(&doomed.files);
            draw_dialog(frame, look, words::DELETE_FILES_TITLE, lines);
        }
        Overlay::Sharing(name, shares) => {
            draw_dialog(
                frame,
                look,
                words::SHARING_TITLE,
                words::sharing(name, *shares),
            );
        }
        Overlay::Same(same) => {
            draw_dialog(frame, look, words::SAME_TITLE, words::same(same));
        }
        _ => {}
    }
}

fn draw_typing(frame: &mut Frame, app: &App, look: Look, typing: &Typing) {
    let (title, label) = words::typing(&typing.what, |place| app.place_name(place));
    let width = 60;
    let (before, after) = typing.line.parts();
    let before = end_of(before, width - 10);
    let after = fit_end(after, (width - 1).saturating_sub(before.width()));
    let typed = format!("{before}{after}");
    let mut lines: Vec<Line> = wrap(&label, width).into_iter().map(Line::from).collect();
    let row = lines.len();
    let style = Style::new().add_modifier(Modifier::UNDERLINED);
    lines.push(Line::styled(pad(&typed, width), style));
    if let Some(problem) = &typing.problem {
        let style = look.color(Color::Red).patch(BOLD);
        let problem = wrap(&format!("! {problem}"), width);
        lines.extend(problem.into_iter().map(|line| Line::styled(line, style)));
    }
    lines.push(Line::default());
    lines.push(Line::from(words::TYPING_END));
    let inside = draw_box(frame, look, title, lines);
    let column = u16::try_from(before.width()).unwrap_or(0);
    let row = u16::try_from(row).unwrap_or(0);
    frame.set_cursor_position(Position::new(inside.x + column, inside.y + row));
}

/// Shows sentences. Those that start with `!` are important.
fn draw_dialog(
    frame: &mut Frame,
    look: Look,
    title: &str,
    lines: impl IntoIterator<Item = String>,
) {
    let mut shown = Vec::new();
    for line in lines {
        let style = if line.starts_with('!') {
            look.color(Color::Red).patch(BOLD)
        } else {
            Style::new()
        };
        if line.is_empty() {
            shown.push(Line::default());
        } else if line.width() <= DIALOG_WIDTH {
            // Keeps the spaces of a table.
            shown.push(Line::styled(line, style));
        } else {
            let parts = wrap(&line, DIALOG_WIDTH).into_iter();
            shown.extend(parts.map(|part| Line::styled(part, style)));
        }
    }
    draw_box(frame, look, title, shown);
}

fn draw_transfers(frame: &mut Frame, app: &App, look: Look, selected: Option<TransferId>) {
    let area = frame.area();
    let width = usize::from(area.width) - 8;
    let mut lines = vec![Line::styled(words::transfer_counts(&app.jobs), DIM)];
    if app.jobs.is_empty() {
        lines = vec![Line::from(words::NO_TRANSFERS)];
    } else {
        // The box is always the same, whatever there is to say about a transfer.
        let height = usize::from(area.height) - 15;
        let row = app.jobs.iter().position(|job| Some(job.id) == selected);
        let row = row.unwrap_or(0);
        let start = (row + 1).saturating_sub(height);
        for index in start..start + height {
            let Some(job) = app.jobs.get(index) else {
                lines.push(Line::default());
                continue;
            };
            let mut style = match job.state {
                TransferState::Failed => look.color(Color::Red),
                TransferState::Done => look.color(Color::Green),
                _ => Style::new(),
            };
            if index == row {
                style = style.add_modifier(Modifier::REVERSED);
            }
            lines.push(Line::styled(job_line(job, width), style));
        }
        lines.push(Line::default());
        let details = words::transfer_details(&app.jobs[row], &app.target(&app.jobs[row]));
        let details = details.iter().flat_map(|line| wrap(line, width));
        let mut details: Vec<_> = details.collect();
        if details.len() > DETAILS {
            details.truncate(DETAILS);
            details[DETAILS - 1] = fit_end(&format!("{} …", details[DETAILS - 1]), width);
        }
        details.resize(DETAILS, String::new());
        lines.extend(details.into_iter().map(Line::from));
    }
    lines.push(Line::default());
    lines.extend(words::TRANSFERS_KEYS.map(Line::from));
    draw_box(frame, look, words::TRANSFERS_TITLE, lines);
}

fn draw_phones(frame: &mut Frame, app: &App, look: Look, selected: Option<[u8; 16]>) {
    let phones = &app.wireless.phones;
    let height = usize::from(frame.area().height) - 10;
    let row = phones.iter().position(|p| Some(p.number) == selected);
    let row = row.unwrap_or(0);
    let start = (row + 1).saturating_sub(height);
    let shown = phones.iter().enumerate().skip(start).take(height);
    let mut lines: Vec<Line> = shown
        .map(|(index, paired)| {
            let status = words::wifi_status(app.phone_of(paired));
            let line = format!(" {}  {} ", pad(&fit(&paired.name, 34), 34), pad(status, 22));
            let is_selected = index == row;
            let modifier = if is_selected {
                Modifier::REVERSED
            } else {
                Modifier::empty()
            };
            Line::styled(line, Style::new().add_modifier(modifier))
        })
        .collect();
    if let Some(problem) = &app.wireless.problem {
        lines.push(Line::default());
        let style = look.color(Color::Red).patch(BOLD);
        let problem = wrap(&format!("! {problem}"), DIALOG_WIDTH);
        lines.extend(problem.into_iter().map(|line| Line::styled(line, style)));
    }
    lines.push(Line::default());
    lines.extend(words::WIFI_KEYS.map(Line::from));
    draw_box(frame, look, words::WIFI_TITLE, lines);
}

fn draw_pairing(frame: &mut Frame, look: Look, pairing: &Pairing) {
    let area = frame.area();
    let Pairing::Offered(offer) = pairing else {
        return draw_dialog(frame, look, words::PAIR_TITLE, words::pairing(pairing));
    };
    let Some(code) = &offer.code else {
        return draw_dialog(frame, look, words::PAIR_TITLE, words::pairing(pairing));
    };
    let width = code.first().map_or(0, |line| line.chars().count());
    // A line above it, and one below.
    if usize::from(area.width) < width || usize::from(area.height) < code.len() + 2 {
        return draw_dialog(frame, look, words::PAIR_TITLE, words::code_too_large());
    }
    // Without a box, because it needs nearly all of a small window.
    frame.render_widget(Clear, area);
    let [above, middle, below] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(u16::try_from(code.len()).unwrap_or(u16::MAX)),
        Constraint::Length(1),
    ])
    .flex(ratatui::layout::Flex::Center)
    .areas(area);
    frame.render_widget(Line::styled(words::SCAN, BOLD).centered(), above);
    // Black on white, whatever the colours of the terminal are, or no phone could read it. So
    // this isn't a question of taste, and `NO_COLOR` doesn't change it.
    let ink = Style::new().fg(Color::Indexed(16)).bg(Color::Indexed(231));
    let lines = code
        .iter()
        .map(|line| Line::styled(line.as_str(), ink).centered());
    let lines: Vec<_> = lines.collect();
    let [middle] = Layout::horizontal([Constraint::Length(u16::try_from(width).unwrap_or(0))])
        .flex(ratatui::layout::Flex::Center)
        .areas(middle);
    frame.render_widget(Paragraph::new(lines), middle);
    let keys = words::code_keys(&time_left(offer.until));
    frame.render_widget(Line::from(keys).centered(), below);
}

/// Returns where the lines are.
fn draw_box(frame: &mut Frame, look: Look, title: &str, lines: Vec<Line>) -> Rect {
    let area = frame.area();
    let width = lines.iter().map(Line::width).max().unwrap_or(0);
    let width = width.max(title.width() + 2) + 4;
    let width = u16::try_from(width).unwrap_or(u16::MAX).min(area.width);
    let height = u16::try_from(lines.len() + 2).unwrap_or(u16::MAX);
    let height = height.min(area.height);
    let place = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    let block = Block::bordered()
        .border_type(BorderType::Double)
        .border_style(look.color(Color::Cyan))
        .title(Span::styled(format!(" {title} "), BOLD))
        .padding(ratatui::widgets::Padding::horizontal(1));
    frame.render_widget(Clear, place);
    let inside = block.inner(place);
    frame.render_widget(Paragraph::new(lines).block(block), place);
    inside
}

// Text that fits (TUI-11)

/// What the user sees as single characters. Accents and joined emoji stay whole.
fn characters(text: &str) -> Vec<String> {
    let span = Span::raw(text);
    let characters = span.styled_graphemes(Style::new());
    characters.map(|c| c.symbol.to_owned()).collect()
}

/// As many characters from the start as fit.
fn start(characters: &[String], width: usize) -> usize {
    let mut used = 0;
    let fits = |c: &&String| {
        used += c.width();
        used <= width
    };
    characters.iter().take_while(fits).count()
}

/// Shortens a name in the middle, because its end says what kind of file it is.
pub fn fit(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let all = characters(text);
    let end = end_of(text, (width / 3).max(1) + 1);
    let end = end.strip_prefix('…').unwrap_or(&end);
    let count = start(&all, width.saturating_sub(end.width() + 1));
    let text = format!("{}…{end}", all[..count].concat());
    if text.width() <= width {
        text
    } else {
        String::new()
    }
}

/// Shortens a sentence.
fn fit_end(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let all = characters(text);
    let count = start(&all, width.saturating_sub(1));
    format!("{}…", all[..count].concat())
}

/// The end of a text that is too long.
fn end_of(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let mut all = characters(text);
    all.reverse();
    all.truncate(start(&all, width.saturating_sub(1)));
    all.reverse();
    format!("…{}", all.concat())
}

fn pad(text: &str, width: usize) -> String {
    let missing = width.saturating_sub(text.width());
    format!("{text}{}", " ".repeat(missing))
}

/// Breaks text into lines at spaces, and inside of a word only if it is longer than a line.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        if !line.is_empty() && line.width() + 1 + word.width() <= width {
            line.push(' ');
            line.push_str(word);
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        let mut rest = characters(word);
        while rest.concat().width() > width {
            let count = start(&rest, width).max(1);
            lines.push(rest.drain(..count).collect());
        }
        line = rest.concat();
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
#[path = "draw_tests.rs"]
mod tests;
