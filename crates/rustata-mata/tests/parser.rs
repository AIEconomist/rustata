//! Lexer, parser, and AST tests for the Mata front end.
//!
//! Cases tagged "probe" were established by black-box differential runs against StataNow/SE
//! 19.5 (`capture mata: ...` and `mata:` blocks, observing `_rc` and computed scalars): Stata
//! either accepted the construct with the value implied by the expected tree, or rejected it
//! with `_rc = 3000`. The parser must agree with Stata on both counts.

use rustata_mata::MataError;
use rustata_mata::MissingTag;
use rustata_mata::ast::{
    Access, BinaryOp, ElType, Expr, ExprKind, IncDecOp, Item, ItemKind, LvalueKind, MemberModifier,
    OrgType, ParseError, PragmaKind, Program, Stmt, StmtKind, StringStyle, Subscript, UnaryOp,
};
use rustata_mata::lexer::{Keyword, TokenKind, lex, lex_recovering};
use rustata_mata::parser::{
    MAX_NESTING, ParseOptions, is_incomplete, parse_expr, parse_expr_with, parse_program,
    parse_program_recovering, parse_program_with, parse_stmt, parse_stmt_with,
};

// -------------------------------------------------------------------------------------------
// Helpers
// -------------------------------------------------------------------------------------------

fn sx(src: &str) -> String {
    parse_expr(src)
        .unwrap_or_else(|err| panic!("{src:?} should parse: {err}"))
        .to_sexpr()
}

fn expr_err(src: &str) -> ParseError {
    match parse_expr(src) {
        Ok(expr) => panic!("{src:?} should be rejected, parsed as {}", expr.to_sexpr()),
        Err(err) => err,
    }
}

fn program(src: &str) -> Program {
    parse_program(src).unwrap_or_else(|err| panic!("program should parse: {err}\n{src}"))
}

fn program_err(src: &str) -> ParseError {
    match parse_program(src) {
        Ok(program) => panic!("program should be rejected:\n{src}\nparsed as:\n{program}"),
        Err(err) => err,
    }
}

/// Wrap `body` in a function definition.
fn in_function(body: &str) -> String {
    format!("void probe()\n{{\n{body}\n}}\n")
}

fn function_body(body: &str) -> Vec<Stmt> {
    let program = program(&in_function(body));
    let function = program.functions().next().expect("one function");
    function.body.stmts.clone()
}

fn assert_function_body_rejected(body: &str) -> ParseError {
    program_err(&in_function(body))
}

fn stmt(src: &str) -> Stmt {
    parse_stmt(src).unwrap_or_else(|err| panic!("{src:?} should parse: {err}"))
}

fn assign_target_sexpr(src: &str) -> String {
    match stmt(src).kind {
        StmtKind::Expr(Expr {
            kind: ExprKind::Assign { target, .. },
            ..
        }) => target.to_sexpr(),
        other => panic!("{src:?} is not an assignment: {other:?}"),
    }
}

fn kinds(src: &str) -> Vec<TokenKind> {
    lex(src)
        .unwrap_or_else(|err| panic!("{src:?} should lex: {err}"))
        .into_iter()
        .map(|token| token.kind)
        .collect()
}

fn ident(name: &str) -> TokenKind {
    TokenKind::Ident(name.to_string())
}

fn single_real(src: &str) -> (String, f64) {
    match kinds(src).as_slice() {
        [TokenKind::Real(lit), TokenKind::Eof] => (lit.text.clone(), lit.value),
        other => panic!("{src:?} should be one real literal, got {other:?}"),
    }
}

/// Print, re-parse, and print again: the canonical form must be a fixed point.
fn assert_round_trip(src: &str) -> String {
    let first = program(src).to_string();
    let reparsed = parse_program(&first)
        .unwrap_or_else(|err| panic!("printed program should re-parse: {err}\n{first}"));
    let second = reparsed.to_string();
    assert_eq!(first, second, "printing is not idempotent for:\n{src}");
    first
}

// -------------------------------------------------------------------------------------------
// Lexer
// -------------------------------------------------------------------------------------------

#[test]
fn lexes_operators_longest_first() {
    assert_eq!(
        kinds("A :* B' :== C ~= D && E || F"),
        vec![
            ident("A"),
            TokenKind::ColonStar,
            ident("B"),
            TokenKind::Quote,
            TokenKind::ColonEqEq,
            ident("C"),
            TokenKind::NotEq,
            ident("D"),
            TokenKind::AmpAmp,
            ident("E"),
            TokenKind::PipePipe,
            ident("F"),
            TokenKind::Eof,
        ]
    );
    assert_eq!(
        kinds("x[|1 \\ 2|] -> :: .. ++ --"),
        vec![
            ident("x"),
            TokenKind::LSubmatrix,
            TokenKind::Real(rustata_mata::ast::NumberLit {
                text: "1".into(),
                value: 1.0
            }),
            TokenKind::Backslash,
            TokenKind::Real(rustata_mata::ast::NumberLit {
                text: "2".into(),
                value: 2.0
            }),
            TokenKind::RSubmatrix,
            TokenKind::Arrow,
            TokenKind::ColonColon,
            TokenKind::DotDot,
            TokenKind::PlusPlus,
            TokenKind::MinusMinus,
            TokenKind::Eof,
        ]
    );
}

#[test]
fn lexes_keywords_and_contextual_words() {
    assert_eq!(
        kinds("real matrix NULL this extends final unused"),
        vec![
            TokenKind::Keyword(Keyword::Real),
            TokenKind::Keyword(Keyword::Matrix),
            TokenKind::Keyword(Keyword::Null),
            ident("this"),
            ident("extends"),
            ident("final"),
            ident("unused"),
            TokenKind::Eof,
        ]
    );
    assert!(Keyword::Pointer.starts_type());
    assert!(!Keyword::If.starts_type());
    assert_eq!(Keyword::from_word("colvector"), Some(Keyword::ColVector));
    assert_eq!(Keyword::from_word("null"), None);
}

#[test]
fn lexes_decimal_literals() {
    for (src, value) in [
        ("42", 42.0),
        ("2.25", 2.25),
        ("1.", 1.0),
        (".5", 0.5),
        ("1e-5", 1e-5),
        ("2E2", 200.0),
        ("2E+2", 200.0),
        ("1.e2", 100.0),
        (".5e1", 5.0),
    ] {
        let (text, parsed) = single_real(src);
        assert_eq!(text, src);
        assert_eq!(parsed, value, "{src}");
    }
}

#[test]
fn lexes_stata_hex_literals() {
    // probe: hexadecimal mantissa and hexadecimal binary exponent.
    for (src, value) in [
        ("1.8x+1", 3.0),
        ("1.8X+1", 3.0),
        ("1.fx+0", 1.9375),
        ("1.ffx+0", 1.99609375),
        ("1.FFx+0", 1.99609375),
        ("1.0x+0", 1.0),
        ("1.0x-1", 0.5),
        ("1.0x+a", 1024.0),
        ("1.0X+A", 1024.0),
        ("1.0x+10", 65536.0),
        ("1.0x+1f", 2_147_483_648.0),
        ("1.0x-a", 0.0009765625),
        ("0.0x-3ff", 0.0),
        ("0.0000000000000X-3FF", 0.0),
        ("1.fffffffffffffX+3ff", f64::MAX),
        ("1.0000000000000x-3fe", f64::MIN_POSITIVE),
    ] {
        let (text, parsed) = single_real(src);
        assert_eq!(text, src);
        assert_eq!(parsed, value, "{src}");
    }
    assert_eq!(sx("1.0X+3ff == 2^1023"), "(== 1.0X+3ff (^ 2 1023))");
    // probe: an imaginary hexadecimal literal (`Im(1.0x+1i)` is 2).
    match kinds("1.0x+1i").as_slice() {
        [TokenKind::Imaginary(lit), TokenKind::Eof] => assert_eq!(lit.value, 2.0),
        other => panic!("{other:?}"),
    }
    // probe: all r(3000): the sign is required, the mantissa is `1.` plus hex digits (or the
    // zero form `0.0x-3ff`), and the exponent needs digits and no trailing name character.
    for src in [
        "1.0x1",
        "1x+0",
        "8x+0",
        "8.0x+0",
        "0.8x+1",
        "1.x+1",
        ".8x+1",
        "a.0x+0",
        "0.0x+0",
        "0.8x-3fe",
        "0.8x-3ff",
        "0.0000000000001x-3ff",
        "1.0x+",
        "1.0x+1g",
        "2.0x+0",
    ] {
        assert!(parse_expr(src).is_err(), "{src} should be rejected");
    }
}

