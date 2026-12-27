//! Mata abstract syntax tree.
//!
//! [`crate::parser`] builds these trees from [`crate::lexer`] tokens. Every
//! node carries a [`Span`] (byte offsets plus 1-based line and column of both ends), and
//! malformed source is reported as a span-annotated [`ParseError`] that converts into
//! [`crate::MataError::Syntax`] (`_rc = 3000`).
//!
//! # Shape of a program
//!
//! A [`Program`] is the body of a `mata:` block (or a `.mata` source file): a list of
//! [`Item`]s, each one of
//!
//! - a [`FunctionDef`] (`real matrix f(real matrix X, | real scalar k) { ... }`, including
//!   class methods `void Name::method()`),
//! - a [`StructDef`] or [`ClassDef`],
//! - a [`Directive`] (`mata set matastrict on`, `mata clear`, `mata drop f()`, ...),
//! - a top-level [`Stmt`] (interactive statements: `x = 1`, `if (...) ...`, loops, blocks).
//!
//! Variable declarations, `pragma`, `goto`/labels, and `return` exist only inside function
//! bodies, and `break`/`continue` only inside loops; StataNow 19.5 rejects them elsewhere with
//! `_rc = 3000`, and so does the parser.
//!
//! # Assignment targets
//!
//! Assignment and `++`/`--` targets are [`Lvalue`]s, a separate type from [`Expr`], so the
//! evaluator dispatches on the target shape directly: `V = X` ([`LvalueKind::Var`], a slot
//! rebind), `V[., .] = X` ([`LvalueKind::Index`], an in-place write that reaches a dataset view),
//! `V[|r1, c1 \ r2, c2|] = X` ([`LvalueKind::Submatrix`]), `s.f = X` ([`LvalueKind::Field`]),
//! `p->f = X` ([`LvalueKind::Arrow`]), and `*p = X` / `(*p) = X` ([`LvalueKind::Deref`]).
//! Parentheses are not kept in the tree, so `(x) = 3` is the same as `x = 3`.
//!
//! # Operator precedence
//!
//! Mata gives almost every operator its own precedence level, and each colon (elementwise)
//! operator sits just below its plain counterpart. The table below (tightest first) was
//! established by black-box differential probes against StataNow/SE 19.5: pairwise
//! `a op1 b op2 c` probes for every ordered operator pair, float-rounding probes for the
//! mathematically associative pairs, and conformability-error probes for the shape-only ones.
//! [`BinaryOp::binding_power`] encodes it.
//!
//! | Level (tightest first) | Operators | Notes |
//! |---|---|---|
//! | postfix | `x[i, j]`, `x[\|r \ c\|]`, `f(args)`, `s.f`, `p->f`, `x++`, `x--` | postfix `++`/`--` only follow a bare variable name |
//! | prefix | `*p`, `&x`, `&f()`, `++x`, `--x` | `*p[1]` is `*(p[1])` |
//! | transpose | `x'` | `*p'` is `(*p)'`; `X'X` and `X'(...)` multiply |
//! | not | `!x` | `!2^0` is `(!2)^0` |
//! | power | `^` | left-associative: `2^3^2` is 64; `2^-1^2` is `(2^-1)^2` |
//! | | `:^` | left-associative |
//! | negation | `-x` | `-2^2` is `-(2^2)`; unary `+` does not exist |
//! | multiplicative | `/` > `:/` > `#` > `*` > `:*` | each its own level |
//! | additive | `-` > `:-` > `+` > `:+` | each its own level |
//! | relational | `!=` (`~=`) > `:!=` > `>` > `:>` > `<` > `:<` > `<=` > `:<=` > `>=` > `:>=` > `==` > `:==` | each its own level |
//! | logical | `&` (`&&`) > `:&` > `\|` (`\|\|`) > `:\|` | |
//! | ranges and joins | `..` > `,` > `::` > `\` | `1..3, 4..6` and `1::3 \ 4::6` |
//! | conditional | `c ? a : b` | right-associative in `b`; `a` may not hold a bare `?:` or `=` |
//! | assignment | `=` | right-associative; `a = b = 1` assigns both |
//!
//! All binary operators are left-associative. Inside call arguments and `[i, j]` subscripts
//! the comma separates arguments instead of joining columns, so `f((1, 2))` passes a row
//! vector, while `f(1 \ 2, 3)` passes a column vector and a scalar.

use std::fmt::{self, Write as _};

use crate::error::MataError;
pub use crate::value::MissingTag;

// ---------------------------------------------------------------------------------------------
// Source locations and diagnostics
// ---------------------------------------------------------------------------------------------

/// A location in Mata source: byte offset plus 1-based line and column.
///
/// Columns count Unicode scalar values, so they match what an editor shows for UTF-8 source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    pub offset: usize,
    pub line: u32,
    pub column: u32,
}

impl Position {
    /// The first character of the source.
    pub const START: Self = Self {
        offset: 0,
        line: 1,
        column: 1,
    };
}

impl Default for Position {
    fn default() -> Self {
        Self::START
    }
}

/// A half-open source range `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub start: Position,
    pub end: Position,
}

impl Span {
    #[must_use]
    pub const fn new(start: Position, end: Position) -> Self {
        Self { start, end }
    }

    /// An empty span at `pos`.
    #[must_use]
    pub const fn point(pos: Position) -> Self {
        Self {
            start: pos,
            end: pos,
        }
    }

    /// The smallest span covering both `self` and `other`.
    #[must_use]
    pub fn to(self, other: Self) -> Self {
        Self {
            start: if other.start.offset < self.start.offset {
                other.start
            } else {
                self.start
            },
            end: if other.end.offset > self.end.offset {
                other.end
            } else {
                self.end
            },
        }
    }

    /// Length in bytes.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.end.offset.saturating_sub(self.start.offset)
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The source text this span covers (empty if `src` is not the text it was built from).
    #[must_use]
    pub fn text<'src>(&self, src: &'src str) -> &'src str {
        src.get(self.start.offset..self.end.offset).unwrap_or("")
    }
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.start.line, self.start.column)
    }
}

/// A malformed-source diagnostic from the lexer or parser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

impl ParseError {
    #[must_use]
    pub fn new(message: impl Into<String>, span: Span) -> Self {
        Self {
            message: message.into(),
            span,
        }
    }

