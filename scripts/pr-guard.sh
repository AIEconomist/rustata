#!/usr/bin/env bash
# Guard for pull requests from outside: reads the commits of one pull request and never runs or
# checks out a file of it. .github/workflows/external-pr-guard.yml runs the copy on `master`, so a
# pull request can't change the rules that it is checked by.
#
# Usage, in a repository (bare is enough) that holds the full history of `master` and the ref
# refs/pull/<number>/head:
#
#   scripts/pr-guard.sh --base <commit of master> --head <commit> --pr <number>
#                       [--repo <owner/name>] [--approved-sha <commit>]
#                       [--require-empty-pending-goldens]
#
#   --base, --head       full commit ids. refs/pull/<number>/head has to be at --head.
#   --repo               look for an owner's approving review on GitHub, when something needs one.
#                        GH_TOKEN or GITHUB_TOKEN is used if set; reading reviews is all it needs.
#   --approved-sha       the commit an owner approved, if the caller already knows. It has to be
#                        --head: an approval of any other commit fails the guard.
#   --require-empty-pending-goldens
#                        for the last check before a merge: every golden has been recorded.
#
# These always fail:
#   1. whatever the clean-room guard of --base (scripts/pre-push-guard.sh) finds in any commit of
#      <base>..<head> or in the files at <head>. It also has to report exactly as many commits as
#      git counts there, and more than none, so a shallow fetch or lost input can't pass;
#   2. a symbolic link, a submodule or an unusual file mode, in any commit;
#   3. a line added in any commit with the header of an ado file (`*!`). Only added lines count:
#      some files on `master` contain such lines of our own;
#   4. with --require-empty-pending-goldens, an entry in tests/differential/pending_goldens.txt.
#
# These fail until an owner approves exactly <head> in a review. One more commit needs a new one:
#   5. a golden added, changed or deleted;
#   6. a tolerance set in a test;
#   7. a test removed, renamed, ignored, or put under a condition;
#   8. a change to a protected path: what builds, tests and checks Rustata, and what instructs the
#      coding agents that work on it (see PROTECTED below).
#
# Rules 5 to 8 compare <head> with the commit where the pull request left `master`, as GitHub does.
# Rules 6 and 7 read the source without compiling it. They find what sets a tolerance or keeps a
# test from running, not whether a test still checks anything: that is for the review.
# What a commit contains is never printed, only where it is.
set -euo pipefail

if ! command -v python3 >/dev/null 2>&1; then
  echo "PR-GUARD: python3 is required" >&2
  exit 1
fi

read -r -d '' GUARD_PY <<'PY' || true
import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
import urllib.request
from collections import Counter

# The people whose approval counts, by GitHub user id. A login can be given up and taken by someone
# else, and for the owner of an organization GitHub reports no more than "MEMBER".
OWNER_IDS = frozenset({16311215})

GOLDEN_DIR = "tests/differential/golden/"
PENDING_GOLDENS = "tests/differential/pending_goldens.txt"
# Never protected: where a new test goes.
OPEN_PATHS = re.compile(
    r"tests/differential/pending_goldens\.txt|crates/rustata-stata-test/tests/.*\.rs"
)
# Matched against the lower-case path, so `agents.md` counts on every file system.
PROTECTED = re.compile(
    r"""
    (?:\.github|\.githooks|scripts)/.*
    | crates/rustata-stata-test/src/.*
    | tests/replication_bundles/.*                  # lists files the clean-room guard rejects
    | crates/rustata-app/(?!src/|tests/).*          # what goes into the installers, and how
    | ui/(?!index\.html\Z)[^/]*                     # package, build and test settings
    | ui/src/test/setup\.ts                         # runs before every test of ui/
    | (?:.*/)?(?:
        \.cargo/.* | rust-toolchain(?:\.toml)? | build\.rs | cargo\.(?:toml|lock)
      | \.?(?:rustfmt|clippy)\.toml
      | package\.json | package-lock\.json | npm-shrinkwrap\.json | \.npmrc
      | tsconfig[^/]*\.json | (?:vite|vitest|playwright)\.config\.[^/]*
      | \.gitattributes | \.gitmodules              # change what git and GitHub show of a file
      | \.(?:agents|claude|codex|cursor|gemini)/.*
      | (?:agents|claude|gemini)(?:\.[^/]*)?\.md | \.mcp\.json
    )
    """,
    re.X | re.S,
)

