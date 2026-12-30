//! Regular expressions: `regexm()`/`regexr()`/`regexs()` (byte strings) and
//! `ustrregexm()`/`ustrregexrf()`/`ustrregexra()`/`ustrregexs()` (Unicode), on a small
//! backtracking engine (no external dependency).
//!
//! Supported syntax: literals and `\`-escapes, `.`, bracket expressions (ranges, negation,
//! POSIX classes such as `[:digit:]`, and `\d \w \s` inside), `^ $`, groups `( )` and
//! `(?: )`, alternation `|`, quantifiers `* + ? {n} {n,} {n,m}` with lazy `?` forms,
//! `\d \D \w \W \s \S`, word boundaries `\b \B`, lookahead `(?=..)` and `(?!..)`, and
//! back-references `\1`-`\9`. Matching is
//! leftmost with ordered (Perl-style) alternation and greedy quantifiers, which is also what
//! Stata's byte-oriented engine does for this subset. The byte functions treat each byte as
//! one character; the Unicode functions work on code points.
//!
//! A leading `(?i)` ignores case. Other syntax Stata accepts (lookbehind, atomic groups, inline
//! flags elsewhere, `\p{..}`, `\x41`, ...) stops with `r(199)`.
//!
//! An invalid pattern is no match for `regexm()` (`0`), `-1` from `ustrregexm()`, the
//! unchanged subject from `regexr()`, and `""` from `ustrregexrf()`/`ustrregexra()`.
//!
//! `regexs(n)`/`ustrregexs(n)` return subexpression `n` of the most recent successful
//! `regexm()`/`ustrregexm()` (`""` for a group that did not participate, after a failed
//! match, or past the last group). `regexr()` replaces the first match with the replacement
//! taken literally; `ustrregexrf()`/`ustrregexra()` replace the first/all matches with ICU
//! replacement syntax (`$n` for a group, `\` escaping the next character).

use super::*;

/// Matching gives up (`r(3300)`) after this many backtracking steps.
const STEP_LIMIT: usize = 20_000_000;

#[derive(Debug, Clone)]
enum ClassItem {
    Char(u32),
    Range(u32, u32),
    Digit(bool),
    Word(bool),
    Space(bool),
    Posix(&'static str),
    /// A set within the set, negated or not.
    Set(Vec<ClassItem>, bool),
}

/// A part of a pattern that is not entered again once it has matched.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Sub {
    /// `(?=..)`: matches here; the position stays.
    Ahead,
    /// `(?!..)`: does not match here.
    NotAhead,
    /// `x++`: goes on behind the match.
    Possessive,
}

#[derive(Debug, Clone)]
enum Inst {
    Char(u32),
    Any,
    Class {
        items: Vec<ClassItem>,
        negated: bool,
    },
    Bol,
    Eol,
    WordBoundary(bool),
    Save(usize),
    Split(usize, usize),
    Jmp(usize),
    Backref(usize),
    /// Record the position in register `r` (loop entry).
    Mark(usize),
    /// The end of a loop's round that began with `Mark(reg)` in front of `body`: another round or on
    /// behind the loop, which a round that matched nothing ends.
    Again {
        reg: usize,
        body: usize,
        greedy: bool,
    },
    /// Run the program behind this instruction on its own and go on at `end`.
    Sub {
        end: usize,
        kind: Sub,
    },
    Match,
}

#[derive(Debug, Clone)]
enum Node {
    Char(u32),
    Any,
    Class(Vec<ClassItem>, bool),
    Bol,
    Eol,
    WordBoundary(bool),
    Backref(usize),
    Group(Box<Node>, Option<usize>),
    Sub(Box<Node>, Sub),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat {
        node: Box<Node>,
        min: usize,
        max: Option<usize>,
        greedy: bool,
    },
}

/// A compiled pattern.
#[derive(Debug, Clone)]
pub(crate) struct Regex {
    prog: Vec<Inst>,
    groups: usize,
    marks: usize,
    icase: bool,
    unicode: bool,
}

struct Parser<'a> {
    s: &'a [u32],
    pos: usize,
    groups: usize,
    depth: usize,
    /// The groups inside each lookahead.
    ahead: Vec<std::ops::RangeInclusive<usize>>,
    closed: Vec<usize>,
    /// The highest group a back-reference names.
    highest: usize,
    /// The last literal member of a set, in ICU other than a plain `&` or `-`.
    literal: Option<u32>,
    unicode: bool,
}

fn syntax(msg: &str) -> MataError {
    MataError::runtime(3300, format!("regular expression: {msg}"))
}

/// Stata accepts the construct but this engine does not: `r(199)`, never "no match".
fn unsupported(text: &str) -> MataError {
    MataError::NotImplemented(format!("regular expression syntax `{text}`"))
}