#[test]
fn lexes_imaginary_literals() {
    for (src, value) in [("2i", 2.0), ("2.5i", 2.5), ("1e3i", 1000.0)] {
        match kinds(src).as_slice() {
            [TokenKind::Imaginary(lit), TokenKind::Eof] => {
                assert_eq!(lit.text, src);
                assert_eq!(lit.value, value);
            }
            other => panic!("{src:?}: {other:?}"),
        }
    }
    // `2if` is not an imaginary literal followed by `f`.
    assert!(parse_expr("2if").is_err());
}

#[test]
fn lexes_dots_by_context() {
    let real = |text: &str, value: f64| {
        TokenKind::Real(rustata_mata::ast::NumberLit {
            text: text.into(),
            value,
        })
    };
    assert_eq!(
        kinds("1..3"),
        vec![
            real("1", 1.0),
            TokenKind::DotDot,
            real("3", 3.0),
            TokenKind::Eof
        ]
    );
    assert_eq!(
        kinds("s.f x[1].g (p).h"),
        vec![
            ident("s"),
            TokenKind::Dot,
            ident("f"),
            ident("x"),
            TokenKind::LBracket,
            real("1", 1.0),
            TokenKind::RBracket,
            TokenKind::Dot,
            ident("g"),
            TokenKind::LParen,
            ident("p"),
            TokenKind::RParen,
            TokenKind::Dot,
            ident("h"),
            TokenKind::Eof,
        ]
    );
    assert_eq!(
        kinds(". .a .z (.)"),
        vec![
            TokenKind::Missing(MissingTag::Dot),
            TokenKind::Missing(MissingTag::A),
            TokenKind::Missing(MissingTag::Z),
            TokenKind::LParen,
            TokenKind::Missing(MissingTag::Dot),
            TokenKind::RParen,
            TokenKind::Eof,
        ]
    );
    assert_eq!(sx("x[., 1]"), "(index x . 1)");
    assert_eq!(sx("x == .b"), "(== x .b)");
}

