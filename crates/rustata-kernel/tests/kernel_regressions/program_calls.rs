//! From its second call on a program runs the lines that were read before instead of its text.

use rustata_kernel::{INTERRUPTED_RC, OutputSink, StataSession};

fn session() -> (tempfile::TempDir, StataSession) {
    let dir = tempfile::tempdir().unwrap();
    let session = StataSession::new(dir.path());
    (dir, session)
}

/// What `code` displays.
fn shown(session: &mut StataSession, code: &str) -> String {
    let start = session.output().len();
    session.run_script(code).unwrap();
    session.output()[start..].to_string()
}

/// Every call says the same, whether it reads the text or not, up to the line of an error.
#[test]
fn later_calls_do_what_the_first_one_did() {
    for (body, said) in [
        (
            "* a { star\n// b }\n/* c\n} d { */ display 1 /* e */ + ///\n 2 // f\ndisplay \"// g\"",
            "3\n// g\n",
        ),
        (
            "if \"`1'\" == \"x\" {\ndisplay \"if\"\n}\nelse if 0 {\ndisplay \"elseif\"\n}\n\
             else {\ndisplay \"else\"\n}\nif 0 {\nif 1 {\nbad\n}\nforeach v in 1 {\nbad\n}\n}\n\
             else display \"end\"",
            "if\nend\n",
        ),
        (
            "forvalues i = 1/2 {\nforeach v in a b {\nif \"`v'\" == \"b\" continue, break\n\
             display \"`i'`v'\"\n}\n}\nlocal j 0\nwhile `j' < 2 {\nlocal ++j\nif `j' == 1 {\n\
             continue\n}\ndisplay `j'\n}",
            "1a\n2a\n2\n",
        ),
        // The loop is read in the middle of the program, its header fails and opens nothing.
        (
            "capture noisily foreach v of nosuch a {\ndisplay \"line\"\n}\ndisplay \"behind\"",
            "foreach ... of nosuch: invalid list type",
        ),
        (
            "#delimit ;\nforeach v in 1 2 { ;\ndisplay\n`v' ;\n} ;\n#delimit cr\ndisplay 3",
            "1\n2\n3\n",
        ),
        // What a macro holds may look like a comment, a brace or a header; that is no new line.
        (
            "local open \"if 1 {\"\nlocal star \"* no\"\n`star' display 1\n`open'\ndisplay 2\n}",
            "2\n",
        ),
        (
            "display 1\nif 1 {\ndisplay 2\nerror 7\n}\ndisplay 3",
            "1\n2\n",
        ),
        ("display 1\n}\ndisplay 2", "1\nunexpected `}` at p:2"),
        (
            "display 1\nif 1 {\ndisplay 2",
            "1\n2\nunexpected end of file",
        ),
        (
            "version 7\nif 1 { display 1 }\nforvalues i = 1/2 { display `i'\n}",
            "1\n1\n2\n",
        ),
        ("if 1 {\nexit\n}\ndisplay \"not reached\"", ""),
    ] {
        let (_dir, mut session) = session();
        let definition = format!("program define p\n{body}\nend\n");
        shown(&mut session, &definition);
        let calls: Vec<String> = (0..4)
            .map(|_| shown(&mut session, "capture noisily p x\ndisplay _rc"))
            .collect();
        assert!(calls[0].starts_with(said), "{body}\n{}", calls[0]);
        for call in &calls[1..] {
            assert_eq!(*call, calls[0], "{body}");
        }
    }
}