impl Parser<'_> {
    fn peek(&self) -> Option<u32> {
        self.s.get(self.pos).copied()
    }

    /// The character `ahead` places further on.
    fn char_at(&self, ahead: usize) -> Option<char> {
        let c = self.s.get(self.pos + ahead)?;
        Some(char::from_u32(*c).unwrap_or('\u{fffd}'))
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c as u32) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// One level further down; ICU takes 99 groups and sets within each other.
    fn deeper(&mut self) -> MataResult<()> {
        self.depth += 1;
        match self.depth {
            101.. if self.unicode => Err(syntax("too deeply nested")),
            401.. => Err(unsupported("(((..")),
            _ => Ok(()),
        }
    }

    fn alt(&mut self) -> MataResult<Node> {
        self.deeper()?;
        let mut branches = vec![self.concat()?];
        while self.eat('|') {
            branches.push(self.concat()?);
        }
        self.depth -= 1;
        Ok(if branches.len() == 1 {
            branches.swap_remove(0)
        } else {
            Node::Alt(branches)
        })
    }

    fn concat(&mut self) -> MataResult<Node> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' as u32 || c == ')' as u32 {
                break;
            }
            let atom = self.atom()?;
            items.push(self.quantified(atom)?);
        }
        Ok(Node::Concat(items))
    }

    /// The number in a repetition count; Boost allows blanks around it.
    fn number(&mut self) -> Option<usize> {
        let blanks = |p: &mut Self| {
            while !p.unicode && matches!(p.char_at(0), Some('\t'..='\r' | ' ')) {
                p.pos += 1;
            }
        };
        blanks(self);
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|c| (b'0' as u32..=b'9' as u32).contains(&c))
        {
            self.pos += 1;
        }
        let digits = self.s[start..self.pos].iter();
        let text: String = digits.filter_map(|&c| char::from_u32(c)).collect();
        blanks(self);
        text.parse().ok()
    }

    fn quantified(&mut self, atom: Node) -> MataResult<Node> {
        let mut node = atom;
        loop {
            let (min, max) = match self.peek().and_then(char::from_u32) {
                Some('*') => {
                    self.pos += 1;
                    (0, None)
                }
                Some('+') => {
                    self.pos += 1;
                    (1, None)
                }
                Some('?') => {
                    self.pos += 1;
                    (0, Some(1))
                }
                Some('{') => {
                    let save = self.pos;
                    self.pos += 1;
                    let Some(lo) = self.number() else {
                        self.pos = save;
                        return Ok(node);
                    };
                    let hi = if self.eat(',') {
                        self.number()
                    } else {
                        Some(lo)
                    };
                    if !self.eat('}') {
                        self.pos = save;
                        return Ok(node);
                    }
                    if hi.is_some_and(|h| h < lo) {
                        return Err(syntax("invalid repetition count"));
                    }
                    (lo, hi)
                }
                _ => return Ok(node),
            };
            let greedy = !self.eat('?');
            let possessive = (greedy || !self.unicode) && self.eat('+');
            let fixed = match &node {
                Node::Bol | Node::Eol => !self.unicode,
                Node::Sub(_, Sub::Ahead | Sub::NotAhead) if !self.unicode => {
                    return Err(unsupported("(?=..)*"));
                }
                Node::Sub(..) => true,
                Node::WordBoundary(_) | Node::Repeat { .. } => true,
                _ => false,
            };
            if fixed {
                return Err(syntax("nothing to repeat"));
            }
            node = Node::Repeat {
                node: Box::new(node),
                min,
                max,
                greedy,
            };
            if possessive {
                node = Node::Sub(Box::new(node), Sub::Possessive);
            }
        }
    }

    fn escape_class(c: char) -> Option<ClassItem> {
        Some(match c {
            'd' => ClassItem::Digit(true),
            'D' => ClassItem::Digit(false),
            'w' => ClassItem::Word(true),
            'W' => ClassItem::Word(false),
            's' => ClassItem::Space(true),
            'S' => ClassItem::Space(false),
            _ => return None,
        })
    }

    fn escape_char(c: char) -> MataResult<u32> {
        Ok((match c {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'f' => '\u{c}',
            'v' => '\u{b}',
            'a' => '\u{7}',
            'e' => '\u{1b}',
            c if "0AGHKLNPQRUVXZcghklpuxz".contains(c) => {
                return Err(unsupported(&format!("\\{c}")));
            }
            other => other,
        }) as u32)
    }

    fn atom(&mut self) -> MataResult<Node> {
        let c = self.peek().ok_or_else(|| syntax("unexpected end"))?;
        self.pos += 1;
        let ch = char::from_u32(c).unwrap_or('\u{fffd}');
        Ok(match ch {
            '.' => Node::Any,
            '^' => Node::Bol,
            '$' => Node::Eol,
            '(' => {
                let capture = if self.eat('?') {
                    if let Some(c @ ('=' | '!')) = self.char_at(0) {
                        self.pos += 1;
                        if !self.unicode && self.char_at(0) == Some(')') {
                            return Err(syntax("empty lookahead"));
                        }
                        let first = self.groups + 1;
                        let inner = Box::new(self.alt()?);
                        if !self.eat(')') {
                            return Err(syntax("missing )"));
                        }
                        self.ahead.push(first..=self.groups);
                        let negated = c == '!';
                        return Ok(Node::Sub(
                            inner,
                            if negated { Sub::NotAhead } else { Sub::Ahead },
                        ));
                    }
                    if self.eat(':') {
                        None
                    } else {
                        let known = if self.unicode {
                            "<>#-imsxduw"
                        } else {
                            "<>#-imsx'|"
                        };
                        return Err(match self.peek().and_then(char::from_u32) {
                            Some(c) if known.contains(c) => unsupported(&format!("(?{c}")),
                            _ => syntax("invalid group syntax"),
                        });
                    }
                } else {
                    self.groups += 1;
                    Some(self.groups)
                };
                let inner = self.alt()?;
                if !self.eat(')') {
                    return Err(syntax("missing )"));
                }
                self.closed.extend(capture);
                Node::Group(Box::new(inner), capture)
            }
            ')' => return Err(syntax("unmatched )")),
            '[' => self.bracket()?,
            '\\' => {
                let e = self.peek().ok_or_else(|| syntax("trailing backslash"))?;
                self.pos += 1;
                let e = char::from_u32(e).unwrap_or('\u{fffd}');
                if let Some(item) = Self::escape_class(e) {
                    Node::Class(vec![item], false)
                } else {
                    match e {
                        'b' => Node::WordBoundary(true),
                        'B' => Node::WordBoundary(false),
                        '<' | '>' | '`' | '\'' if !self.unicode => {
                            return Err(unsupported(&format!("\\{e}")));
                        }
                        '1'..='9' => {
                            let k = e as usize - '0' as usize;
                            // ICU looks for the start of a match without these groups.
                            if self.unicode && self.ahead.iter().any(|a| a.contains(&k)) {
                                return Err(unsupported(&format!("(?=..)\\{k}")));
                            }
                            // Boost knows the groups that are closed, ICU also those to come.
                            if !self.closed.contains(&k) {
                                if !self.unicode {
                                    return Err(syntax("no such group"));
                                }
                                if k <= self.groups {
                                    return Err(unsupported(&format!("(..\\{k}..)")));
                                }
                            }
                            self.highest = self.highest.max(k);
                            Node::Backref(k)
                        }
                        other => Node::Char(Self::escape_char(other)?),
                    }
                }
            }
            '*' | '+' | '?' => return Err(syntax("nothing to repeat")),
            '{' | '}' if self.unicode => return Err(syntax("unmatched brace")),
            _ => Node::Char(c),
        })
    }

    /// A bracket expression behind its `[`. A byte pattern follows Boost: `[` is a plain member and
    /// a dash behind a range or class an error. A Unicode pattern follows ICU: `[` opens a set
    /// within the set, and `&&` and `--` are operators, which stop with `r(199)`.
    fn bracket(&mut self) -> MataResult<Node> {
        if self.unicode && self.char_at(0) == Some(':') {
            // `[:alpha:]` alone is the class, too.
            self.pos -= 1;
            if let Some((name, inverse)) = self.posix_name()? {
                return Ok(Node::Class(vec![ClassItem::Posix(name)], inverse));
            }
            self.pos += 1;
        }
        self.deeper()?;
        let negated = self.eat('^');
        let start = self.pos;
        let mut items = Vec::new();
        // Boost joins the negated classes of a set: `[\D\S]` holds what is neither.
        let mut neither = Vec::new();
        let mut last_is_set = false;
        loop {
            let c = self.char_at(0).ok_or_else(|| syntax("missing ]"))?;
            let next = self.char_at(1);
            let behind_set = std::mem::replace(&mut last_is_set, false);
            if c == ']' && self.pos > start {
                self.pos += 1;
                break;
            }
            if c == '['
                && next == Some(':')
                && let Some((name, inverse)) = self.posix_name()?
            {
                let class = ClassItem::Posix(name);
                match (inverse, self.unicode) {
                    (false, _) => items.push(class),
                    (true, true) => items.push(ClassItem::Set(vec![class], true)),
                    (true, false) => neither.push(class),
                }
                last_is_set = true;
                continue;
            }
            if let Some(item) = next.filter(|_| c == '\\').and_then(Self::escape_class) {
                self.pos += 2;
                match item {
                    ClassItem::Digit(false) if !self.unicode => {
                        neither.push(ClassItem::Digit(true));
                    }
                    ClassItem::Word(false) if !self.unicode => neither.push(ClassItem::Word(true)),
                    ClassItem::Space(false) if !self.unicode => {
                        neither.push(ClassItem::Space(true));
                    }
                    item => items.push(item),
                }
                continue;
            }
            if self.unicode {
                if c == '[' {
                    self.pos += 1;
                    if let Node::Class(inner, inverse) = self.bracket()? {
                        items.push(ClassItem::Set(inner, inverse));
                    }
                    last_is_set = true;
                    continue;
                }
                if matches!(c, '&' | '-') && (next == Some(c) || behind_set && next == Some('[')) {
                    return Err(if items.is_empty() {
                        syntax("set operator without a left side")
                    } else {
                        unsupported(&format!("[..{c}{c}..]"))
                    });
                }
            }
            let first = self.pos == start;
            let lo = self.member(first)?;
            if self.unicode && matches!(c, '&' | '-') {
                items.push(ClassItem::Char(lo));
            } else {
                self.literal = Some(lo);
            }
            let range = self.char_at(0) == Some('-')
                && match self.char_at(1) {
                    Some('-' | '[') => !self.unicode,
                    after => after != Some(']'),
                };
            if !range {
                items.push(ClassItem::Char(lo));
                continue;
            }
            self.pos += 1;
            let class = self.char_at(1).and_then(Self::escape_class);
            let hi = match class.filter(|_| self.unicode && self.char_at(0) == Some('\\')) {
                Some(_) => return Err(syntax("invalid range")),
                None => self.member(first)?,
            };
            // Behind a plain `&`, ICU begins the range at the literal before it, even in an earlier set.
            let lo = self.literal.unwrap_or(u32::MAX);
            let dash = self.char_at(0) == Some('-') && self.char_at(1) != Some(']');
            if hi < lo || (dash && !self.unicode) {
                return Err(syntax("invalid range"));
            }
            items.push(ClassItem::Range(lo, hi));
        }
        if !neither.is_empty() {
            items.push(ClassItem::Set(neither, true));
        }
        self.depth -= 1;
        Ok(Node::Class(items, negated))
    }

    /// One character of a bracket expression, alone or as an end of a range.
    fn member(&mut self, first: bool) -> MataResult<u32> {
        let c = self.peek().ok_or_else(|| syntax("missing ]"))?;
        let next = self.char_at(1);
        self.pos += 1;
        match char::from_u32(c).unwrap_or('\u{fffd}') {
            '-' if !self.unicode && !first && next != Some(']') => Err(syntax("invalid range")),
            '[' if !self.unicode && matches!(next, Some('.' | '=')) => {
                Err(unsupported(&format!("[{}", next.unwrap_or_default())))
            }
            '\\' => {
                self.pos += 1;
                match next.ok_or_else(|| syntax("missing ]"))? {
                    'b' if !self.unicode => Ok(8),
                    '1'..='9' if !self.unicode => Err(syntax("invalid escape")),
                    'v' if self.unicode => Err(unsupported("\\v")),
                    // In a Boost range these letters stand for themselves.
                    c => Self::escape_char(c),
                }
            }
            _ => Ok(c),
        }
    }

    /// The class at a `[:`, and whether `^` negates it. In a Unicode pattern a `[:` without its
    /// `:]` opens a set (`None`).
    fn posix_name(&mut self) -> MataResult<Option<(&'static str, bool)>> {
        let rest = &self.s[self.pos + 2..];
        let end = rest.iter().skip(1).position(|&c| c == ':' as u32);
        let end = end
            .map(|i| i + 1)
            .filter(|&i| rest.get(i + 1) == Some(&(']' as u32)));
        // `[:^:]` names no class.
        let Some(end) = end.filter(|&i| !self.unicode || rest[..i] != ['^' as u32]) else {
            return if self.unicode {
                Ok(None)
            } else {
                Err(syntax("bad character class"))
            };
        };
        let name = rest[..end].iter().filter_map(|&c| char::from_u32(c));
        let name = name.collect::<String>().to_ascii_lowercase();
        let (plain, inverse) = match name.strip_prefix('^') {
            Some(plain) => (plain, true),
            None => (name.as_str(), false),
        };
        const NAMES: [&str; 13] = [
            "alpha", "digit", "alnum", "upper", "lower", "space", "punct", "xdigit", "blank",
            "cntrl", "print", "graph", "word",
        ];
        match NAMES.into_iter().find(|known| *known == plain) {
            Some(known) => {
                self.pos += end + 4;
                Ok(Some((known, inverse)))
            }
            // ICU knows every Unicode property here.
            None if self.unicode => Err(unsupported(&format!("[:{plain}:]"))),
            None => Err(syntax("bad character class")),
        }
    }
}