    /// 1-based line of the offending source.
    #[must_use]
    pub const fn line(&self) -> u32 {
        self.span.start.line
    }

    /// 1-based column of the offending source.
    #[must_use]
    pub const fn column(&self) -> u32 {
        self.span.start.column
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "line {}, column {}: {}",
            self.span.start.line, self.span.start.column, self.message
        )
    }
}

impl std::error::Error for ParseError {}

impl From<ParseError> for MataError {
    fn from(err: ParseError) -> Self {
        Self::Syntax(err.to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// Names and literals
// ---------------------------------------------------------------------------------------------

/// An identifier with its source span.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

impl Ident {
    #[must_use]
    pub fn new(name: impl Into<String>, span: Span) -> Self {
        Self {
            name: name.into(),
            span,
        }
    }
}

impl fmt::Display for Ident {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

/// A numeric literal: its source spelling and its value.
///
/// Decimal (`42`, `3.14`, `.5`, `1.`, `1e-5`, `2E2`) and Stata hexadecimal (`1.8x+1` is 3,
/// `1.fx+0` is 1.9375, `1.0x+10` is 65536: hex mantissa, hex binary exponent, required sign)
/// spellings are supported. For an
/// imaginary literal (`2i`, `2.5i`, `1e3i`) `text` includes the trailing `i` and `value` is
/// the imaginary part.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberLit {
    pub text: String,
    pub value: f64,
}

/// How a string literal was quoted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StringStyle {
    /// `"..."`. Mata strings have no escape sequences: `"a\nb"` has four characters.
    Plain,
    /// Stata compound quotes `` `"..."' ``, which nest and may contain `"`.
    Compound,
}

// ---------------------------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------------------------

/// A Mata expression.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
    /// True when this expression was directly enclosed in parentheses in source (`(e)`).
    pub parenthesized: bool,
}

impl Expr {
    #[must_use]
    pub const fn new(kind: ExprKind, span: Span) -> Self {
        Self {
            kind,
            span,
            parenthesized: false,
        }
    }

    /// A compact, fully parenthesized S-expression rendering of the tree, for tests and
    /// debugging: `1 + 2 * 3` is `(+ 1 (* 2 3))`.
    #[must_use]
    pub fn to_sexpr(&self) -> String {
        let mut out = String::new();
        sexpr_expr(&mut out, self);
        out
    }

    /// True for the literal `.` (system missing), which as a subscript selects every row or
    /// column (`A[., j]`).
    #[must_use]
    pub const fn is_missing_dot(&self) -> bool {
        matches!(self.kind, ExprKind::Missing(MissingTag::Dot))
    }
}

/// Expression variants.
#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    /// Real literal.
    Real(NumberLit),
    /// Pure-imaginary literal such as `2i`.
    Imaginary(NumberLit),
    /// Missing literal `.`, `.a`, ..., `.z`.
    Missing(MissingTag),
    /// String literal (raw contents, no escape processing).
    /// A string literal's exact bytes.
    String {
        value: crate::value::MataString,
        style: StringStyle,
    },
    /// The `NULL` pointer.
    Null,
    /// A variable (or, as a call's callee, a function) name.
    Ident(String),
    /// `&f()`: a pointer to function `f`, never a call.
    FuncAddr(Ident),
    /// A prefix or postfix operator other than `++`/`--`.
    Unary { op: UnaryOp, operand: Box<Expr> },
    /// `++x`, `--x`, `x++`, `x--`.
    IncDec { op: IncDecOp, target: Box<Lvalue> },
    /// A binary operator, including the joins `,` and `\` and the ranges `..` and `::`.
    Binary {
        op: BinaryOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// `cond ? then_expr : else_expr`.
    Ternary {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
    },
    /// Assignment; it is an expression in Mata (`a = b = 1`, `if ((x = f()) != .)`).
    Assign {
        op: AssignOp,
        target: Box<Lvalue>,
        value: Box<Expr>,
    },
    /// A call. `callee` is an [`ExprKind::Ident`] for `f(x)`, an [`ExprKind::Member`] for a
    /// method call `s.f(x)` / `p->f(x)`, or any other expression for an indirect call through
    /// a function pointer, as in `(*fp)(x)`.
    Call { callee: Box<Expr>, args: Vec<Expr> },
    /// `A[i]` or `A[i, j]`.
    Index {
        base: Box<Expr>,
        subscript: Subscript,
    },
    /// Range subscript `A[|r1, c1 \ r2, c2|]` (or `A[|i \ j|]` on a vector). `range` is the
    /// whole expression between the bars, usually a 2x2 matrix of corners.
    Submatrix { base: Box<Expr>, range: Box<Expr> },
    /// `s.field` (`arrow == false`) or `p->field` (`arrow == true`).
    Member {
        base: Box<Expr>,
        field: Ident,
        arrow: bool,
    },
}

/// `A[i]` (one index) or `A[i, j]` (row and column). A literal `.` index selects everything
/// along that dimension (see [`Expr::is_missing_dot`]); an omitted index (`A[i,]`, `A[,j]`,
/// `A[,]`) means the same and is stored as `.`.
#[derive(Debug, Clone, PartialEq)]
pub enum Subscript {
    Single(Box<Expr>),
    Pair(Box<Expr>, Box<Expr>),
}

/// Unary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    /// `-x`
    Neg,
    /// `!x`
    Not,
    /// `*p`
    Deref,
    /// `&x`
    AddrOf,
    /// Postfix `x'` (conjugate transpose).
    Transpose,
    /// `+x`: only produced with [`ParseOptions::extended`](crate::parser::ParseOptions);
    /// StataNow 19.5 rejects unary plus (`_rc = 3000`).
    Plus,
    /// `(void) x`: evaluate `x` and discard its value.
    Void,
}

impl UnaryOp {
    /// Source spelling.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Neg => "-",
            Self::Not => "!",
            Self::Deref => "*",
            Self::AddrOf => "&",
            Self::Transpose => "'",
            Self::Plus => "+",
            Self::Void => "(void) ",
        }
    }

    const fn sexpr_name(self) -> &'static str {
        match self {
            Self::Neg => "neg",
            Self::Not => "not",
            Self::Deref => "deref",
            Self::AddrOf => "addr",
            Self::Transpose => "transpose",
            Self::Plus => "plus",
            Self::Void => "void",
        }
    }
}

