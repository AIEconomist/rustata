//! Mata lexer.
//!
//! Turns Mata source into span-annotated [`Token`]s.
//!
//! Lexical rules (checked against StataNow/SE 19.5 by black-box probes where Mata's behavior
//! was not obvious):
//!
//! - Source is a byte string, as Stata's is: string literal contents are taken byte for byte
//!   (a lone `0xC3` expanded from a macro is a one-byte string), and bytes that are not UTF-8
//!   are only an error outside strings and comments.
//! - `'` is always the postfix transpose operator; Mata has no single-quoted strings. Strings
//!   are `"..."` (no escape sequences) or Stata compound strings `` `"..."' ``, which nest.
//! - `//` starts a comment to the end of the line, `///` additionally joins the next line, and
//!   `/* ... */` comments nest and swallow the newlines inside them. `*` is never a comment.
//! - `.` is, depending on context, member access (`s.f`, after a name, `)`, `]`, or `|]`), a
//!   missing literal (`.`, `.a`–`.z`), the start of a number (`.5`), or part of the row range
//!   `..` (`1..3` is three tokens).
//! - Numbers: `42`, `3.14`, `1.`, `.5`, `1e-5`, `2E+2`, Stata hexadecimal `1.8x+1` (= 3; the
//!   binary exponent is hexadecimal too, `1.0x+10` = 65536, and its sign is required), and
//!   imaginary literals `2i`, `2.5i`, `1e3i`, `1.0x+1i`.
//! - Operators are matched longest-first, so `:-` is always the colon operator (`c ? 1 :-1` is a
//!   syntax error in Mata too) and `--3` is a decrement. `~=` and `&&`/`||` are accepted
//!   spellings of `!=` and `&`/`|`; a lone `~` is not an operator.
//! - Statements end at `;` or a newline. Newlines inside `( )`, `[ ]`, and `[| |]` are dropped,
//!   so a parenthesized expression or argument list may span lines; the parser additionally
//!   continues an expression across a newline that follows a binary operator.

use std::fmt;

use crate::ast::{NumberLit, ParseError, Position, Span, StringStyle};
use crate::value::{MataString, MissingTag};

/// Message of the lexer error for a `/* */` comment still open at the end of the input
/// (see [`crate::parser::is_incomplete`]).
pub(crate) const UNTERMINATED_BLOCK_COMMENT: &str = "unterminated `/* */` comment";

/// A token with its source span.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

/// Reserved words the grammar uses.
///
/// `this`, `super`, `extends`, `final`, `unused`, and `unset` are contextual and lex as
/// identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Keyword {
    If,
    Else,
    For,
    While,
    Do,
    Break,
    Continue,
    Return,
    Goto,
    Struct,
    Class,
    Function,
    Void,
    Real,
    Complex,
    String,
    Numeric,
    Transmorphic,
    Pointer,
    Scalar,
    Vector,
    RowVector,
    ColVector,
    Matrix,
    External,
    Static,
    Public,
    Private,
    Protected,
    Virtual,
    Pragma,
    Version,
    Mata,
    End,
    Null,
}