struct Compiler {
    prog: Vec<Inst>,
    marks: usize,
}

impl Compiler {
    fn emit(&mut self, i: Inst) -> usize {
        self.prog.push(i);
        self.prog.len() - 1
    }

    fn node(&mut self, n: &Node) {
        match n {
            Node::Char(c) => {
                self.emit(Inst::Char(*c));
            }
            Node::Any => {
                self.emit(Inst::Any);
            }
            Node::Class(items, negated) => {
                self.emit(Inst::Class {
                    items: items.clone(),
                    negated: *negated,
                });
            }
            Node::Bol => {
                self.emit(Inst::Bol);
            }
            Node::Eol => {
                self.emit(Inst::Eol);
            }
            Node::WordBoundary(b) => {
                self.emit(Inst::WordBoundary(*b));
            }
            Node::Backref(k) => {
                self.emit(Inst::Backref(*k));
            }
            Node::Group(inner, cap) => {
                if let Some(k) = cap {
                    self.emit(Inst::Save(2 * k));
                    self.node(inner);
                    self.emit(Inst::Save(2 * k + 1));
                } else {
                    self.node(inner);
                }
            }
            Node::Sub(inner, kind) => {
                let start = self.emit(Inst::Match);
                self.node(inner);
                self.emit(Inst::Save(1));
                let end = self.emit(Inst::Match) + 1;
                self.prog[start] = Inst::Sub { end, kind: *kind };
            }
            Node::Concat(items) => {
                for i in items {
                    self.node(i);
                }
            }
            Node::Alt(branches) => {
                let mut jumps = Vec::new();
                for (i, b) in branches.iter().enumerate() {
                    if i + 1 < branches.len() {
                        let split = self.emit(Inst::Split(0, 0));
                        self.node(b);
                        jumps.push(self.emit(Inst::Jmp(0)));
                        let next = self.prog.len();
                        self.prog[split] = Inst::Split(split + 1, next);
                    } else {
                        self.node(b);
                    }
                }
                let end = self.prog.len();
                for j in jumps {
                    self.prog[j] = Inst::Jmp(end);
                }
            }
            Node::Repeat {
                node,
                min,
                max,
                greedy,
            } => {
                for _ in 0..min.saturating_sub(max.is_none().into()) {
                    self.node(node);
                }
                match max {
                    None => {
                        let reg = self.marks;
                        self.marks += 1;
                        let split = (*min == 0).then(|| self.emit(Inst::Split(0, 0)));
                        let body = self.emit(Inst::Mark(reg));
                        self.node(node);
                        self.emit(Inst::Again {
                            reg,
                            body,
                            greedy: *greedy,
                        });
                        let end = self.prog.len();
                        if let Some(split) = split {
                            self.prog[split] = if *greedy {
                                Inst::Split(body, end)
                            } else {
                                Inst::Split(end, body)
                            };
                        }
                    }
                    Some(max) => {
                        let mut splits = Vec::new();
                        for _ in *min..*max {
                            splits.push(self.emit(Inst::Split(0, 0)));
                            self.node(node);
                        }
                        let end = self.prog.len();
                        for s in splits {
                            self.prog[s] = if *greedy {
                                Inst::Split(s + 1, end)
                            } else {
                                Inst::Split(end, s + 1)
                            };
                        }
                    }
                }
            }
        }
    }
}

