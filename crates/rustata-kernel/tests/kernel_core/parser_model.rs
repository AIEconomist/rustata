use rustata_kernel::{RestrictionKind, SourceContext, StataParser};

#[test]
fn unrestricted_parser_parses_import_regression_and_arbitrary_commands() {
    let parser = StataParser;
    let script = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "stdin".to_string(),
        },
        "import delimited \"auto.csv\", clear\nquietly regress price mpg if foreign == 1 in 1/10, vce(robust)\nsummarize price\n",
    );

    assert!(script.diagnostics.is_empty());
    assert_eq!(script.commands.len(), 3);
    assert_eq!(script.commands[0].command_id, "import_delimited");
    assert_eq!(script.commands[0].options[0].option_id, "clear");

    let regress = &script.commands[1];
    assert_eq!(regress.command_id, "regress");
    assert_eq!(regress.prefixes.len(), 1);
    assert_eq!(regress.arguments.len(), 2);
    assert_eq!(regress.restrictions.len(), 2);
    assert_eq!(regress.restrictions[0].kind, RestrictionKind::If);
    assert_eq!(regress.restrictions[1].kind, RestrictionKind::In);
    assert_eq!(regress.options.len(), 1);
    assert_eq!(regress.options[0].option_id, "vce");
    assert_eq!(regress.options[0].value_text.as_deref(), Some("robust"));

    assert_eq!(script.commands[2].command_id, "summarize");
    assert_eq!(script.commands[2].arguments[0].text, "price");
}

#[test]
fn unrestricted_parser_splits_multiple_parenthesized_and_flag_options_after_comma() {
    let parser = StataParser;
    let script = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "stdin".to_string(),
        },
        "ppmlhdfe y x1, absorb(firm) vce(cluster id) noconstant\n",
    );

    assert!(script.diagnostics.is_empty());
    assert_eq!(script.commands.len(), 1);

    let ppmlhdfe = &script.commands[0];
    assert_eq!(ppmlhdfe.command_id, "ppmlhdfe");
    assert_eq!(ppmlhdfe.options.len(), 3);
    assert_eq!(ppmlhdfe.options[0].option_id, "absorb");
    assert_eq!(ppmlhdfe.options[0].value_text.as_deref(), Some("firm"));
    assert_eq!(ppmlhdfe.options[1].option_id, "vce");
    assert_eq!(
        ppmlhdfe.options[1].value_text.as_deref(),
        Some("cluster id")
    );
    assert_eq!(ppmlhdfe.options[2].option_id, "noconstant");
    assert_eq!(ppmlhdfe.options[2].value_text, None);
}

#[test]
fn unrestricted_parser_handles_block_comments_continuations_and_expr_commas() {
    let parser = StataParser;
    let script = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "crater_real_world.do".to_string(),
        },
        "/* multi-line header with \"quotes\" and apostrophe's\n   still inside comment */\n\
         gen double z = cond(x > 0, 1, 0)\n\
         reghdfe y x ///\n\
             , absorb(firm year) ///\n\
               vce(cluster firm)\n\
         foreach v in x y {\n\
             display \"val=\" `v'\n\
         }\n",
    );

    assert!(
        script.diagnostics.is_empty(),
        "unexpected parser diagnostics: {:?}",
        script.diagnostics
    );
    assert!(script.commands.iter().any(|c| c.command_id == "reghdfe"));
    let reghdfe = script
        .commands
        .iter()
        .find(|c| c.command_id == "reghdfe")
        .unwrap();
    assert_eq!(reghdfe.options.len(), 2);

    // `/*` and `///` inside a `//` line comment must NOT open a block comment or swallow the next line.
    let script_comments =
        "// loop over raw/*.dta files\nregress y x\n// note /// not a continuation\nsummarize x\n";
    let parsed2 = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "comments.do".into(),
        },
        script_comments,
    );
    assert!(parsed2.diagnostics.is_empty());
    let ids: Vec<&str> = parsed2
        .commands
        .iter()
        .map(|c| c.command_id.as_str())
        .collect();
    assert_eq!(ids, vec!["regress", "summarize"]);
}

