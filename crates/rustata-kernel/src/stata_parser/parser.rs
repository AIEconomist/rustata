#![allow(clippy::result_large_err)]

use crate::stata_parser::{
    CommandArgument, CommandOption, CommandPrefix, CommandRestriction, DiagnosticKind,
    DiagnosticSeverity, ParsedCommandNode, ParsedScript, ParserDiagnostic, PrefixKind,
    RestrictionKind, SourceContext, SourcePosition, SourceSpan,
};

/// Unrestricted Stata command-shape parser preserving source spans, prefixes,
/// positional arguments, `if`/`in` restrictions, and comma-separated options.
#[derive(Debug, Clone, Copy, Default)]
pub struct StataParser;

impl StataParser {
    #[must_use]
    pub fn parse(&self, source: SourceContext, input: &str) -> ParsedScript {
        parse_command_shape(source, input)
    }
}

/// Strip `/* ... */` multi-line block comments (outside quotes, `//` line comments, and raw
/// `mata`/`python`/`input` blocks), strip inline `//` comments, join `///` line continuations,
/// and honor `#delimit ;` / `#delimit cr` blocks (and standard Stata abbreviations `#d`..`#delim`)
/// into logical statements `(start_line_number, start_byte_offset, start_col_offset, logical_text)`.
fn logical_lines(input: &str) -> Vec<(usize, usize, usize, String)> {
    // Pass 1: strip `/* ... */` block comments outside quotes / compound quotes / `//` comments /
    // raw `mata`/`python`/`input` blocks while preserving newlines. Note: in Stata, an unquoted
    // `/*` on a `*` comment line DOES open a multi-line block comment, whereas a quoted `"/*"`
    // or a `//` comment line does NOT.
    let bytes = input.as_bytes();
    let mut cleaned = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut in_dq = false;
    let mut compound_depth = 0usize;
    let mut in_slash_comment = false;
    let mut in_star_comment = false;
    let mut in_raw_block = false;
    let mut block_depth = 0usize;
    let mut at_line_start = true;
    while i < bytes.len() {
        if in_raw_block {
            // Pass the entire physical line verbatim until a standalone `end` line closes the
            // embedded `mata`/`python`/`input` block (never letting `/*` inside Python/Mata
            // strings open a Stata block comment).
            let line_end = bytes[i..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(bytes.len(), |rel| i + rel);
            let raw_slice = &input[i..line_end];
            cleaned.push_str(raw_slice);
            if raw_slice.trim().eq_ignore_ascii_case("end") {
                in_raw_block = false;
            }
            if line_end < bytes.len() {
                cleaned.push('\n');
                i = line_end + 1;
            } else {
                i = line_end;
            }
            at_line_start = true;
            in_dq = false;
            compound_depth = 0;
            continue;
        }
        if block_depth > 0 {
            if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                block_depth += 1;
                cleaned.push_str("  ");
                i += 2;
                continue;
            }
            if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                block_depth -= 1;
                cleaned.push_str("  ");
                i += 2;
                continue;
            }
            if bytes[i] == b'\n' {
                cleaned.push('\n');
                at_line_start = true;
            } else if bytes[i] == b'\r' {
                cleaned.push('\r');
            } else {
                // Replace each stripped byte with one ASCII space so `cleaned` preserves
                // exact 1-to-1 byte offsets with `input`.
                cleaned.push(' ');
            }
            i += 1;
            continue;
        }
        if in_slash_comment {
            let ch = input[i..].chars().next().expect("valid utf8");
            cleaned.push(ch);
            if ch == '\n' {
                in_slash_comment = false;
                in_dq = false;
                compound_depth = 0;
                at_line_start = true;
            }
            i += ch.len_utf8();
            continue;
        }
        if in_star_comment {
            if bytes[i] == b'\n' {
                cleaned.push('\n');
                in_star_comment = false;
                in_dq = false;
                compound_depth = 0;
                at_line_start = true;
                i += 1;
                continue;
            }
            let in_quote = in_dq || compound_depth > 0;
            if !in_quote && bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                block_depth = 1;
                in_star_comment = false;
                cleaned.push_str("  ");
                i += 2;
                continue;
            }
            if !in_dq && bytes[i] == b'`' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                compound_depth += 1;
                cleaned.push_str("`\"");
                i += 2;
                continue;
            }
            if compound_depth > 0
                && bytes[i] == b'"'
                && i + 1 < bytes.len()
                && bytes[i + 1] == b'\''
            {
                compound_depth -= 1;
                cleaned.push_str("\"'");
                i += 2;
                continue;
            }
            if compound_depth == 0 && bytes[i] == b'"' {
                in_dq = !in_dq;
            }
            let ch = input[i..].chars().next().expect("valid utf8");
            cleaned.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if at_line_start {
            if bytes[i] == b' ' || bytes[i] == b'\t' || bytes[i] == b'\r' {
                cleaned.push(bytes[i] as char);
                i += 1;
                continue;
            }
            if bytes[i] == b'*' {
                in_star_comment = true;
                at_line_start = false;
                cleaned.push('*');
                i += 1;
                continue;
            }
            if bytes[i] != b'\n' {
                // Check if this line opens a raw `mata`/`python`/`input` block (so its body
                // bypasses Stata `/*` stripping until `end`).
                let line_end = bytes[i..]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(bytes.len(), |rel| i + rel);
                let rest_line = &input[i..line_end];
                let (code_before_slash, _) = split_line_comment(rest_line);
                if opens_raw_end_block(code_before_slash.trim()) {
                    cleaned.push_str(rest_line);
                    if line_end < bytes.len() {
                        cleaned.push('\n');
                        i = line_end + 1;
                    } else {
                        i = line_end;
                    }
                    in_raw_block = true;
                    at_line_start = true;
                    continue;
                }
                at_line_start = false;
            }
        }
        let in_quote = in_dq || compound_depth > 0;
        if !in_quote
            && bytes[i] == b'/'
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'/'
            && (i == 0 || bytes[i - 1].is_ascii_whitespace())
        {
            // `//` (including `///`) comments out the remainder of the line, so a `/*` inside
            // a `//` comment never opens a block comment.
            in_slash_comment = true;
            cleaned.push_str("//");
            i += 2;
            continue;
        }
        if !in_quote && bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            block_depth = 1;
            cleaned.push_str("  ");
            i += 2;
            continue;
        }
        // Track compound quotes `` `"..."' `` and plain `"..."`.
        if !in_dq && bytes[i] == b'`' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
            compound_depth += 1;
            cleaned.push_str("`\"");
            i += 2;
            continue;
        }
        if compound_depth > 0 && bytes[i] == b'"' && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
            compound_depth -= 1;
            cleaned.push_str("\"'");
            i += 2;
            continue;
        }
        if compound_depth == 0 && bytes[i] == b'"' {
            in_dq = !in_dq;
        } else if bytes[i] == b'\n' {
            in_dq = false;
            compound_depth = 0;
            at_line_start = true;
        }
        let ch = input[i..].chars().next().expect("valid utf8");
        cleaned.push(ch);
        i += ch.len_utf8();
    }

    // Pass 2: join `///` continuations, strip trailing `//` inline comments, and handle
    // `#delimit ;` / `#delimit cr` blocks (tracking accurate byte & column offsets).
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut cur_line = 1usize;
    let mut cur_offset = 0usize;
    let mut cur_col = 0usize;
    let mut offset = 0usize;
    let mut continuing = false;
    let mut semicolon_mode = false;
    let mut pass2_raw_block = false;
    for (idx, raw_line) in cleaned.split_inclusive('\n').enumerate() {
        let ln = idx + 1;
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim_start();

        if pass2_raw_block {
            out.push((ln, offset, 0, line.to_string()));
            if line.trim().eq_ignore_ascii_case("end") {
                pass2_raw_block = false;
            }
            offset += raw_line.len();
            continue;
        }

        // Detect `#delimit ;` / `#delimit cr` (and `#d`..`#delim`) directives, and skip
        // other `#...` lines (Stata ignores non-`#delimit` leading-`#` lines in do-files).
        // A `///` banner line leaves `cur` empty, so directives on the next line still apply.
        if cur.trim().is_empty() {
            if let Some(new_mode) = parse_delimit_directive(trimmed) {
                semicolon_mode = new_mode;
                cur.clear();
                continuing = false;
                offset += raw_line.len();
                continue;
            }
            if trimmed.starts_with('#') {
                cur.clear();
                continuing = false;
                offset += raw_line.len();
                continue;
            }
        }

        if semicolon_mode {
            // In `#delimit ;` mode, `//` ends at newline, while `*` comments terminate at the
            // first top-level `;` (so `* note; append using one.dta;` still executes `append`).
            if cur.trim().is_empty() && trimmed.starts_with("//") {
                offset += raw_line.len();
                continue;
            }
            let effective_line_owned: String;
            let effective_line: &str = if cur.trim().is_empty() && trimmed.starts_with('*') {
                if let Some(semi_pos) = find_top_level_semicolon(line) {
                    let mut masked = " ".repeat(semi_pos + 1);
                    masked.push_str(&line[semi_pos + 1..]);
                    effective_line_owned = masked;
                    &effective_line_owned
                } else {
                    offset += raw_line.len();
                    continue;
                }
            } else {
                line
            };
            let (code_part, _) = split_line_comment(effective_line);
            let lead_ws = code_part.len() - code_part.trim_start().len();
            let trimmed_code = code_part.trim();
            if cur.is_empty() {
                cur_line = ln;
                cur_offset = offset + lead_ws;
                cur_col = lead_ws;
            }
            let mut line_col_base = cur_col;
            let same_line_origin = cur.is_empty();
            if !trimmed_code.is_empty() {
                if !cur.is_empty() {
                    cur.push(' ');
                }
                cur.push_str(trimmed_code);
            }
            // Flush every complete `;`-terminated statement (outside quotes/compound quotes).
            let mut consumed_on_line = 0usize;
            while let Some(semi_pos) = find_top_level_semicolon(&cur) {
                let raw_stmt = &cur[..semi_pos];
                let stmt_lead = raw_stmt.len() - raw_stmt.trim_start().len();
                let stmt = raw_stmt.trim().to_string();
                let after_semi = &cur[semi_pos + 1..];
                let after_lead = after_semi.len() - after_semi.trim_start().len();
                let rest = after_semi.trim_start().to_string();
                if !stmt.is_empty() {
                    out.push((cur_line, cur_offset + stmt_lead, cur_col + stmt_lead, stmt));
                }
                consumed_on_line += semi_pos + 1 + after_lead;
                cur = rest;
                cur_line = ln;
                if same_line_origin {
                    let next_col = line_col_base + consumed_on_line;
                    cur_col = next_col;
                    cur_offset = offset + next_col;
                } else {
                    // Statement spanned prior lines; locate remaining fragment on current line.
                    let next_col = if !cur.is_empty()
                        && let Some(pos) = code_part.find(&cur)
                    {
                        pos
                    } else {
                        lead_ws
                    };
                    line_col_base = next_col;
                    consumed_on_line = 0;
                    cur_col = next_col;
                    cur_offset = offset + next_col;
                }
            }
            offset += raw_line.len();
            continue;
        }

        if !continuing {
            cur.clear();
            cur_line = ln;
            cur_offset = offset;
            cur_col = 0;
        }
        let (code_part, is_cont) = split_line_comment(line);
        if cur.trim().is_empty() && trimmed.starts_with("//") {
            cur.clear();
            continuing = false;
            offset += raw_line.len();
            continue;
        }
        if !is_cont && cur.trim().is_empty() && opens_raw_end_block(code_part.trim()) {
            let lead_ws = code_part.len() - code_part.trim_start().len();
            out.push((ln, offset + lead_ws, lead_ws, code_part.trim().to_string()));
            cur.clear();
            continuing = false;
            pass2_raw_block = true;
            offset += raw_line.len();
            continue;
        }
        if is_cont {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(code_part.trim_end());
            continuing = true;
        } else {
            if !cur.is_empty() {
                cur.push(' ');
                cur.push_str(code_part.trim_start());
            } else {
                cur.push_str(code_part);
            }
            let stmt = std::mem::take(&mut cur);
            if !stmt.trim_start().starts_with('*') {
                out.push((cur_line, cur_offset, cur_col, stmt));
            }
            continuing = false;
        }
        offset += raw_line.len();
    }
    if !cur.trim().is_empty() {
        out.push((cur_line, cur_offset, cur_col, cur));
    }
    out
}