/// The character `c` as the classes see it: a byte above 127 belongs to none.
fn class_char(c: u32, unicode: bool) -> Option<char> {
    char::from_u32(c).filter(|ch| unicode || ch.is_ascii())
}

/// Whether the character `c` ends a line, in Boost (bytes) or in ICU.
fn ends_line(c: u32, unicode: bool) -> bool {
    matches!(c, 10 | 12 | 13) || unicode && matches!(c, 11 | 0x85 | 0x2028 | 0x2029)
}

fn is_word(c: u32, unicode: bool) -> bool {
    class_char(c, unicode).is_some_and(|c| c.is_alphanumeric() || c == '_')
}

fn is_space(c: u32, unicode: bool) -> bool {
    class_char(c, unicode).is_some_and(|c| c.is_whitespace())
}

fn posix(name: &str, c: u32, unicode: bool) -> bool {
    let Some(ch) = class_char(c, unicode) else {
        return false;
    };
    match name {
        "alpha" => ch.is_alphabetic(),
        "digit" => ch.is_ascii_digit(),
        "alnum" => ch.is_alphanumeric(),
        "upper" => ch.is_uppercase(),
        "lower" => ch.is_lowercase(),
        "space" => ch.is_whitespace(),
        // The ASCII symbols are no punctuation in ICU.
        "punct" if unicode => {
            ch.is_ascii_punctuation() && !"$+<=>^`|~".contains(ch)
                || "\u{a1}\u{a7}\u{ab}\u{b6}\u{b7}\u{bb}\u{bf}".contains(ch)
                || (('\u{2010}'..='\u{205e}').contains(&ch)
                    && !ch.is_whitespace()
                    && !matches!(ch, '\u{2028}'..='\u{202f}' | '\u{2044}' | '\u{2052}'))
                || matches!(ch, '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}')
        }
        "punct" => ch.is_ascii_punctuation(),
        "xdigit" => ch.is_ascii_hexdigit(),
        // Boost counts the vertical tab as a blank.
        "blank" if unicode => {
            ch == '\t'
                || ch.is_whitespace() && !ch.is_control() && !matches!(ch, '\u{2028}' | '\u{2029}')
        }
        "blank" => matches!(ch, ' ' | '\t' | '\u{b}'),
        "cntrl" => ch.is_control(),
        "print" => !ch.is_control(),
        "graph" => !ch.is_control() && !ch.is_whitespace(),
        "word" => is_word(c, unicode),
        _ => false,
    }
}

