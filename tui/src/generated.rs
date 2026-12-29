// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The shell completions and the manual pages in `tui/generated/`, made from the commands.
//!
//! They are in the repository, so that a release only has to copy them. After a change of
//! a command, this writes them again:
//!
//! ```sh
//! UPDATE_GENERATED=1 cargo test -p ferry-cli --lib generated
//! ```

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;
use std::{env, fs, io};

use clap::{Arg, Command, CommandFactory, ValueHint};
use clap_complete::{Shell, generate};
use clap_mangen::Man;

use crate::Cli;

/// The names of the files, and what is in them.
fn files() -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let written = |shell| {
        let mut text = Vec::new();
        generate(shell, &mut Cli::command(), "freight", &mut text);
        String::from_utf8(text).unwrap()
    };
    let zsh = one_rule_for_paths(&written(Shell::Zsh));
    let fish = written(Shell::Fish) + FISH_PATHS;
    files.insert("_freight".to_owned(), zsh.into_bytes());
    files.insert("freight.fish".to_owned(), fish.into_bytes());
    files.insert("freight.bash".to_owned(), bash().into_bytes());
    let mut command = Cli::command().disable_help_subcommand(true);
    command.build();
    files.insert("freight.1".to_owned(), page(&command).unwrap());
    for command in command.get_subcommands() {
        let name = format!("freight-{}.1", command.get_name());
        files.insert(name, page(command).unwrap());
    }
    files
}

/// fish offers files wherever a command doesn't say otherwise.
const FISH_PATHS: &str = r#"complete -c freight -n "__fish_freight_using_subcommand devices ls import" -f
complete -c freight -n "__fish_freight_using_subcommand pull" -f -a "(__fish_complete_directories)"
"#;

/// clap's own completions don't suit the old bash of macOS: they type a "-" where a path is
/// expected, and don't know "--option=value".
fn bash() -> String {
    let mut command = Cli::command();
    command.build();
    let names: Vec<_> = command.get_subcommands().map(Command::get_name).collect();
    let mut values = String::new();
    let mut options = String::new();
    for command in command.get_subcommands() {
        let name = command.get_name();
        let longs: Vec<_> = command.get_arguments().filter_map(Arg::get_long).collect();
        if !longs.is_empty() {
            let longs = longs.join(" --");
            writeln!(options, "    {name}) words=\"--{longs}\" ;;").unwrap();
        }
        for argument in command.get_arguments() {
            let Some(long) = argument.get_long() else {
                continue;
            };
            let choices: Vec<_> = argument
                .get_possible_values()
                .iter()
                .map(|value| value.get_name().to_owned())
                .collect();
            let action = if !argument.get_action().takes_values() {
                continue;
            } else if !choices.is_empty() {
                format!("words=\"{}\"", choices.join(" "))
            } else if argument.get_value_hint() == ValueHint::DirPath {
                "kind=folders".to_owned()
            } else {
                "return".to_owned()
            };
            writeln!(values, "    \"{name} --{long}\") {action} ;;").unwrap();
        }
    }
    BASH.replace("@names@", &names.join(" "))
        .replace("@values@\n", &values)
        .replace("@options@\n", &options)
}

/// Without an answer, bash completes files.
const BASH: &str = r#"# Completions of freight for bash 3.2 and later.
_freight() {
  local cur="${COMP_WORDS[COMP_CWORD]}" before="" words="" kind=words place line
  COMPREPLY=()
  if ((COMP_CWORD == 1)); then
    COMPREPLY=($(compgen -W "@names@ --help --version" -- "$cur"))
    return
  fi
  ((COMP_CWORD == 0)) || before="${COMP_WORDS[COMP_CWORD - 1]}"
  # "--option=value" is one word for bash 3.2, and three for later versions.
  if [[ $cur == --*=* ]]; then
    before="${cur%%=*}" cur="${cur#*=}"
  elif [[ $cur == "=" ]]; then
    cur=""
  elif [[ $before == "=" ]]; then
    before="${COMP_WORDS[COMP_CWORD - 2]}"
  fi
  # After "--", everything is a path.
  for ((place = 2; place < COMP_CWORD; place++)); do
    [[ ${COMP_WORDS[place]} != "--" ]] || return
  done
  case "${COMP_WORDS[1]} $before" in
@values@
    "help "*) words="@names@" ;;
    *)
      [[ $cur == -* ]] || return
      case "${COMP_WORDS[1]}" in
@options@
      esac
      ;;
  esac
  if [[ $kind == folders ]]; then
    # bash itself understands quotes, "\" and "~" better.
    [[ $cur != *[\"\'\\~]* ]] || return
    while IFS= read -r line; do COMPREPLY+=("$line"); done < <(compgen -d -- "$cur")
  else
    COMPREPLY=($(compgen -W "$words" -- "$cur"))
  fi
}
complete -o default -o filenames -F _freight freight
"#;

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
    // The usage of clap_mangen lacks what options need, and that there can be several paths.
    let usage = command.clone().render_usage().to_string();
    let usage = usage.trim_start_matches("Usage: ").to_owned();
    let man = Man::new(command.clone().override_usage(usage))
        .source("Freight Commander")
        .manual("Freight Commander");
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
    let page = page.replace(".SH EXTRA\n", ".SH NOTES\n");
    // Without quotes, what follows the empty date would be taken for it.
    let title = " 1  \"Freight Commander\" \"Freight Commander\"\n";
    assert!(
        page.contains(title),
        "clap_mangen writes titles differently now"
    );
    Ok(page
        .replacen(
            title,
            " 1 \"\" \"Freight Commander\" \"Freight Commander\"\n",
            1,
        )
        .into_bytes())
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
            "{name} is out of date. Run: UPDATE_GENERATED=1 cargo test -p ferry-cli --lib generated"
        );
    }
}