impl Keyword {
    /// Look up a reserved word.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        Some(match word {
            "if" => Self::If,
            "else" => Self::Else,
            "for" => Self::For,
            "while" => Self::While,
            "do" => Self::Do,
            "break" => Self::Break,
            "continue" => Self::Continue,
            "return" => Self::Return,
            "goto" => Self::Goto,
            "struct" => Self::Struct,
            "class" => Self::Class,
            "function" => Self::Function,
            "void" => Self::Void,
            "real" => Self::Real,
            "complex" => Self::Complex,
            "string" => Self::String,
            "numeric" => Self::Numeric,
            "transmorphic" => Self::Transmorphic,
            "pointer" => Self::Pointer,
            "scalar" => Self::Scalar,
            "vector" => Self::Vector,
            "rowvector" => Self::RowVector,
            "colvector" => Self::ColVector,
            "matrix" => Self::Matrix,
            "external" => Self::External,
            "static" => Self::Static,
            "public" => Self::Public,
            "private" => Self::Private,
            "protected" => Self::Protected,
            "virtual" => Self::Virtual,
            "pragma" => Self::Pragma,
            "version" => Self::Version,
            "mata" => Self::Mata,
            "end" => Self::End,
            "NULL" => Self::Null,
            _ => return None,
        })
    }

    /// Source spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::If => "if",
            Self::Else => "else",
            Self::For => "for",
            Self::While => "while",
            Self::Do => "do",
            Self::Break => "break",
            Self::Continue => "continue",
            Self::Return => "return",
            Self::Goto => "goto",
            Self::Struct => "struct",
            Self::Class => "class",
            Self::Function => "function",
            Self::Void => "void",
            Self::Real => "real",
            Self::Complex => "complex",
            Self::String => "string",
            Self::Numeric => "numeric",
            Self::Transmorphic => "transmorphic",
            Self::Pointer => "pointer",
            Self::Scalar => "scalar",
            Self::Vector => "vector",
            Self::RowVector => "rowvector",
            Self::ColVector => "colvector",
            Self::Matrix => "matrix",
            Self::External => "external",
            Self::Static => "static",
            Self::Public => "public",
            Self::Private => "private",
            Self::Protected => "protected",
            Self::Virtual => "virtual",
            Self::Pragma => "pragma",
            Self::Version => "version",
            Self::Mata => "mata",
            Self::End => "end",
            Self::Null => "NULL",
        }
    }

    /// True for the words that can start a type (`real`, `matrix`, `pointer`, `struct`, ...).
    #[must_use]
    pub const fn starts_type(self) -> bool {
        matches!(
            self,
            Self::Void
                | Self::Real
                | Self::Complex
                | Self::String
                | Self::Numeric
                | Self::Transmorphic
                | Self::Pointer
                | Self::Scalar
                | Self::Vector
                | Self::RowVector
                | Self::ColVector
                | Self::Matrix
                | Self::Struct
                | Self::Class
        )
    }
}

/// Token kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    Ident(String),
    Keyword(Keyword),
    Real(NumberLit),
    Imaginary(NumberLit),
    Missing(MissingTag),
    Str {
        value: MataString,
        style: StringStyle,
    },
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `[`
    LBracket,
    /// `]`
    RBracket,
    /// `[|`
    LSubmatrix,
    /// `|]`
    RSubmatrix,
    /// `{`
    LBrace,
    /// `}`
    RBrace,
    /// `,`
    Comma,
    /// `;`
    Semicolon,
    /// `\`
    Backslash,
    /// `:`
    Colon,
    /// `::`
    ColonColon,
    /// `?`
    Question,
    /// `.` (member access)
    Dot,
    /// `..`
    DotDot,
    /// `->`
    Arrow,
    /// `'`
    Quote,
    /// `+`
    Plus,
    /// `-`
    Minus,
    /// `*`
    Star,
    /// `/`
    Slash,
    /// `^`
    Caret,
    /// `#`
    Hash,
    /// `!`
    Bang,
    /// `&`
    Amp,
    /// `&&`
    AmpAmp,
    /// `|`
    Pipe,
    /// `||`
    PipePipe,
    /// `=`
    Assign,
    /// `==`
    EqEq,
    /// `!=` or `~=`
    NotEq,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `++`
    PlusPlus,
    /// `--`
    MinusMinus,
    /// `+=`
    PlusAssign,
    /// `-=`
    MinusAssign,
    /// `*=`
    StarAssign,
    /// `/=`
    SlashAssign,
    /// `:+`
    ColonPlus,
    /// `:-`
    ColonMinus,
    /// `:*`
    ColonStar,
    /// `:/`
    ColonSlash,
    /// `:^`
    ColonCaret,
    /// `:==`
    ColonEqEq,
    /// `:!=`
    ColonNotEq,
    /// `:<`
    ColonLt,
    /// `:<=`
    ColonLe,
    /// `:>`
    ColonGt,
    /// `:>=`
    ColonGe,
    /// `:&`
    ColonAmp,
    /// `:|`
    ColonPipe,
    /// A statement-terminating newline (never emitted inside brackets).
    Newline,
    Eof,
}