fn fold(c: u32, unicode: bool) -> u32 {
    char::from_u32(c)
        .filter(|ch| unicode || ch.is_ascii())
        .and_then(|ch| ch.to_lowercase().next())
        .map_or(c, |l| l as u32)
}

impl Regex {
    pub(crate) fn new(pattern: &[u32], unicode: bool, icase: bool) -> MataResult<Self> {
        let flag = "(?i)".chars().map(|c| c as u32).collect::<Vec<_>>();
        let (pattern, icase) = match pattern.strip_prefix(flag.as_slice()) {
            Some(rest) => (rest, true),
            None => (pattern, icase),
        };
        let mut p = Parser {
            s: pattern,
            pos: 0,
            groups: 0,
            depth: 0,
            ahead: Vec::new(),
            closed: Vec::new(),
            highest: 0,
            literal: None,
            unicode,
        };
        let ast = p.alt()?;
        if p.pos != pattern.len() {
            return Err(syntax("unmatched )"));
        }
        if p.highest > p.groups {
            return Err(syntax("no such group"));
        }
        let mut c = Compiler {
            prog: Vec::new(),
            marks: 0,
        };
        c.emit(Inst::Save(0));
        c.node(&ast);
        c.emit(Inst::Save(1));
        c.emit(Inst::Match);
        Ok(Self {
            prog: c.prog,
            groups: p.groups,
            marks: c.marks,
            icase,
            unicode,
        })
    }

    fn same_char(&self, x: u32, y: u32) -> bool {
        x == y || (self.icase && fold(x, self.unicode) == fold(y, self.unicode))
    }

    fn class_match(&self, items: &[ClassItem], negated: bool, c: u32) -> bool {
        let unicode = self.unicode;
        let test = |c: u32| {
            items.iter().any(|it| match it {
                ClassItem::Char(x) => *x == c,
                ClassItem::Range(lo, hi) => (*lo..=*hi).contains(&c),
                ClassItem::Digit(pos) => {
                    char::from_u32(c).is_some_and(|ch| ch.is_ascii_digit()) == *pos
                }
                ClassItem::Word(pos) => is_word(c, unicode) == *pos,
                ClassItem::Space(pos) => is_space(c, unicode) == *pos,
                ClassItem::Posix(name) => posix(name, c, unicode),
                ClassItem::Set(items, negated) => self.class_match(items, *negated, c),
            })
        };
        let hit = test(c)
            || (self.icase && (self.unicode || c < 128) && {
                let l = fold(c, self.unicode);
                let u = char::from_u32(c)
                    .and_then(|ch| ch.to_uppercase().next())
                    .map_or(c, |u| u as u32);
                test(l) || test(u)
            });
        hit != negated
    }

    /// Match starting exactly at `start`; capture positions on success.
    fn match_at(
        &self,
        s: &[u32],
        start: usize,
        steps: &mut usize,
    ) -> MataResult<Option<Vec<Option<usize>>>> {
        let ncap = 2 * (self.groups + 1);
        let mut regs = vec![None; ncap + self.marks];
        let found = self.run(s, (0, start), &mut regs, steps)?;
        regs.truncate(ncap);
        Ok(found.then_some(regs))
    }