/// A program may drop, replace and call itself; a call that is running goes on with its own lines.
#[test]
fn a_running_program_keeps_its_lines() {
    let (_dir, mut session) = session();
    let old = "program define p\nforvalues i = 1/2 {\ndisplay \"old `i' `1'\"\n\
               if `1' == 1 & `i' == 1 {\nredefine\np 5\n}\n}\nend\n";
    let helper = "program define redefine\nprogram drop p\nrun new.do\nend\n";
    std::fs::write(
        session.working_directory().join("new.do"),
        "program define p\nforvalues i = 1/2 {\ndisplay \"new `i' `1'\"\n}\nend\n",
    )
    .unwrap();
    shown(&mut session, &format!("{old}{helper}"));
    for _ in 0..3 {
        assert_eq!(shown(&mut session, "p 0"), "old 1 0\nold 2 0\n");
    }
    assert_eq!(
        shown(&mut session, "p 1"),
        "old 1 1\nnew 1 5\nnew 2 5\nold 2 1\n"
    );
    for _ in 0..3 {
        assert_eq!(shown(&mut session, "p 1"), "new 1 1\nnew 2 1\n");
    }

    // The loop of the outer call is running while the inner calls run it.
    let nested = "program define nested\nforvalues i = 1/2 {\ndisplay \"`1'`i'\"\n\
                  if `1' > 0 nested `=`1' - 1'\n}\nend\n";
    shown(&mut session, nested);
    for _ in 0..3 {
        assert_eq!(shown(&mut session, "nested 1"), "11\n01\n02\n12\n01\n02\n");
    }
}

/// What a loop's statements remember of the data ends with the call.
#[test]
fn a_loop_sees_the_data_of_its_call() {
    let (_dir, mut session) = session();
    shown(
        &mut session,
        "program define p\nforvalues i = 1/2 {\nquietly replace v = v + `i'\n\
         quietly summarize v if g == 1\ndisplay r(sum)\n}\nend\n",
    );
    for (data, said) in [
        ("generate g = 1\ngenerate v = _n", "9\n15\n"),
        (
            "generate v = _n\ngenerate str1 w = \"a\"\ngenerate g = _n > 1",
            "7\n11\n",
        ),
        ("generate double g = _n == 1\ngenerate byte v = 1", "2\n4\n"),
        ("generate v = _n\ngenerate g = 1", "9\n15\n"),
    ] {
        let code = format!("clear\nset obs 3\n{data}\np");
        let output = shown(&mut session, &code);
        assert!(output.ends_with(said), "{data}\n{output}");
    }
}

/// Cancel stops a call in the middle of its loops, and the next call runs all of them again.
#[test]
fn a_cancelled_call_leaves_the_program_whole() {
    let (_dir, mut session) = session();
    let program = "program define p\nforvalues i = 1/3 {\nforeach v in a b {\n\
                   display \"`i'`v'\"\n}\n}\ndisplay \"end\"\nend\n";
    shown(&mut session, program);
    let whole = "1a\n1b\n2a\n2b\n3a\n3b\nend\n";
    for _ in 0..3 {
        assert_eq!(shown(&mut session, "p"), whole);
        let token = session.cancel_token().clone();
        session.set_output_sink(Some(OutputSink::new(move |text| {
            if text.contains("2a") {
                token.cancel();
            }
        })));
        let start = session.output().len();
        let stopped = session.run_script("capture noisily p").unwrap_err();
        assert_eq!(stopped.rc(), INTERRUPTED_RC);
        assert!(!session.output()[start..].contains("2b"));
        session.set_output_sink(None);
        session.cancel_token().reset();
    }
}

/// Lines behind an `exit` cost a call nothing. Splitting 60,000 of them again for each of 20,000
/// calls does not end in reasonable time.
#[test]
fn a_call_does_not_read_the_whole_text_again() {
    let (_dir, mut session) = session();
    let rest = "display \"never\" // behind the exit\n".repeat(60_000);
    let program = format!("program define p\nglobal n = $n + 1\nexit\n{rest}end\n");
    shown(&mut session, &program);
    shown(&mut session, "global n 0\nforvalues i = 1/20000 {\np\n}");
    assert_eq!(session.global_macro("n"), Some("20000"));
}

