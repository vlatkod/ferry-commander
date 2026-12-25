// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The shell completions and the manual pages in `tui/generated/`, made from the commands.
//!
//! They are in the repository, so that a release only has to copy them. After a change of
//! a command, this writes them again:
//!
//! ```sh
//! UPDATE_GENERATED=1 cargo test -p tether-cli --lib generated
//! ```

use std::collections::BTreeMap;
use std::path::Path;
use std::{env, fs, io};

use clap::{Command, CommandFactory};
use clap_complete::{Shell, generate};
use clap_mangen::Man;

use crate::Cli;

/// The names of the files, and what is in them.
fn files() -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    for (shell, name) in [
        (Shell::Zsh, "_tether"),
        (Shell::Bash, "tether.bash"),
        (Shell::Fish, "tether.fish"),
    ] {
        let mut text = Vec::new();
        generate(shell, &mut Cli::command(), "tether", &mut text);
        if shell == Shell::Zsh {
            text = one_rule_for_paths(&String::from_utf8(text).unwrap()).into_bytes();
        }
        files.insert(name.to_owned(), text);
    }
    let mut command = Cli::command().disable_help_subcommand(true);
    command.build();
    files.insert("tether.1".to_owned(), page(&command).unwrap());
    for command in command.get_subcommands() {
        let name = format!("tether-{}.1", command.get_name());
        files.insert(name, page(command).unwrap());
    }
    files
}

/// After "any number of sources", clap writes a rule for the target. zsh uses that one for the
/// first path. Only one of the two is on the Mac and can be completed, so it is for all paths.
fn one_rule_for_paths(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        match lines.last_mut() {
            Some(last) if last.starts_with("'*::") && line.starts_with("':") => {
                let rule = if last.contains(":_files") {
                    &last[4..]
                } else {
                    &line[2..]
                };
                *last = format!("'*:{rule}");
            }
            _ => lines.push(line.to_owned()),
        }
    }
    lines.join("\n") + "\n"
}

/// Without the version, so that a new one doesn't change every page.
fn page(command: &Command) -> io::Result<Vec<u8>> {
    let man = Man::new(command.clone()).source("Tether").manual("Tether");
    let mut page = Vec::new();
    man.render_title(&mut page)?;
    man.render_name_section(&mut page)?;
    man.render_synopsis_section(&mut page)?;
    man.render_description_section(&mut page)?;
    man.render_options_section(&mut page)?;
    if command.has_subcommands() {
        man.render_subcommands_section(&mut page)?;
    }
    if command.get_after_help().is_some() {
        man.render_extra_section(&mut page)?;
    }
    // “EXTRA” says nothing.
    let page = String::from_utf8(page).unwrap();
    Ok(page.replace(".SH EXTRA\n", ".SH NOTES\n").into_bytes())
}

#[test]
fn completions_and_manual_are_up_to_date() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("generated");
    let files = files();
    if env::var_os("UPDATE_GENERATED").is_some() {
        fs::create_dir_all(&folder).unwrap();
        for (name, text) in &files {
            fs::write(folder.join(name), text).unwrap();
        }
    }
    let mut there: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    there.sort();
    assert!(there.iter().eq(files.keys()), "other files: {there:?}");
    for (name, text) in files {
        assert!(
            fs::read(folder.join(&name)).unwrap() == text,
            "{name} is out of date. Run: UPDATE_GENERATED=1 cargo test -p tether-cli --lib generated"
        );
    }
}