fn parse_delimit_directive(trimmed: &str) -> Option<bool> {
    let low = trimmed.to_ascii_lowercase();
    let after_hash = low.strip_prefix('#')?.trim_start();
    let kw_end = after_hash
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(after_hash.len());
    let kw = &after_hash[..kw_end];
    if kw.is_empty() || !"delimit".starts_with(kw) {
        return None;
    }
    let rest = &after_hash[kw_end..];
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) && !rest.starts_with(';') {
        return None;
    }
    let arg = rest.trim();
    if arg.starts_with(';') {
        Some(true)
    } else if arg.starts_with("cr") {
        Some(false)
    } else {
        None
    }
}

/// Split a single line at the first `//` or `///` comment outside quotes/compound quotes
/// (preceded by whitespace or at column 0). Returns `(code_before_comment, is_continuation_triple_slash)`.
fn split_line_comment(line: &str) -> (&str, bool) {
    let bytes = line.as_bytes();
    let mut in_dq = false;
    let mut compound_depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if !in_dq && bytes[i] == b'`' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
            compound_depth += 1;
            i += 2;
            continue;
        }
        if compound_depth > 0 && bytes[i] == b'"' && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
            compound_depth -= 1;
            i += 2;
            continue;
        }
        if compound_depth == 0 && bytes[i] == b'"' {
            in_dq = !in_dq;
            i += 1;
            continue;
        }
        if !in_dq
            && compound_depth == 0
            && i + 1 < bytes.len()
            && bytes[i] == b'/'
            && bytes[i + 1] == b'/'
            && (i == 0 || bytes[i - 1].is_ascii_whitespace())
        {
            let is_cont = i + 2 < bytes.len() && bytes[i + 2] == b'/';
            return (&line[..i], is_cont);
        }
        i += 1;
    }
    (line, false)
}