ORDINARY_MODES = {"100644", "100755"}
MODE_NAMES = {"120000": "symbolic link", "160000": "submodule"}

# `*!` at the start of a line, of a quoted text or after a log's prompt, also as `\n*!` inside a
# string. Not `**bold**!`, `/*! a licence */` or `(a*b)*!c`.
ADO_HEADER = re.compile(rb"(?<![\w*/.,;:)\]}!?])\*!|\\[nrt]\*!|\*![ \t]*version\b", re.I)
# In an image or a font the two bytes also occur by chance, so there some text has to follow.
ADO_HEADER_IN_BINARY = re.compile(rb"\*![ \t]*[\x20-\x7e]{6}")
BINARY_SUFFIXES = (
    ".dta", ".gif", ".gz", ".icns", ".ico", ".jpeg", ".jpg", ".ods", ".pdf", ".png", ".ttf",
    ".wasm", ".webp", ".woff", ".woff2", ".xls", ".xlsx", ".zip",
)  # fmt: skip

TOLERANCE = re.compile(r"(?:\.|::)\s*(?:tolerances|with_output_tolerance)\b")
# In the tests of the harness also the fields behind these calls, and their names in JSON.
HARNESS = "crates/rustata-stata-test/"
HARNESS_TOLERANCE = re.compile(
    r"\b(?:tolerances|with_output_tolerance|abs_tol|rel_tol|output_tolerances)\b"
)
TOLERANCE_KEY = re.compile(r"""["'](?:abs_tol|rel_tol|output_tolerances)\b""")
# A name used as a value: not a field, a call or a path.
RUST_VALUE = re.compile(
    r"(?<![\w.])(?!(?:None|as|else|f64|if|mut|self)\b)[A-Za-z_]\w*\b(?!\s*(?:\(|::|!))"
)
RUST_TOKEN = re.compile(
    r"""\b[bc]?r(#*)".*?"\1|'(?:\\.[^'\n]*|[^\\'\n])'|"(?:\\.|[^"\\])*"|//[^\n]*|/\*""", re.S
)
# An attribute, a bracket, the end of an item, a function, or the call of a macro.
RUST_MARK = re.compile(r"#\s*(!?)\s*\[|[;(){}\[\]]|\bfn\s+(\$?\w+)|\b(\w+)\s*!(?=\s*[(\[{])")
RUST_TEST = re.compile(r"(?:::\s*)?(?:\w+\s*::\s*)*test\b(?!\s*::)")
RUST_CONDITION = re.compile(
    r"cfg\b(?!\s*\(\s*test\s*\)$)|cfg_attr\b.*\b(?:cfg|ignore|path)\b|ignore\b|path\b", re.S
)
RUST_MODULE = re.compile(r"\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:unsafe\s+)?mod\s+(\w+)\s*")
# What cargo compiles without a `mod` line for it.
RUST_ROOT = re.compile(r"(?:.*/)?(?:src/(?:lib|main|bin/[^/]+)|tests/[^/]+(?:/main)?)\.rs")
UI_TEST_FILE = re.compile(r"ui/.*\.(?:test|spec)\.[cm]?[jt]sx?")
UI_TEST = re.compile(
    r"""^[ \t]*(?:it|test)(?:\.\w+)*\s*\(\s*(?:(["'`])((?:\\.|(?!\1).)*)\1)?""", re.M
)
UI_TOKEN = re.compile(
    r""""(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`|//[^\n]*|/\*.*?(?:\*/|\Z)""", re.S
)
UI_SKIP_WORD = r"(?:skip|only|todo|fails|fixme|skipIf|runIf)"
UI_SKIP = re.compile(
    r"\b(?:it|test|describe|suite)(?:\.\w+)*\.%s\b|([\"'`])%s\1"
    r"|^[ \t]*(?:xit|xtest|xdescribe|fit|fdescribe)\s*\(" % (UI_SKIP_WORD, UI_SKIP_WORD),
    re.M,
)
HUNK = re.compile(rb"@@ -\d+(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")


class Stop(Exception):
    """The pull request can't be checked, which fails it."""