/// An `.ado` program stands in the execution trace once for each content of its file, where it
/// first ran. One entry for each call would fill the memory of a long simulation.
#[test]
fn an_ado_program_is_traced_once() {
    let (dir, mut session) = session();
    let write = |name: &str, word: &str| {
        let text = format!("program define {name}\ndisplay \"{word}\"\nend\n");
        std::fs::write(dir.path().join(format!("{name}.ado")), text).unwrap();
    };
    let names = |session: &StataSession| -> Vec<String> {
        let trace = session.execution_trace();
        trace.iter().map(|entry| entry.name.clone()).collect()
    };
    write("early", "old");
    write("late", "late");
    let output = shown(
        &mut session,
        "late\nearly\nforvalues i = 1/100 {\nearly\nlate\n}",
    );
    assert_eq!(
        output,
        "late\nold\n".to_string() + &"old\nlate\n".repeat(100)
    );
    assert_eq!(names(&session), ["late", "early"]);

    write("early", "new");
    let output = shown(&mut session, "program drop early\nearly\nearly");
    assert_eq!(output, "new\nnew\n");
    assert_eq!(names(&session), ["late", "early", "early"]);
    let trace = session.execution_trace();
    assert_eq!(trace[1].source_path, trace[2].source_path);
    assert_ne!(trace[1].source_sha256, trace[2].source_sha256);

    // The old content again, and a program that is only loaded again.
    write("early", "old");
    let output = shown(&mut session, "program drop early\nearly\ndiscard\nlate");
    assert_eq!(output, "old\nlate\n");
    assert_eq!(names(&session), ["late", "early", "early"]);

    session.clear_execution_trace();
    shown(&mut session, "early\nearly");
    assert_eq!(names(&session), ["early"]);
}

/// At the end of a program the scalars and matrices go whose names start with one of its temporary
/// names, and with three or more of these names the variables, too. Names beside them stay, however
/// many others there are.
#[test]
fn temporary_names_take_only_their_own_with_them() {
    let (two, three) = (("a b", "x __000001y"), ("a b c", "x"));
    for ((names, variables), others) in [(two, 0), (three, 0), (two, 50), (three, 50)] {
        let (_dir, mut session) = session();
        let code = format!(
            "clear
quietly set obs 1
generate x = 1
forvalues i = 1/{others} {{
scalar s`i' = 1
matrix m`i' = (1)
}}
scalar __00000 = 1
scalar __0000 = 2
scalar __zz = 3
matrix __00000 = (4)
program p
tempname {names}
display \"`a' `b'\"
scalar `a' = 1
scalar `a'x = 2
scalar `b'_y = 3
scalar __00000Z = 4
matrix `b' = (5)
matrix `a'more = (6)
matrix __000 = (7)
generate `a' = 1
generate `b'y = 1
end
p
local scalars : all scalars \"__*\"
local matrices : all matrices \"__*\"
display \"`scalars'\"
display \"`matrices'\"
unab all : _all
display \"`all'\""
        );
        let said = shown(&mut session, &code);
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(
            lines,
            [
                "__000000 __000001",
                "__00000Z __zz __0000",
                "__000 __00000",
                variables,
            ],
            "{names}, {others} others"
        );
    }
}

/// A program that makes thousands of temporary names, and one that a loop calls, leave nothing.
#[test]
fn many_temporary_names_leave_nothing() {
    let (_dir, mut session) = session();
    let said = shown(
        &mut session,
        "clear
quietly set obs 1
generate x = 1
scalar kept = 1
matrix kept_matrix = (1)
program many
forvalues i = 1/3000 {
tempname s m
tempvar v
scalar `s' = `i'
scalar `s'x = `i'
matrix `m' = (`i')
if `i' <= 300 generate byte `v' = 1
}
end
program single
tempname s
scalar `s' = 1
end
many
forvalues i = 1/3 {
single
}
local scalars : all scalars
local matrices : all matrices
unab all : _all
display \"`scalars'|`matrices'|`all'\"",
    );
    assert_eq!(said, "kept|kept_matrix|x\n");
}

/// A program that a loop defines takes the place of the command that lines behind an `if` named
/// before.
#[test]
fn a_program_of_a_loop_hides_a_command_of_its_later_lines() {
    let (_dir, mut session) = session();
    let code = r"quietly set obs 20
generate double y = _n + mod(_n, 3)
generate double x = _n
local dep y
forvalues i = 1/9 {
    scalar calls = 0
    if `i' == 5 {
        program define reg
            scalar calls = calls + 1
        end
    }
    if `i' == 8 program drop reg
    if `i' > 0 quietly reg y x
    if `i' < 0 local z = 1
    else quietly reg `dep' x
    display calls
}";
    let calls = "0\n0\n0\n0\n2\n2\n2\n0\n0\n";
    assert_eq!(shown(&mut session, code), calls);
}