impl TokenKind {
    /// Fixed spelling of punctuation and operator tokens.
    #[must_use]
    pub const fn punct(&self) -> Option<&'static str> {
        Some(match self {
            Self::LParen => "(",
            Self::RParen => ")",
            Self::LBracket => "[",
            Self::RBracket => "]",
            Self::LSubmatrix => "[|",
            Self::RSubmatrix => "|]",
            Self::LBrace => "{",
            Self::RBrace => "}",
            Self::Comma => ",",
            Self::Semicolon => ";",
            Self::Backslash => "\\",
            Self::Colon => ":",
            Self::ColonColon => "::",
            Self::Question => "?",
            Self::Dot => ".",
            Self::DotDot => "..",
            Self::Arrow => "->",
            Self::Quote => "'",
            Self::Plus => "+",
            Self::Minus => "-",
            Self::Star => "*",
            Self::Slash => "/",
            Self::Caret => "^",
            Self::Hash => "#",
            Self::Bang => "!",
            Self::Amp => "&",
            Self::AmpAmp => "&&",
            Self::Pipe => "|",
            Self::PipePipe => "||",
            Self::Assign => "=",
            Self::EqEq => "==",
            Self::NotEq => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::PlusPlus => "++",
            Self::MinusMinus => "--",
            Self::PlusAssign => "+=",
            Self::MinusAssign => "-=",
            Self::StarAssign => "*=",
            Self::SlashAssign => "/=",
            Self::ColonPlus => ":+",
            Self::ColonMinus => ":-",
            Self::ColonStar => ":*",
            Self::ColonSlash => ":/",
            Self::ColonCaret => ":^",
            Self::ColonEqEq => ":==",
            Self::ColonNotEq => ":!=",
            Self::ColonLt => ":<",
            Self::ColonLe => ":<=",
            Self::ColonGt => ":>",
            Self::ColonGe => ":>=",
            Self::ColonAmp => ":&",
            Self::ColonPipe => ":|",
            _ => return None,
        })
    }
}

impl fmt::Display for TokenKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ident(name) => write!(f, "`{name}`"),
            Self::Keyword(keyword) => write!(f, "`{}`", keyword.as_str()),
            Self::Real(lit) | Self::Imaginary(lit) => write!(f, "number `{}`", lit.text),
            Self::Missing(tag) => write!(f, "missing value `{tag}`"),
            Self::Str { .. } => f.write_str("string literal"),
            Self::Newline => f.write_str("end of line"),
            Self::Eof => f.write_str("end of input"),
            other => write!(f, "`{}`", other.punct().unwrap_or("?")),
        }
    }
}

/// Tokenize `src`, failing on the first lexical error. The result always ends with
/// [`TokenKind::Eof`].
pub fn lex(src: impl AsRef<[u8]>) -> Result<Vec<Token>, ParseError> {
    let (tokens, mut errors) = lex_recovering(src);
    if errors.is_empty() {
        Ok(tokens)
    } else {
        Err(errors.swap_remove(0))
    }
}

/// Tokenize `src`, collecting every lexical error instead of stopping at the first. Bad
/// characters are skipped and an unterminated string runs to the end of its line, so the
/// token stream is always usable for error recovery.
#[must_use]
pub fn lex_recovering(src: impl AsRef<[u8]>) -> (Vec<Token>, Vec<ParseError>) {
    let mut lexer = Lexer {
        bytes: src.as_ref(),
        pos: Position::START,
        depth: 0,
        tokens: Vec::new(),
        errors: Vec::new(),
    };
    lexer.run();
    (lexer.tokens, lexer.errors)
}

#[inline]
const fn is_ascii_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