def shown(text):
    """Text from a pull request, fit for a public log: on one line, and no command to the runner."""
    text = text.encode("utf-8", "surrogateescape").decode("utf-8", "backslashreplace")
    text = "".join(c if c.isprintable() else c.encode("unicode_escape").decode() for c in text)
    return text[:300].replace("##[", "# #[")


def git(*args, data=None):
    proc = subprocess.run(["git", *args], input=data, capture_output=True)
    if proc.returncode != 0:
        raise Stop("git %s failed: %s" % (args[0], proc.stderr.decode("utf-8", "replace").strip()))
    return proc.stdout


def commit_id(rev):
    """The full id of a commit, or None. Never fetches anything."""
    proc = subprocess.run(
        ["git", "rev-parse", "--verify", "--quiet", "--end-of-options", rev + "^{commit}"],
        capture_output=True,
    )
    return proc.stdout.decode().strip() if proc.returncode == 0 else None


def tree_entries(rev, *paths):
    """path -> (mode, object id) of every file in a commit."""
    out = {}
    for entry in git("ls-tree", "-r", "-z", "--full-tree", rev, "--", *paths).split(b"\0"):
        if entry:
            meta, path = entry.split(b"\t", 1)
            mode, _kind, oid = meta.decode().split()
            out[path.decode("utf-8", "surrogateescape")] = (mode, oid)
    return out


def changes(old, new):
    """path -> (old id or None, new mode, new id or None) of every file that differs."""
    raw = git("diff-tree", "-r", "-z", "--no-renames", "--no-commit-id", old, new).split(b"\0")
    out = {}
    for meta, path in zip(raw[::2], raw[1::2]):
        old_mode, mode, old_oid, oid, _status = meta.decode().lstrip(":").split()
        out[path.decode("utf-8", "surrogateescape")] = (
            None if set(old_mode) == {"0"} else old_oid,
            mode,
            None if set(mode) == {"0"} else oid,
        )
    return out


def read_blobs(oids):
    """Content of every blob. One that is missing stops the guard."""
    oids = sorted(set(oids))
    data = git("cat-file", "--batch", data="".join(oid + "\n" for oid in oids).encode())
    out, pos = {}, 0
    for oid in oids:
        end = data.index(b"\n", pos)
        header = data[pos:end].decode().split()
        if len(header) != 3 or header[:2] != [oid, "blob"]:
            raise Stop("object %s is missing here: fetch the full history" % oid)
        pos = end + 1 + int(header[2]) + 1
        out[oid] = data[end + 1 : pos - 1]
    return out


def require_blobs(oids):
    """The clean-room guard passes over a blob that it can't read, so all have to be here."""
    asked = "".join(oid + "\n" for oid in sorted(set(oids))).encode()
    for line in git("cat-file", "--batch-check", data=asked).decode().splitlines():
        if line.split()[1:2] != ["blob"]:
            raise Stop("object %s is missing here: fetch the full history" % line.split()[0])


def added_lines(old_oid, new_oid, blob):
    """Numbers of the lines of `blob` that start with `+` in its diff."""
    if old_oid is None:
        return set(range(1, blob.count(b"\n") + 2))
    diff = git(
        "diff", "--no-ext-diff", "--no-textconv", "--no-color", "--text", "--unified=0",
        "--inter-hunk-context=0", old_oid, new_oid,
    ).split(b"\n")  # fmt: skip
    out, pos = set(), 0
    while pos < len(diff):
        hunk = HUNK.match(diff[pos])
        pos += 1
        if not hunk:
            continue
        old_left, line, new_left = (int(n) if n else 1 for n in hunk.groups())
        while old_left or new_left:
            kind = diff[pos][:1]
            pos += 1
            if kind == b"\\":
                continue
            if kind == b"+":
                out.add(line)
            if kind != b"-":
                line, new_left = line + 1, new_left - 1
            if kind != b"+":
                old_left -= 1
    return out


def blank(text):
    return re.sub(r"[^\n]", " ", text)


def rust_code(text, literals=False):
    """Rust source with spaces for its comments, and for its literals unless they are wanted.
    Every character keeps its place."""
    out, pos = [], 0
    while token := RUST_TOKEN.search(text, pos):
        end = token.end()
        if token[0] == "/*":
            depth = 1
            while depth and (edge := re.compile(r"/\*|\*/").search(text, end)):
                depth += 1 if edge[0] == "/*" else -1
                end = edge.end()
            end = len(text) if depth else end
        found = text[token.start() : end]
        out += [text[pos : token.start()], found if literals and found[0] != "/" else blank(found)]
        pos = end
    return "".join(out) + text[pos:]