/// Increment and decrement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IncDecOp {
    PreIncrement,
    PreDecrement,
    PostIncrement,
    PostDecrement,
}

impl IncDecOp {
    #[must_use]
    pub const fn is_prefix(self) -> bool {
        matches!(self, Self::PreIncrement | Self::PreDecrement)
    }

    #[must_use]
    pub const fn is_increment(self) -> bool {
        matches!(self, Self::PreIncrement | Self::PostIncrement)
    }

    /// Source spelling: `++` or `--`.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        if self.is_increment() { "++" } else { "--" }
    }
}

/// Binary operators, including joins and ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    /// `^`
    Pow,
    /// `:^`
    ColonPow,
    /// `/`
    Div,
    /// `:/`
    ColonDiv,
    /// `#` (Kronecker product)
    Kron,
    /// `*`, also the implicit product in `X'X` and `X'(...)`
    Mul,
    /// `:*`
    ColonMul,
    /// `-`
    Sub,
    /// `:-`
    ColonSub,
    /// `+`
    Add,
    /// `:+`
    ColonAdd,
    /// `!=` (also spelled `~=`)
    Ne,
    /// `:!=`
    ColonNe,
    /// `>`
    Gt,
    /// `:>`
    ColonGt,
    /// `<`
    Lt,
    /// `:<`
    ColonLt,
    /// `<=`
    Le,
    /// `:<=`
    ColonLe,
    /// `>=`
    Ge,
    /// `:>=`
    ColonGe,
    /// `==`
    Eq,
    /// `:==`
    ColonEq,
    /// `&` (also spelled `&&`)
    And,
    /// `:&`
    ColonAnd,
    /// `|` (also spelled `||`)
    Or,
    /// `:|`
    ColonOr,
    /// `a..b`, a row vector from `a` to `b`
    RowRange,
    /// `,` column join
    ColJoin,
    /// `a::b`, a column vector from `a` to `b`
    ColRange,
    /// `\` row join
    RowJoin,
}

impl BinaryOp {
    /// Every binary operator, tightest first.
    pub const ALL: [Self; 31] = [
        Self::Pow,
        Self::ColonPow,
        Self::Div,
        Self::ColonDiv,
        Self::Kron,
        Self::Mul,
        Self::ColonMul,
        Self::Sub,
        Self::ColonSub,
        Self::Add,
        Self::ColonAdd,
        Self::Ne,
        Self::ColonNe,
        Self::Gt,
        Self::ColonGt,
        Self::Lt,
        Self::ColonLt,
        Self::Le,
        Self::ColonLe,
        Self::Ge,
        Self::ColonGe,
        Self::Eq,
        Self::ColonEq,
        Self::And,
        Self::ColonAnd,
        Self::Or,
        Self::ColonOr,
        Self::RowRange,
        Self::ColJoin,
        Self::ColRange,
        Self::RowJoin,
    ];

    /// Canonical source spelling.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Pow => "^",
            Self::ColonPow => ":^",
            Self::Div => "/",
            Self::ColonDiv => ":/",
            Self::Kron => "#",
            Self::Mul => "*",
            Self::ColonMul => ":*",
            Self::Sub => "-",
            Self::ColonSub => ":-",
            Self::Add => "+",
            Self::ColonAdd => ":+",
            Self::Ne => "!=",
            Self::ColonNe => ":!=",
            Self::Gt => ">",
            Self::ColonGt => ":>",
            Self::Lt => "<",
            Self::ColonLt => ":<",
            Self::Le => "<=",
            Self::ColonLe => ":<=",
            Self::Ge => ">=",
            Self::ColonGe => ":>=",
            Self::Eq => "==",
            Self::ColonEq => ":==",
            Self::And => "&",
            Self::ColonAnd => ":&",
            Self::Or => "|",
            Self::ColonOr => ":|",
            Self::RowRange => "..",
            Self::ColJoin => ",",
            Self::ColRange => "::",
            Self::RowJoin => "\\",
        }
    }

    /// Binding power: higher binds tighter. All binary operators are left-associative.
    ///
    /// The values are spaced by two between [`ASSIGN_BINDING_POWER`] and
    /// [`PREFIX_BINDING_POWER`]; see the module documentation for the table.
    #[must_use]
    pub const fn binding_power(self) -> u8 {
        match self {
            Self::RowJoin => 6,
            Self::ColRange => 8,
            Self::ColJoin => 10,
            Self::RowRange => 12,
            Self::ColonOr => 14,
            Self::Or => 16,
            Self::ColonAnd => 18,
            Self::And => 20,
            Self::ColonEq => 22,
            Self::Eq => 24,
            Self::ColonGe => 26,
            Self::Ge => 28,
            Self::ColonLe => 30,
            Self::Le => 32,
            Self::ColonLt => 34,
            Self::Lt => 36,
            Self::ColonGt => 38,
            Self::Gt => 40,
            Self::ColonNe => 42,
            Self::Ne => 44,
            Self::ColonAdd => 46,
            Self::Add => 48,
            Self::ColonSub => 50,
            Self::Sub => 52,
            Self::ColonMul => 54,
            Self::Mul => 56,
            Self::Kron => 58,
            Self::ColonDiv => 60,
            Self::Div => 62,
            Self::ColonPow => 66,
            Self::Pow => 68,
        }
    }

    /// True for the elementwise colon operators (`:+`, `:==`, `:&`, ...).
    #[must_use]
    pub const fn is_colon(self) -> bool {
        matches!(
            self,
            Self::ColonPow
                | Self::ColonDiv
                | Self::ColonMul
                | Self::ColonSub
                | Self::ColonAdd
                | Self::ColonNe
                | Self::ColonGt
                | Self::ColonLt
                | Self::ColonLe
                | Self::ColonGe
                | Self::ColonEq
                | Self::ColonAnd
                | Self::ColonOr
        )
    }
}