#[inline]
const fn is_ascii_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Black-box Stata 19.5 Unicode Mata identifier start: ASCII letters, `_`, or Unicode letters
/// (excluding letter-numbers `Nl` such as Roman numerals U+2160..).
#[inline]
fn is_ident_start_char(ch: char) -> bool {
    ch == '_' || (ch.is_alphabetic() && !ch.is_numeric())
}

/// Black-box Stata 19.5 Unicode Mata identifier continuation: ASCII alphanumerics, `_`, or any
/// non-ASCII UTF-8 character.
#[inline]
const fn is_ident_continue_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || !ch.is_ascii()
}

struct Lexer<'src> {
    bytes: &'src [u8],
    pos: Position,
    /// Nesting depth of `(`, `[`, and `[|`; newlines inside are not statement terminators.
    depth: u32,
    tokens: Vec<Token>,
    errors: Vec<ParseError>,
}

impl Lexer<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos.offset).copied()
    }

    fn peek_at(&self, n: usize) -> Option<u8> {
        self.bytes.get(self.pos.offset + n).copied()
    }

    #[inline]
    fn peek_char_at(&self, n: usize) -> Option<char> {
        let rest = self.bytes.get(self.pos.offset + n..)?;
        let &first = rest.first()?;
        if first.is_ascii() {
            return Some(char::from(first));
        }
        let width = utf8_width(rest)?;
        std::str::from_utf8(&rest[..width]).ok()?.chars().next()
    }

    #[inline]
    fn peek_char(&self) -> Option<char> {
        self.peek_char_at(0)
    }

    /// The source bytes from `from` to the current position.
    fn slice(&self, from: usize) -> &[u8] {
        &self.bytes[from..self.pos.offset]
    }

    /// ASCII source text from `from` to the current position (names and numbers).
    fn ascii(&self, from: usize) -> String {
        String::from_utf8_lossy(self.slice(from)).into_owned()
    }

    /// Advance one character (one UTF-8 sequence, or one byte that is not UTF-8), tracking
    /// line and column.
    fn bump(&mut self) {
        let Some(b) = self.peek() else { return };
        let width = utf8_width(&self.bytes[self.pos.offset..]).unwrap_or(1);
        debug_assert!(b >= 0x80 || width == 1);
        self.pos.offset += width;
        if b == b'\n' {
            self.pos.line += 1;
            self.pos.column = 1;
        } else {
            self.pos.column += 1;
        }
    }

    fn bump_n(&mut self, n: usize) {
        for _ in 0..n {
            self.bump();
        }
    }

    fn push(&mut self, kind: TokenKind, start: Position) {
        match kind {
            TokenKind::LParen | TokenKind::LBracket | TokenKind::LSubmatrix => self.depth += 1,
            TokenKind::RParen | TokenKind::RBracket | TokenKind::RSubmatrix => {
                self.depth = self.depth.saturating_sub(1);
            }
            // Braces never occur inside brackets, so an unclosed `(` stops swallowing
            // newlines at the next brace instead of at the end of the file.
            TokenKind::LBrace | TokenKind::RBrace => self.depth = 0,
            _ => {}
        }
        self.tokens.push(Token {
            kind,
            span: Span::new(start, self.pos),
        });
    }

    /// Consume `n` characters and push `kind` for them.
    fn op(&mut self, n: usize, kind: TokenKind) {
        let start = self.pos;
        self.bump_n(n);
        self.push(kind, start);
    }

    fn error(&mut self, message: impl Into<String>, start: Position) {
        self.errors
            .push(ParseError::new(message, Span::new(start, self.pos)));
    }

    /// Whether the previous token ends an operand that `.name` can follow as member access.
    fn after_member_base(&self) -> bool {
        matches!(
            self.tokens.last().map(|t| &t.kind),
            Some(
                TokenKind::Ident(_)
                    | TokenKind::RParen
                    | TokenKind::RBracket
                    | TokenKind::RSubmatrix
            )
        )
    }

    fn run(&mut self) {
        while let Some(b) = self.peek() {
            match b {
                b' ' | b'\t' | b'\r' | 0x0c => self.bump(),
                b'\n' => {
                    let start = self.pos;
                    self.bump();
                    let redundant = self
                        .tokens
                        .last()
                        .is_none_or(|t| t.kind == TokenKind::Newline);
                    if self.depth == 0 && !redundant {
                        self.push(TokenKind::Newline, start);
                    }
                }
                b'/' => self.slash(),
                b'"' => self.plain_string(),
                b'`' => self.backtick(),
                b'0'..=b'9' => self.number(),
                b'.' => self.dot(),
                _ if is_ascii_ident_start(b)
                    || (!b.is_ascii() && self.peek_char().is_some_and(is_ident_start_char)) =>
                {
                    self.ident();
                }
                _ => self.operator(b),
            }
        }
        let end = self.pos;
        self.tokens.push(Token {
            kind: TokenKind::Eof,
            span: Span::point(end),
        });
    }

    fn slash(&mut self) {
        match self.peek_at(1) {
            Some(b'/') => {
                let continuation = self.peek_at(2) == Some(b'/');
                while self.peek().is_some_and(|b| b != b'\n') {
                    self.bump();
                }
                if continuation {
                    // `///` joins the next line: swallow the newline too.
                    self.bump();
                }
            }
            Some(b'*') => self.block_comment(),
            Some(b'=') => self.op(2, TokenKind::SlashAssign),
            _ => self.op(1, TokenKind::Slash),
        }
    }

    fn block_comment(&mut self) {
        let start = self.pos;
        self.bump_n(2);
        let mut depth = 1u32;
        loop {
            match (self.peek(), self.peek_at(1)) {
                (None, _) => {
                    self.error(UNTERMINATED_BLOCK_COMMENT, start);
                    return;
                }
                (Some(b'/'), Some(b'*')) => {
                    depth += 1;
                    self.bump_n(2);
                }
                (Some(b'*'), Some(b'/')) => {
                    self.bump_n(2);
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                _ => self.bump(),
            }
        }
    }

    fn plain_string(&mut self) {
        let start = self.pos;
        self.bump();
        let content_start = self.pos.offset;
        loop {
            match self.peek() {
                Some(b'"') => {
                    let value = MataString::from(self.slice(content_start));
                    self.bump();
                    self.push(
                        TokenKind::Str {
                            value,
                            style: StringStyle::Plain,
                        },
                        start,
                    );
                    return;
                }
                None | Some(b'\n') => {
                    let value = MataString::from(self.slice(content_start));
                    self.error("unterminated string literal", start);
                    self.push(
                        TokenKind::Str {
                            value,
                            style: StringStyle::Plain,
                        },
                        start,
                    );
                    return;
                }
                Some(_) => self.bump(),
            }
        }
    }

    fn backtick(&mut self) {
        let start = self.pos;
        if self.peek_at(1) != Some(b'"') {
            self.bump();
            self.error(
                "unexpected '`' (an unexpanded Stata local macro?); compound strings are written `\"...\"'",
                start,
            );
            return;
        }
        self.bump_n(2);
        let content_start = self.pos.offset;
        let mut depth = 1u32;
        loop {
            match (self.peek(), self.peek_at(1)) {
                (None | Some(b'\n'), _) => {
                    let value = MataString::from(self.slice(content_start));
                    self.error("unterminated compound string literal", start);
                    self.push(
                        TokenKind::Str {
                            value,
                            style: StringStyle::Compound,
                        },
                        start,
                    );
                    return;
                }
                (Some(b'`'), Some(b'"')) => {
                    depth += 1;
                    self.bump_n(2);
                }
                (Some(b'"'), Some(b'\'')) => {
                    depth -= 1;
                    if depth == 0 {
                        let value = MataString::from(self.slice(content_start));
                        self.bump_n(2);
                        self.push(
                            TokenKind::Str {
                                value,
                                style: StringStyle::Compound,
                            },
                            start,
                        );
                        return;
                    }
                    self.bump_n(2);
                }
                _ => self.bump(),
            }
        }
    }

    fn dot(&mut self) {
        let next = self.peek_at(1);
        if next == Some(b'.') {
            self.op(2, TokenKind::DotDot);
        } else if self.after_member_base() && self.peek_char_at(1).is_some_and(is_ident_start_char)
        {
            self.op(1, TokenKind::Dot);
        } else if next.is_some_and(|b| b.is_ascii_digit()) {
            self.number();
        } else if let Some(letter @ b'a'..=b'z') = next
            && !self.peek_char_at(2).is_some_and(is_ident_continue_char)
        {
            let tag =
                MissingTag::parse(&format!(".{}", char::from(letter))).unwrap_or(MissingTag::Dot);
            self.op(2, TokenKind::Missing(tag));
        } else {
            self.op(1, TokenKind::Missing(MissingTag::Dot));
        }
    }

    fn ident(&mut self) {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if is_ascii_ident_continue(b)
                || (!b.is_ascii() && self.peek_char().is_some_and(is_ident_continue_char))
            {
                self.bump();
            } else {
                break;
            }
        }
        let word = self.ascii(start.offset);
        let kind = Keyword::from_word(&word).map_or(TokenKind::Ident(word), TokenKind::Keyword);
        self.push(kind, start);
    }

    /// Length of a Stata hexadecimal literal starting here, if any, excluding an imaginary
    /// `i` suffix.
    ///
    /// Probe-verified grammar: `1.` + one or more hex digits + `x`/`X` + a required sign + one
    /// or more hex digits for the binary exponent (`1.8x+1` is 3, `1.0x+10` is 65536,
    /// `1.fffffffffffffX+3ff` is the largest double), plus zero written `0.0x-3ff`. Any other
    /// leading digit (`8.0x+0`), a missing `.` or fraction (`1x+0`, `1.x+1`), a missing exponent
    /// sign or digits, and a name character after the exponent are all `_rc = 3000` in Stata,
    /// and fall through to decimal lexing here, which then fails to parse.
    fn hex_literal_len(&self) -> Option<usize> {
        let at = |n: usize| self.peek_at(n);
        let lead = at(0)?;
        if !matches!(lead, b'0' | b'1') || at(1) != Some(b'.') {
            return None;
        }
        let mut n = 2;
        while at(n).is_some_and(|b| b.is_ascii_hexdigit()) {
            n += 1;
        }
        if n == 2 || !matches!(at(n), Some(b'x' | b'X')) {
            return None;
        }
        let negative = match at(n + 1) {
            Some(b'+') => false,
            Some(b'-') => true,
            _ => return None,
        };
        n += 2;
        let exponent_start = n;
        while at(n).is_some_and(|b| b.is_ascii_hexdigit()) {
            n += 1;
        }
        if n == exponent_start {
            return None;
        }
        let suffix_ok = match at(n) {
            // `1.0x+1i` is an imaginary literal.
            Some(b'i') => !self.peek_char_at(n + 1).is_some_and(is_ident_continue_char),
            Some(_) => !self.peek_char_at(n).is_some_and(is_ident_continue_char),
            None => true,
        };
        if !suffix_ok {
            return None;
        }
        if lead == b'0' {
            // Only zero itself, `0.0x-3ff` (any number of zeros): subnormal spellings such as
            // `0.8x-3ff` and other exponents such as `0.0x+0` are errors (probe).
            let mantissa = &self.bytes[self.pos.offset + 2..self.pos.offset + exponent_start - 2];
            let exponent = &self.bytes[self.pos.offset + exponent_start..self.pos.offset + n];
            if !negative
                || !exponent.eq_ignore_ascii_case(b"3ff")
                || mantissa.iter().any(|&b| b != b'0')
            {
                return None;
            }
        }
        Some(n)
    }

    fn number(&mut self) {
        let start = self.pos;
        if self.peek().is_some_and(|b| b.is_ascii_digit())
            && let Some(len) = self.hex_literal_len()
        {
            self.bump_n(len);
            let mut text = self.ascii(start.offset);
            let value = parse_hex_literal(&text);
            if self.peek() == Some(b'i') {
                self.bump();
                text.push('i');
                self.push(TokenKind::Imaginary(NumberLit { text, value }), start);
            } else {
                self.push(TokenKind::Real(NumberLit { text, value }), start);
            }
            return;
        }
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.bump();
        }
        // `1..3` is `1`, `..`, `3`: never take the first dot of `..`.
        if self.peek() == Some(b'.') && self.peek_at(1) != Some(b'.') {
            self.bump();
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.bump();
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let exponent_digits = match self.peek_at(1) {
                Some(b'+' | b'-') => self.peek_at(2).is_some_and(|b| b.is_ascii_digit()),
                Some(b) => b.is_ascii_digit(),
                None => false,
            };
            if exponent_digits {
                self.bump_n(2);
                while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                    self.bump();
                }
            }
        }
        let text = self.ascii(start.offset);
        let value = text.parse::<f64>().unwrap_or(f64::NAN);
        if self.peek() == Some(b'i') && !self.peek_char_at(1).is_some_and(is_ident_continue_char) {
            self.bump();
            let mut text = text;
            text.push('i');
            self.push(TokenKind::Imaginary(NumberLit { text, value }), start);
        } else {
            self.push(TokenKind::Real(NumberLit { text, value }), start);
        }
    }

    fn operator(&mut self, b: u8) {
        let next = self.peek_at(1);
        let next2 = self.peek_at(2);
        match b {
            b'(' => self.op(1, TokenKind::LParen),
            b')' => self.op(1, TokenKind::RParen),
            b'[' if next == Some(b'|') => self.op(2, TokenKind::LSubmatrix),
            b'[' => self.op(1, TokenKind::LBracket),
            b']' => self.op(1, TokenKind::RBracket),
            b'{' => self.op(1, TokenKind::LBrace),
            b'}' => self.op(1, TokenKind::RBrace),
            b',' => self.op(1, TokenKind::Comma),
            b';' => self.op(1, TokenKind::Semicolon),
            b'\\' => self.op(1, TokenKind::Backslash),
            b'?' => self.op(1, TokenKind::Question),
            b'\'' => self.op(1, TokenKind::Quote),
            b'^' => self.op(1, TokenKind::Caret),
            b'#' => self.op(1, TokenKind::Hash),
            b'+' => match next {
                Some(b'+') => self.op(2, TokenKind::PlusPlus),
                Some(b'=') => self.op(2, TokenKind::PlusAssign),
                _ => self.op(1, TokenKind::Plus),
            },
            b'-' => match next {
                Some(b'-') => self.op(2, TokenKind::MinusMinus),
                Some(b'=') => self.op(2, TokenKind::MinusAssign),
                Some(b'>') => self.op(2, TokenKind::Arrow),
                _ => self.op(1, TokenKind::Minus),
            },
            b'*' if next == Some(b'=') => self.op(2, TokenKind::StarAssign),
            b'*' => self.op(1, TokenKind::Star),
            b'!' if next == Some(b'=') => self.op(2, TokenKind::NotEq),
            b'!' => self.op(1, TokenKind::Bang),
            b'~' if next == Some(b'=') => self.op(2, TokenKind::NotEq),
            b'=' if next == Some(b'=') => self.op(2, TokenKind::EqEq),
            b'=' => self.op(1, TokenKind::Assign),
            b'<' if next == Some(b'=') => self.op(2, TokenKind::Le),
            b'<' => self.op(1, TokenKind::Lt),
            b'>' if next == Some(b'=') => self.op(2, TokenKind::Ge),
            b'>' => self.op(1, TokenKind::Gt),
            b'&' if next == Some(b'&') => self.op(2, TokenKind::AmpAmp),
            b'&' => self.op(1, TokenKind::Amp),
            b'|' => match next {
                Some(b']') => self.op(2, TokenKind::RSubmatrix),
                Some(b'|') => self.op(2, TokenKind::PipePipe),
                _ => self.op(1, TokenKind::Pipe),
            },
            b':' => match (next, next2) {
                (Some(b':'), _) => self.op(2, TokenKind::ColonColon),
                (Some(b'+'), _) => self.op(2, TokenKind::ColonPlus),
                (Some(b'-'), _) => self.op(2, TokenKind::ColonMinus),
                (Some(b'*'), _) => self.op(2, TokenKind::ColonStar),
                (Some(b'/'), _) => self.op(2, TokenKind::ColonSlash),
                (Some(b'^'), _) => self.op(2, TokenKind::ColonCaret),
                (Some(b'='), Some(b'=')) => self.op(3, TokenKind::ColonEqEq),
                (Some(b'!' | b'~'), Some(b'=')) => self.op(3, TokenKind::ColonNotEq),
                (Some(b'<'), Some(b'=')) => self.op(3, TokenKind::ColonLe),
                (Some(b'<'), _) => self.op(2, TokenKind::ColonLt),
                (Some(b'>'), Some(b'=')) => self.op(3, TokenKind::ColonGe),
                (Some(b'>'), _) => self.op(2, TokenKind::ColonGt),
                (Some(b'&'), _) => self.op(2, TokenKind::ColonAmp),
                (Some(b'|'), _) => self.op(2, TokenKind::ColonPipe),
                _ => self.op(1, TokenKind::Colon),
            },
            _ => {
                let start = self.pos;
                let rest = &self.bytes[start.offset..];
                let ch = utf8_width(rest)
                    .and_then(|w| std::str::from_utf8(&rest[..w]).ok())
                    .and_then(|t| t.chars().next())
                    .unwrap_or(char::REPLACEMENT_CHARACTER);
                self.bump();
                let hint = match ch {
                    '$' => " (an unexpanded Stata global macro?)",
                    '~' => " (Mata's \"not\" operator is `!`)",
                    _ => "",
                };
                self.error(format!("unexpected character `{ch}`{hint}"), start);
            }
        }
    }
}