def ui_code(text, literals):
    """The same for a test of ui/. A literal over several lines always goes: it can hide tests."""
    return UI_TOKEN.sub(
        lambda m: m[0] if literals and m[0][0] != "/" and "\n" not in m[0] else blank(m[0]), text
    )


def parts(code, pos):
    """(start, end) of what stands between the commas in the bracket that opens before `pos`."""
    out, start, depth = [], pos, 0
    for mark in re.compile(r"[(){}\[\],]").finditer(code, pos):
        if not depth and mark[0] in ",)}]":
            out.append((start, mark.start()))
            start = mark.end()
            if mark[0] != ",":
                return out
        elif mark[0] != ",":
            depth += 1 if mark[0] in "({[" else -1
    return [*out, (start, len(code))]


def rust_items(text):
    """Tests and `mod name;` lines, each as (name, what it depends on), and (start, end) of every
    attribute that ignores a test. A test depends on the conditions on itself and on the modules
    around it, and on anything else around it: a macro can drop it, and in a function it never runs.
    The call of a macro that holds a test counts as a test as well."""
    code = rust_code(text)
    tests, modules, ignored, macros = [], [], [], set()
    # Of the item being read: where it starts after its attributes, these attributes, and the
    # `#![...]` of what it is in. `around` holds the same for every open bracket, and its place.
    start, attributes, inner, around = 0, [], [], []

    def depends():
        out = []
        for begin, outer, own, end in [*around, (0, attributes, inner, 0)]:
            header = " ".join(code[begin:end].split())
            if header and not RUST_MODULE.fullmatch(header):
                out.append(header)
            # The code without literals shows what is a condition, the text which one.
            out += [words for bare, words in outer + own if RUST_CONDITION.match(bare)]
        return tuple(sorted(out))

    pos = 0
    while mark := RUST_MARK.search(code, pos):
        pos, kind = mark.end(), mark[0][0]
        if kind == "#":
            pos = parts(code, pos)[-1][1] + 1
            bare = code[mark.end() : pos - 1].strip()
            words = " ".join(text[mark.end() : pos - 1].split())
            if "ignore" in bare and RUST_CONDITION.match(bare):
                ignored.append((mark.start(), pos))
            if mark[1]:
                inner = [*inner, (bare, words)]
            else:
                attributes = [*attributes, (bare, words)]
            start = pos
        elif mark[2]:
            if any(RUST_TEST.match(bare) for bare, _words in attributes):
                tests.append((mark[2], depends()))
                for begin, _outer, _own, end in around:
                    macro = re.match(r"\s*macro_rules\s*!\s*(\w+)", code[begin:end])
                    macros.update(macro.groups() if macro else ())
        elif mark[3]:
            if mark[3] in macros:
                opening = re.compile(r"\s*.").match(code, pos).end()
                names = " ".join(re.compile(r"[\s\w,]*").match(code, opening)[0].split())
                tests.append(("%s!(%s)" % (mark[3], names.rstrip(" ,")), depends()))
        elif kind in "({[":
            around.append((start, attributes, inner, mark.start()))
            start, attributes, inner = pos, [], []
        elif kind in ")}]":
            if around:
                start, attributes, inner, _place = around.pop()
            if kind == "}":
                start, attributes = pos, []
        else:
            module = RUST_MODULE.fullmatch(code, start, mark.start())
            if module:
                modules.append((module[1], depends()))
            start, attributes = pos, []
    return tests, modules, ignored


def module_files(path, name):
    """Where the source of `mod name;` in the file `path` can be."""
    folder, _, file = path.rpartition("/")
    return {
        "%s/%s%s" % (place, name, end)
        for place in (folder, folder + "/" + file[: -len(".rs")])
        for end in (".rs", "/mod.rs")
    }


def other_place(path):
    """`x/mod.rs` for `x.rs`, and the other way round."""
    return path[: -len("/mod.rs")] + ".rs" if path.endswith("/mod.rs") else path[:-3] + "/mod.rs"


