//! The data files that the do-files of a project read and write, as far as their text tells.

use std::path::{Component, Path};

use crate::commands::split_options;
use crate::runtime::control_flow::{find_outside_quotes, leading_word, split_condition};
use crate::runtime::macros::unquoted_elements;
use crate::runtime::source::{SourceCursor, SourceItem};
use crate::runtime::validate::{MACRO, behind_colon, mask_macros};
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
                SourceItem::Statement { text, .. } => {
                    let text = mask_macros(&text);
                    let command = without_prefixes(&text);
                    self.add_command(command);
                    if matches!(split_command_word(command).0, "inp" | "inpu" | "input") {
                        // Without an `end` the rows go on to the last line.
                        let _ = cursor.skip_input_rows();
                    }
                }
                SourceItem::DefineProgram(program) => {
                    let lines = program.lines.iter().map(|line| line.raw_source.as_str());
                    let body = lines.collect::<Vec<_>>().join("\n");
                    self.add(&body, program.delimit_semicolon);
                }
            }
        }
    }

    /// Add what `command`, without prefixes, names.
    fn add_command(&mut self, command: &str) {
        for option in ["saving(", "sav("] {
            for (at, _) in command.match_indices(option) {
                let name = command[at + option.len()..].split([',', ')']).next();
                self.written
                    .extend(elements(name.unwrap_or("")).into_iter().next());
            }
        }
        let (word, rest) = split_command_word(command);
        let ab = |full: &str, min: usize| word.len() >= min && full.starts_with(word);
        let (main, options) = split_options(rest);
        let names = elements(main);
        let behind_using = || {
            let at = find_outside_quotes(main, |at, byte| {
                byte == b'u'
                    && main[at..].starts_with("using")
                    && main[at + 5..].starts_with([' ', '"', '`'])
                    && (at == 0 || main.as_bytes()[at - 1] == b' ')
            })?;
            Some(elements(&main[at + 5..]))
        };
        let first = |skip: usize| names.iter().skip(skip).take(1).cloned().collect();
        let (files, ending) = if ab("use", 1) {
            (behind_using().unwrap_or_else(|| first(0)), "dta")
        } else if ab("merge", 3)
            || ab("append", 3)
            || ab("describe", 1)
            || matches!(word, "joinby" | "cross")
        {
            (behind_using().unwrap_or_default(), "dta")
        } else if word == "import" {
            let sub = names.first().map_or("", String::as_str);
            if sub.len() < 5 || !"delimited".starts_with(sub) {
                return;
            }
            (behind_using().unwrap_or_else(|| first(1)), "csv")
        } else {
            let reads = matches!(word, "infile" | "infix" | "insheet" | "checksum")
                || word == "file" && options.contains("read") && !options.contains("write");
            if reads {
                return;
            }
            if word == "copy" {
                // A file from the web may keep its name.
                let is_new = |(at, name): &(usize, &String)| *at == 1 || name.contains("://");
                let new = names.iter().enumerate().filter(is_new);
                self.written.extend(new.map(|(_, name)| name.clone()));
                return;
            }
            let saves = ab("save", 2) || matches!(word, "saveold" | "export" | "frames");
            let files = behind_using().or_else(|| saves.then(|| names.clone()));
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
    /// name stands for any text; a name of nothing but macros says nothing.
    pub(super) fn writes(&self, file: &str) -> bool {
        let path = Path::new(file);
        let part =
            |part: Option<&std::ffi::OsStr>| part.and_then(|s| s.to_str().map(str::to_owned));
        let (Some(name), Some(stem)) = (part(path.file_name()), part(path.file_stem())) else {
            return false;
        };
        self.written.iter().any(|written| {
            let written = written.rsplit(['/', '\\']).next().unwrap_or("");
            let text = written.rsplit_once('.').map_or(written, |(stem, _)| stem);
            let has_text = text.replace(MACRO, "").contains(char::is_alphanumeric);
            has_text && (could_be(written, &name) || could_be(written, &stem))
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
    let Some((head, rest)) = pattern.split_once(MACRO) else {
        return pattern == name;
    };
    let (middle, tail) = rest.rsplit_once(MACRO).unwrap_or(("", rest));
    let Some(name) = name.strip_prefix(head) else {
        return false;
    };
    let Some(mut name) = name.strip_suffix(tail) else {
        return false;
    };
    // The first place that fits leaves the most for the parts behind it.
    middle.split(MACRO).all(|part| {
        let found = name.split_once(part);
        name = found.map_or(name, |(_, behind)| behind);
        found.is_some()
    })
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
            "version" | "frame" => behind_colon(word, tail),
            _ => split_by_prefix(text).ok().flatten().map(|split| split.1),
        };
        match command {
            Some(command) => text = command,
            None => return text,
        }
    }
}