/// Binding power of `=` (right-associative, loosest).
pub const ASSIGN_BINDING_POWER: u8 = 2;
/// Binding power of `?:` (right-associative in its else branch).
pub const TERNARY_BINDING_POWER: u8 = 4;
/// Binding power of prefix `-`.
pub const NEG_BINDING_POWER: u8 = 64;
/// Binding power of prefix `!`.
pub const NOT_BINDING_POWER: u8 = 70;
/// Binding power of postfix `'`.
pub const TRANSPOSE_BINDING_POWER: u8 = 72;
/// Binding power of prefix `*`, `&`, `++`, and `--`.
pub const PREFIX_BINDING_POWER: u8 = 74;

/// Assignment operators. Only [`AssignOp::Assign`] is Mata: StataNow 19.5 rejects `+=`,
/// `-=`, `*=`, and `/=` with `_rc = 3000`, so the parser produces the compound forms only
/// under [`ParseOptions::extended`](crate::parser::ParseOptions::extended).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AssignOp {
    Assign,
    AddAssign,
    SubAssign,
    MulAssign,
    DivAssign,
}

impl AssignOp {
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Assign => "=",
            Self::AddAssign => "+=",
            Self::SubAssign => "-=",
            Self::MulAssign => "*=",
            Self::DivAssign => "/=",
        }
    }

    /// The arithmetic operator a compound assignment applies (`x += y` is `x = x + y`).
    #[must_use]
    pub const fn binary_op(self) -> Option<BinaryOp> {
        match self {
            Self::Assign => None,
            Self::AddAssign => Some(BinaryOp::Add),
            Self::SubAssign => Some(BinaryOp::Sub),
            Self::MulAssign => Some(BinaryOp::Mul),
            Self::DivAssign => Some(BinaryOp::Div),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Assignment targets
// ---------------------------------------------------------------------------------------------

/// The target of an assignment or of `++`/`--`.
#[derive(Debug, Clone, PartialEq)]
pub struct Lvalue {
    pub kind: LvalueKind,
    pub span: Span,
    /// True when this target node was directly enclosed in parentheses in source (`(lv)`).
    pub parenthesized: bool,
}

impl Lvalue {
    /// S-expression rendering (see [`Expr::to_sexpr`]).
    #[must_use]
    pub fn to_sexpr(&self) -> String {
        let mut out = String::new();
        sexpr_lvalue(&mut out, self);
        out
    }
}

/// Assignment-target shapes.
#[derive(Debug, Clone, PartialEq)]
pub enum LvalueKind {
    /// `x = ...`: rebinds the variable's slot.
    Var(String),
    /// `x[i] = ...`, `x[i, j] = ...`, `x[., .] = ...`: writes elements in place.
    Index {
        base: Box<Lvalue>,
        subscript: Subscript,
    },
    /// `x[|r1, c1 \ r2, c2|] = ...`.
    Submatrix { base: Box<Lvalue>, range: Box<Expr> },
    /// `s.f = ...`.
    Field { base: Box<Lvalue>, field: Ident },
    /// `p->f = ...` where `pointer` is any pointer-valued expression.
    Arrow { pointer: Box<Expr>, field: Ident },
    /// `*p = ...` (also written `(*p) = ...`).
    Deref(Box<Expr>),
    /// A parenthesized assignment used as the base of a member or subscript target:
    /// `(s = smatrix()).M = X` performs `s = smatrix()` and then targets `s.M`.
    Expr(Box<Expr>),
}

// ---------------------------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------------------------

/// A declared type: element type and organization, either of which may be omitted
/// (`real`, `matrix`, `real matrix`, `pointer(real matrix function) scalar`).
#[derive(Debug, Clone, PartialEq)]
pub struct TypeSpec {
    pub eltype: Option<ElType>,
    pub orgtype: Option<OrgType>,
    pub span: Span,
}

/// Element types.
#[derive(Debug, Clone, PartialEq)]
pub enum ElType {
    Transmorphic,
    Numeric,
    Real,
    Complex,
    String,
    /// Function return type only.
    Void,
    /// `pointer` or `pointer(target)`.
    Pointer(Option<Box<PointerTarget>>),
    /// `struct name`.
    Struct(Ident),
    /// `class name`.
    Class(Ident),
}

/// What a `pointer(...)` points at: `pointer(real matrix)`, `pointer(struct s scalar)`,
/// `pointer(function)`, `pointer(real scalar function)`.
#[derive(Debug, Clone, PartialEq)]
pub struct PointerTarget {
    pub ty: Option<TypeSpec>,
    /// True for a function pointer (`pointer(... function)`).
    pub function: bool,
    pub span: Span,
}

/// Organizations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrgType {
    Scalar,
    Vector,
    RowVector,
    ColVector,
    Matrix,
}

impl OrgType {
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Scalar => "scalar",
            Self::Vector => "vector",
            Self::RowVector => "rowvector",
            Self::ColVector => "colvector",
            Self::Matrix => "matrix",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Statements
// ---------------------------------------------------------------------------------------------

/// `{ stmt* }`.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

/// A statement.
#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

/// Statement variants.
#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    /// An expression statement. At the top level a non-assignment expression displays its
    /// value.
    Expr(Expr),
    /// A local (or `external`) variable declaration inside a function body.
    Decl(VarDecl),
    Block(Block),
    /// `if (cond) stmt [else stmt]`; `else` binds to the nearest `if`. An `else if` chain
    /// nests through `else_branch` and may be hundreds of arms long (the parser reads it
    /// iteratively, outside [`MAX_NESTING`](crate::parser::MAX_NESTING)), so consumers should
    /// walk such chains in a loop rather than by recursion, as the printer does.
    If {
        cond: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
    },
    /// `for (init; cond; step) body`. `init` and `step` are optional; `cond` is required by
    /// Mata (`None` only under [`ParseOptions::extended`](crate::parser::ParseOptions)).
    /// Mata has no comma operator: `for (i = 1, j = 2; ...)` is a syntax error.
    For {
        init: Option<Box<Expr>>,
        cond: Option<Box<Expr>>,
        step: Option<Box<Expr>>,
        body: Box<Stmt>,
    },
    While {
        cond: Expr,
        body: Box<Stmt>,
    },
    /// `do body while (cond)`.
    DoWhile {
        body: Box<Stmt>,
        cond: Expr,
    },
    Break,
    Continue,
    /// `return` or `return(expr)`; Mata requires the parentheses around a returned value.
    Return(Option<Expr>),
    Goto(Ident),
    /// `name:`, a `goto` target; the statement that follows it is a separate [`Stmt`].
    Label(Ident),
    /// `pragma unused name` / `pragma unset name`.
    Pragma {
        kind: PragmaKind,
        name: Ident,
    },
    /// `version #`.
    Version(Option<NumberLit>),
    /// A lone `;` used as a statement body (`for (...) ;`).
    Empty,
}

/// A variable declaration: `[external] type name[, name ...]`.
#[derive(Debug, Clone, PartialEq)]
pub struct VarDecl {
    pub external: bool,
    /// `None` only for a bare `external name` declaration.
    pub ty: Option<TypeSpec>,
    pub names: Vec<Ident>,
    pub span: Span,
}

/// `pragma` kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PragmaKind {
    Unused,
    Unset,
}

