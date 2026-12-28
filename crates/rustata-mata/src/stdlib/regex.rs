//! Regular expressions: `regexm()`/`regexr()`/`regexs()` (byte strings) and
//! `ustrregexm()`/`ustrregexrf()`/`ustrregexra()`/`ustrregexs()` (Unicode), on a small
//! backtracking engine (no external dependency).
//!
//! Supported syntax: literals and `\`-escapes, `.`, bracket expressions (ranges, negation,
//! POSIX classes such as `[:digit:]`, and `\d \w \s` inside), `^ $`, groups `( )` and
//! `(?: )`, alternation `|`, quantifiers `* + ? {n} {n,} {n,m}` with lazy `?` forms,
//! `\d \D \w \W \s \S`, word boundaries `\b \B` and back-references `\1`-`\9`. Matching is
//! leftmost with ordered (Perl-style) alternation and greedy quantifiers, which is also what
//! Stata's byte-oriented engine does for this subset. The byte functions treat each byte as
//! one character; the Unicode functions work on code points.
//!
//! A leading `(?i)` ignores case. Other syntax Stata accepts (lookaround, atomic groups, inline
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
    /// Fail when the position has not moved since `Mark(r)` (empty loop iteration).
    Progress(usize),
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

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c as u32) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn alt(&mut self) -> MataResult<Node> {
        let mut branches = vec![self.concat()?];
        while self.eat('|') {
            branches.push(self.concat()?);
        }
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

    fn number(&mut self) -> Option<usize> {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|c| (b'0' as u32..=b'9' as u32).contains(&c))
        {
            self.pos += 1;
        }
        if start == self.pos {
            return None;
        }
        let text: String = self.s[start..self.pos]
            .iter()
            .filter_map(|&c| char::from_u32(c))
            .collect();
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
            // Possessive `+` is treated as greedy.
            if self.unicode {
                self.eat('+');
            }
            if matches!(node, Node::Bol | Node::Eol) {
                return Err(syntax("nothing to repeat"));
            }
            node = Node::Repeat {
                node: Box::new(node),
                min,
                max,
                greedy,
            };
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
            c if "AGHKLNPQRUVXZcghklpuxz".contains(c) => {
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
                    if self.eat(':') {
                        None
                    } else {
                        let known = if self.unicode {
                            "=!<>#-imsxduw"
                        } else {
                            "=!<>#-imsx'|"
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
                        '1'..='9' => Node::Backref(e as usize - '0' as usize),
                        other => Node::Char(Self::escape_char(other)?),
                    }
                }
            }
            '*' | '+' | '?' => return Err(syntax("nothing to repeat")),
            _ => Node::Char(c),
        })
    }

    fn bracket(&mut self) -> MataResult<Node> {
        let negated = self.eat('^');
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let c = self.peek().ok_or_else(|| syntax("missing ]"))?;
            if c == ']' as u32 && !first {
                self.pos += 1;
                break;
            }
            first = false;
            self.pos += 1;
            let ch = char::from_u32(c).unwrap_or('\u{fffd}');
            let lo = if ch == '[' && self.peek() == Some(':' as u32) {
                let rest: String = self.s[self.pos..]
                    .iter()
                    .filter_map(|&c| char::from_u32(c))
                    .collect();
                let Some(end) = rest.find(":]") else {
                    return Err(syntax("bad character class"));
                };
                let name = &rest[1..end];
                let cls = match name {
                    "alpha" => "alpha",
                    "digit" => "digit",
                    "alnum" => "alnum",
                    "upper" => "upper",
                    "lower" => "lower",
                    "space" => "space",
                    "punct" => "punct",
                    "xdigit" => "xdigit",
                    "blank" => "blank",
                    "cntrl" => "cntrl",
                    "print" => "print",
                    "graph" => "graph",
                    _ => return Err(syntax("bad character class")),
                };
                self.pos += rest[..end + 2].chars().count();
                items.push(ClassItem::Posix(cls));
                continue;
            } else if ch == '\\' {
                let e = self.peek().ok_or_else(|| syntax("missing ]"))?;
                self.pos += 1;
                let e = char::from_u32(e).unwrap_or('\u{fffd}');
                if let Some(item) = Self::escape_class(e) {
                    items.push(item);
                    continue;
                }
                Self::escape_char(e)?
            } else {
                c
            };
            if self.peek() == Some('-' as u32)
                && self.s.get(self.pos + 1).is_some_and(|&n| n != ']' as u32)
            {
                self.pos += 1;
                let mut hi = self.peek().ok_or_else(|| syntax("missing ]"))?;
                self.pos += 1;
                if hi == '\\' as u32 {
                    let e = self.peek().ok_or_else(|| syntax("missing ]"))?;
                    self.pos += 1;
                    hi = Self::escape_char(char::from_u32(e).unwrap_or('\u{fffd}'))?;
                }
                if hi < lo {
                    return Err(syntax("invalid range"));
                }
                items.push(ClassItem::Range(lo, hi));
            } else {
                items.push(ClassItem::Char(lo));
            }
        }
        Ok(Node::Class(items, negated))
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
                for _ in 0..*min {
                    self.node(node);
                }
                match max {
                    None => {
                        let reg = self.marks;
                        self.marks += 1;
                        let split = self.emit(Inst::Split(0, 0));
                        self.emit(Inst::Mark(reg));
                        self.node(node);
                        self.emit(Inst::Progress(reg));
                        self.emit(Inst::Jmp(split));
                        let end = self.prog.len();
                        self.prog[split] = if *greedy {
                            Inst::Split(split + 1, end)
                        } else {
                            Inst::Split(end, split + 1)
                        };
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

fn is_word(c: u32) -> bool {
    char::from_u32(c).is_some_and(|c| c.is_alphanumeric() || c == '_')
}

fn posix(name: &str, c: u32) -> bool {
    let Some(ch) = char::from_u32(c) else {
        return false;
    };
    match name {
        "alpha" => ch.is_alphabetic(),
        "digit" => ch.is_ascii_digit(),
        "alnum" => ch.is_alphanumeric(),
        "upper" => ch.is_uppercase(),
        "lower" => ch.is_lowercase(),
        "space" => ch.is_whitespace(),
        "punct" => ch.is_ascii_punctuation(),
        "xdigit" => ch.is_ascii_hexdigit(),
        "blank" => ch == ' ' || ch == '\t',
        "cntrl" => ch.is_control(),
        "print" => !ch.is_control(),
        "graph" => !ch.is_control() && !ch.is_whitespace(),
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
            unicode,
        };
        let ast = p.alt()?;
        if p.pos != pattern.len() {
            return Err(syntax("unmatched )"));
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
        let test = |c: u32| {
            items.iter().any(|it| match it {
                ClassItem::Char(x) => *x == c,
                ClassItem::Range(lo, hi) => (*lo..=*hi).contains(&c),
                ClassItem::Digit(pos) => {
                    char::from_u32(c).is_some_and(|ch| ch.is_ascii_digit()) == *pos
                }
                ClassItem::Word(pos) => is_word(c) == *pos,
                ClassItem::Space(pos) => char::from_u32(c).is_some_and(char::is_whitespace) == *pos,
                ClassItem::Posix(name) => posix(name, c),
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
        let mut regs: Vec<Option<usize>> = vec![None; ncap + self.marks];
        // Backtrack stack: (pc, pos, register undo log length) entries and undo records.
        enum Frame {
            Try(usize, usize),
            Undo(usize, Option<usize>),
        }
        let mut stack: Vec<Frame> = vec![Frame::Try(0, start)];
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
                    Inst::Match => {
                        regs.truncate(ncap);
                        return Ok(Some(regs));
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
                            .is_some_and(|&x| !self.unicode || x != '\n' as u32);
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
                        if pos != 0 {
                            break;
                        }
                        pc += 1;
                    }
                    Inst::Eol => {
                        let at_end = pos == s.len()
                            || (self.unicode && pos + 1 == s.len() && s[pos] == '\n' as u32);
                        if !at_end {
                            break;
                        }
                        pc += 1;
                    }
                    Inst::WordBoundary(want) => {
                        let before = pos > 0 && is_word(s[pos - 1]);
                        let after = pos < s.len() && is_word(s[pos]);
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
                    Inst::Progress(r) => {
                        if regs[ncap + r] == Some(pos) {
                            break;
                        }
                        pc += 1;
                    }
                    Inst::Split(a, b) => {
                        stack.push(Frame::Try(*b, pos));
                        pc = *a;
                    }
                    Inst::Jmp(a) => pc = *a,
                    Inst::Backref(k) => {
                        let (Some(Some(a)), Some(Some(b))) = (regs.get(2 * k), regs.get(2 * k + 1))
                        else {
                            // An unset group matches the empty string.
                            pc += 1;
                            continue;
                        };
                        let (a, b) = (*a, *b);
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
        Ok(None)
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

/// ICU replacement text: `$n` inserts group `n`, `\x` is `x`.
fn icu_replacement(repl: &[u32], s: &[u32], caps: &[Option<usize>]) -> Vec<u32> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < repl.len() {
        let c = repl[i];
        if c == '\\' as u32 && i + 1 < repl.len() {
            out.push(repl[i + 1]);
            i += 2;
        } else if c == '$' as u32
            && repl
                .get(i + 1)
                .is_some_and(|d| (b'0' as u32..=b'9' as u32).contains(d))
        {
            let k = (repl[i + 1] - '0' as u32) as usize;
            if let (Some(Some(a)), Some(Some(b))) = (caps.get(2 * k), caps.get(2 * k + 1)) {
                out.extend_from_slice(&s[*a..*b]);
            }
            i += 2;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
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
            if unicode {
                result.extend(icu_replacement(&repl_units, &units, &caps));
            } else {
                result.extend_from_slice(&repl_units);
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