def compiled_files(files):
    """Of `files`, path -> (whether it is new, names of the modules in it), those that are still
    compiled as far as the pull request shows: all but new ones that nothing mentions."""
    out = {path for path, (new, _names) in files.items() if not new or RUST_ROOT.fullmatch(path)}
    while True:
        named = (module_files(path, name) for path in out for name in files[path][1])
        more = (set().union(*named) & set(files)) - out
        if not more:
            return out
        out |= more


def tolerance_spans(code):
    """(start, end) of what sets a tolerance in a test of the harness: the calls and the fields,
    then the definitions of the names used there and, if such a name is a parameter of a function
    or a closure, the values that its callers give."""
    spans, values, seen, places = [], [], set(), {}
    for match in HARNESS_TOLERANCE.finditer(code):
        call = re.compile(r"[\s)]*\(").match(code, match.end())
        end = re.compile(r"[^;{}]*").match(code, match.end()).end()
        given = parts(code, call.end()) if call else [(match.end(), end)]
        spans.append((match.start(), given[-1][1]))
        values += given
    for match in re.finditer(r"\bfn\s+(\w+)[^(;{]*\(|\blet\s+(\w+)\s*=\s*(?:move\s+)?\|", code):
        text, pos = code, match.end()
        if match[2]:
            text, pos = code[pos : code.find("|", pos)] + ")", 0
        for place, (start, end) in enumerate(parts(text, pos) if values else ()):
            name = re.match(r"\s*(?:mut\s+)?(\w+)\s*(?::|$)", text[start:end])
            if name:
                places.setdefault(name[1], set()).add((match[1] or match[2], place))
    while values:
        start, end = values.pop()
        for name in set(RUST_VALUE.findall(code[start:end])) - seen:
            seen.add(name)
            definition = (
                r"\b(?:const|static|let)\b[^=;]*\b%s\b[^=;]*=[^;]*|\b%s\s*[-+*/]?=(?!=)[^;]*"
            )
            spans += [m.span() for m in re.finditer(definition % (name, name), code)]
            for function, place in places.get(name, ()):
                for call in re.finditer(r"(?<!fn )\b%s\s*\(" % function, code):
                    given = parts(code, call.end())[place : place + 1]
                    spans += given
                    values += given
    return spans


def clean_room_problems(base, head, pr, count):
    """Rule 1: runs the clean-room guard as it is at `base` and checks what it says it read."""
    guard = git("cat-file", "blob", base + ":scripts/pre-push-guard.sh")
    update = "refs/pull/%s/head %s refs/heads/master %s\n" % (pr, head, base)
    # It knows a pinned file by the lists in the commits that it reads. This line has it read the
    # files at `base` too, so a pull request can't take a file off the list and then add it.
    update += "refs/heads/master %s refs/heads/master %s\n" % (base, base)
    with tempfile.TemporaryDirectory() as folder:
        script = os.path.join(folder, "pre-push-guard.sh")
        with open(script, "wb") as file:
            file.write(guard)
        proc = subprocess.run(["bash", script], input=update.encode(), capture_output=True)
    if proc.returncode != 0:
        print("PR-GUARD: the clean-room guard of %s says:" % base[:12])
        for line in proc.stderr.decode("utf-8", "surrogateescape").splitlines()[:200]:
            print("  | " + shown(line))
        return ["the clean-room guard failed (see above)"]
    # Its standard output holds no text of the pull request.
    said = proc.stdout.decode("utf-8", "replace").splitlines()
    read = [
        (int(m[1]), int(m[2]))
        for m in (
            re.match(
                r"PRE-PUSH-GUARD: push to .*\(2 ref update\(s\).*\): "
                r"inspected (\d+) commit\(s\), (\d+) tip tree\(s\)",
                line,
            )
            for line in said
        )
        if m
    ]
    if read != [(count, 2)] or said[-1:] != ["PRE-PUSH-GUARD: passed"]:
        return [
            "the clean-room guard has to read %d commit(s) and the files of 2, but reports %s"
            % (count, " and ".join("%d and %d" % r for r in read) or "no pushed commit")
        ]
    print("PR-GUARD: the clean-room guard of %s read all %d commit(s)" % (base[:12], count))
    return []