impl PragmaKind {
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Unused => "unused",
            Self::Unset => "unset",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Top-level items
// ---------------------------------------------------------------------------------------------

/// A parsed `mata` block or `.mata` file.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub items: Vec<Item>,
    pub span: Span,
}

impl Program {
    /// Function definitions, in source order.
    pub fn functions(&self) -> impl Iterator<Item = &FunctionDef> {
        self.items.iter().filter_map(|item| match &item.kind {
            ItemKind::Function(def) => Some(def.as_ref()),
            _ => None,
        })
    }
}

/// A top-level item.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub kind: ItemKind,
    pub span: Span,
}

/// Top-level item variants.
#[derive(Debug, Clone, PartialEq)]
pub enum ItemKind {
    Function(Box<FunctionDef>),
    Struct(StructDef),
    Class(ClassDef),
    Directive(Directive),
    Stmt(Stmt),
}

/// A function (or class method) definition.
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionDef {
    /// Declared return type; `None` for `function f(...)`, which returns `transmorphic`.
    pub return_type: Option<TypeSpec>,
    /// Whether the `function` keyword was written.
    pub function_keyword: bool,
    /// `Some(class)` for a method definition `type class::name(...)`.
    pub class: Option<Ident>,
    pub name: Ident,
    pub params: Vec<Param>,
    /// The body. Mata also accepts a single unbraced statement as the body
    /// (`real scalar f(x) return(x + 1)`); it is stored as a one-statement block.
    pub body: Block,
    pub span: Span,
}

impl FunctionDef {
    /// Number of required (non-optional) parameters.
    #[must_use]
    pub fn required_params(&self) -> usize {
        self.params.iter().filter(|p| !p.optional).count()
    }
}

/// A function parameter. Parameters after `|` are optional.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub ty: Option<TypeSpec>,
    pub name: Ident,
    pub optional: bool,
    pub span: Span,
}

/// `struct name { ... }`. Members are newline-separated declarations; structs cannot
/// `extends`.
#[derive(Debug, Clone, PartialEq)]
pub struct StructDef {
    pub name: Ident,
    pub fields: Vec<FieldDecl>,
    pub span: Span,
}

/// A struct member declaration: `type name[, name ...]`.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldDecl {
    pub ty: TypeSpec,
    pub names: Vec<Ident>,
    pub span: Span,
}

/// `class name [extends parent] { ... }`.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassDef {
    pub name: Ident,
    pub extends: Option<Ident>,
    pub members: Vec<ClassMember>,
    pub span: Span,
}

/// A class member declaration (variables or method prototypes).
#[derive(Debug, Clone, PartialEq)]
pub struct ClassMember {
    /// The access section the member sits in (`public:`, ...), if any label preceded it.
    pub access: Option<Access>,
    pub modifiers: Vec<MemberModifier>,
    pub ty: TypeSpec,
    pub declarators: Vec<MemberDeclarator>,
    pub span: Span,
}

/// Access sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Access {
    Public,
    Protected,
    Private,
}

impl Access {
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Protected => "protected",
            Self::Private => "private",
        }
    }
}

/// Per-member modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemberModifier {
    Public,
    Protected,
    Private,
    Static,
    Virtual,
    Final,
}

impl MemberModifier {
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Protected => "protected",
            Self::Private => "private",
            Self::Static => "static",
            Self::Virtual => "virtual",
            Self::Final => "final",
        }
    }
}

/// One declared member name: a variable, or a method prototype when `params` is `Some`.
#[derive(Debug, Clone, PartialEq)]
pub struct MemberDeclarator {
    pub name: Ident,
    pub params: Option<Vec<Param>>,
    pub span: Span,
}

/// A `mata ...` command inside Mata source (`mata set matastrict on`, `mata clear`,
/// `mata drop f()`, `mata describe`, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directive {
    /// The first word after `mata` (`set`, `clear`, `drop`, ...).
    pub command: String,
    /// Everything after `mata `, verbatim (`set matastrict on`).
    pub text: String,
    pub span: Span,
}

// ---------------------------------------------------------------------------------------------
// Canonical source printing
// ---------------------------------------------------------------------------------------------
//
// `Display` renders canonical Mata source that re-parses to the same tree: compound operands
// are always parenthesized, every statement sits on its own line, and blocks use braces on
// their own lines. Printing is therefore idempotent through a parse.

const INDENT: &str = "    ";

fn is_atomic(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Real(_)
            | ExprKind::Imaginary(_)
            | ExprKind::Missing(_)
            | ExprKind::String { .. }
            | ExprKind::Null
            | ExprKind::Ident(_)
            | ExprKind::FuncAddr(_)
            | ExprKind::Call { .. }
            | ExprKind::Index { .. }
            | ExprKind::Submatrix { .. }
            | ExprKind::Member { .. }
    )
}

fn write_operand(f: &mut dyn fmt::Write, expr: &Expr) -> fmt::Result {
    if is_atomic(expr) {
        write_expr(f, expr)
    } else {
        f.write_char('(')?;
        write_expr(f, expr)?;
        f.write_char(')')
    }
}

fn write_string(
    f: &mut dyn fmt::Write,
    value: &crate::value::MataString,
    style: StringStyle,
) -> fmt::Result {
    match style {
        StringStyle::Plain => write!(f, "\"{value}\""),
        StringStyle::Compound => write!(f, "`\"{value}\"'"),
    }
}