#[test]
fn unrestricted_parser_handles_delimit_semicolon_inline_comments_compound_quotes_and_raw_blocks() {
    let parser = StataParser;
    let script = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "crater_delimit_and_blocks.do".to_string(),
        },
        "\
* Full-line comment with \"unmatched quote and /* no block start
regress y x // inline comment with \"unmatched quote and (paren
#delimit ;
twoway (scatter y x),
    title(\"Model (1), GDP per capita\")
    note(`\"Source: \"Survey (2024)\"\"');
#delimit cr
mata:
    real matrix X
    X = st_data(., \"y x\")
    \"unclosed inside mata doesn't leak
end
input x y
    1 2
    3 4
end
drop in
summarize y
",
    );

    assert!(
        script.diagnostics.is_empty(),
        "unexpected parser diagnostics: {:?}",
        script.diagnostics
    );
    let ids: Vec<&str> = script
        .commands
        .iter()
        .map(|c| c.command_id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec!["regress", "twoway", "mata", "input", "drop", "summarize"]
    );
    let twoway = &script.commands[1];
    assert_eq!(twoway.options.len(), 2);
    assert_eq!(twoway.options[0].option_id, "title");
    assert_eq!(
        twoway.options[0].value_text.as_deref(),
        Some("\"Model (1), GDP per capita\"")
    );
    assert_eq!(twoway.options[1].option_id, "note");
}

#[test]
fn unrestricted_parser_handles_star_block_comments_raw_python_delim_abbrev_and_embedded_quotes() {
    let parser = StataParser;

    // 1. Unquoted `/*` inside a `*` line opens a multi-line block comment (matching Stata),
    //    whereas a quoted `"/*"` inside a `*` line does NOT.
    let star_block = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "star_block.do".into(),
        },
        "* note \"/*\" stays on one line\n\
         summarize x\n\
         * see data/*.dta\n\
         regress y x\n\
         end of comment */\n\
         describe y\n",
    );
    assert!(
        star_block.diagnostics.is_empty(),
        "{:?}",
        star_block.diagnostics
    );
    let ids: Vec<&str> = star_block
        .commands
        .iter()
        .map(|c| c.command_id.as_str())
        .collect();
    assert_eq!(ids, vec!["summarize", "describe"]);

    // 2. Python raw block containing `raw/*.csv` must NOT open a Stata block comment, and
    //    prefixed `quietly input` must skip data rows until `end`.
    let raw_blocks = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "raw_blocks.do".into(),
        },
        "python:\n\
         import glob\n\
         files = glob.glob(\"raw/*.csv\")\n\
         end\n\
         regress y x\n\
         quietly input a b\n\
         1 2\n\
         3 4\n\
         end\n\
         summarize a\n",
    );
    assert!(
        raw_blocks.diagnostics.is_empty(),
        "{:?}",
        raw_blocks.diagnostics
    );
    let ids2: Vec<&str> = raw_blocks
        .commands
        .iter()
        .map(|c| c.command_id.as_str())
        .collect();
    assert_eq!(ids2, vec!["python", "regress", "input", "summarize"]);

    // 3. Unterminated raw block emits `parser.unterminated_block`.
    let unterminated_block = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "unterm_block.do".into(),
        },
        "mata:\nreal scalar x\nx = 1\n",
    );
    assert!(
        unterminated_block
            .diagnostics
            .iter()
            .any(|d| d.code == "parser.unterminated_block"),
        "{:?}",
        unterminated_block.diagnostics
    );

    // 4. `#delim ;` abbreviation + distinct column/offset for multiple statements on one line.
    let semi_cols = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "semi_cols.do".into(),
        },
        "#delim ;\nregress y x; summarize x;\n#d cr\n",
    );
    assert!(
        semi_cols.diagnostics.is_empty(),
        "{:?}",
        semi_cols.diagnostics
    );
    assert_eq!(semi_cols.commands.len(), 2);
    assert_eq!(semi_cols.commands[0].span.start.column, 1);
    assert!(
        semi_cols.commands[1].span.start.column > 10,
        "second semicolon statement must start at its true column, got {:?}",
        semi_cols.commands[1].span
    );
    assert!(
        semi_cols.commands[1].span.start.byte_offset > semi_cols.commands[0].span.start.byte_offset
    );

    // 5. Quoted opening paren inside restriction does not swallow `, robust`; unterminated
    //    embedded quote produces `parser.unterminated_string`.
    let quoted_paren = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "quoted_paren.do".into(),
        },
        "regress y x if s == \"(foo\", robust\n",
    );
    assert!(
        quoted_paren.diagnostics.is_empty(),
        "{:?}",
        quoted_paren.diagnostics
    );
    assert_eq!(quoted_paren.commands[0].options.len(), 1);
    assert_eq!(quoted_paren.commands[0].options[0].option_id, "robust");

    let unterm_embedded = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "unterm_embedded.do".into(),
        },
        "twoway scatter y x, title(\"unclosed\n",
    );
    assert!(
        unterm_embedded
            .diagnostics
            .iter()
            .any(|d| d.code == "parser.unterminated_string"),
        "{:?}",
        unterm_embedded.diagnostics
    );

    // 6. Exact byte offsets under CRLF and following `/* ... */` block comments.
    let crlf_src = "#delim ;\r\n/* comment */ display 1; summarize x;\r\n";
    let crlf_parsed = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "crlf_offsets.do".into(),
        },
        crlf_src,
    );
    assert!(
        crlf_parsed.diagnostics.is_empty(),
        "{:?}",
        crlf_parsed.diagnostics
    );
    assert_eq!(crlf_parsed.commands.len(), 2);
    assert_eq!(
        crlf_parsed.commands[0].span.start.byte_offset,
        crlf_src.find("display 1").unwrap()
    );
    assert_eq!(
        crlf_parsed.commands[1].span.start.byte_offset,
        crlf_src.find("summarize x").unwrap()
    );

    // 7. Raw `python:` block closed by `end   ` (with trailing spaces) closes consistently across
    //    all passes so subsequent `#delimit ;` statements are parsed separately.
    let trailing_end = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "trailing_end.do".into(),
        },
        "python:\nx = 1\nend   \n#delimit ;\ndisplay 1; display 2;\n#delimit cr\n",
    );
    assert!(
        trailing_end.diagnostics.is_empty(),
        "{:?}",
        trailing_end.diagnostics
    );
    let ids7: Vec<&str> = trailing_end
        .commands
        .iter()
        .map(|c| c.command_id.as_str())
        .collect();
    assert_eq!(ids7, vec!["python", "display", "display"]);

    // 8. In `#delimit ;` mode, `* note; append using one.dta;` ends the `*` comment at `;`
    //    and parses `append` at its exact byte offset, and indented `mata:` records true column.
    let semi_star_src =
        "#delimit ;\n* note; append using one.dta;\n#delimit cr\n    mata:\nx = 1\nend\n";
    let semi_star = parser.parse(
        SourceContext {
            source_path: None,
            source_name: "semi_star.do".into(),
        },
        semi_star_src,
    );
    assert!(
        semi_star.diagnostics.is_empty(),
        "{:?}",
        semi_star.diagnostics
    );
    let ids8: Vec<&str> = semi_star
        .commands
        .iter()
        .map(|c| c.command_id.as_str())
        .collect();
    assert_eq!(ids8, vec!["append", "mata"]);
    assert_eq!(
        semi_star.commands[0].span.start.byte_offset,
        semi_star_src.find("append").unwrap()
    );
    assert_eq!(
        semi_star.commands[1].span.start.byte_offset,
        semi_star_src.find("mata:").unwrap()
    );
    assert_eq!(semi_star.commands[1].span.start.column, 5);
}