def own_changes(commit, parents):
    """path -> (ids before, mode, id) of what a commit itself brings in: for a merge, only what
    differs from every parent. The rest of a merge comes from commits that are checked as well, or
    from `master`."""
    empty = git("hash-object", "-t", "tree", "--stdin", data=b"").decode().strip()
    per_parent = [changes(parent, commit) for parent in parents or [empty]]
    return {
        path: ([c[path][0] for c in per_parent], mode, oid)
        for path, (_old, mode, oid) in per_parent[0].items()
        if all(path in c for c in per_parent)
    }


def mode_problems(where, files):
    """Rule 2."""
    for path, (_old, mode, oid) in files.items():
        if oid is not None and mode not in ORDINARY_MODES:
            kind = MODE_NAMES.get(mode, "file with the mode " + mode)
            yield "%s: %s (%s)" % (kind, shown(path), where)


def header_problems(commit, files, blobs, on_master):
    """Rule 3."""
    for path, (olds, mode, oid) in files.items():
        if oid is None or mode not in ORDINARY_MODES or oid in on_master:
            continue
        binary = path.lower().endswith(BINARY_SUFFIXES)
        pattern = ADO_HEADER_IN_BINARY if binary else ADO_HEADER
        # Text in UTF-16 has a NUL beside every letter.
        lines = enumerate(blobs[oid].split(b"\n"), 1)
        hits = {n for n, line in lines if pattern.search(line.replace(b"\0", b""))}
        for old in olds if hits else ():
            hits &= added_lines(old, oid, blobs[oid])
        for line in sorted(hits):
            yield "header of an ado file (`*!`) on an added line: %s:%d (commit %s)" % (
                shown(path), line, commit[:12],
            )  # fmt: skip


def path_findings(files):
    """Rules 5 and 8."""
    for path, (old, _mode, new) in files.items():
        what = "added" if old is None else "deleted" if new is None else "changed"
        if path.lower().startswith(GOLDEN_DIR):
            yield "golden %s: %s" % (what, shown(path))
        elif PROTECTED.fullmatch(path.lower()) and not OPEN_PATHS.fullmatch(path):
            yield "protected path %s: %s" % (what, shown(path))


def test_findings(files, blobs, on_master):
    """Rules 6 and 7."""
    # path -> (its tests, its modules), before and after.
    rust = ({}, {})
    ui_tests = (Counter(), Counter())
    for path, (old, mode, new) in files.items():
        if path.lower().endswith((".md", ".json", *BINARY_SUFFIXES)) or mode == "160000":
            continue
        is_rust, is_ui_test = path.endswith(".rs"), UI_TEST_FILE.fullmatch(path)
        text, ignored = "", []
        for side, oid in enumerate((old, new)):
            if oid not in blobs:
                continue
            text = blobs[oid].decode("utf-8", "replace")
            if is_rust:
                *rust[side][path], ignored = rust_items(text)
            elif is_ui_test:
                # By folder, because only the tests in ui/src run in every check.
                ui_tests[side].update(
                    (path.split("/")[1], m[2] or "(no fixed title)")
                    for m in UI_TEST.finditer(ui_code(text, literals=True))
                )
        if new is None or new in on_master:
            continue
        code = rust_code(text) if is_rust else text
        spans = [(start, end, "test ignored") for start, end in ignored]
        if is_rust and path.startswith(HARNESS):
            found = tolerance_spans(code)
            found += [m.span() for m in TOLERANCE_KEY.finditer(rust_code(text, literals=True))]
        else:
            found = [(m.start(), parts(code, m.end())[0][1]) for m in TOLERANCE.finditer(code)]
        spans += [(start, end, "tolerance set") for start, end in found]
        if is_ui_test:
            words = re.finditer(r"\b%s\b" % UI_SKIP_WORD, ui_code(text, literals=False))
            spans += [(*m.span(), "test skipped") for m in (*UI_SKIP.finditer(text), *words)]
        added = added_lines(old, new, blobs[new]) if spans else ()
        for start, end, what in spans:
            end = start + len(code[start:end].rstrip())
            start = end - len(code[start:end].lstrip())
            lines = range(code.count("\n", 0, start) + 1, code.count("\n", 0, end) + 2)
            line = next((n for n in lines if n in added), None)
            if line:
                yield "%s: %s:%d" % (what, shown(path), line)

    # Names over all files: a test that only moved is still there, if its new file is compiled.
    deleted = {path for path, (_old, _mode, new) in files.items() if new is None}
    compiled = compiled_files(
        {
            path: (
                files[path][0] is None and other_place(path) not in deleted,
                [name for name, _on in modules],
            )
            for path, (_tests, modules) in rust[1].items()
        }
    )
    # The tests of a module that went with its file are missing by themselves.
    gone = Counter(
        name
        for path, (_tests, modules) in rust[0].items()
        for name, _on in modules
        if module_files(path, name) & deleted
    )
    for kind, what in enumerate(("test removed or renamed", "module no longer compiled")):
        before = Counter(item for found in rust[0].values() for item in found[kind])
        after = Counter(item for path in compiled for item in rust[1][path][kind])
        names, left = (Counter(name for name, _on in c.elements()) for c in (before, after))
        for name in names - left - (gone if kind else Counter()):
            yield "%s: %s" % (what, shown(name))
        for name, on in after - before:
            if on and name in names and name not in names - left:
                yield "%s under a new condition: %s" % (what.split()[0], shown(name))
    for _folder, title in ui_tests[0] - ui_tests[1]:
        yield "ui test removed or renamed: %s" % shown(title)