    /// Run the program from `(instruction, position)` to its `Match`, if it gets there.
    fn run(
        &self,
        s: &[u32],
        (pc, start): (usize, usize),
        regs: &mut Vec<Option<usize>>,
        steps: &mut usize,
    ) -> MataResult<bool> {
        let ncap = 2 * (self.groups + 1);
        // Backtrack stack: (pc, pos, register undo log length) entries and undo records.
        enum Frame {
            Try(usize, usize),
            Undo(usize, Option<usize>),
        }
        let mut stack: Vec<Frame> = vec![Frame::Try(pc, start)];
        while let Some(frame) = stack.pop() {
            let (mut pc, mut pos) = match frame {
                Frame::Undo(r, v) => {
                    regs[r] = v;
                    continue;
                }
                Frame::Try(pc, pos) => (pc, pos),
            };
            loop {
                *steps += 1;
                if *steps > STEP_LIMIT {
                    return Err(MataError::runtime(3300, "regular expression too complex"));
                }
                match &self.prog[pc] {
                    Inst::Match => return Ok(true),
                    Inst::Sub { end, kind } => {
                        *steps += regs.len() / 16;
                        let before = regs.clone();
                        let found = self.run(s, (pc + 1, pos), regs, steps)?;
                        let behind = regs[1];
                        // The groups inside keep what they matched: in Boost for good, in ICU until
                        // the match takes this place back.
                        if self.unicode && *kind == Sub::NotAhead {
                            *regs = before;
                        } else if self.unicode {
                            let changed = before.into_iter().enumerate();
                            let changed = changed.filter(|&(r, v)| regs[r] != v);
                            stack.extend(changed.map(|(r, v)| Frame::Undo(r, v)));
                        }
                        if found == (*kind == Sub::NotAhead) {
                            break;
                        }
                        if *kind == Sub::Possessive {
                            pos = behind.unwrap_or(pos);
                        }
                        pc = *end;
                    }
                    Inst::Char(c) => {
                        let ok = s.get(pos).is_some_and(|&x| self.same_char(x, *c));
                        if !ok {
                            break;
                        }
                        pc += 1;
                        pos += 1;
                    }
                    Inst::Any => {
                        let ok = s
                            .get(pos)
                            .is_some_and(|&x| !self.unicode || !ends_line(x, true));
                        if !ok {
                            break;
                        }
                        pc += 1;
                        pos += 1;
                    }
                    Inst::Class { items, negated } => {
                        let ok = s
                            .get(pos)
                            .is_some_and(|&x| self.class_match(items, *negated, x));
                        if !ok {
                            break;
                        }
                        pc += 1;
                        pos += 1;
                    }
                    Inst::Bol => {
                        if pos != 0
                            && (self.unicode
                                || !ends_line(s[pos - 1], false)
                                || s[pos - 1..].starts_with(&[13, 10]))
                        {
                            break;
                        }
                        pc += 1;
                    }
                    Inst::Eol => {
                        // Boost: the end of any line; ICU: also before a line end that closes the text.
                        let crlf = |at: usize| s[at..].starts_with(&[13, 10]);
                        let at_end = pos == s.len()
                            || ends_line(s[pos], self.unicode)
                                && !(pos > 0 && crlf(pos - 1))
                                && (!self.unicode || pos + 1 + usize::from(crlf(pos)) == s.len());
                        if !at_end {
                            break;
                        }
                        pc += 1;
                    }
                    Inst::WordBoundary(want) => {
                        let before = pos > 0 && is_word(s[pos - 1], self.unicode);
                        let after = pos < s.len() && is_word(s[pos], self.unicode);
                        if (before != after) != *want {
                            break;
                        }
                        pc += 1;
                    }
                    Inst::Save(r) | Inst::Mark(r) => {
                        let r = if matches!(self.prog[pc], Inst::Mark(_)) {
                            ncap + r
                        } else {
                            *r
                        };
                        stack.push(Frame::Undo(r, regs[r]));
                        regs[r] = Some(pos);
                        pc += 1;
                    }
                    Inst::Again { reg, body, greedy } => {
                        let (first, second) = match greedy {
                            true => (*body, pc + 1),
                            false => (pc + 1, *body),
                        };
                        pc += 1;
                        if regs[ncap + reg] != Some(pos) {
                            stack.push(Frame::Try(second, pos));
                            pc = first;
                        }
                    }
                    Inst::Split(a, b) => {
                        stack.push(Frame::Try(*b, pos));
                        pc = *a;
                    }
                    Inst::Jmp(a) => pc = *a,
                    Inst::Backref(k) => {
                        // A group that has not matched matches nothing.
                        let (Some(a), Some(b)) = (regs[2 * k], regs[2 * k + 1]) else {
                            break;
                        };
                        let len = b - a;
                        if pos + len > s.len()
                            || (0..len).any(|i| !self.same_char(s[a + i], s[pos + i]))
                        {
                            break;
                        }
                        pc += 1;
                        pos += len;
                    }
                }
            }
        }
        Ok(false)
    }

    /// The leftmost match at or after `from`: capture positions (pairs per group).
    pub(crate) fn find(&self, s: &[u32], from: usize) -> MataResult<Option<Vec<Option<usize>>>> {
        let mut steps = 0;
        for start in from..=s.len() {
            if let Some(caps) = self.match_at(s, start, &mut steps)? {
                return Ok(Some(caps));
            }
        }
        Ok(None)
    }
}

// ---------------------------------------------------------------------------------------------
// Built-ins
// ---------------------------------------------------------------------------------------------

fn bytes_units(b: &[u8]) -> Vec<u32> {
    b.iter().map(|&x| u32::from(x)).collect()
}

fn units_bytes(u: &[u32]) -> Vec<u8> {
    u.iter().map(|&x| x as u8).collect()
}

fn text_units(b: &[u8]) -> Vec<u32> {
    String::from_utf8_lossy(b)
        .chars()
        .map(|c| c as u32)
        .collect()
}

fn units_text(u: &[u32]) -> Vec<u8> {
    u.iter()
        .filter_map(|&c| char::from_u32(c))
        .collect::<String>()
        .into_bytes()
}

fn captured(s: &[u32], caps: &[Option<usize>], unicode: bool) -> Vec<Option<Vec<u8>>> {
    caps.chunks(2)
        .map(|p| match (p[0], p.get(1).copied().flatten()) {
            (Some(a), Some(b)) if a <= b => Some(if unicode {
                units_text(&s[a..b])
            } else {
                units_bytes(&s[a..b])
            }),
            _ => None,
        })
        .collect()
}

