// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Draws the page that shows what fills a phone. Every part of the bar has a character of its own,
//! which is also in front of its name (STO-8).

use ferry_core::{FileType, UsageFile};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use super::{App, BOLD, DATE_WIDTH, DIM, Look, SIZE_WIDTH, draw_text, end_of, fit, fit_end, pad};
use crate::screen::app::{Progress, Usage};
use crate::screen::words;
use crate::text::{self, printable};

const COLORS: [Color; 6] = [
    Color::Blue,
    Color::Magenta,
    Color::Green,
    Color::Yellow,
    Color::Red,
    Color::Cyan,
];

struct Part {
    sign: &'static str,
    style: Style,
    size: u64,
    label: &'static str,
    /// The key that shows only this type.
    key: String,
    is_chosen: bool,
}

pub fn draw_page(frame: &mut Frame, app: &mut App, look: Look, area: Rect) {
    let width = usize::from(area.width);
    let Some(usage) = app.usage_page() else {
        return;
    };
    let name = app.name(&usage.device);
    let title = words::usage_title(&name, &usage.storage);
    let title = Line::styled(fit_end(&title, width), BOLD);
    if let Some(problem) = app.usage_problem(usage) {
        let [head, rest] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
        frame.render_widget(title, head);
        draw_text(frame, &problem, rest);
        return;
    }
    let parts = parts(usage, look);
    let mut lines = vec![title];
    let (used, state) = words::usage_state(usage);
    let room = width.saturating_sub(state.width() + 1);
    lines.push(Line::from(vec![
        Span::raw(pad(&fit_end(&used, room), room + 1)),
        Span::styled(state, BOLD),
    ]));
    let cells = cells(&parts, usage.storage.capacity, width);
    let bar = parts.iter().zip(cells);
    let bar = bar.map(|(part, count)| Span::styled(part.sign.repeat(count), part.style));
    lines.push(bar.collect());
    let half = width / 2;
    for pair in parts.chunks(2) {
        let mut line = Line::default();
        for part in pair {
            line.push_span(Span::styled(pad(&part.key, 4), look.color(Color::Cyan)));
            line.push_span(Span::styled(part.sign.repeat(2), part.style));
            let label = format!(" {} ", pad(part.label, 23));
            let size = format!("{:>5}", text::size(part.size));
            let style = if part.is_chosen {
                BOLD.add_modifier(Modifier::REVERSED)
            } else {
                Style::new()
            };
            line.push_span(Span::styled(format!("{label}{size}"), style));
            line.push_span(" ".repeat(half.saturating_sub(4 + 2 + 25 + 5)));
        }
        lines.push(line);
    }
    lines.push(Line::styled(fit_end(&words::usage_note(usage), width), DIM));
    lines.push(Line::from(words::usage_filters(usage)));
    let head = file_row(
        ["", words::COLUMNS[0], words::IN_FOLDER, "Size", "Changed"],
        width,
    );
    lines.push(Line::styled(head, DIM));

    let head = u16::try_from(lines.len()).unwrap_or(0);
    let [top, list, below] = Layout::vertical([
        Constraint::Length(head),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    frame.render_widget(Paragraph::new(lines), top);
    frame.render_widget(Line::from(fit_end(&words::usage_sum(usage), width)), below);
    draw_files(frame, app, look, list);
}

fn draw_files(frame: &mut Frame, app: &mut App, look: Look, area: Rect) {
    let width = usize::from(area.width);
    let Some(usage) = &mut app.usage else {
        return;
    };
    usage.height = area.height.into();
    usage.scroll();
    let shown = usage.files.iter().enumerate();
    let mut lines: Vec<Line> = shown
        .skip(usage.top)
        .take(usage.height)
        .map(|(index, file)| {
            let is_marked = usage.is_marked(file);
            let mut style = if is_marked {
                look.color(Color::Yellow).patch(BOLD)
            } else {
                Style::new()
            };
            if index == usage.cursor {
                style = style.add_modifier(Modifier::REVERSED);
            }
            Line::styled(row_of(file, is_marked, width, look), style)
        })
        .collect();
    if lines.is_empty() {
        let text = if usage.progress() == Progress::Reading {
            words::READING
        } else {
            words::NO_FILES
        };
        lines.push(Line::styled(text, DIM));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn row_of(file: &UsageFile, is_marked: bool, width: usize, look: Look) -> String {
    let mut names: Vec<_> = file.path.components().map(printable).collect();
    let name = names.pop().unwrap_or_default();
    let date = file.modified.as_ref();
    let date = date.map_or_else(|| "-".into(), |date| text::date(date, look.year));
    let mark = if is_marked { "*" } else { "" };
    let folder = format!("/{}", names.join("/"));
    file_row([mark, &name, &folder, &text::size(file.size), &date], width)
}

fn file_row([mark, name, folder, size, date]: [&str; 5], width: usize) -> String {
    let end = format!("  {size:>SIZE_WIDTH$}  {}", pad(date, DATE_WIDTH));
    let room = width.saturating_sub(end.width() + 4);
    let folders = room * 2 / 5;
    let names = room - folders;
    // The end of a path says more than its start.
    let folder = pad(&end_of(folder, folders), folders);
    format!(
        "{} {}  {folder}{end}",
        pad(mark, 1),
        pad(&fit(name, names), names)
    )
}

fn parts(usage: &Usage, look: Look) -> Vec<Part> {
    let types = usage.types().into_iter().zip(COLORS).enumerate();
    let mut parts: Vec<_> = types
        .map(|(index, ((file_type, amount), color))| Part {
            sign: sign(file_type),
            style: look.color(color),
            size: amount.size,
            label: words::file_type(file_type),
            key: format!("[{}]", index + 1),
            is_chosen: usage.file_type == Some(file_type),
        })
        .collect();
    let is_complete = usage.progress() == Progress::Complete;
    let other = |sign, size, label| Part {
        sign,
        style: Style::new(),
        size,
        label,
        key: String::new(),
        is_chosen: false,
    };
    let sign = if is_complete { "=" } else { "?" };
    parts.push(other(sign, usage.rest(), words::usage_rest(usage)));
    let free = usage.storage.free.min(usage.storage.capacity);
    parts.push(other("·", free, words::FREE));
    parts
}

fn sign(file_type: FileType) -> &'static str {
    match file_type {
        FileType::Photo => "█",
        FileType::Video => "▓",
        FileType::Music => "▒",
        FileType::Document => "▚",
        FileType::Archive => "▞",
        FileType::Other => "░",
    }
}

/// How many characters each part gets. What is there gets at least one.
fn cells(parts: &[Part], capacity: u64, width: usize) -> Vec<usize> {
    let share = |size: u64| {
        let cells = u128::from(size) * width as u128;
        let cells = cells.checked_div(u128::from(capacity)).unwrap_or(0);
        usize::try_from(cells).unwrap_or(width).min(width)
    };
    let mut cells: Vec<usize> = (parts.iter())
        .map(|part| share(part.size).max(usize::from(part.size > 0)))
        .collect();
    // The largest part takes what was rounded away, or gives what is too much.
    loop {
        let sum: usize = cells.iter().sum();
        let Some(largest) = cells.iter_mut().max().filter(|largest| **largest > 0) else {
            return cells;
        };
        if sum <= width {
            *largest += width - sum;
            return cells;
        }
        *largest -= (sum - width).min((*largest).div_ceil(2));
    }
}