fn find_top_level_semicolon(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut in_dq = false;
    let mut compound_depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if !in_dq && bytes[i] == b'`' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
            compound_depth += 1;
            i += 2;
            continue;
        }
        if compound_depth > 0 && bytes[i] == b'"' && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
            compound_depth -= 1;
            i += 2;
            continue;
        }
        if compound_depth == 0 && bytes[i] == b'"' {
            in_dq = !in_dq;
            i += 1;
            continue;
        }
        if !in_dq && compound_depth == 0 && bytes[i] == b';' {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Strip leading Stata command modifiers (`quietly`, `capture`, `noisily` and standard
/// abbreviations, with or without `:`) from a trimmed statement.
fn strip_leading_raw_prefixes(trimmed: &str) -> &str {
    let mut rest = trimmed;
    loop {
        let Some((first, tail)) = rest.split_once(char::is_whitespace) else {
            return rest;
        };
        let fl = first.trim_end_matches(':').to_ascii_lowercase();
        let is_prefix = matches!(
            fl.as_str(),
            "qui"
                | "quie"
                | "quiet"
                | "quietl"
                | "quietly"
                | "cap"
                | "capt"
                | "captu"
                | "captur"
                | "capture"
                | "noi"
                | "nois"
                | "noisi"
                | "noisil"
                | "noisily"
        );
        if is_prefix {
            rest = tail.trim_start();
        } else {
            return rest;
        }
    }
}

/// Whether a logical line opens an embedded non-Stata or raw-data block (`mata`, `mata:`,
/// `python`, `python:`, or `input ...`, optionally prefixed with `quietly`/`capture`/`noisily`)
/// terminated by a standalone `end` line.
fn opens_raw_end_block(trimmed: &str) -> bool {
    let core = strip_leading_raw_prefixes(trimmed);
    let low = core.to_ascii_lowercase();
    if low == "mata" || low == "mata:" || low == "python" || low == "python:" {
        return true;
    }
    let first = low.split_whitespace().next().unwrap_or("");
    first == "input"
}

/// Parse any Stata script into command-shape nodes without any command allowlist.
#[must_use]
pub fn parse_command_shape(source: SourceContext, input: &str) -> ParsedScript {
    let mut commands = Vec::new();
    let mut diagnostics = Vec::new();
    let mut node_id = 1usize;
    let mut open_raw_block: Option<(usize, usize, usize, String)> = None;

    for (line_number, byte_offset, col_offset, line) in logical_lines(input) {
        let trimmed = line.trim();
        if let Some((_, _, _, _)) = &open_raw_block {
            if trimmed.eq_ignore_ascii_case("end") {
                open_raw_block = None;
            }
            continue;
        }

        if trimmed.is_empty()
            || trimmed.starts_with('*')
            || trimmed.starts_with("//")
            || parse_delimit_directive(trimmed).is_some()
        {
            continue;
        }

        if opens_raw_end_block(trimmed) {
            let core = strip_leading_raw_prefixes(trimmed);
            let first_word = core
                .split(|c: char| c.is_whitespace() || c == ':')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let span =
                span_for_slice_with_col(line_number, byte_offset, col_offset, 0, trimmed.len());
            open_raw_block = Some((line_number, byte_offset, col_offset, first_word.clone()));
            commands.push(ParsedCommandNode {
                node_id,
                command_id: first_word,
                raw_text: trimmed.to_string(),
                span,
                prefixes: Vec::new(),
                arguments: Vec::new(),
                options: Vec::new(),
                restrictions: Vec::new(),
            });
            node_id += 1;
            continue;
        }

        let tokens = match tokenize_line(&line, line_number, byte_offset, col_offset) {
            Ok(tokens) => tokens,
            Err(diagnostic) => {
                diagnostics.push(diagnostic);
                continue;
            }
        };
        if tokens.is_empty() {
            continue;
        }

        match parse_command_line(node_id, &line, &tokens) {
            Ok(node) => {
                node_id += 1;
                commands.push(node);
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }

    if let Some((ln, off, col, kind)) = open_raw_block {
        diagnostics.push(parse_error(
            "parser.unterminated_block",
            &format!("unterminated `{kind}` block (missing `end`)"),
            span_for_slice_with_col(ln, off, col, 0, kind.len()),
            DiagnosticKind::ParseError,
            None,
        ));
    }

    ParsedScript {
        source,
        commands,
        diagnostics,
    }
}

#[derive(Debug, Clone)]
struct Token {
    text: String,
    span: SourceSpan,
    quoted: bool,
}

fn parse_command_line(
    node_id: usize,
    raw_line: &str,
    tokens: &[Token],
) -> Result<ParsedCommandNode, ParserDiagnostic> {
    let mut index = 0usize;
    let mut prefixes = Vec::new();

    while let Some((kind, command_id)) =
        prefix_kind(tokens.get(index).map(|token| token.text.as_str()))
    {
        let token = &tokens[index];
        prefixes.push(CommandPrefix {
            kind,
            command_id: command_id.to_string(),
            span: token.span.clone(),
        });
        index += 1;
        if tokens.get(index).is_some_and(|t| t.text == ":") {
            index += 1;
        }
    }

    if index >= tokens.len() {
        return Err(parse_error(
            "parser.missing_command",
            "expected a command after prefixes",
            prefixes
                .last()
                .map(|prefix| prefix.span.clone())
                .unwrap_or_else(|| tokens[0].span.clone()),
            DiagnosticKind::ParseError,
            None,
        ));
    }

    let (command_id, command_span, consumed) = normalize_command(tokens, index);
    index += consumed;
    let command_tokens = &tokens[index..];

    // Find the first top-level comma (outside parentheses and quotes).
    let mut comma_index = None;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let suppress_options = matches!(
        command_id.as_str(),
        "if" | "else"
            | "foreach"
            | "fore"
            | "forea"
            | "foreac"
            | "forvalues"
            | "forv"
            | "forva"
            | "forval"
            | "forvalu"
            | "forvalue"
            | "while"
            | "local"
            | "loc"
            | "loca"
            | "global"
            | "gl"
            | "glo"
            | "glob"
            | "globa"
            | "display"
            | "di"
            | "dis"
            | "disp"
            | "displ"
            | "displa"
            | "scalar"
            | "sca"
            | "scal"
            | "scala"
            | "matrix"
            | "mat"
            | "matr"
            | "matri"
            | "mata"
            | "mata:"
            | "python"
            | "python:"
            | "file"
            | "program"
            | "prog"
            | "progr"
            | "progra"
            | "syntax"
            | "args"
            | "return"
            | "ereturn"
            | "sreturn"
            | "c_local"
            | "gettoken"
            | "tokenize"
            | "note"
            | "notes"
            | "label"
            | "la"
            | "lab"
            | "labe"
            | "tempvar"
            | "tempname"
            | "tempfile"
            | "confirm"
            | "post"
            | "postfile"
            | "postclose"
            | "putdocx"
            | "putpdf"
            | "putexcel"
            | "{"
            | "}"
            | "end"
            | "version"
            | "shell"
            | "!"
    );
    if !suppress_options {
        for (pos, token) in command_tokens.iter().enumerate() {
            if !token.quoted {
                if token.text == "," && paren_depth == 0 && bracket_depth == 0 {
                    comma_index = Some(pos);
                    break;
                }
                let (p_open, p_close) = count_unquoted_parens(&token.text);
                paren_depth += p_open;
                paren_depth = paren_depth.saturating_sub(p_close);
                let (b_open, b_close) = count_unquoted_brackets(&token.text);
                bracket_depth += b_open;
                bracket_depth = bracket_depth.saturating_sub(b_close);
            }
        }
    }
    let (main_tokens, option_tokens) = match comma_index {
        Some(position) => (&command_tokens[..position], &command_tokens[position + 1..]),
        None => (command_tokens, &[][..]),
    };

    let (arguments, restrictions) = if suppress_options {
        let args = main_tokens
            .iter()
            .enumerate()
            .map(|(position, token)| CommandArgument {
                position,
                text: token.text.clone(),
                span: token.span.clone(),
            })
            .collect();
        (args, Vec::new())
    } else {
        parse_arguments_and_restrictions(main_tokens)?
    };
    let options = parse_options(option_tokens)?;

    let line_span = SourceSpan {
        start: prefixes
            .first()
            .map(|prefix| prefix.span.start.clone())
            .unwrap_or_else(|| command_span.start.clone()),
        end: options
            .last()
            .map(|option| option.span.end.clone())
            .or_else(|| {
                restrictions
                    .last()
                    .map(|restriction| restriction.span.end.clone())
            })
            .or_else(|| arguments.last().map(|argument| argument.span.end.clone()))
            .unwrap_or_else(|| command_span.end.clone()),
    };

    Ok(ParsedCommandNode {
        node_id,
        command_id,
        raw_text: raw_line.trim().to_string(),
        span: line_span,
        prefixes,
        arguments,
        options,
        restrictions,
    })
}

fn normalize_command(tokens: &[Token], index: usize) -> (String, SourceSpan, usize) {
    let token = &tokens[index];
    let lower = token.text.to_ascii_lowercase();
    if lower == "import"
        && let Some(next) = tokens.get(index + 1)
        && next.text.eq_ignore_ascii_case("delimited")
    {
        return (
            "import_delimited".to_string(),
            SourceSpan {
                start: token.span.start.clone(),
                end: next.span.end.clone(),
            },
            2,
        );
    }
    if lower == "export"
        && let Some(next) = tokens.get(index + 1)
        && next.text.eq_ignore_ascii_case("delimited")
    {
        return (
            "export_delimited".to_string(),
            SourceSpan {
                start: token.span.start.clone(),
                end: next.span.end.clone(),
            },
            2,
        );
    }

    (lower, token.span.clone(), 1)
}

fn parse_arguments_and_restrictions(
    tokens: &[Token],
) -> Result<(Vec<CommandArgument>, Vec<CommandRestriction>), ParserDiagnostic> {
    let mut arguments = Vec::new();
    let mut restrictions = Vec::new();
    let mut argument_tokens: Vec<&Token> = Vec::new();
    let mut current_kind: Option<RestrictionKind> = None;
    let mut current_span_start: Option<SourcePosition> = None;
    let mut current_tokens: Vec<&Token> = Vec::new();

    let mut paren_depth = 0usize;
    let mut owned_slices: Vec<Token> = Vec::new();
    let mut split_indices: Vec<(usize, Option<Token>)> = Vec::new();
    for (idx, token) in tokens.iter().enumerate() {
        let attached = if !token.quoted && paren_depth == 0 {
            attached_if_tail(&token.text)
        } else {
            None
        };
        if let Some(tail) = attached {
            let tail_span = SourceSpan {
                start: SourcePosition {
                    line: token.span.start.line,
                    column: token.span.start.column + 2,
                    byte_offset: token.span.start.byte_offset + 2,
                },
                end: token.span.end.clone(),
            };
            split_indices.push((
                idx,
                Some(Token {
                    text: tail.to_string(),
                    span: tail_span,
                    quoted: false,
                }),
            ));
        } else {
            split_indices.push((idx, None));
        }
        if !token.quoted {
            let (opens, closes) = count_unquoted_parens(&token.text);
            paren_depth += opens;
            paren_depth = paren_depth.saturating_sub(closes);
        }
    }
    let _ = &owned_slices;
    owned_slices.reserve(split_indices.len());
    for (idx, attached_tail) in split_indices {
        if let Some(tail_tok) = attached_tail {
            let orig = &tokens[idx];
            owned_slices.push(Token {
                text: "if".to_string(),
                span: SourceSpan {
                    start: orig.span.start.clone(),
                    end: SourcePosition {
                        line: orig.span.start.line,
                        column: orig.span.start.column + 2,
                        byte_offset: orig.span.start.byte_offset + 2,
                    },
                },
                quoted: false,
            });
            owned_slices.push(tail_tok);
        } else {
            owned_slices.push(tokens[idx].clone());
        }
    }

    paren_depth = 0;
    for (idx, token) in owned_slices.iter().enumerate() {
        let has_following = owned_slices.get(idx + 1).is_some_and(|next| {
            next.text != "{" && next.text != "}" && restriction_kind(&next.text).is_none()
        });
        if !token.quoted
            && paren_depth == 0
            && has_following
            && let Some(kind) = restriction_kind(&token.text)
        {
            if let Some(previous_kind) = current_kind.take() {
                restrictions.push(build_restriction(
                    previous_kind,
                    current_span_start.take(),
                    &current_tokens,
                )?);
                current_tokens.clear();
            }

            current_kind = Some(kind);
            current_span_start = Some(token.span.start.clone());
            continue;
        }
        if !token.quoted {
            let (opens, closes) = count_unquoted_parens(&token.text);
            paren_depth += opens;
            paren_depth = paren_depth.saturating_sub(closes);
        }

        if current_kind.is_some() {
            current_tokens.push(token);
        } else {
            argument_tokens.push(token);
        }
    }

    if let Some(kind) = current_kind.take() {
        restrictions.push(build_restriction(
            kind,
            current_span_start.take(),
            &current_tokens,
        )?);
    }

    for (position, token) in argument_tokens.into_iter().enumerate() {
        arguments.push(CommandArgument {
            position,
            text: token.text.clone(),
            span: token.span.clone(),
        });
    }

    Ok((arguments, restrictions))
}

fn build_restriction(
    kind: RestrictionKind,
    start: Option<SourcePosition>,
    tokens: &[&Token],
) -> Result<CommandRestriction, ParserDiagnostic> {
    let start = start.expect("restriction start should be present");
    tokens.first().ok_or_else(|| {
        parse_error(
            "parser.empty_restriction",
            "expected expression text after restriction keyword",
            SourceSpan {
                start: start.clone(),
                end: start.clone(),
            },
            DiagnosticKind::ParseError,
            None,
        )
    })?;

    let end = tokens
        .last()
        .expect("first token implies last token")
        .span
        .end
        .clone();
    Ok(CommandRestriction {
        kind,
        expression_text: tokens
            .iter()
            .map(|token| token.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        span: SourceSpan { start, end },
    })
}

fn parse_options(tokens: &[Token]) -> Result<Vec<CommandOption>, ParserDiagnostic> {
    if tokens.is_empty() {
        return Ok(Vec::new());
    }

    let mut groups: Vec<Vec<&Token>> = Vec::new();
    let mut current: Vec<&Token> = Vec::new();
    let mut paren_depth: usize = 0;

    for token in tokens {
        if token.text == "," && paren_depth == 0 {
            if !current.is_empty() {
                groups.push(std::mem::take(&mut current));
            }
            continue;
        }

        if paren_depth == 0
            && !current.is_empty()
            && !token.quoted
            && (current
                .last()
                .is_some_and(|last| last.text.ends_with(')') || !last.text.contains('(')))
        {
            // Flush completed single-flag or parenthesized option before next option token.
            let prev_is_closed_paren = current.last().is_some_and(|last| last.text.ends_with(')'));
            let prev_is_bare_flag = current.len() == 1
                && !current[0].text.contains('(')
                && !current[0].text.contains('=');
            if prev_is_closed_paren || (prev_is_bare_flag && !token.text.starts_with('=')) {
                groups.push(std::mem::take(&mut current));
            }
        }

        if !token.quoted {
            let (opens, closes) = count_unquoted_parens(&token.text);
            paren_depth += opens;
            paren_depth = paren_depth.saturating_sub(closes);
        }
        current.push(token);
    }
    if !current.is_empty() {
        groups.push(current);
    }

    let mut options = Vec::new();
    for group in groups {
        let first = group.first().expect("group should be non-empty");
        let last = group.last().expect("group should be non-empty");
        let text = group
            .iter()
            .map(|token| token.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");

        let (option_id, value_text) = if first.quoted {
            (first.text.to_ascii_lowercase(), None)
        } else if let Some(paren_index) = find_unquoted_char(&text, '(') {
            if text.ends_with(')') {
                (
                    text[..paren_index].trim().to_ascii_lowercase(),
                    Some(text[paren_index + 1..text.len() - 1].trim().to_string()),
                )
            } else {
                return Err(parse_error(
                    "parser.invalid_option",
                    "unterminated option parentheses",
                    SourceSpan {
                        start: first.span.start.clone(),
                        end: last.span.end.clone(),
                    },
                    DiagnosticKind::UnsupportedOption,
                    None,
                ));
            }
        } else if let Some(eq_index) = find_unquoted_char(&text, '=') {
            (
                text[..eq_index].trim().to_ascii_lowercase(),
                Some(text[eq_index + 1..].trim().to_string()),
            )
        } else if group.len() == 1 {
            (first.text.to_ascii_lowercase(), None)
        } else {
            (
                first.text.to_ascii_lowercase(),
                Some(
                    group[1..]
                        .iter()
                        .map(|token| token.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
            )
        };

        options.push(CommandOption {
            option_id,
            value_text,
            span: SourceSpan {
                start: first.span.start.clone(),
                end: last.span.end.clone(),
            },
        });
    }

    Ok(options)
}

fn prefix_kind(token: Option<&str>) -> Option<(PrefixKind, &'static str)> {
    let token = token?.trim_end_matches(':');
    let lower = token.to_ascii_lowercase();
    match lower.as_str() {
        "qui" | "quie" | "quiet" | "quietl" | "quietly" => Some((PrefixKind::Quietly, "quietly")),
        "n" | "no" if matches!(token, "n" | "no") => Some((PrefixKind::Noisily, "noisily")),
        "noi" | "nois" | "noisi" | "noisil" | "noisily" => Some((PrefixKind::Noisily, "noisily")),
        "cap" | "capt" | "captu" | "captur" | "capture" => Some((PrefixKind::Capture, "capture")),
        _ => None,
    }
}

fn restriction_kind(token: &str) -> Option<RestrictionKind> {
    if token.eq_ignore_ascii_case("if") {
        Some(RestrictionKind::If)
    } else if token.eq_ignore_ascii_case("in") {
        Some(RestrictionKind::In)
    } else {
        None
    }
}

/// Split an unspaced `if` qualifier token such as `if(x>0)` or `if!missing(x)` into its
/// trailing expression slice (matching Stata 19.5's `if` boundary characters).
fn attached_if_tail(token: &str) -> Option<&str> {
    let bytes = token.as_bytes();
    if bytes.len() > 2
        && &bytes[..2] == b"if"
        && matches!(bytes[2], b'(' | b'[' | b'"' | b'`' | b'!' | b'-' | b'+')
    {
        Some(&token[2..])
    } else {
        None
    }
}

fn parse_error(
    code: &str,
    message: &str,
    span: SourceSpan,
    kind: DiagnosticKind,
    command_id: Option<String>,
) -> ParserDiagnostic {
    ParserDiagnostic {
        severity: DiagnosticSeverity::Error,
        kind,
        code: code.to_string(),
        message: message.to_string(),
        span,
        command_id,
        notes: Vec::new(),
    }
}

fn tokenize_line(
    line: &str,
    line_number: usize,
    line_offset: usize,
    col_offset: usize,
) -> Result<Vec<Token>, ParserDiagnostic> {
    let mut tokens = Vec::new();
    let mut chars = line.char_indices().peekable();
    let mut paren_depth = 0usize;

    while let Some((index, ch)) = chars.next() {
        if ch.is_whitespace() {
            continue;
        }

        if ch == ',' && paren_depth == 0 {
            tokens.push(Token {
                text: ",".to_string(),
                span: span_for_slice_with_col(
                    line_number,
                    line_offset,
                    col_offset,
                    index,
                    index + ch.len_utf8(),
                ),
                quoted: false,
            });
            continue;
        }

        // Handle compound quotes `"..."'
        if ch == '`' && chars.peek().is_some_and(|&(_, next_ch)| next_ch == '"') {
            chars.next();
            let start = index;
            let mut end = index + 2;
            let mut depth = 1usize;
            while let Some((next_index, next_ch)) = chars.next() {
                end = next_index + next_ch.len_utf8();
                if next_ch == '`' && chars.peek().is_some_and(|&(_, c)| c == '"') {
                    let (q_idx, q_ch) = chars.next().unwrap();
                    end = q_idx + q_ch.len_utf8();
                    depth += 1;
                } else if next_ch == '"' && chars.peek().is_some_and(|&(_, c)| c == '\'') {
                    let (q_idx, q_ch) = chars.next().unwrap();
                    end = q_idx + q_ch.len_utf8();
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            if depth != 0 {
                return Err(parse_error(
                    "parser.unterminated_string",
                    "unterminated compound string literal",
                    span_for_slice_with_col(line_number, line_offset, col_offset, start, end),
                    DiagnosticKind::ParseError,
                    None,
                ));
            }
            let inner = &line[start + 2..end - 2];
            tokens.push(Token {
                text: inner.to_string(),
                span: span_for_slice_with_col(line_number, line_offset, col_offset, start, end),
                quoted: true,
            });
            continue;
        }

        if ch == '"' {
            let start = index;
            let mut end = index + ch.len_utf8();
            let mut closed = false;
            for (next_index, next_ch) in chars.by_ref() {
                end = next_index + next_ch.len_utf8();
                if next_ch == '"' {
                    closed = true;
                    break;
                }
            }
            if !closed {
                return Err(parse_error(
                    "parser.unterminated_string",
                    "unterminated string literal",
                    span_for_slice_with_col(line_number, line_offset, col_offset, start, end),
                    DiagnosticKind::ParseError,
                    None,
                ));
            }
            let raw = &line[start..end];
            tokens.push(Token {
                text: raw.trim_matches('"').to_string(),
                span: span_for_slice_with_col(line_number, line_offset, col_offset, start, end),
                quoted: true,
            });
            continue;
        }

        let start = index;
        let mut end = index + ch.len_utf8();
        let mut tok_in_dq = false;
        let mut tok_compound_depth = 0usize;
        if ch == '(' {
            paren_depth += 1;
        } else if ch == ')' {
            paren_depth = paren_depth.saturating_sub(1);
        }
        while let Some((next_index, next_ch)) = chars.peek().copied() {
            let in_tok_quote = tok_in_dq || tok_compound_depth > 0;
            if !in_tok_quote && (next_ch.is_whitespace() || (next_ch == ',' && paren_depth == 0)) {
                break;
            }
            chars.next();
            end = next_index + next_ch.len_utf8();
            if !tok_in_dq && next_ch == '`' && chars.peek().is_some_and(|&(_, c)| c == '"') {
                let (q_idx, q_ch) = chars.next().unwrap();
                end = q_idx + q_ch.len_utf8();
                tok_compound_depth += 1;
            } else if tok_compound_depth > 0
                && next_ch == '"'
                && chars.peek().is_some_and(|&(_, c)| c == '\'')
            {
                let (q_idx, q_ch) = chars.next().unwrap();
                end = q_idx + q_ch.len_utf8();
                tok_compound_depth -= 1;
            } else if tok_compound_depth == 0 && next_ch == '"' {
                tok_in_dq = !tok_in_dq;
            } else if !in_tok_quote {
                if next_ch == '(' {
                    paren_depth += 1;
                } else if next_ch == ')' {
                    paren_depth = paren_depth.saturating_sub(1);
                }
            }
        }
        if tok_in_dq || tok_compound_depth > 0 {
            return Err(parse_error(
                "parser.unterminated_string",
                "unterminated string literal",
                span_for_slice_with_col(line_number, line_offset, col_offset, start, end),
                DiagnosticKind::ParseError,
                None,
            ));
        }

        tokens.push(Token {
            text: line[start..end].to_string(),
            span: span_for_slice_with_col(line_number, line_offset, col_offset, start, end),
            quoted: false,
        });
    }

    Ok(tokens)
}

fn count_unquoted_pair(text: &str, open_b: u8, close_b: u8) -> (usize, usize) {
    let bytes = text.as_bytes();
    let mut in_dq = false;
    let mut compound_depth = 0usize;
    let mut opens = 0usize;
    let mut closes = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if !in_dq && bytes[i] == b'`' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
            compound_depth += 1;
            i += 2;
            continue;
        }
        if compound_depth > 0 && bytes[i] == b'"' && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
            compound_depth -= 1;
            i += 2;
            continue;
        }
        if compound_depth == 0 && bytes[i] == b'"' {
            in_dq = !in_dq;
            i += 1;
            continue;
        }
        if !in_dq && compound_depth == 0 {
            if bytes[i] == open_b {
                opens += 1;
            } else if bytes[i] == close_b {
                closes += 1;
            }
        }
        i += 1;
    }
    (opens, closes)
}

fn count_unquoted_parens(text: &str) -> (usize, usize) {
    count_unquoted_pair(text, b'(', b')')
}

fn count_unquoted_brackets(text: &str) -> (usize, usize) {
    count_unquoted_pair(text, b'[', b']')
}

fn find_unquoted_char(text: &str, needle: char) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut in_dq = false;
    let mut compound_depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if !in_dq && bytes[i] == b'`' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
            compound_depth += 1;
            i += 2;
            continue;
        }
        if compound_depth > 0 && bytes[i] == b'"' && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
            compound_depth -= 1;
            i += 2;
            continue;
        }
        if compound_depth == 0 && bytes[i] == b'"' {
            in_dq = !in_dq;
            i += 1;
            continue;
        }
        if !in_dq && compound_depth == 0 && bytes[i] == needle as u8 {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn span_for_slice_with_col(
    line_number: usize,
    line_offset: usize,
    col_offset: usize,
    start: usize,
    end: usize,
) -> SourceSpan {
    SourceSpan {
        start: SourcePosition {
            line: line_number,
            column: col_offset + start + 1,
            byte_offset: line_offset + start,
        },
        end: SourcePosition {
            line: line_number,
            column: col_offset + end + 1,
            byte_offset: line_offset + end,
        },
    }
}