fn write_subscript(f: &mut dyn fmt::Write, subscript: &Subscript) -> fmt::Result {
    f.write_char('[')?;
    match subscript {
        Subscript::Single(index) => write_operand(f, index)?,
        Subscript::Pair(row, col) => {
            write_operand(f, row)?;
            f.write_str(", ")?;
            write_operand(f, col)?;
        }
    }
    f.write_char(']')
}

fn write_expr(f: &mut dyn fmt::Write, expr: &Expr) -> fmt::Result {
    match &expr.kind {
        ExprKind::Real(lit) | ExprKind::Imaginary(lit) => f.write_str(&lit.text),
        ExprKind::Missing(tag) => f.write_str(tag.as_str()),
        ExprKind::String { value, style } => write_string(f, value, *style),
        ExprKind::Null => f.write_str("NULL"),
        ExprKind::Ident(name) => f.write_str(name),
        ExprKind::FuncAddr(name) => write!(f, "&{name}()"),
        ExprKind::Unary { op, operand } => match op {
            UnaryOp::Transpose => {
                write_operand(f, operand)?;
                f.write_char('\'')
            }
            UnaryOp::Void => {
                f.write_str("(void) ")?;
                write_operand(f, operand)
            }
            UnaryOp::AddrOf if matches!(operand.kind, ExprKind::Call { .. }) => {
                // `&f()` would re-parse as a function pointer.
                f.write_str("&(")?;
                write_expr(f, operand)?;
                f.write_char(')')
            }
            _ => {
                f.write_str(op.symbol())?;
                write_operand(f, operand)
            }
        },
        ExprKind::IncDec { op, target } => {
            if op.is_prefix() {
                f.write_str(op.symbol())?;
                write_lvalue(f, target)
            } else {
                write_lvalue(f, target)?;
                f.write_str(op.symbol())
            }
        }
        ExprKind::Binary { op, lhs, rhs } => {
            write_operand(f, lhs)?;
            match op {
                BinaryOp::ColJoin => f.write_str(", ")?,
                _ => write!(f, " {} ", op.symbol())?,
            }
            write_operand(f, rhs)
        }
        ExprKind::Ternary {
            cond,
            then_expr,
            else_expr,
        } => {
            write_operand(f, cond)?;
            f.write_str(" ? ")?;
            write_operand(f, then_expr)?;
            f.write_str(" : ")?;
            write_operand(f, else_expr)
        }
        ExprKind::Assign { op, target, value } => {
            write_lvalue(f, target)?;
            write!(f, " {} ", op.symbol())?;
            write_operand(f, value)
        }
        ExprKind::Call { callee, args } => {
            if matches!(callee.kind, ExprKind::Ident(_) | ExprKind::Member { .. }) {
                write_expr(f, callee)?;
            } else {
                f.write_char('(')?;
                write_expr(f, callee)?;
                f.write_char(')')?;
            }
            f.write_char('(')?;
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    f.write_str(", ")?;
                }
                write_operand(f, arg)?;
            }
            f.write_char(')')
        }
        ExprKind::Index { base, subscript } => {
            write_operand(f, base)?;
            write_subscript(f, subscript)
        }
        ExprKind::Submatrix { base, range } => {
            write_operand(f, base)?;
            f.write_str("[|")?;
            write_expr(f, range)?;
            f.write_str("|]")
        }
        ExprKind::Member { base, field, arrow } => {
            write_operand(f, base)?;
            f.write_str(if *arrow { "->" } else { "." })?;
            f.write_str(&field.name)
        }
    }
}

fn write_lvalue_base(f: &mut dyn fmt::Write, lvalue: &Lvalue) -> fmt::Result {
    if matches!(lvalue.kind, LvalueKind::Deref(_)) {
        f.write_char('(')?;
        write_lvalue(f, lvalue)?;
        f.write_char(')')
    } else {
        write_lvalue(f, lvalue)
    }
}

fn write_lvalue(f: &mut dyn fmt::Write, lvalue: &Lvalue) -> fmt::Result {
    match &lvalue.kind {
        LvalueKind::Var(name) => f.write_str(name),
        LvalueKind::Index { base, subscript } => {
            write_lvalue_base(f, base)?;
            write_subscript(f, subscript)
        }
        LvalueKind::Submatrix { base, range } => {
            write_lvalue_base(f, base)?;
            f.write_str("[|")?;
            write_expr(f, range)?;
            f.write_str("|]")
        }
        LvalueKind::Field { base, field } => {
            write_lvalue_base(f, base)?;
            write!(f, ".{field}")
        }
        LvalueKind::Arrow { pointer, field } => {
            write_operand(f, pointer)?;
            write!(f, "->{field}")
        }
        LvalueKind::Deref(pointer) => {
            f.write_char('*')?;
            write_operand(f, pointer)
        }
        LvalueKind::Expr(expr) => {
            f.write_char('(')?;
            write_expr(f, expr)?;
            f.write_char(')')
        }
    }
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_expr(f, self)
    }
}

impl fmt::Display for Lvalue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_lvalue(f, self)
    }
}

impl fmt::Display for TypeSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(eltype) = &self.eltype {
            write!(f, "{eltype}")?;
            if self.orgtype.is_some() {
                f.write_char(' ')?;
            }
        }
        if let Some(orgtype) = self.orgtype {
            f.write_str(orgtype.keyword())?;
        }
        Ok(())
    }
}

impl fmt::Display for ElType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transmorphic => f.write_str("transmorphic"),
            Self::Numeric => f.write_str("numeric"),
            Self::Real => f.write_str("real"),
            Self::Complex => f.write_str("complex"),
            Self::String => f.write_str("string"),
            Self::Void => f.write_str("void"),
            Self::Pointer(None) => f.write_str("pointer"),
            Self::Pointer(Some(target)) => {
                f.write_str("pointer(")?;
                if let Some(ty) = &target.ty {
                    write!(f, "{ty}")?;
                    if target.function {
                        f.write_char(' ')?;
                    }
                }
                if target.function {
                    f.write_str("function")?;
                }
                f.write_char(')')
            }
            Self::Struct(name) => write!(f, "struct {name}"),
            Self::Class(name) => write!(f, "class {name}"),
        }
    }
}