def pending_goldens(head):
    """Entries of the list, read the way the test harness reads it."""
    entry = tree_entries(head, PENDING_GOLDENS)
    if not entry:
        return []
    if list(entry) != [PENDING_GOLDENS]:
        raise Stop("%s is not a file" % PENDING_GOLDENS)
    _mode, oid = entry[PENDING_GOLDENS]
    lines = (line.strip() for line in read_blobs([oid])[oid].split(b"\n"))
    return [line for line in lines if line and not line.startswith(b"#")]


def approved_on_github(repo, pr, head):
    """Whether the last verdict of an owner approves exactly `head`. Comments are no verdict."""
    api = os.environ.get("GITHUB_API_URL") or "https://api.github.com"
    token = os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN")
    verdicts = {}
    for page in range(1, 101):
        request = urllib.request.Request(
            "%s/repos/%s/pulls/%s/reviews?per_page=100&page=%d" % (api.rstrip("/"), repo, pr, page),
            headers={"Accept": "application/vnd.github+json", "User-Agent": "rustata-pr-guard"},
        )
        if token:
            request.add_unredirected_header("Authorization", "Bearer " + token)
        with urllib.request.urlopen(request, timeout=30) as response:
            reviews = json.load(response)
        # Oldest first.
        for review in reviews:
            reviewer = (review.get("user") or {}).get("id")
            if reviewer in OWNER_IDS and review["state"] in (
                "APPROVED", "CHANGES_REQUESTED", "DISMISSED",
            ):  # fmt: skip
                verdicts[reviewer] = (review["state"], review["commit_id"])
        if not reviews:
            return ("APPROVED", head) in verdicts.values()
    raise Stop("the pull request has too many reviews to read")


def arguments():
    parser = argparse.ArgumentParser(prog="pr-guard.sh", allow_abbrev=False)
    parser.add_argument("--base", required=True)
    parser.add_argument("--head", required=True)
    parser.add_argument("--pr", required=True)
    parser.add_argument("--repo")
    parser.add_argument("--approved-sha")
    parser.add_argument("--require-empty-pending-goldens", action="store_true")
    options = parser.parse_args()
    for name in ("base", "head", "approved_sha"):
        value = getattr(options, name)
        if value is not None and not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", value):
            parser.error("--%s takes a full commit id" % name.replace("_", "-"))
    if not re.fullmatch(r"[1-9][0-9]{0,9}", options.pr):
        parser.error("--pr takes the number of a pull request")
    if options.repo is not None and not re.fullmatch(r"[\w.-]+/[\w.-]+", options.repo, re.A):
        parser.error("--repo takes <owner>/<name>")
    return options


def report(title, problems, limit=100):
    print("PR-GUARD: " + title)
    for problem in problems[:limit]:
        print("PR-GUARD:   - " + problem)
    if len(problems) > limit:
        print("PR-GUARD:   - and %d more" % (len(problems) - limit))