/// `None` for a pattern that Stata calls invalid too.
fn compile(units: &[u32], unicode: bool, icase: bool) -> MataResult<Option<Regex>> {
    match Regex::new(units, unicode, icase) {
        Ok(rx) => Ok(Some(rx)),
        Err(err @ MataError::NotImplemented(_)) => Err(err),
        Err(_) => Ok(None),
    }
}

/// Elementwise over a string matrix subject and a scalar (or conformable) pattern.
fn regex_match(c: &mut Call<'_>, unicode: bool) -> MataResult<MataValue> {
    c.arity(2, 3)?;
    let s = c.string(0)?.into_owned();
    let re = c.string(1)?.into_owned();
    let icase = unicode && c.has(2) && c.flag(2, false)?;
    let shape = colon_shape(s.shape(), re.shape())?;
    let mut out = crate::value::alloc_elements(shape.0, shape.1)?;
    let mut last: Option<Vec<Option<Vec<u8>>>> = None;
    let mut cache: Option<(Vec<u8>, Option<Regex>)> = None;
    for i in 0..shape.0 {
        for j in 0..shape.1 {
            let part = |b: &[u8]| {
                if unicode {
                    b.to_vec()
                } else {
                    before_nul(b).to_vec()
                }
            };
            let subject = part(bcast(&s, i, j).as_bytes());
            let pat = part(bcast(&re, i, j).as_bytes());
            let hit = cache.take().filter(|(p, _)| *p == pat);
            let entry = match hit {
                Some(entry) => entry,
                None => {
                    let units = if unicode {
                        text_units(&pat)
                    } else {
                        bytes_units(&pat)
                    };
                    let rx = compile(&units, unicode, icase)?;
                    (pat, rx)
                }
            };
            let (_, compiled) = cache.insert(entry);
            // An invalid pattern is no match for `regexm()` and `-1` for `ustrregexm()`.
            let Some(rx) = compiled else {
                last = None;
                out.push(if unicode {
                    MataReal::new(-1.0)
                } else {
                    MataReal::ZERO
                });
                continue;
            };
            let units = if unicode {
                text_units(&subject)
            } else {
                bytes_units(&subject)
            };
            match rx.find(&units, 0)? {
                Some(caps) => {
                    last = Some(captured(&units, &caps, unicode));
                    out.push(MataReal::ONE);
                }
                None => {
                    last = None;
                    out.push(MataReal::ZERO);
                }
            }
        }
    }
    let state = &mut c.vm.runtime;
    if unicode {
        state.uregex = last;
    } else {
        state.regex = last;
    }
    Ok(rv(Matrix::from_vec(shape.0, shape.1, out)?))
}

fn regex_sub(c: &mut Call<'_>, unicode: bool) -> MataResult<MataValue> {
    c.arity(1, 1)?;
    let n = c.real_scalar(0)?.value().unwrap_or(-1.0);
    let state = if unicode {
        &c.vm.runtime.uregex
    } else {
        &c.vm.runtime.regex
    };
    if n < 0.0 {
        return Err(range_error(&c.what()));
    }
    let n = n as usize;
    let value = match state {
        Some(groups) => {
            if n >= groups.len() {
                return Err(MataError::runtime(
                    3300,
                    format!("{}: subexpression {n} out of range", c.what()),
                ));
            }
            groups[n].clone().unwrap_or_default()
        }
        None => Vec::new(),
    };
    Ok(sv(value))
}

/// A replacement text in pieces: some characters, and the group that comes behind them.
pub type IcuReplacement = Vec<(Vec<u32>, Option<usize>)>;

/// Read the replacement text of `ustrregexrf()` and `ustrregexra()` by the rules of ICU for a
/// pattern with `groups` groups, which `named` finds by their names. `None` if a `$` has no group
/// behind it: the result is then empty, unless nothing matches.
pub fn icu_replacement(
    text: &[u32],
    groups: usize,
    named: impl Fn(&str) -> Option<usize>,
) -> MataResult<Option<IcuReplacement>> {
    let mut pieces: IcuReplacement = vec![(Vec::new(), None)];
    let char_at = |i: usize| text.get(i).copied().and_then(char::from_u32);
    let digit_at = |i: usize, radix: u32| char_at(i).and_then(|c| c.to_digit(radix));
    let mut i = 0;
    while i < text.len() {
        let c = char_at(i);
        i += 1;
        let group = match (c, char_at(i)) {
            (Some('$'), Some('{')) => {
                let name = text[i + 1..].iter().map_while(|&c| char::from_u32(c));
                let name: String = name.take_while(|&c| c != '}').collect();
                i += name.chars().count() + 2;
                named(&name).filter(|_| i <= text.len())
            }
            (Some('$'), _) => {
                // `$10` is group 1 and a zero if there is no group 10.
                let mut group = None;
                while let Some(digit) = digit_at(i, 10) {
                    let next = group.unwrap_or(0) * 10 + digit as usize;
                    if next > groups {
                        break;
                    }
                    group = Some(next);
                    i += 1;
                }
                group
            }
            (literal, next) => {
                let mut code = text[i - 1];
                if literal == Some('\\') {
                    // A backslash at the end is nothing.
                    let Some(&escaped) = text.get(i) else { break };
                    code = escaped;
                    i += 1;
                }
                let digits = match next {
                    Some('u') if literal == Some('\\') => 4,
                    Some('U') if literal == Some('\\') => 8,
                    _ => 0,
                };
                if digits > 0 {
                    let read = (i..i + digits).map_while(|i| digit_at(i, 16));
                    let read: Vec<u32> = read.collect();
                    i += read.len();
                    if read.len() < digits {
                        // Without all of its digits nothing is left of it, nor of what follows.
                        i += 1;
                        continue;
                    }
                    code = read.iter().fold(0, |code, digit| code << 4 | digit);
                    if char::from_u32(code).is_none() {
                        return Err(unsupported("a surrogate in a replacement text"));
                    }
                }
                pieces.last_mut().expect("one piece").0.push(code);
                continue;
            }
        };
        let Some(group) = group else {
            return Ok(None);
        };
        pieces.last_mut().expect("one piece").1 = Some(group);
        pieces.push((Vec::new(), None));
    }
    Ok(Some(pieces))
}