fn write_params(f: &mut dyn fmt::Write, params: &[Param]) -> fmt::Result {
    f.write_char('(')?;
    let mut seen_optional = false;
    for (i, param) in params.iter().enumerate() {
        if i > 0 {
            f.write_str(", ")?;
        }
        if param.optional && !seen_optional {
            seen_optional = true;
            f.write_str("| ")?;
        }
        if let Some(ty) = &param.ty {
            write!(f, "{ty} ")?;
        }
        f.write_str(&param.name.name)?;
    }
    f.write_char(')')
}

fn write_names(f: &mut dyn fmt::Write, names: &[Ident]) -> fmt::Result {
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            f.write_str(", ")?;
        }
        f.write_str(&name.name)?;
    }
    Ok(())
}

fn write_indent(f: &mut dyn fmt::Write, depth: usize) -> fmt::Result {
    for _ in 0..depth {
        f.write_str(INDENT)?;
    }
    Ok(())
}

fn write_block(f: &mut dyn fmt::Write, block: &Block, depth: usize) -> fmt::Result {
    write_indent(f, depth)?;
    f.write_str("{\n")?;
    for stmt in &block.stmts {
        write_stmt(f, stmt, depth + 1)?;
    }
    write_indent(f, depth)?;
    f.write_str("}\n")
}

/// A statement used as the body of `if`/`for`/`while`/`do`: blocks stay at `depth`, other
/// statements are indented one level.
fn write_body(f: &mut dyn fmt::Write, body: &Stmt, depth: usize) -> fmt::Result {
    if let StmtKind::Block(block) = &body.kind {
        write_block(f, block, depth)
    } else {
        write_stmt(f, body, depth + 1)
    }
}

/// True when `stmt` ends in an `if` without an `else`, which would capture an `else` printed
/// after it (the dangling-else ambiguity).
fn ends_in_open_if(mut stmt: &Stmt) -> bool {
    loop {
        match &stmt.kind {
            StmtKind::If {
                else_branch: None, ..
            } => return true,
            StmtKind::If {
                else_branch: Some(else_branch),
                ..
            } => stmt = else_branch,
            StmtKind::For { body, .. } | StmtKind::While { body, .. } => stmt = body,
            _ => return false,
        }
    }
}

/// `if` statements, printing an `else if` chain flat (iteratively) at one depth.
fn write_if<'a>(
    f: &mut dyn fmt::Write,
    mut cond: &'a Expr,
    mut then_branch: &'a Stmt,
    mut else_branch: Option<&'a Stmt>,
    depth: usize,
) -> fmt::Result {
    loop {
        f.write_str("if (")?;
        write_expr(f, cond)?;
        f.write_str(")\n")?;
        if else_branch.is_some() && ends_in_open_if(then_branch) {
            // Brace the then-branch so the `else` stays with this `if`.
            write_indent(f, depth)?;
            f.write_str("{\n")?;
            write_stmt(f, then_branch, depth + 1)?;
            write_indent(f, depth)?;
            f.write_str("}\n")?;
        } else {
            write_body(f, then_branch, depth)?;
        }
        let Some(next) = else_branch else {
            return Ok(());
        };
        write_indent(f, depth)?;
        if let StmtKind::If {
            cond: next_cond,
            then_branch: next_then,
            else_branch: next_else,
        } = &next.kind
        {
            f.write_str("else ")?;
            cond = next_cond;
            then_branch = next_then;
            else_branch = next_else.as_deref();
        } else {
            f.write_str("else\n")?;
            return write_body(f, next, depth);
        }
    }
}

fn write_opt_expr(f: &mut dyn fmt::Write, expr: Option<&Expr>) -> fmt::Result {
    match expr {
        Some(expr) => write_expr(f, expr),
        None => Ok(()),
    }
}

fn write_stmt(f: &mut dyn fmt::Write, stmt: &Stmt, depth: usize) -> fmt::Result {
    if let StmtKind::Block(block) = &stmt.kind {
        return write_block(f, block, depth);
    }
    write_indent(f, depth)?;
    match &stmt.kind {
        StmtKind::Block(_) => unreachable!("handled above"),
        StmtKind::Expr(expr) => write_expr(f, expr)?,
        StmtKind::Decl(decl) => {
            if decl.external {
                f.write_str("external ")?;
            }
            if let Some(ty) = &decl.ty {
                write!(f, "{ty} ")?;
            }
            write_names(f, &decl.names)?;
        }
        StmtKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            return write_if(f, cond, then_branch, else_branch.as_deref(), depth);
        }
        StmtKind::For {
            init,
            cond,
            step,
            body,
        } => {
            f.write_str("for (")?;
            write_opt_expr(f, init.as_deref())?;
            f.write_str("; ")?;
            write_opt_expr(f, cond.as_deref())?;
            f.write_str("; ")?;
            write_opt_expr(f, step.as_deref())?;
            f.write_str(")\n")?;
            return write_body(f, body, depth);
        }
        StmtKind::While { cond, body } => {
            f.write_str("while (")?;
            write_expr(f, cond)?;
            f.write_str(")\n")?;
            return write_body(f, body, depth);
        }
        StmtKind::DoWhile { body, cond } => {
            f.write_str("do\n")?;
            write_body(f, body, depth)?;
            write_indent(f, depth)?;
            f.write_str("while (")?;
            write_expr(f, cond)?;
            f.write_char(')')?;
        }
        StmtKind::Break => f.write_str("break")?,
        StmtKind::Continue => f.write_str("continue")?,
        StmtKind::Return(None) => f.write_str("return")?,
        StmtKind::Return(Some(expr)) => {
            f.write_str("return(")?;
            write_expr(f, expr)?;
            f.write_char(')')?;
        }
        StmtKind::Goto(label) => write!(f, "goto {label}")?,
        StmtKind::Label(label) => write!(f, "{label}:")?,
        StmtKind::Pragma { kind, name } => write!(f, "pragma {} {name}", kind.keyword())?,
        StmtKind::Version(None) => f.write_str("version")?,
        StmtKind::Version(Some(number)) => write!(f, "version {}", number.text)?,
        StmtKind::Empty => f.write_char(';')?,
    }
    f.write_char('\n')
}