def main():
    options = arguments()
    base, head, pr = options.base, options.head, options.pr

    if git("rev-parse", "--is-shallow-repository").strip() != b"false":
        raise Stop("this clone is shallow, so commits are missing: fetch the full history")
    for name, rev in (("--base", base), ("--head", head)):
        if commit_id(rev) != rev:
            raise Stop("%s %s is not a commit in this repository" % (name, rev))
    at = commit_id("refs/pull/%s/head" % pr)
    if at is None:
        raise Stop("refs/pull/%s/head is not here: fetch it first" % pr)
    if at != head:
        raise Stop("pull request %s is at %s now, not at %s" % (pr, at, head))
    count = int(git("rev-list", "--count", "%s..%s" % (base, head)))
    if count < 1:
        raise Stop("no commit to check between %s and %s" % (base, head))
    merge_bases = subprocess.run(
        ["git", "merge-base", "--all", base, head], capture_output=True
    ).stdout.decode().split()  # fmt: skip
    if not merge_bases:
        raise Stop("the pull request shares no history with the base")
    print("PR-GUARD: pull request %s, %d commit(s): %s..%s" % (pr, count, base[:12], head[:12]))

    commits = [
        line.split()
        for line in git("rev-list", "--parents", "%s..%s" % (base, head)).decode().splitlines()
    ]
    own = {commit: own_changes(commit, parents) for commit, *parents in commits}
    # More than one merge base is rare; then whatever differs from any of them counts.
    nets = [changes(merge_base, head) for merge_base in merge_bases]
    on_master = {oid for rev in merge_bases for _mode, oid in tree_entries(rev).values()}
    wanted = {oid for mode, oid in tree_entries(head).values() if mode != "160000"}
    for files in own.values():
        wanted |= {oid for _old, mode, oid in files.values() if oid and mode != "160000"}
    require_blobs(wanted)

    problems = clean_room_problems(base, head, pr, count)
    readable = not problems
    for commit, files in own.items():
        problems += mode_problems("commit " + commit[:12], files)
    for files in nets:
        problems += mode_problems("files at " + head[:12], files)
    gated = [finding for files in nets for finding in path_findings(files)]

    # What the clean-room guard rejects is not read any further.
    if readable:
        blobs = read_blobs(
            oid
            for files in own.values()
            for _old, mode, oid in files.values()
            if oid and mode in ORDINARY_MODES
        )
        for commit, files in own.items():
            problems += header_problems(commit, files, blobs, on_master)
        seen = on_master | set(blobs)
        for files in nets:
            blobs = read_blobs(
                oid
                for old, mode, new in files.values()
                for oid in (old, new)
                if oid and mode != "160000"
            )
            # A merge can also bring back a file from before, which no commit here adds.
            others = {path: ([old], mode, new) for path, (old, mode, new) in files.items()}
            problems += header_problems(head, others, blobs, seen)
            gated += test_findings(files, blobs, on_master)
        pending = pending_goldens(head)
        print("PR-GUARD: %d golden(s) still to be recorded" % len(pending))
        if options.require_empty_pending_goldens and pending:
            problems.append(
                "%s has to be empty before the merge: %d entries" % (PENDING_GOLDENS, len(pending))
            )
    else:
        print("PR-GUARD: the content of the files was not checked any further")

    if options.approved_sha not in (None, head):
        problems.append(
            "the approval is for %s, not for %s" % (options.approved_sha[:12], head[:12])
        )
    problems = list(dict.fromkeys(problems))
    gated = list(dict.fromkeys(gated))
    if gated:
        if options.approved_sha == head or (
            options.repo and approved_on_github(options.repo, pr, head)
        ):
            report("an owner approved %s, which includes:" % head[:12], gated)
        else:
            report("needs an owner's approval of %s:" % head[:12], gated)
            print("PR-GUARD: An owner approves this exact commit in a review and runs this check")
            print("PR-GUARD: again. If you didn't mean to change one of these, please undo it.")
            problems.append("%d change(s) need an owner's approval" % len(gated))
    if problems:
        report("FAILED:", problems)
        return 1
    print("PR-GUARD: passed")
    return 0


# Only objects that are here count: no replacements, and no fetch behind our back.
os.environ.update(GIT_NO_REPLACE_OBJECTS="1", GIT_NO_LAZY_FETCH="1")
sys.stdout.reconfigure(errors="backslashreplace", line_buffering=True)
try:
    sys.exit(main())
except (Stop, OSError, ValueError, KeyError, IndexError) as error:
    print("PR-GUARD: FAILED: %s" % shown("%s" % error or type(error).__name__))
    sys.exit(1)
PY

exec python3 -I -c "$GUARD_PY" "$@"