fn regex_replace(c: &mut Call<'_>, unicode: bool, all: bool) -> MataResult<MataValue> {
    c.arity(3, 4)?;
    let s = c.string(0)?.into_owned();
    let re = c.str_bytes(1)?;
    let repl = c.str_bytes(2)?;
    let icase = unicode && c.has(3) && c.flag(3, false)?;
    let to_units = |b: &[u8]| {
        if unicode {
            text_units(b)
        } else {
            bytes_units(before_nul(b))
        }
    };
    let Some(rx) = compile(&to_units(re.as_bytes()), unicode, icase)? else {
        // An invalid pattern leaves `regexr()`'s subject up to a zero byte and empties
        // `ustrregexr*()`'s.
        let out = s.try_map(|x| {
            if unicode {
                MataString::new()
            } else {
                MataString::from_bytes(before_nul(x.as_bytes()).to_vec())
            }
        })?;
        return Ok(MataValue::StringMatrix(out));
    };
    let repl_units = to_units(repl.as_bytes());
    let pieces = if unicode {
        icu_replacement(&repl_units, rx.groups, |_| None)?
    } else {
        Some(vec![(repl_units, None)])
    };
    let mut out = crate::value::alloc_elements(s.rows(), s.cols())?;
    for subject in s.as_slice() {
        let units = to_units(subject.as_bytes());
        let mut result = Vec::with_capacity(units.len());
        let mut at = 0;
        while at <= units.len() {
            let Some(caps) = rx.find(&units, at)? else {
                break;
            };
            let (Some(a), Some(b)) = (caps[0], caps[1]) else {
                break;
            };
            result.extend_from_slice(&units[at..a]);
            let Some(pieces) = &pieces else {
                (result, at) = (Vec::new(), units.len());
                break;
            };
            for (piece, group) in pieces {
                result.extend_from_slice(piece);
                let ends = group.map(|k| (caps.get(2 * k), caps.get(2 * k + 1)));
                if let Some((Some(Some(a)), Some(Some(b)))) = ends {
                    result.extend_from_slice(&units[*a..*b]);
                }
            }
            if b == a {
                if a < units.len() {
                    result.push(units[a]);
                }
                at = a + 1;
            } else {
                at = b;
            }
            if !all {
                break;
            }
        }
        if at < units.len() {
            result.extend_from_slice(&units[at..]);
        }
        out.push(MataString::from(if unicode {
            units_text(&result)
        } else {
            units_bytes(&result)
        }));
    }
    Ok(MataValue::StringMatrix(Matrix::from_vec(
        s.rows(),
        s.cols(),
        out,
    )?))
}

pub(super) fn register(
    map: &mut std::collections::HashMap<&'static str, super::BuiltinEntry>,
    next_id: &mut u16,
) {
    use crate::effects::{BuiltinEffects as E, BuiltinMeta as M};
    super::register_builtins!(map, next_id,
        "regexm" [M::readonly(E::STATEFUL_RUNTIME)] => |c| regex_match(c, false),
        "ustrregexm" [M::readonly(E::STATEFUL_RUNTIME)] => |c| regex_match(c, true),
        "regexs" [M::readonly(E::STATEFUL_RUNTIME)] => |c| regex_sub(c, false),
        "ustrregexs" [M::readonly(E::STATEFUL_RUNTIME)] => |c| regex_sub(c, true),
        "regexr" [M::readonly(E::STATEFUL_RUNTIME)] => |c| regex_replace(c, false, false),
        "ustrregexrf" [M::readonly(E::STATEFUL_RUNTIME)] => |c| regex_replace(c, true, false),
        "ustrregexra" [M::readonly(E::STATEFUL_RUNTIME)] => |c| regex_replace(c, true, true),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(re: &str, s: &str) -> Option<String> {
        let rx = Regex::new(&text_units(re.as_bytes()), true, false).unwrap();
        let u = text_units(s.as_bytes());
        rx.find(&u, 0)
            .unwrap()
            .map(|c| String::from_utf8(units_text(&u[c[0].unwrap()..c[1].unwrap()])).unwrap())
    }

    #[test]
    fn engine_basics() {
        assert_eq!(find("a+b", "xaaab"), Some("aaab".into()));
        assert_eq!(find("^[0-9]+$", "12345"), Some("12345".into()));
        assert_eq!(find("^[0-9]+$", "12a45"), None);
        assert_eq!(find("(foo|foobar)x", "foobarx"), Some("foobarx".into()));
        assert_eq!(find("a{2,3}", "aaaa"), Some("aaa".into()));
        assert_eq!(find("a+?", "aaa"), Some("a".into()));
        assert_eq!(find("\\d+", "ab 42 c"), Some("42".into()));
        assert_eq!(find("(a*)*b", "aaab"), Some("aaab".into()));
        assert_eq!(find("(\\w)\\1", "abccd"), Some("cc".into()));
        assert_eq!(find("[[:alpha:]]+", "12abc3"), Some("abc".into()));
        assert_eq!(find("\\bcat\\b", "concat cat"), Some("cat".into()));
    }
}
