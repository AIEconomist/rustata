//! The data files that the do-files of a project read and write, as far as their text tells.

use std::path::{Component, Path};

use crate::commands::split_options;
use crate::runtime::control_flow::{leading_word, split_condition};
use crate::runtime::macros::unquoted_elements;
use crate::runtime::source::{SourceCursor, SourceItem};
use crate::runtime::validate::{MACRO, mask_macros};
use crate::runtime::{peel_prefixes, split_by_prefix, split_command_word};

#[derive(Debug, Default)]
pub(super) struct NamedFiles {
    /// Names without macros, with the ending that the command adds.
    pub(super) read: Vec<String>,
    written: Vec<String>,
}

impl NamedFiles {
    /// Add the files that the do-file or program body `source` names.
    pub(super) fn add(&mut self, source: &str, semicolon: bool) {
        let mut cursor = SourceCursor::with_delimit("", source, semicolon);
        // What follows a syntax error isn't read.
        while let Ok(Some(item)) = cursor.next_item() {
            match item {
                SourceItem::Statement { text, .. } => self.add_statement(&mask_macros(&text)),
                SourceItem::DefineProgram(program) => {
                    let lines = program.lines.iter().map(|line| line.raw_source.as_str());
                    let body = lines.collect::<Vec<_>>().join("\n");
                    self.add(&body, program.delimit_semicolon);
                }
            }
        }
    }

    fn add_statement(&mut self, text: &str) {
        let command = without_prefixes(text);
        for option in ["saving(", "sav("] {
            for (at, _) in command.match_indices(option) {
                let name = command[at + option.len()..].split([',', ')']).next();
                self.written
                    .extend(elements(name.unwrap_or("")).into_iter().next());
            }
        }
        let (word, rest) = split_command_word(command);
        let ab = |full: &str, min: usize| word.len() >= min && full.starts_with(word);
        let names = elements(split_options(rest).0);
        let using = names.iter().position(|name| name == "using");
        let behind_using = |names: &[String]| using.map(|at| names[at + 1..].to_vec());
        let is_delimited = names
            .first()
            .is_some_and(|sub| sub.len() > 4 && "delimited".starts_with(sub.as_str()));
        let (files, ending) = if ab("use", 1) {
            let first = || names.iter().take(1).cloned().collect();
            (behind_using(&names).unwrap_or_else(first), "dta")
        } else if ab("merge", 3) || ab("append", 3) {
            (behind_using(&names).unwrap_or_default(), "dta")
        } else if word == "import" && is_delimited {
            let first = || names.iter().skip(1).take(1).cloned().collect();
            (behind_using(&names).unwrap_or_else(first), "csv")
        } else {
            let saves = ab("save", 2) || matches!(word, "saveold" | "export" | "copy" | "frames");
            let files = behind_using(&names).or_else(|| saves.then(|| names.clone()));
            self.written.extend(files.unwrap_or_default());
            return;
        };
        let known = |name: &String| {
            !name.contains([':', '$']) && !name.contains(MACRO) && !name.starts_with('~')
        };
        for name in files.iter().filter(|name| known(name)) {
            // Windows authors write `\`.
            let name = name.replace('\\', "/");
            let ends = Path::new(&name).extension().is_some();
            self.read.push(if ends {
                name
            } else {
                format!("{name}.{ending}")
            });
        }
    }

    /// Whether some command writes a file of the name of `file`, in whatever folder. A macro in a
    /// name stands for any text; one that is the whole name says nothing.
    pub(super) fn writes(&self, file: &str) -> bool {
        let path = Path::new(file);
        let part =
            |part: Option<&std::ffi::OsStr>| part.and_then(|s| s.to_str().map(str::to_owned));
        let (Some(name), Some(stem)) = (part(path.file_name()), part(path.file_stem())) else {
            return false;
        };
        self.written.iter().any(|written| {
            let written = written.rsplit(['/', '\\']).next().unwrap_or("");
            written != MACRO && (could_be(written, &name) || could_be(written, &stem))
        })
    }
}

/// `path` without the `..` and `.` at its start.
pub(super) fn inner_path(path: &Path) -> &Path {
    let mut parts = path.components();
    loop {
        let rest = parts.as_path();
        match parts.next() {
            Some(Component::ParentDir | Component::CurDir) => {}
            _ => return rest,
        }
    }
}

/// Whether `pattern` is `name` when each macro in it holds the right text.
fn could_be(pattern: &str, name: &str) -> bool {
    let Some((head, tail)) = pattern.split_once(MACRO) else {
        return pattern == name;
    };
    let Some(rest) = name.strip_prefix(head) else {
        return false;
    };
    let starts = rest.char_indices().map(|(at, _)| at).chain([rest.len()]);
    starts.into_iter().any(|at| could_be(tail, &rest[at..]))
}

fn elements(text: &str) -> Vec<String> {
    unquoted_elements(text).unwrap_or_default()
}

/// The command of a statement, behind its prefixes and conditions.
fn without_prefixes(mut text: &str) -> &str {
    loop {
        text = peel_prefixes(text.trim_start_matches(['{', '}', ' ']))
            .1
            .trim();
        let (word, tail) = leading_word(text);
        let command = match word {
            "if" => split_condition(tail.trim()).map(|split| split.1),
            "else" => Some(tail),
            "version" | "frame" => tail.split_once(':').map(|split| split.1),
            _ => split_by_prefix(text).ok().flatten().map(|split| split.1),
        };
        match command {
            Some(command) => text = command,
            None => return text,
        }
    }
}