fn write_function(f: &mut dyn fmt::Write, def: &FunctionDef) -> fmt::Result {
    if let Some(ty) = &def.return_type {
        write!(f, "{ty} ")?;
    }
    if def.function_keyword {
        f.write_str("function ")?;
    }
    if let Some(class) = &def.class {
        write!(f, "{class}::")?;
    }
    f.write_str(&def.name.name)?;
    write_params(f, &def.params)?;
    f.write_char('\n')?;
    write_block(f, &def.body, 0)
}

fn write_struct(f: &mut dyn fmt::Write, def: &StructDef) -> fmt::Result {
    writeln!(f, "struct {} {{", def.name)?;
    for field in &def.fields {
        write!(f, "{INDENT}{} ", field.ty)?;
        write_names(f, &field.names)?;
        f.write_char('\n')?;
    }
    f.write_str("}\n")
}

fn write_class(f: &mut dyn fmt::Write, def: &ClassDef) -> fmt::Result {
    write!(f, "class {}", def.name)?;
    if let Some(parent) = &def.extends {
        write!(f, " extends {parent}")?;
    }
    f.write_str(" {\n")?;
    let mut access = None;
    for member in &def.members {
        if member.access != access {
            access = member.access;
            if let Some(access) = access {
                writeln!(f, "{}:", access.keyword())?;
            }
        }
        f.write_str(INDENT)?;
        for modifier in &member.modifiers {
            write!(f, "{} ", modifier.keyword())?;
        }
        write!(f, "{} ", member.ty)?;
        for (i, declarator) in member.declarators.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            f.write_str(&declarator.name.name)?;
            if let Some(params) = &declarator.params {
                write_params(f, params)?;
            }
        }
        f.write_char('\n')?;
    }
    f.write_str("}\n")
}

impl fmt::Display for Stmt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_stmt(f, self, 0)
    }
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            ItemKind::Function(def) => write_function(f, def),
            ItemKind::Struct(def) => write_struct(f, def),
            ItemKind::Class(def) => write_class(f, def),
            ItemKind::Directive(directive) => writeln!(f, "mata {}", directive.text),
            ItemKind::Stmt(stmt) => write_stmt(f, stmt, 0),
        }
    }
}

impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for item in &self.items {
            write!(f, "{item}")?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// S-expressions
// ---------------------------------------------------------------------------------------------

fn sexpr_subscript(out: &mut String, subscript: &Subscript) {
    match subscript {
        Subscript::Single(index) => {
            out.push(' ');
            sexpr_expr(out, index);
        }
        Subscript::Pair(row, col) => {
            out.push(' ');
            sexpr_expr(out, row);
            out.push(' ');
            sexpr_expr(out, col);
        }
    }
}

fn sexpr_expr(out: &mut String, expr: &Expr) {
    match &expr.kind {
        ExprKind::Real(_)
        | ExprKind::Imaginary(_)
        | ExprKind::Missing(_)
        | ExprKind::String { .. }
        | ExprKind::Null
        | ExprKind::Ident(_) => {
            let _ = write_expr(out, expr);
        }
        ExprKind::FuncAddr(name) => {
            let _ = write!(out, "(funcaddr {name})");
        }
        ExprKind::Unary { op, operand } => {
            let _ = write!(out, "({} ", op.sexpr_name());
            sexpr_expr(out, operand);
            out.push(')');
        }
        ExprKind::IncDec { op, target } => {
            let name = match op {
                IncDecOp::PreIncrement => "pre++",
                IncDecOp::PreDecrement => "pre--",
                IncDecOp::PostIncrement => "post++",
                IncDecOp::PostDecrement => "post--",
            };
            let _ = write!(out, "({name} ");
            sexpr_lvalue(out, target);
            out.push(')');
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let _ = write!(out, "({} ", op.symbol());
            sexpr_expr(out, lhs);
            out.push(' ');
            sexpr_expr(out, rhs);
            out.push(')');
        }
        ExprKind::Ternary {
            cond,
            then_expr,
            else_expr,
        } => {
            out.push_str("(? ");
            sexpr_expr(out, cond);
            out.push(' ');
            sexpr_expr(out, then_expr);
            out.push(' ');
            sexpr_expr(out, else_expr);
            out.push(')');
        }
        ExprKind::Assign { op, target, value } => {
            let _ = write!(out, "({} ", op.symbol());
            sexpr_lvalue(out, target);
            out.push(' ');
            sexpr_expr(out, value);
            out.push(')');
        }
        ExprKind::Call { callee, args } => {
            out.push_str("(call ");
            sexpr_expr(out, callee);
            for arg in args {
                out.push(' ');
                sexpr_expr(out, arg);
            }
            out.push(')');
        }
        ExprKind::Index { base, subscript } => {
            out.push_str("(index ");
            sexpr_expr(out, base);
            sexpr_subscript(out, subscript);
            out.push(')');
        }
        ExprKind::Submatrix { base, range } => {
            out.push_str("(submatrix ");
            sexpr_expr(out, base);
            out.push(' ');
            sexpr_expr(out, range);
            out.push(')');
        }
        ExprKind::Member { base, field, arrow } => {
            let _ = write!(out, "({} ", if *arrow { "->" } else { "." });
            sexpr_expr(out, base);
            let _ = write!(out, " {field})");
        }
    }
}

fn sexpr_lvalue(out: &mut String, lvalue: &Lvalue) {
    match &lvalue.kind {
        LvalueKind::Var(name) => out.push_str(name),
        LvalueKind::Index { base, subscript } => {
            out.push_str("(index ");
            sexpr_lvalue(out, base);
            sexpr_subscript(out, subscript);
            out.push(')');
        }
        LvalueKind::Submatrix { base, range } => {
            out.push_str("(submatrix ");
            sexpr_lvalue(out, base);
            out.push(' ');
            sexpr_expr(out, range);
            out.push(')');
        }
        LvalueKind::Field { base, field } => {
            out.push_str("(. ");
            sexpr_lvalue(out, base);
            let _ = write!(out, " {field})");
        }
        LvalueKind::Arrow { pointer, field } => {
            out.push_str("(-> ");
            sexpr_expr(out, pointer);
            let _ = write!(out, " {field})");
        }
        LvalueKind::Deref(pointer) => {
            out.push_str("(deref ");
            sexpr_expr(out, pointer);
            out.push(')');
        }
        LvalueKind::Expr(expr) => sexpr_expr(out, expr),
    }
}