/// Value of a Stata hexadecimal literal `1.hhhx±eee` (see [`Lexer::hex_literal_len`]): the
/// mantissa and the binary exponent are both hexadecimal. The only `0.` form is zero.
/// Width of the UTF-8 sequence at the start of `bytes`, or `None` when it does not start with
/// one (a stray or truncated byte).
fn utf8_width(bytes: &[u8]) -> Option<usize> {
    let width = match *bytes.first()? {
        0x00..=0x7F => return Some(1),
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return None,
    };
    std::str::from_utf8(bytes.get(..width)?).ok().map(|_| width)
}

fn parse_hex_literal(text: &str) -> f64 {
    let (mantissa, exponent) = text.split_once(['x', 'X']).unwrap_or((text, "+0"));
    let (int_part, frac_part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let mut value = 0.0f64;
    for digit in int_part.chars().chain(frac_part.chars()) {
        value = value * 16.0 + f64::from(digit.to_digit(16).unwrap_or(0));
    }
    let (negative, digits) = match exponent.as_bytes().first() {
        Some(b'-') => (true, &exponent[1..]),
        Some(b'+') => (false, &exponent[1..]),
        _ => (false, exponent),
    };
    // Saturate absurdly long exponents; the result is 0 or infinity either way.
    let magnitude = i64::from_str_radix(digits, 16).unwrap_or(1 << 40);
    let exp = if negative { -magnitude } else { magnitude };
    let frac_len = i64::try_from(frac_part.len()).unwrap_or(1 << 40);
    scale_by_power_of_two(value, exp.saturating_sub(frac_len.saturating_mul(4)))
}

/// `value * 2^exp` without overflowing the intermediate power.
fn scale_by_power_of_two(mut value: f64, mut exp: i64) -> f64 {
    while exp > 1000 {
        value *= 2f64.powi(1000);
        exp -= 1000;
    }
    while exp < -1000 {
        value *= 2f64.powi(-1000);
        exp += 1000;
    }
    // `exp` now fits in i32.
    value * 2f64.powi(i32::try_from(exp).unwrap_or(0))
}