#[test]
fn lexes_strings_without_escapes() {
    match kinds(r#""a\nb""#).as_slice() {
        [TokenKind::Str { value, style }, TokenKind::Eof] => {
            assert_eq!(value, r"a\nb");
            assert_eq!(*style, StringStyle::Plain);
        }
        other => panic!("{other:?}"),
    }
    match kinds(r#"`"say "hi" `"nested"'"'"#).as_slice() {
        [TokenKind::Str { value, style }, TokenKind::Eof] => {
            assert_eq!(value, r#"say "hi" `"nested"'"#);
            assert_eq!(*style, StringStyle::Compound);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn lexes_comments_and_line_joins() {
    assert_eq!(
        kinds("x // comment\ny"),
        vec![ident("x"), TokenKind::Newline, ident("y"), TokenKind::Eof]
    );
    assert_eq!(
        kinds("x /// joined\ny"),
        vec![ident("x"), ident("y"), TokenKind::Eof]
    );
    assert_eq!(
        kinds("x /* outer /* nested */\n still */ y"),
        vec![ident("x"), ident("y"), TokenKind::Eof]
    );
    // `*` never starts a comment in Mata.
    assert_eq!(sx("2 * 3"), "(* 2 3)");
}

#[test]
fn suppresses_newlines_inside_brackets_and_collapses_runs() {
    assert_eq!(
        kinds("f(1,\n2)\n\n\nx[1,\n2]"),
        vec![
            ident("f"),
            TokenKind::LParen,
            TokenKind::Real(rustata_mata::ast::NumberLit {
                text: "1".into(),
                value: 1.0
            }),
            TokenKind::Comma,
            TokenKind::Real(rustata_mata::ast::NumberLit {
                text: "2".into(),
                value: 2.0
            }),
            TokenKind::RParen,
            TokenKind::Newline,
            ident("x"),
            TokenKind::LBracket,
            TokenKind::Real(rustata_mata::ast::NumberLit {
                text: "1".into(),
                value: 1.0
            }),
            TokenKind::Comma,
            TokenKind::Real(rustata_mata::ast::NumberLit {
                text: "2".into(),
                value: 2.0
            }),
            TokenKind::RBracket,
            TokenKind::Eof,
        ]
    );
}

#[test]
fn reports_lexical_errors_with_positions() {
    let err = lex("x = 1\ny = $z").expect_err("`$` is not Mata");
    assert_eq!((err.line(), err.column()), (2, 5));
    assert!(err.message.contains('$'), "{err}");

    // probe: `~=` is fine but a lone `~` is r(3000).
    let err = lex("~x").expect_err("lone `~`");
    assert_eq!((err.line(), err.column()), (1, 1));

    let err = lex("s = \"open").expect_err("unterminated string");
    assert_eq!((err.line(), err.column()), (1, 5));

    let (tokens, errors) = lex_recovering("a = $b\nc = ~d\ne = `f");
    assert_eq!(errors.len(), 3, "{errors:?}");
    assert_eq!(
        errors.iter().map(ParseError::line).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert_eq!(tokens.last().map(|t| &t.kind), Some(&TokenKind::Eof));
}

#[test]
fn spans_carry_offsets_lines_and_columns() {
    let src = "alpha +\n  beta * gamma";
    let expr = parse_expr(src).unwrap();
    assert_eq!(expr.span.start.offset, 0);
    assert_eq!(expr.span.end.offset, src.len());
    assert_eq!(expr.span.text(src), src);
    let ExprKind::Binary { op, rhs, .. } = &expr.kind else {
        panic!("{expr:?}");
    };
    assert_eq!(*op, BinaryOp::Add);
    assert_eq!(rhs.span.text(src), "beta * gamma");
    assert_eq!((rhs.span.start.line, rhs.span.start.column), (2, 3));
    assert_eq!((rhs.span.end.line, rhs.span.end.column), (2, 15));

    // Parenthesized expressions span their parentheses.
    let src = "(a + b)'";
    let expr = parse_expr(src).unwrap();
    let ExprKind::Unary { operand, .. } = &expr.kind else {
        panic!("{expr:?}");
    };
    assert_eq!(operand.span.text(src), "(a + b)");

    // Columns count characters, not bytes.
    let err = parse_expr("\"é\" + )").unwrap_err();
    assert_eq!((err.line(), err.column()), (1, 7));
}

// -------------------------------------------------------------------------------------------
// Operator precedence and associativity
// -------------------------------------------------------------------------------------------

/// Binary operators from tightest to loosest; each sits on its own precedence level (probe:
/// pairwise `a op1 b op2 c` runs for every ordered pair).
const PRECEDENCE_CHAIN: [BinaryOp; 31] = [
    BinaryOp::Pow,
    BinaryOp::ColonPow,
    BinaryOp::Div,
    BinaryOp::ColonDiv,
    BinaryOp::Kron,
    BinaryOp::Mul,
    BinaryOp::ColonMul,
    BinaryOp::Sub,
    BinaryOp::ColonSub,
    BinaryOp::Add,
    BinaryOp::ColonAdd,
    BinaryOp::Ne,
    BinaryOp::ColonNe,
    BinaryOp::Gt,
    BinaryOp::ColonGt,
    BinaryOp::Lt,
    BinaryOp::ColonLt,
    BinaryOp::Le,
    BinaryOp::ColonLe,
    BinaryOp::Ge,
    BinaryOp::ColonGe,
    BinaryOp::Eq,
    BinaryOp::ColonEq,
    BinaryOp::And,
    BinaryOp::ColonAnd,
    BinaryOp::Or,
    BinaryOp::ColonOr,
    BinaryOp::RowRange,
    BinaryOp::ColJoin,
    BinaryOp::ColRange,
    BinaryOp::RowJoin,
];

#[test]
fn binding_powers_follow_the_probed_chain() {
    for pair in PRECEDENCE_CHAIN.windows(2) {
        assert!(
            pair[0].binding_power() > pair[1].binding_power(),
            "{} must bind tighter than {}",
            pair[0].symbol(),
            pair[1].symbol()
        );
    }
    let mut all = BinaryOp::ALL.to_vec();
    all.sort_by_key(|op| std::cmp::Reverse(op.binding_power()));
    assert_eq!(all, PRECEDENCE_CHAIN.to_vec());
    assert!(BinaryOp::ColonMul.is_colon());
    assert!(!BinaryOp::Mul.is_colon());
}

#[test]
fn every_operator_pair_parses_by_precedence() {
    for &first in &PRECEDENCE_CHAIN {
        for &second in &PRECEDENCE_CHAIN {
            let src = format!("a {} b {} c", first.symbol(), second.symbol());
            let expected = if first.binding_power() >= second.binding_power() {
                format!("({} ({} a b) c)", second.symbol(), first.symbol())
            } else {
                format!("({} a ({} b c))", first.symbol(), second.symbol())
            };
            assert_eq!(sx(&src), expected, "{src}");
        }
    }
}

#[test]
fn spot_checks_from_probes() {
    for (src, expected) in [
        ("1 + 2 * 3", "(+ 1 (* 2 3))"),
        // `^` is left-associative: 2^3^2 is 64.
        ("2^3^2", "(^ (^ 2 3) 2)"),
        // A `-` after `^` negates only the next operand: 2^-1^2 is 0.25.
        ("2^-1^2", "(^ (^ 2 (neg 1)) 2)"),
        ("2^-(-1)", "(^ 2 (neg (neg 1)))"),
        ("2^- -1", "(^ 2 (neg (neg 1)))"),
        ("2:^-1", "(:^ 2 (neg 1))"),
        // Negation is looser than `^`: -2^2 is -4.
        ("-2^2", "(neg (^ 2 2))"),
        // `!` is tighter than `^`: !2^0 is 1.
        ("!2^0", "(^ (not 2) 0)"),
        ("-a * b", "(* (neg a) b)"),
        ("a - -b", "(- a (neg b))"),
        // Subtraction binds tighter than addition: 1 + 2 - 3 is 1 + (2 - 3).
        ("1 + 2 - 3", "(+ 1 (- 2 3))"),
        ("8 / 4 / 2", "(/ (/ 8 4) 2)"),
        ("2 * 3 # 4", "(* 2 (# 3 4))"),
        ("a == b & c", "(& (== a b) c)"),
        ("a & b | c & d", "(| (& a b) (& c d))"),
        ("a && b || c", "(| (& a b) c)"),
        ("1..3, 4..6", "(, (.. 1 3) (.. 4 6))"),
        ("1::3 \\ 4::6", "(\\ (:: 1 3) (:: 4 6))"),
        ("1, 2 \\ 3, 4", "(\\ (, 1 2) (, 3 4))"),
        ("a = b = 1", "(= a (= b 1))"),
        ("x = 1, 2", "(= x (, 1 2))"),
    ] {
        assert_eq!(sx(src), expected, "{src}");
    }
}

#[test]
fn conditional_expressions() {
    assert_eq!(sx("c ? 1 : 2"), "(? c 1 2)");
    // Right-associative in the else-branch.
    assert_eq!(sx("c ? 1 : d ? 2 : 3"), "(? c 1 (? d 2 3))");
    // The then-branch takes joins, the else-branch binds looser than everything but `=`.
    assert_eq!(sx("c ? 1 \\ 2 : 3"), "(? c (\\ 1 2) 3)");
    assert_eq!(sx("c ? 1 : 2 \\ 3"), "(? c 1 (\\ 2 3))");
    assert_eq!(sx("a == b ? 1 : 2"), "(? (== a b) 1 2)");
    assert_eq!(sx("x = c ? 1 : 2"), "(= x (? c 1 2))");
    assert_eq!(sx("c ? (d ? 1 : 2) : 3"), "(? c (? d 1 2) 3)");
    // probe: a bare conditional or assignment in the then-branch is r(3000).
    let err = expr_err("c ? d ? 1 : 2 : 3");
    assert!(err.message.contains("parenthesize"), "{err}");
    expr_err("1 ? x = 2 : 3");
    // probe: `:-` is one token, so `c ? 1 :-1` is r(3000).
    let err = expr_err("c ? 1 :-1");
    assert!(err.message.contains("elementwise operator"), "{err}");
    assert_eq!(sx("c ? 1 : -1"), "(? c 1 (neg 1))");
}

#[test]
fn transpose_and_implicit_multiplication() {
    for (src, expected) in [
        ("X'", "(transpose X)"),
        ("X''", "(transpose (transpose X))"),
        // probe: a name or `(` right after `'` multiplies.
        ("X'X", "(* (transpose X) X)"),
        ("X' X", "(* (transpose X) X)"),
        ("X' (Y)", "(* (transpose X) Y)"),
        ("X'(Y + Z)", "(* (transpose X) (+ Y Z))"),
        ("2'X", "(* (transpose 2) X)"),
        ("X'X'", "(* (transpose X) (transpose X))"),
        ("a + X'X * 2", "(+ a (* (* (transpose X) X) 2))"),
        ("X'X^2", "(* (transpose X) (^ X 2))"),
        ("-X'X", "(* (neg (transpose X)) X)"),
        // probe: `*p'` is `(*p)'` and `X'[1,2]` is `(X')[1,2]`.
        ("*p'", "(transpose (deref p))"),
        ("X'[1, 2]", "(index (transpose X) 1 2)"),
        ("!X'", "(not (transpose X))"),
        ("(a, b)'", "(transpose (, a b))"),
    ] {
        assert_eq!(sx(src), expected, "{src}");
    }
    // probe: these are r(3000).
    for src in ["X'2", "X'\"a\"", "X'.", "X'!X"] {
        expr_err(src);
    }
}

#[test]
fn prefix_and_postfix_operators() {
    for (src, expected) in [
        // probe: `*p[1]` is `*(p[1])`.
        ("*p[1]", "(deref (index p 1))"),
        ("**pp", "(deref (deref pp))"),
        ("&x", "(addr x)"),
        ("&x[2]", "(addr (index x 2))"),
        ("&f()", "(funcaddr f)"),
        ("&f(1)", "(addr (call f 1))"),
        ("(*fp)(2, 3)", "(call (deref fp) 2 3)"),
        ("(*fp)()", "(call (deref fp))"),
        ("++i", "(pre++ i)"),
        ("--i", "(pre-- i)"),
        ("i++", "(post++ i)"),
        ("i--", "(post-- i)"),
        // probe: a space before postfix `++` is fine.
        ("x ++", "(post++ x)"),
        // probe: prefix `++` takes any target.
        ("++X[1]", "(pre++ (index X 1))"),
        ("++s.n", "(pre++ (. s n))"),
        // probe: postfix `++`/`--` also follow a struct member.
        ("s.n--", "(post-- (. s n))"),
        ("p->n++", "(post++ (-> p n))"),
        ("i++ + 1", "(+ (post++ i) 1)"),
        ("!a & b", "(& (not a) b)"),
    ] {
        assert_eq!(sx(src), expected, "{src}");
    }
    // probe: postfix `++`/`--` only follow a bare variable name or a member.
    for src in ["X[1]++", "(i)++", "f(x)++", "1++"] {
        let err = expr_err(src);
        assert!(err.message.contains("variable name"), "{src}: {err}");
    }
    expr_err("++1");
}

#[test]
fn subscripts_calls_and_members() {
    for (src, expected) in [
        ("X[1]", "(index X 1)"),
        ("X[1, 2]", "(index X 1 2)"),
        ("X[., 1]", "(index X . 1)"),
        // probe: inside `[ ]` and `( )` argument lists the comma separates.
        ("X[1 \\ 2, 1]", "(index X (\\ 1 2) 1)"),
        ("X[(1, 2)]", "(index X (, 1 2))"),
        (
            "select(1 \\ 2, (1 \\ 0))",
            "(call select (\\ 1 2) (\\ 1 0))",
        ),
        ("f((1, 2))", "(call f (, 1 2))"),
        ("f()", "(call f)"),
        ("f(a, b, c)", "(call f a b c)"),
        ("J(2, 2, 7)[1, 2]", "(index (call J 2 2 7) 1 2)"),
        ("X[2, .][1, 2]", "(index (index X 2 .) 1 2)"),
        ("X[|1, 1 \\ 2, 2|]", "(submatrix X (\\ (, 1 1) (, 2 2)))"),
        ("X[|2 \\ 3|]", "(submatrix X (\\ 2 3))"),
        ("p->b", "(-> p b)"),
        ("o.in.M[2, 1]", "(index (. (. o in) M) 2 1)"),
        ("s.f(1)", "(call (. s f) 1)"),
        ("p->f(1)", "(call (-> p f) 1)"),
        ("(*p).b", "(. (deref p) b)"),
        ("this.x", "(. this x)"),
        (
            "f(g(1), h(2, 3))[1]",
            "(index (call f (call g 1) (call h 2 3)) 1)",
        ),
        ("f(a = 1)", "(call f (= a 1))"),
        ("f(c ? 1 : 2)", "(call f (? c 1 2))"),
        // probe: an omitted subscript bound selects everything, like `.`.
        ("X[2,]", "(index X 2 .)"),
        ("X[,3]", "(index X . 3)"),
        ("X[,]", "(index X . .)"),
        ("vals[ord,]", "(index vals ord .)"),
        ("panelstats(u)[,3]", "(index (call panelstats u) . 3)"),
        // whitespace after a member dot (boottest's `Clust.   multiplier`).
        ("s.   n * 2", "(* (. s n) 2)"),
        // `(void)` evaluates and discards; `::f()` names the global function.
        ("(void) f(1)", "(void (call f 1))"),
        ("::swap(a, b)", "(call ::swap a b)"),
        // probe (StataNow/SE 19.5): single trailing comma in non-empty calls is accepted & ignored.
        ("f(1,)", "(call f 1)"),
        ("f(a, b,)", "(call f a b)"),
    ] {
        assert_eq!(sx(src), expected, "{src}");
    }
    let err = expr_err("X[]");
    assert!(err.message.contains("empty subscript"), "{err}");
    let err = expr_err("X[1, 2, 3]");
    assert!(err.message.contains("at most two"), "{err}");
    expr_err("f(1)(2)");
    expr_err("X[1](2)");
    expr_err("f(,)");
    expr_err("f(1,,)");
    expr_err("f(, 1)");
    expr_err("s.");
    expr_err("p->1");
}

#[test]
fn literals() {
    let expr = parse_expr("1e3i").unwrap();
    assert!(matches!(&expr.kind, ExprKind::Imaginary(lit) if lit.value == 1000.0));
    let expr = parse_expr("1.8x+1").unwrap();
    assert!(matches!(&expr.kind, ExprKind::Real(lit) if lit.value == 3.0 && lit.text == "1.8x+1"));
    assert!(matches!(
        parse_expr(".a").unwrap().kind,
        ExprKind::Missing(MissingTag::A)
    ));
    assert!(parse_expr(".").unwrap().is_missing_dot());
    assert!(!parse_expr(".z").unwrap().is_missing_dot());
    assert!(matches!(parse_expr("NULL").unwrap().kind, ExprKind::Null));
    assert!(matches!(
        parse_expr("\"text\"").unwrap().kind,
        ExprKind::String { ref value, style: StringStyle::Plain } if value == "text"
    ));
    assert!(matches!(
        parse_expr("`\"a \"b\"\"'").unwrap().kind,
        ExprKind::String { ref value, style: StringStyle::Compound } if value == "a \"b\""
    ));
    assert_eq!(sx("1 + 2i"), "(+ 1 2i)");
    assert_eq!(sx("p == NULL"), "(== p NULL)");
}

#[test]
fn rejected_expressions() {
    // probe: all r(3000).
    let err = expr_err("()");
    assert!(err.message.contains("`()`"), "{err}");
    let err = expr_err("+x");
    assert!(err.message.contains("unary `+`"), "{err}");
    for src in ["x += 1", "x -= 1", "x *= 2", "x /= 2"] {
        let err = expr_err(src);
        assert!(err.message.contains("compound assignment"), "{src}: {err}");
    }
    for src in [
        "1 +",
        "(1",
        "[1]",
        "a b",
        "1 = x",
        "f(x) = 1",
        "x + 1 = 2",
        "2^--1",
    ] {
        expr_err(src);
    }
    let err = expr_err("(1 + 2");
    assert!(err.message.contains("to close `(`"), "{err}");
}

#[test]
fn extended_options_accept_c_style_forms() {
    let ext = ParseOptions::extended();
    let sx_ext = |src: &str| parse_expr_with(src, ext).unwrap().to_sexpr();
    assert_eq!(sx_ext("+x"), "(plus x)");
    assert_eq!(sx_ext("x += 1"), "(+= x 1)");
    assert_eq!(sx_ext("X[1] -= 2 * y"), "(-= (index X 1) (* 2 y))");
    assert_eq!(sx_ext("x *= y /= 2"), "(*= x (/= y 2))");
    let stmt = parse_stmt_with("for (;;) x++", ext).unwrap();
    assert!(matches!(stmt.kind, StmtKind::For { cond: None, .. }));
    assert_eq!(ParseOptions::default(), ParseOptions::stata());
    let program = parse_program_with("x += 1", ext).unwrap();
    assert_eq!(program.to_string(), "x += 1\n");
    assert!(parse_program_with("x += 1", ParseOptions::stata()).is_err());
}

// -------------------------------------------------------------------------------------------
// Assignment targets
// -------------------------------------------------------------------------------------------

#[test]
fn assignment_targets_are_lvalues() {
    for (src, expected) in [
        ("x = 1", "x"),
        // probe: a parenthesized target is fine.
        ("(x) = 3", "x"),
        ("X[1, 2] = 3", "(index X 1 2)"),
        ("X[., 1] = v", "(index X . 1)"),
        (
            "X[|1, 1 \\ 1, 2|] = (5, 6)",
            "(submatrix X (\\ (, 1 1) (, 1 2)))",
        ),
        ("s.f = 1", "(. s f)"),
        ("o.in.M[2, 1] = 9", "(index (. (. o in) M) 2 1)"),
        ("p->b = 2", "(-> p b)"),
        ("*p = 1", "(deref p)"),
        ("(*p) = 1", "(deref p)"),
        ("*p[2] = 1", "(deref (index p 2))"),
        ("(*p).b = 1", "(. (deref p) b)"),
        ("s.p->f = 1", "(-> (. s p) f)"),
        ("X[2,] = v", "(index X 2 .)"),
        ("idset[i,] = v", "(index idset i .)"),
        ("X[,j] = v", "(index X . j)"),
        ("u1ddot[2].M = v", "(. (index u1ddot 2) M)"),
        ("(*p)[i, j] = v", "(index (deref p) i j)"),
        ("arr[k]->M = v", "(-> (index arr k) M)"),
        // boottest: an assignment expression as the base of a member target.
        ("(s = smatrix()).M = X", "(. (= s (call smatrix)) M)"),
    ] {
        assert_eq!(assign_target_sexpr(src), expected, "{src}");
    }

    let StmtKind::Expr(Expr {
        kind: ExprKind::Assign { target, .. },
        ..
    }) = stmt("o.in.M[2, 1] = 9").kind
    else {
        panic!("not an assignment");
    };
    let LvalueKind::Index { base, subscript } = &target.kind else {
        panic!("{target:?}");
    };
    assert!(matches!(subscript, Subscript::Pair(..)));
    assert!(matches!(base.kind, LvalueKind::Field { .. }));

    for src in [
        "1 = x",
        "f(x) = 1",
        "X' = 1",
        "-x = 1",
        "(a, b) = 1",
        "&x = 1",
    ] {
        let err = parse_stmt(src).expect_err(src);
        assert!(err.message.contains("assignment target"), "{src}: {err}");
    }
}

#[test]
fn increment_targets_are_lvalues() {
    let expr = parse_expr("++X[1]").unwrap();
    let ExprKind::IncDec { op, target } = &expr.kind else {
        panic!("{expr:?}");
    };
    assert_eq!(*op, IncDecOp::PreIncrement);
    assert!(op.is_prefix() && op.is_increment());
    assert!(matches!(target.kind, LvalueKind::Index { .. }));
    let expr = parse_expr("i--").unwrap();
    let ExprKind::IncDec { op, target } = &expr.kind else {
        panic!("{expr:?}");
    };
    assert_eq!(*op, IncDecOp::PostDecrement);
    assert!(matches!(&target.kind, LvalueKind::Var(name) if name == "i"));
}

// -------------------------------------------------------------------------------------------
// Statements
// -------------------------------------------------------------------------------------------

#[test]
fn loops_and_conditionals() {
    let body = function_body(
        "real scalar i, n
n = 0
for (i = 1; i <= 10; i++) {
    if (mod(i, 2) == 0) continue
    if (i > 7) break
    n = n + i
}
while (n > 0) n--
do {
    n++
} while (n < 3)
for (; n < 5; ) n++
if (n == 5) {
    n = 1
}
else if (n == 6) {
    n = 2
}

else n = 3
if (n) {
    n = 4
} else {
    n = 5
}",
    );
    let kinds: Vec<&str> = body
        .iter()
        .map(|stmt| match &stmt.kind {
            StmtKind::Decl(_) => "decl",
            StmtKind::Expr(_) => "expr",
            StmtKind::For { .. } => "for",
            StmtKind::While { .. } => "while",
            StmtKind::DoWhile { .. } => "do",
            StmtKind::If { .. } => "if",
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        ["decl", "expr", "for", "while", "do", "for", "if", "if"]
    );
    let StmtKind::For {
        init,
        cond,
        step,
        body: for_body,
    } = &body[2].kind
    else {
        unreachable!()
    };
    assert_eq!(init.as_deref().map(Expr::to_sexpr).unwrap(), "(= i 1)");
    assert_eq!(cond.as_deref().map(Expr::to_sexpr).unwrap(), "(<= i 10)");
    assert_eq!(step.as_deref().map(Expr::to_sexpr).unwrap(), "(post++ i)");
    let StmtKind::Block(block) = &for_body.kind else {
        panic!("{for_body:?}");
    };
    assert_eq!(block.stmts.len(), 3);
    assert!(matches!(
        &block.stmts[0].kind,
        StmtKind::If { then_branch, else_branch: None, .. }
            if matches!(then_branch.kind, StmtKind::Continue)
    ));
    let StmtKind::For { init, step, .. } = &body[5].kind else {
        unreachable!()
    };
    assert!(init.is_none() && step.is_none());

    // `else if` chains nest, and `else` may follow a blank line (probe).
    let StmtKind::If {
        else_branch: Some(else_branch),
        ..
    } = &body[6].kind
    else {
        panic!("{:?}", body[6]);
    };
    assert!(matches!(
        &else_branch.kind,
        StmtKind::If {
            else_branch: Some(_),
            ..
        }
    ));
    assert!(matches!(
        &body[7].kind,
        StmtKind::If {
            else_branch: Some(_),
            ..
        }
    ));
}

#[test]
fn statement_terminators() {
    // probe: `;` separates statements, extra `;` are fine, `{` may share a line. Inside a
    // block, `;` is a separator, so no empty statements are kept.
    let body = function_body("x = 1; y = 2;;\nif (x) { y = 3; }\n;");
    assert_eq!(body.len(), 3);
    assert!(matches!(body[2].kind, StmtKind::If { .. }));
    // A lone `;` is an empty loop body.
    let body = function_body("while (f()) ;");
    assert!(matches!(
        &body[0].kind,
        StmtKind::While { body, .. } if matches!(body.kind, StmtKind::Empty)
    ));
    // probe: `}` does not end a statement.
    let err = assert_function_body_rejected("if (1) { x = 4 }");
    assert!(err.message.contains("before `}`"), "{err}");
    // probe: `else` cannot follow a statement on the same line.
    let err = assert_function_body_rejected("if (0) x = 1 else x = 2");
    assert!(err.message.contains("`else`"), "{err}");
    assert_function_body_rejected("x = 1 y = 2");
    // probe: `if (c) x = 1; else x = 2` is fine: the `;` ends the then-branch.
    let body = function_body("if (0) x = 1; else x = 2");
    assert!(matches!(
        body[0].kind,
        StmtKind::If {
            else_branch: Some(_),
            ..
        }
    ));
}

#[test]
fn line_continuation() {
    // probe: an expression continues after a binary operator, after `=`, inside parentheses,
    // and after a comma in declarations.
    let body = function_body(
        "real scalar a,
    b
a = 1 +
    2
b =
    3
x = f(1,
      2)
y = (1
     + 2)
z = 1, ///
    2",
    );
    assert_eq!(body.len(), 6);
    let StmtKind::Decl(decl) = &body[0].kind else {
        panic!("{:?}", body[0]);
    };
    assert_eq!(decl.names.len(), 2);
    let sexprs: Vec<String> = body[1..]
        .iter()
        .map(|stmt| match &stmt.kind {
            StmtKind::Expr(expr) => expr.to_sexpr(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        sexprs,
        [
            "(= a (+ 1 2))",
            "(= b 3)",
            "(= x (call f 1 2))",
            "(= y (+ 1 2))",
            "(= z (, 1 2))"
        ]
    );
}

#[test]
fn return_forms() {
    let body = function_body("return(4)\nreturn (4)\nreturn\nreturn;");
    let returns: Vec<Option<String>> = body
        .iter()
        .map(|stmt| match &stmt.kind {
            StmtKind::Return(value) => value.as_ref().map(Expr::to_sexpr),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        returns,
        [Some("4".to_string()), Some("4".to_string()), None, None]
    );
    let StmtKind::Return(Some(value)) = stmt("return((1, 2) \\ (3, 4))").kind else {
        panic!("not a return");
    };
    assert_eq!(value.to_sexpr(), "(\\ (, 1 2) (, 3 4))");
}

#[test]
fn rejected_returns() {
    // probe: `return x` and `return (x)*2` are r(3000).
    let err = assert_function_body_rejected("return x");
    assert!(err.message.contains("parenthesized"), "{err}");
    assert_function_body_rejected("return (x)*2");
    assert_function_body_rejected("return ()");
}

#[test]
fn rejected_loops() {
    // probe: a `for` loop needs a condition, and there is no comma operator.
    let err = assert_function_body_rejected("for (;;) x++");
    assert!(err.message.contains("condition"), "{err}");
    assert_function_body_rejected("for (i = 1, j = 10; i < j; i++) x++");
    let err = assert_function_body_rejected("break");
    assert!(err.message.contains("inside a loop"), "{err}");
    assert_function_body_rejected("if (1) continue");
    assert_function_body_rejected("do x++");
    assert_function_body_rejected("while x < 3 x++");
    // A nested loop restores the enclosing depth: `break` after the inner loop is still in
    // the outer one.
    function_body("while (1) {\n    while (0) {\n    }\n    break\n}");
}

#[test]
fn declarations() {
    let body = function_body(
        "real scalar x, y
x = 1
string matrix S
scalar k
matrix M
transmorphic t
pointer(real matrix) scalar p
pointer(real scalar function) scalar fp
pointer(pointer(real) scalar) scalar pp
pointer vector pv
struct zs scalar s
class C rowvector objs
external real matrix shared
real colvector v",
    );
    let decls: Vec<String> = body
        .iter()
        .filter_map(|stmt| match &stmt.kind {
            StmtKind::Decl(decl) => Some(format!(
                "{}{} {}",
                if decl.external { "external " } else { "" },
                decl.ty
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                decl.names
                    .iter()
                    .map(|n| n.name.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        decls,
        [
            "real scalar x,y",
            "string matrix S",
            "scalar k",
            "matrix M",
            "transmorphic t",
            "pointer(real matrix) scalar p",
            "pointer(real scalar function) scalar fp",
            "pointer(pointer(real) scalar) scalar pp",
            "pointer vector pv",
            "struct zs scalar s",
            "class C rowvector objs",
            "external real matrix shared",
            "real colvector v",
        ]
    );
    let StmtKind::Decl(decl) = &body[7].kind else {
        panic!("{:?}", body[7]);
    };
    let ty = decl.ty.as_ref().unwrap();
    assert_eq!(ty.orgtype, Some(OrgType::Scalar));
    let Some(ElType::Pointer(Some(target))) = &ty.eltype else {
        panic!("{ty:?}");
    };
    assert!(target.function);
    assert_eq!(target.ty.as_ref().unwrap().eltype, Some(ElType::Real));
}

#[test]
fn rejected_declarations() {
    // probe: no static locals and no nested function prototypes.
    let err = assert_function_body_rejected("static real scalar n");
    assert!(err.message.contains("static"), "{err}");
    let err = assert_function_body_rejected("real scalar g()");
    assert!(err.message.contains("inside a function body"), "{err}");
    // probe: declarations, `external`, `pragma`, labels, `goto`, and `return` are only
    // allowed inside functions.
    for src in [
        "real scalar x",
        "external real scalar g",
        "pragma unused x",
        "goto done",
        "done:",
        "return",
        "return(1)",
        "static real scalar f() return(1)",
        "break",
    ] {
        let err = program_err(src);
        assert_eq!(MataError::from(err).stata_rc(), 3000, "{src}");
    }
}

#[test]
fn goto_labels_and_pragmas() {
    let body = function_body(
        "pragma unused a
pragma unset b
again:
i++
if (i < 3) goto again
finish: i = 0",
    );
    assert!(matches!(
        &body[0].kind,
        StmtKind::Pragma { kind: PragmaKind::Unused, name } if name.name == "a"
    ));
    assert!(matches!(
        &body[1].kind,
        StmtKind::Pragma { kind: PragmaKind::Unset, name } if name.name == "b"
    ));
    assert!(matches!(&body[2].kind, StmtKind::Label(name) if name.name == "again"));
    assert!(matches!(
        &body[4].kind,
        StmtKind::If { then_branch, .. }
            if matches!(&then_branch.kind, StmtKind::Goto(label) if label.name == "again")
    ));
    assert!(matches!(&body[5].kind, StmtKind::Label(name) if name.name == "finish"));
    assert!(matches!(&body[6].kind, StmtKind::Expr(_)));
    // probe: a label may sit right before the closing brace.
    let body = function_body("goto done\nx = 4\ndone:");
    assert!(matches!(&body[2].kind, StmtKind::Label(name) if name.name == "done"));
    assert_function_body_rejected("pragma used x");
    assert_function_body_rejected("goto");
}

#[test]
fn version_statements() {
    let program = program("version 17\nmata set matastrict on\nvoid f()\n{\n    version 18.5\n}");
    assert!(matches!(
        &program.items[0].kind,
        ItemKind::Stmt(Stmt { kind: StmtKind::Version(Some(lit)), .. }) if lit.value == 17.0
    ));
    let body = &program.functions().next().unwrap().body.stmts;
    assert!(matches!(
        &body[0].kind,
        StmtKind::Version(Some(lit)) if lit.text == "18.5"
    ));
}

// -------------------------------------------------------------------------------------------
// Functions, structs, classes, directives
// -------------------------------------------------------------------------------------------

#[test]
fn function_definitions() {
    let program = program(
        "real matrix ols(real matrix X, real colvector y, | real scalar robust, k)
{
    return(invsym(X'X) * X'y)
}

function plain(x)
{
}

void zf() {}

real scalar one() { return(1); }

real scalar next_line()
    return(2)

transmorphic matrix C::method(real scalar i) return(i)
pointer(real scalar function) scalar getter() return(&one())
struct zs scalar make() {
    struct zs scalar s
    return(s)
}
",
    );
    let functions: Vec<_> = program.functions().collect();
    assert_eq!(functions.len(), 8);

    let ols = functions[0];
    assert_eq!(ols.name.name, "ols");
    assert_eq!(ols.return_type.as_ref().unwrap().to_string(), "real matrix");
    assert_eq!(ols.params.len(), 4);
    assert_eq!(ols.required_params(), 2);
    assert_eq!(
        ols.params
            .iter()
            .map(|p| (p.name.name.as_str(), p.optional))
            .collect::<Vec<_>>(),
        [("X", false), ("y", false), ("robust", true), ("k", true)]
    );
    // `k` inherits nothing: an untyped optional parameter.
    assert!(ols.params[3].ty.is_none());
    let StmtKind::Return(Some(value)) = &ols.body.stmts[0].kind else {
        panic!("{:?}", ols.body.stmts[0]);
    };
    // `A * X'y` is `(A * X') * y`: the implicit product is an ordinary left-associative `*`.
    assert_eq!(
        value.to_sexpr(),
        "(* (* (call invsym (* (transpose X) X)) (transpose X)) y)"
    );

    let plain = functions[1];
    assert!(plain.function_keyword && plain.return_type.is_none());
    assert!(plain.params[0].ty.is_none());
    assert!(functions[2].body.stmts.is_empty());
    assert_eq!(functions[3].body.stmts.len(), 1);
    // probe: a one-statement body may start on the next line.
    assert!(matches!(
        functions[4].body.stmts[0].kind,
        StmtKind::Return(Some(_))
    ));
    let method = functions[5];
    assert_eq!(method.class.as_ref().unwrap().name, "C");
    assert_eq!(method.name.name, "method");
    let getter = functions[6];
    let StmtKind::Return(Some(value)) = &getter.body.stmts[0].kind else {
        panic!();
    };
    assert_eq!(value.to_sexpr(), "(funcaddr one)");
    assert!(matches!(
        &functions[7].return_type.as_ref().unwrap().eltype,
        Some(ElType::Struct(name)) if name.name == "zs"
    ));
}

#[test]
fn rejected_function_headers() {
    // probe: no storage modifiers on functions, `|` at most once.
    assert!(
        program_err("static real scalar f() return(1)")
            .message
            .contains("class members")
    );
    program_err("real scalar f(| real scalar a, | real scalar b) return(1)");
    program_err("real scalar f(real scalar) return(1)");
    program_err("real scalar f(real scalar a b) return(1)");
    program_err("real scalar f()");
    program_err("real scalar f() {\n    return(1)\n");
    let err = program_err("real scalar x");
    assert!(err.message.contains("inside function bodies"), "{err}");
    // probe: an untyped `zf(x) {}` is a call followed by junk, not a definition.
    program_err("zf(x) {}");
    // A function definition inside a function body.
    let err = program_err("void f()\n{\n    function g() return(1)\n}");
    assert!(err.message.contains("top level"), "{err}");
}

#[test]
fn struct_definitions() {
    let program = program(
        "struct point {
    real scalar x, y
    pointer(struct point scalar) scalar next
    string rowvector labels
}
struct empty
{
}",
    );
    let structs: Vec<_> = program
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Struct(def) => Some(def),
            _ => None,
        })
        .collect();
    assert_eq!(structs.len(), 2);
    assert_eq!(structs[0].name.name, "point");
    assert_eq!(structs[0].fields.len(), 3);
    assert_eq!(structs[0].fields[0].names.len(), 2);
    assert_eq!(
        structs[0].fields[1].ty.to_string(),
        "pointer(struct point scalar) scalar"
    );
    assert!(structs[1].fields.is_empty());

    // probe: `extends`, `;`, and `}` on a member's line are r(3000) in a struct.
    let err = program_err("struct b extends a {\n    real scalar x\n}");
    assert!(err.message.contains("extends"), "{err}");
    let err = program_err("struct s {\n    real scalar x;\n}");
    assert!(err.message.contains("`;`"), "{err}");
    let err = program_err("struct s {\n    real scalar x }");
    assert!(err.message.contains("new line"), "{err}");
    program_err("struct s {\n    x\n}");
    program_err("void f()\n{\n    struct s {\n    }\n}");
}

#[test]
fn class_definitions() {
    let program = program(
        "class animal {
    string scalar name
    virtual string scalar sound()
    void new()
}
class dog extends animal {
public:
    real scalar legs
    final string scalar sound(), describe(| real scalar verbose)
private:
    static real scalar count
    virtual void secret()
}
string scalar dog::sound() return(\"woof\")
void dog::new()
{
    this.legs = 4
    super.new()
}",
    );
    let classes: Vec<_> = program
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Class(def) => Some(def),
            _ => None,
        })
        .collect();
    assert_eq!(classes.len(), 2);
    assert!(classes[0].extends.is_none());
    assert!(classes[0].members.iter().all(|m| m.access.is_none()));
    assert_eq!(classes[0].members[1].modifiers, [MemberModifier::Virtual]);
    assert_eq!(classes[0].members[1].declarators[0].params, Some(vec![]));
    assert!(classes[0].members[0].declarators[0].params.is_none());

    let dog = classes[1];
    assert_eq!(dog.extends.as_ref().unwrap().name, "animal");
    let summary: Vec<(Option<Access>, Vec<MemberModifier>, Vec<&str>)> = dog
        .members
        .iter()
        .map(|m| {
            (
                m.access,
                m.modifiers.clone(),
                m.declarators.iter().map(|d| d.name.name.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (Some(Access::Public), vec![], vec!["legs"]),
            (
                Some(Access::Public),
                vec![MemberModifier::Final],
                vec!["sound", "describe"]
            ),
            (
                Some(Access::Private),
                vec![MemberModifier::Static],
                vec!["count"]
            ),
            (
                Some(Access::Private),
                vec![MemberModifier::Virtual],
                vec!["secret"]
            ),
        ]
    );
    let describe = &dog.members[1].declarators[1];
    assert!(describe.params.as_ref().unwrap()[0].optional);

    let methods: Vec<_> = program.functions().collect();
    assert_eq!(methods.len(), 2);
    assert!(
        methods
            .iter()
            .all(|m| m.class.as_ref().unwrap().name == "dog")
    );
    let StmtKind::Expr(call) = &methods[1].body.stmts[1].kind else {
        panic!();
    };
    assert_eq!(call.to_sexpr(), "(call (. super new))");

    // A class-typed function is not a class definition.
    let program =
        self::program("class dog scalar make() {\n    class dog scalar d\n    return(d)\n}");
    assert_eq!(program.functions().count(), 1);

    program_err("class c {\n    real scalar x;\n}");
    program_err("class c {\n    real scalar x }");
    program_err("class c extends {\n}");
}

#[test]
fn mata_directives() {
    let program = program(
        "mata clear
mata set matastrict off
mata drop f()
x = 1",
    );
    let directives: Vec<(&str, &str)> = program
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Directive(d) => Some((d.command.as_str(), d.text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        directives,
        [
            ("clear", "clear"),
            ("set", "set matastrict off"),
            ("drop", "drop f()")
        ]
    );
    assert!(matches!(program.items[3].kind, ItemKind::Stmt(_)));
    program_err("mata");
    program_err("mata: x = 1");
    program_err("void f()\n{\n    mata clear\n}");
}

#[test]
fn top_level_statements() {
    let program = program(
        "x = 1
for (i = 1; i <= 3; i++) {
    x = x * i
}
if (x > 1) printf(\"%f\\n\", x)
{
    y = 2
}
end_marker = .",
    );
    assert_eq!(program.items.len(), 5);
    assert!(
        program
            .items
            .iter()
            .all(|item| matches!(item.kind, ItemKind::Stmt(_)))
    );
    let err = program_err("end");
    assert!(err.message.contains("`end`"), "{err}");
    program_err("else x = 1");
}

// -------------------------------------------------------------------------------------------
// Realistic programs
// -------------------------------------------------------------------------------------------

const REALISTIC: &str = r#"
mata set matastrict on

struct regresult {
    real colvector b
    real matrix V
    real scalar N, df_r
}

/* Ordinary least squares with an optional constant.
   /* nested comment */ still a comment */
struct regresult scalar ols(real matrix X, real colvector y, | real scalar addcons)
{
    struct regresult scalar r
    real matrix XX, Xc
    real colvector e
    real scalar k

    if (args() < 3) addcons = 1
    Xc = (addcons ? (X, J(rows(X), 1, 1)) : X)
    XX = invsym(Xc'Xc)
    r.b = XX * Xc'y
    e = y - Xc * r.b
    r.N = rows(Xc)
    k = cols(Xc)
    r.df_r = r.N - k
    r.V = (e'e / r.df_r) :* XX
    return(r)
}

real matrix trim_rows(real matrix X, real scalar lo, real scalar hi)
{
    real colvector keep
    real scalar i

    keep = J(rows(X), 1, 0)
    for (i = 1; i <= rows(X); i++) {
        keep[i] = (X[i, 1] >= lo & X[i, 1] <= hi)
    }
    return(select(X, keep))
}

void apply(pointer(real scalar function) scalar f, real vector v)
{
    real scalar i
    for (i = 1; i <= length(v); i++) v[i] = (*f)(v[i])
}

real scalar sq(real scalar x) return(x^2)

void demo()
{
    real matrix A
    pointer(real matrix) scalar p
    string scalar s

    A = (1, 2 \ 3, 4)
    A[|1, 1 \ 1, 2|] = (9, 9)
    p = &A
    (*p)[2, 2] = -1
    s = "result: " + strofreal(sum(A))
    printf("%s\n", s)
    apply(&sq(), A[1, .])
    if (missing(A)) {
        displayas("err")
    }
    else {
        A = A :/ max(A)
    }
    do {
        A = A :* 0.5
    } while (max(abs(A)) > 1e-3)
}
"#;

#[test]
fn parses_a_realistic_program() {
    let program = program(REALISTIC);
    let names: Vec<&str> = program.functions().map(|f| f.name.name.as_str()).collect();
    assert_eq!(names, ["ols", "trim_rows", "apply", "sq", "demo"]);
    assert!(matches!(program.items[0].kind, ItemKind::Directive(_)));
    assert!(matches!(program.items[1].kind, ItemKind::Struct(_)));

    let ols = program.functions().next().unwrap();
    let rendered: Vec<String> = ols
        .body
        .stmts
        .iter()
        .filter_map(|stmt| match &stmt.kind {
            StmtKind::Expr(expr) => Some(expr.to_sexpr()),
            _ => None,
        })
        .collect();
    assert_eq!(
        rendered,
        [
            "(= Xc (? addcons (, X (call J (call rows X) 1 1)) X))",
            "(= XX (call invsym (* (transpose Xc) Xc)))",
            "(= (. r b) (* (* XX (transpose Xc)) y))",
            "(= e (- y (* Xc (. r b))))",
            "(= (. r N) (call rows Xc))",
            "(= k (call cols Xc))",
            "(= (. r df_r) (- (. r N) k))",
            // `/` binds tighter than `*`: `e'e / df` is `e' * (e / df)`.
            "(= (. r V) (:* (* (transpose e) (/ e (. r df_r))) XX))",
        ]
    );

    let demo = program.functions().last().unwrap();
    let assign_targets: Vec<String> = demo
        .body
        .stmts
        .iter()
        .filter_map(|stmt| match &stmt.kind {
            StmtKind::Expr(Expr {
                kind: ExprKind::Assign { target, .. },
                ..
            }) => Some(target.to_sexpr()),
            _ => None,
        })
        .collect();
    assert_eq!(
        assign_targets,
        [
            "A",
            "(submatrix A (\\ (, 1 1) (, 1 2)))",
            "p",
            "(index (deref p) 2 2)",
            "s"
        ]
    );
}

#[test]
fn printing_round_trips() {
    let printed = assert_round_trip(REALISTIC);
    assert!(printed.contains("mata set matastrict on\n"));
    assert!(printed.contains(
        "struct regresult scalar ols(real matrix X, real colvector y, | real scalar addcons)\n{\n"
    ));
    assert!(printed.contains("    return(r)\n"));
    assert!(printed.contains("&sq()"));

    for src in [
        "x = -(a + b)'\ny = &(f())\nz = *p[1]\nw = (*p)[1]",
        "a = b = c ? d : e ? f : g\nh = (c ? (d ? 1 : 2) : 3)",
        "x = 2^-1^2 - -3\ny = X'X'(Z)\nk = `\"a \"quoted\" b\"'",
        "class dog extends animal {\npublic:\n    real scalar legs\nprivate:\n    static virtual void f(real x, | y)\n}",
        "void f()\n{\n    pragma unused x\n    again:\n    x++\n    if (x < 3) goto again\n    do\n        x--\n    while (x)\n    for (; x < 3; ) {\n    }\n    ;\n    return\n}",
        "version 17\nmata drop f()",
        "x = (1, 2 \\ 3, 4)[2, .]\ny = X[|1, 1 \\ 2, 2|]\nz = (*fp)(1, (2, 3))\nf(o.in.M[2, 1], p->b)",
        "x = .a\ny = 1.8x+1 + 2i + 1e-3 + .5",
    ] {
        assert_round_trip(src);
    }
}

#[test]
fn printer_braces_a_dangling_if_before_else() {
    // Build `if (a) <if (b) x = 1> else y = 2` with an unbraced inner `if`, which source text
    // cannot express directly.
    let src = "void f()\n{\n    if (a) {\n        if (b) x = 1\n    }\n    else y = 2\n}";
    let mut program = program(src);
    let ItemKind::Function(def) = &mut program.items[0].kind else {
        panic!();
    };
    let StmtKind::If { then_branch, .. } = &mut def.body.stmts[0].kind else {
        panic!();
    };
    let StmtKind::Block(block) = &then_branch.kind else {
        panic!();
    };
    let inner = block.stmts[0].clone();
    **then_branch = inner;
    let printed = program.to_string();
    let reparsed = parse_program(&printed).unwrap();
    let ItemKind::Function(def) = &reparsed.items[0].kind else {
        panic!();
    };
    // The `else` still belongs to the outer `if`.
    assert!(matches!(
        &def.body.stmts[0].kind,
        StmtKind::If { else_branch: Some(else_branch), .. }
            if matches!(else_branch.kind, StmtKind::Expr(_))
    ));
    assert_eq!(reparsed.to_string(), printed);
}

// -------------------------------------------------------------------------------------------
// Errors and recovery
// -------------------------------------------------------------------------------------------

#[test]
fn errors_report_line_and_column() {
    let src = "void f()\n{\n    x = 1 +\n}\n";
    let err = program_err(src);
    assert_eq!((err.line(), err.column()), (4, 1));
    assert_eq!(err.span.start.offset, src.find('}').unwrap());
    assert!(err.to_string().starts_with("line 4, column 1: "), "{err}");

    let err = program_err("void f()\n{\n    if (x == 1 {\n    }\n}");
    assert_eq!(err.line(), 3);
    assert!(err.message.contains("to close `(`"), "{err}");
    assert!(err.message.contains("line 3, column 8"), "{err}");

    let err = program_err("void f()\n{\n    x = 1\n");
    assert!(err.message.contains("never closed"), "{err}");
    assert_eq!((err.line(), err.column()), (2, 1));
}

#[test]
fn parse_errors_convert_to_mata_syntax_errors() {
    let err = program_err("x = (1 + ");
    let mata: MataError = err.clone().into();
    assert_eq!(mata.stata_rc(), 3000);
    assert!(matches!(&mata, MataError::Syntax(message) if message == &err.to_string()));
    assert!(mata.to_string().contains("line 1"), "{mata}");
    let std_err: &dyn std::error::Error = &err;
    assert!(!std_err.to_string().is_empty());
}

#[test]
fn recovering_parser_reports_every_error() {
    let src = "void good1()
{
    x = 1
}

void bad()
{
    y = (1 + )
    z = 2
    return x
    w = 3
}

real scalar broken(real scalar a b)
{
    q = 1
}

v = 4 4
void good2() return
";
    let output = parse_program_recovering(src);
    let lines: Vec<u32> = output.errors.iter().map(ParseError::line).collect();
    assert_eq!(lines, [8, 10, 14, 19], "{:#?}", output.errors);
    let names: Vec<&str> = output
        .program
        .functions()
        .map(|f| f.name.name.as_str())
        .collect();
    assert_eq!(names, ["good1", "bad", "good2"]);
    // `bad` keeps the statements that parsed; the body of `broken` is skipped, not parsed
    // as top-level code.
    let bad = output.program.functions().nth(1).unwrap();
    assert_eq!(bad.body.stmts.len(), 2);
    assert_eq!(output.program.items.len(), 3);

    // An unclosed `(` stops swallowing newlines at the next brace.
    let output = parse_program_recovering("void f()\n{\n    x = (1\n}\nvoid g() return\n");
    assert_eq!(output.errors.len(), 1, "{:#?}", output.errors);
    assert_eq!(output.program.functions().count(), 2);

    // Lexical and syntax errors are merged in source order.
    let output = parse_program_recovering("a = $b\nc = (1 +)\nd = `x");
    let lines: Vec<u32> = output.errors.iter().map(ParseError::line).collect();
    assert_eq!(lines, [1, 2, 3], "{:#?}", output.errors);

    // A clean program has no errors.
    let output = parse_program_recovering(REALISTIC);
    assert!(output.errors.is_empty(), "{:#?}", output.errors);
    assert_eq!(output.program, program(REALISTIC));
}

#[test]
fn recovery_never_loops() {
    for src in [
        "}",
        "}}}",
        "{",
        "((((",
        ")))",
        "void f() {",
        "struct s {",
        "class c {",
        "else",
        "if",
        "for (",
        "x = ;",
        "?:",
        "|]",
        "void f()\n{\n    }}}\n}",
    ] {
        let output = parse_program_recovering(src);
        assert!(!output.errors.is_empty(), "{src:?}");
        assert!(parse_program(src).is_err(), "{src:?}");
    }
}

#[test]
fn single_statement_entry_point() {
    assert!(matches!(stmt("real scalar x").kind, StmtKind::Decl(_)));
    assert!(matches!(stmt("return(1)").kind, StmtKind::Return(Some(_))));
    assert!(matches!(stmt("{\n    x = 1\n}").kind, StmtKind::Block(_)));
    assert!(matches!(stmt("x = 1;").kind, StmtKind::Expr(_)));
    assert!(parse_stmt("x = 1\ny = 2").is_err());
    assert!(parse_stmt("break").is_err());
    assert!(parse_expr("x = 1;").is_ok());
    assert!(parse_expr("1; 2").is_err());
}

#[test]
fn unary_ops_have_symbols() {
    assert_eq!(UnaryOp::Neg.symbol(), "-");
    assert_eq!(UnaryOp::Transpose.symbol(), "'");
    let item: &Item = &program("x = 1").items[0];
    assert_eq!(item.to_string(), "x = 1\n");
}

#[test]
fn deep_nesting_is_an_error_not_a_stack_overflow() {
    // Integration tests run on 2 MiB threads in debug builds, the tightest stack the parser
    // must survive.
    let ok = usize::try_from(MAX_NESTING).unwrap() - 8;
    for src in [
        format!("{}1{}", "(".repeat(ok), ")".repeat(ok)),
        format!("{}1{}", "f(".repeat(ok), ")".repeat(ok)),
        format!("{}1{}", "x[".repeat(ok), "]".repeat(ok)),
        format!("{}1", "c ? 1 : ".repeat(ok)),
        format!("{}1", "- ".repeat(ok)),
        format!("2^{}1", "- ".repeat(ok)),
    ] {
        parse_expr(&src).unwrap_or_else(|err| panic!("{err}"));
    }
    function_body(&format!("{}x = 1\n{}", "{\n".repeat(ok), "}\n".repeat(ok)));
    function_body(&format!("{}x = 1", "if (1) ".repeat(ok)));

    // `else if` chains and `^ -` runs are read iteratively, so their length is unbounded.
    let chain = format!(
        "if (x == 0) y = 0\n{}else y = -1",
        (1..=500)
            .map(|i| format!("else if (x == {i}) y = {i}\n"))
            .collect::<String>()
    );
    let body = function_body(&chain);
    let mut arms = 0;
    let mut stmt = &body[0];
    while let StmtKind::If { else_branch, .. } = &stmt.kind {
        arms += 1;
        stmt = else_branch.as_deref().expect("final else");
    }
    assert_eq!(arms, 501);
    // The printer keeps the chain flat, and the output re-parses to the same text.
    let printed = program(&in_function(&chain)).to_string();
    assert!(printed.contains("\n    else if (x == 500)\n        y = 500\n    else\n"));
    assert_eq!(program(&printed).to_string(), printed);
    let negations = format!("2^{}1", "- ".repeat(10_000));
    assert!(
        parse_expr(&negations).is_err(),
        "deeper than MAX_NESTING negations"
    );

    // Pathological input fails cleanly instead of overflowing the stack.
    for src in [
        format!("x = {}1{}", "(".repeat(10_000), ")".repeat(10_000)),
        format!("x = {}1{}", "f(".repeat(10_000), ")".repeat(10_000)),
        format!("x = {}1{}", "x[".repeat(10_000), "]".repeat(10_000)),
        format!("x = {}1", "c ? 1 : ".repeat(10_000)),
        format!("x = {}1", "a = ".repeat(10_000)),
        format!("{}x", "- ".repeat(10_000)),
        format!("{}x", "*".repeat(10_000)),
        format!("{}x", "!".repeat(10_000)),
        format!("{}1", "if (1) ".repeat(10_000)),
        format!("{}1", "while (1) ".repeat(10_000)),
        format!("{}{}", "{\n".repeat(10_000), "}\n".repeat(10_000)),
        format!(
            "{}real{} scalar p",
            "pointer(".repeat(10_000),
            ")".repeat(10_000)
        ),
    ] {
        let output = parse_program_recovering(in_function(&src));
        assert!(
            output
                .errors
                .iter()
                .any(|e| e.message.contains("nested too deeply")),
            "{:?}",
            output.errors.first()
        );
        assert!(parse_program(in_function(&src)).is_err());
    }
}

/// Interactive Mata reads another line while the input so far is an unfinished statement or
/// definition; complete input, and input that is wrong before its end, runs (or fails) now.
#[test]
fn is_incomplete_detects_unfinished_statements_and_definitions() {
    for src in [
        "x = (1,\n",
        "x = 1 +\n",
        "real scalar f()\n",
        "real scalar f()\n{\n    return(1)\n",
        "if (x)\n",
        "for (i = 1; i <= 3; i++)\n",
        "do {\n    x = 1\n}\n",
        "struct s\n",
        "/* comment\n",
        "x = f(1,\n2\n",
    ] {
        assert!(is_incomplete(src), "{src:?} should be incomplete");
    }
    for src in [
        "",
        "\n",
        "// comment\n",
        "x = 1\n",
        "x = (1,\n2)\n",
        "real scalar f() return(1)\n",
        "real scalar f()\n{\n    return(1)\n}\n",
        "if (x) y = 1\n",
        "x = 1 )\n",
        "}\n",
        "s = \"unterminated\n",
        "/* closed */ x = 1\n",
    ] {
        assert!(!is_incomplete(src), "{src:?} should be complete");
    }
}
