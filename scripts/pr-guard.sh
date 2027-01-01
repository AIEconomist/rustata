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
#   6. a tolerance set in a test, also by calling a function that sets it. And any edit of code in
#      crates/rustata-stata-test/tests that is there already, because there are too many ways to
#      loosen a tolerance with one. New tests, files and imports beside it need no approval;
#   7. a test removed, renamed, ignored, or put under a condition;
#   8. a change to a protected path: what builds, tests and checks Rustata, and what instructs the
#      coding agents that work on it (see PROTECTED below).
#
# Rules 5 to 8 compare <head> with the commit where the pull request left `master`, as GitHub does.
# Rules 6 and 7 read the source without compiling it. They find a changed tolerance and what keeps a
# test from running, not whether a test still checks anything: that is for the review.
# What a commit contains is never printed, only where it is.
set -euo pipefail

if ! command -v python3 >/dev/null 2>&1; then
  echo "PR-GUARD: python3 is required" >&2
  exit 1
fi

read -r -d '' GUARD_PY <<'PY' || true
import argparse
import functools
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
    | crates/rustata-stata-test/(?!tests/).*        # the harness and the data it is built with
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
# In the tests that use the harness also the fields behind these calls, and their names in JSON.
HARNESS_TESTS = "crates/rustata-stata-test/tests/"
HARNESS_TOLERANCE = re.compile(
    r"\b(?:tolerances|with_output_tolerance|abs_tol|rel_tol|output_tolerances)\b"
)
TOLERANCE_KEY = re.compile(r"""["'](?:abs_tol|rel_tol|output_tolerances)\b""")
RUST_TOKEN = re.compile(
    r"""\b[bc]?r(#*)".*?"\1|'(?:\\.[^'\n]*|[^\\'\n])'|"(?:\\.|[^"\\])*"|//[^\n]*|/\*""", re.S
)
RUST_SPACE = re.compile(RUST_TOKEN.pattern + r"|\s+", re.S)
# Items that end at a `;`, whatever brackets they contain.
RUST_TO_SEMICOLON = re.compile(
    r"\s*(?:pub(?:\s*\([^)]*\))?\s+)?"
    r"(?:const(?!\s+(?:async\s+|unsafe\s+|extern\s+)*fn\b)|static|type|use)\b"
)
RUST_IMPORT = re.compile(r"((?:#\s*\[.*\]\s*)?(?:pub(?:\s*\([^)]*\))?\s+)?use )(.*);", re.S)
RUST_NAME = re.compile(
    r"\b(?:fn|const|static|type|struct|enum|union|trait|mod|macro_rules\s*!)\s+"
    r"(?!(?:fn|mut|unsafe|extern|async)\b)(\w+)"
)
# An attribute, a bracket, the end of an item, a function, or the call of a macro.
RUST_MARK = re.compile(r"#\s*(!?)\s*\[|[;(){}\[\]]|\bfn\s+(\$?\w+)|\b(\w+)\s*!(?=\s*[(\[{])")
RUST_TEST = re.compile(r"(?:::\s*)?(?:\w+\s*::\s*)*test\b(?!\s*::)")
RUST_CONDITION = re.compile(
    r"cfg\b(?!\s*\(\s*test\s*\)$)|cfg_attr\b.*\b(?:cfg|ignore|path|should_panic)\b"
    r"|(?:ignore|path|should_panic)\b",
    re.S,
)
RUST_MODULE = re.compile(r"\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:unsafe\s+)?mod\s+(\w+)\s*")
# Where cargo looks for tests by itself. Everything else needs a `mod` line that leads to it.
RUST_ROOT = re.compile(r"crates/[^/]+/(?:src/(?:lib|main)|tests/[^/]+(?:/main)?)\.rs")
# What ui/vite.config.ts and ui/playwright.config.ts run.
UI_TEST_FILE = re.compile(r"ui/(?:src/.*\.test\.tsx?|e2e/.*\.(?:test|spec)\.[cm]?[jt]sx?)")
UI_TEST = re.compile(
    r"""^[ \t]*(?:it|test)(?:\.\w+)*\s*\(\s*(?:(["'`])((?:\\.|(?!\1).)*)\1)?""", re.M
)
# The last one is a regular expression: a `/` where a value starts.
UI_TOKEN = re.compile(
    r"""(?P<comment>//[^\n]*|/\*.*?(?:\*/|\Z))"""
    r"""|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`"""
    r"""|(?<=[=(,:\[!&|?{;])[ \t]*/(?![/*])(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\n\[])+/""",
    re.S,
)
UI_SKIP_WORD = r"(?:skip|only|todo|fails|fixme|skipIf|runIf)"
UI_SKIP = re.compile(
    r"\b(?:it|test|describe|suite)(?:\.\w+)*\.%s\b|([\"'`])%s\1"
    r"|^[ \t]*(?:xit|xtest|xdescribe|fit|fdescribe)\s*\(" % (UI_SKIP_WORD, UI_SKIP_WORD),
    re.M,
)
HUNK = re.compile(rb"@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")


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


def hunks(old_oid, new_oid):
    """(first line, number of lines) before and after, for every change between two blobs."""
    diff = git(
        "diff", "--no-ext-diff", "--no-textconv", "--no-color", "--text", "--unified=0",
        "--inter-hunk-context=0", old_oid, new_oid,
    )  # fmt: skip
    # Without context, every other line starts with `+`, `-`, `\` or a word.
    found = (HUNK.match(line) for line in diff.split(b"\n"))
    return [[int(n) if n else 1 for n in hunk.groups()] for hunk in found if hunk]


def added_lines(old_oid, new_oid, blob):
    """Numbers of the lines of `blob` that start with `+` in its diff."""
    if old_oid is None:
        return set(range(1, blob.count(b"\n") + 2))
    return {
        line
        for _old, _count, first, count in hunks(old_oid, new_oid)
        for line in range(first, first + count)
    }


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
    code = "".join(out) + text[pos:]
    # `r#cfg` is the same as `cfg`.
    return code if literals else re.sub(r"\br#(?=\w)", "  ", code)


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
    attribute that ignores a test, or that puts a condition on one from inside. `mod b;` in
    `mod a { .. }` has the name `a/b`. A test depends on the conditions on itself and on the modules
    around it, and on anything else around it: a macro can drop it, and in a function it never runs.
    The call of a macro that holds a test counts as a test as well."""
    code = rust_code(text)
    tests, modules, ignored, macros = [], [], [], set()
    # Of the item being read: where it starts after its attributes, these attributes, and the
    # `#![...]` of what it is in. `around` holds the same for every open bracket, and its place.
    start, attributes, inner, around = 0, [], [], []

    def attribute(begin):
        end = parts(code, begin)[-1][1]
        return end + 1, (code[begin:end].strip(), " ".join(text[begin:end].split()))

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
            pos, (bare, words) = attribute(pos)
            within = mark[1] and around and code[around[-1][0] : around[-1][3]]
            inside = within and not RUST_MODULE.fullmatch(within)
            if ("ignore" in bare or inside) and RUST_CONDITION.match(bare):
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
                within = (RUST_MODULE.fullmatch(code, begin, end) for begin, _a, _i, end in around)
                modules.append(("/".join([m[1] for m in within if m] + [module[1]]), depends()))
            start, attributes = pos, []
    return tests, modules, ignored


@functools.cache
def rust_file(oid):
    return rust_items(read_blobs([oid])[oid].decode("utf-8", "replace"))


def module_folder(path):
    """The folder of the modules that the file `path` names."""
    folder, _, file = path.rpartition("/")
    return folder if file == "mod.rs" or RUST_ROOT.fullmatch(path) else path[: -len(".rs")]


def way_to(path, tree):
    """What the `mod` lines that lead to a file of `tree` depend on, or None if none lead there:
    then the file is not compiled, or in a way that isn't understood here."""
    if RUST_ROOT.fullmatch(path):
        return () if "/".join(path.split("/")[:2]) + "/Cargo.toml" in tree else None
    module = re.sub(r"(?:/mod)?\.rs\Z", "", path)
    folder = module
    while "/" in folder:
        folder = folder.rpartition("/")[0]
        for parent in (folder + "/lib.rs", folder + "/main.rs", folder + "/mod.rs", folder + ".rs"):
            if parent == path or parent not in tree or module_folder(parent) != folder:
                continue
            for name, on in rust_file(tree[parent][1])[1]:
                elsewhere = any(re.match(r"path\b|cfg_attr\b.*\bpath\b", words) for words in on)
                if folder + "/" + name == module and not elsewhere:
                    above = way_to(parent, tree)
                    if above is not None:
                        return above + on
    return None


def file_tests(path, old, new, before, after):
    """The tests in a file before and after, each as ((crates, name), what it depends on)."""
    # The tests of these two crates don't run with the others.
    crates = re.match(r"crates/rustata-(?:app|wasm)/|", path)[0]
    ways = [way_to(path, tree) if oid else None for oid, tree in ((old, before), (new, after))]
    out = []
    for oid, way in zip((old, new), ways):
        tests = rust_file(oid)[0] if oid else []
        out.append([((crates, name), tuple(sorted((way or ()) + on))) for name, on in tests])
    if ways[1] is None:
        # Nobody compiles this file as far as one can see. If that was so before, its own tests
        # are still as they were. Others that came here are gone.
        own = Counter(name for name, _on in out[0]) if ways[0] is None else Counter()
        kept = []
        for name, on in out[1]:
            if own[name]:
                own[name] -= 1
                kept.append((name, on))
        out[1] = kept
    return out


def tolerance_spans(pattern, code):
    """(start, end) of what sets a tolerance, with the arguments if it is a call."""
    for match in pattern.finditer(code):
        call = re.compile(r"[\s)]*\(").match(code, match.end())
        yield match.start(), parts(code, call.end())[-1][1] if call else match.end()


def helper_calls(code):
    """(start, end) wherever a test file uses one of its functions that takes a decimal number and
    sets a tolerance that isn't always the same, or hands it on to such a function."""
    variable = re.compile(r"(?<![\w.])[a-z_]\w*\b(?!\s*[(:!])")
    bodies, helpers = {}, set()
    for match in re.finditer(r"\bfn\s+(\w+)([^;{]*)\{", code):
        if re.search(r"\bf(?:32|64)\b", match[2]):
            body = code[match.end() : parts(code, match.end())[-1][1]]
            bodies[match[1]] = set(re.findall(r"\w+", body))
            for start, end in tolerance_spans(HARNESS_TOLERANCE, body):
                _name, call, values = body[start:end].partition("(")
                if not call or variable.search(values):
                    helpers.add(match[1])
    while more := {name for name, words in bodies.items() if words & helpers} - helpers:
        helpers |= more
    if helpers:
        for use in re.finditer(r"(\bfn\s+)?\b(?:%s)\b(\s*\()?" % "|".join(helpers), code):
            if not use[1]:
                yield use.start(), parts(code, use.end())[-1][1] if use[2] else use.end()


def imports(tree):
    """`a::{b, c::{d, e}}` as `a::b`, `a::c::d` and `a::c::e`."""
    start, brace, rest = tree.partition("{")
    if not brace:
        return [tree.strip()]
    within = [rest[a:b] for a, b in parts(rest, 0)]
    return [start.strip() + name for one in within if one.strip() for name in imports(one)]


def file_items(text):
    """(text, line) of every item of a Rust file with its attributes, without comments and with one
    space for any other. Every import is an item of its own."""
    code, full = rust_code(text), rust_code(text, literals=True)
    out, start, depth = [], 0, 0
    # `bare` is where the item starts after its attributes.
    bare = None
    for mark in re.finditer(r"[;(){}\[\]]|[^\s;(){}\[\]#!]|\Z", code):
        if mark[0] and mark[0] in "({[":
            depth += 1
        elif mark[0] and mark[0] in ")}]":
            depth -= 1
        elif mark[0] not in (";", "") and not depth and bare is None:
            bare = mark.start()
        ends = mark[0] == ";" or mark[0] == "}" and not RUST_TO_SEMICOLON.match(code, bare or start)
        if mark[0] and (depth or not ends):
            continue
        item = RUST_SPACE.sub(lambda m: " " if m[0].isspace() else m[0], full[start : mark.end()])
        line = code.count("\n", 0, start + len(code[start:]) - len(code[start:].lstrip())) + 1
        names = RUST_IMPORT.fullmatch(item.strip())
        out += [(names[1] + name, line) for name in imports(names[2])] if names else []
        out += [(item.strip(), line)] if item.strip() and not names else []
        start, depth, bare = mark.end(), 0, None
    return out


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


def edit_findings(files, blobs):
    """Rule 6, the second half."""
    harness = {
        path: [blobs[oid].decode("utf-8", "replace") if oid else "" for oid in (old, new)]
        for path, (old, _mode, new) in files.items()
        if path.startswith(HARNESS_TESTS) and path.endswith(".rs")
    }
    places = {new for path, (_old, _mode, new) in files.items() if path in harness}
    for path, (before, after) in harness.items():
        old, _mode, new = files[path]
        if not new:
            if old not in places:
                yield "existing test code changed or removed: %s" % shown(path)
            continue
        left = file_items(after)
        kept = Counter(item for item, _line in left)
        reported = set()
        for item, line in file_items(before):
            if kept[item] > 0:
                kept[item] -= 1
                continue
            reported.update(RUST_NAME.findall(item)[:1])
            what = "existing test code changed or removed: %s, line %d before the change"
            yield what % (shown(path), line)
        # A macro or an import can take the place of what the code there uses by that name.
        words = set(re.findall(r"\w+", rust_code(before)))
        for item, line in left:
            if kept[item] > 0:
                kept[item] -= 1
                # An import ends with the name that it brings in.
                name = RUST_NAME.search(item) or re.search(r"(\w+)$", item)
                if name and name[1] in words - reported:
                    yield "a name that existing test code uses: %s:%d" % (shown(path), line)


def module_findings(files, before, after):
    """Rule 7 for the `mod` lines of changed files: the files they lead to are still compiled, under
    the same conditions. The tests in deleted files are looked at by themselves."""
    for path, (old, _mode, new) in files.items():
        if not old or not path.endswith(".rs"):
            continue
        left = Counter(rust_file(new)[1]) if new else Counter()
        for name, _on in Counter(rust_file(old)[1]) - left:
            place = module_folder(path) + "/" + name
            there = [file for file in (place + ".rs", place + "/mod.rs") if file in before]
            ways = [(way_to(f, before), way_to(f, after)) for f in there if f in after]
            # Where a `#[path]` leads isn't followed.
            if any(None in way for way in ways) or not there:
                yield "module no longer compiled: %s" % shown(name)
            elif any(sorted(was) != sorted(now) for was, now in ways):
                yield "module under a new condition: %s" % shown(name)


def test_findings(files, blobs, on_master, before, after):
    """Rules 6 and 7. `before` and `after` are all files at both ends."""
    tests, ui_tests = (Counter(), Counter()), (Counter(), Counter())
    for path, (old, mode, new) in files.items():
        if path.lower().endswith((".md", ".json", *BINARY_SUFFIXES)) or mode == "160000":
            continue
        spans, text = [], blobs[new].decode("utf-8", "replace") if new in blobs else ""
        if path.endswith(".rs"):
            for side, found in zip(tests, file_tests(path, old, new, before, after)):
                side.update(found)
            if new:
                spans += [(*span, "test ignored") for span in rust_file(new)[2]]
        elif UI_TEST_FILE.fullmatch(path):
            for side, oid in zip(ui_tests, (old, new)):
                code = ui_code(blobs[oid].decode("utf-8", "replace"), True) if oid in blobs else ""
                # By folder, because src/ and e2e/ run on their own.
                side.update(
                    (path.split("/")[1], m[2] or "(no fixed title)") for m in UI_TEST.finditer(code)
                )
            words = re.finditer(r"\b%s\b" % UI_SKIP_WORD, ui_code(text, False))
            found = (*UI_SKIP.finditer(ui_code(text, True)), *words)
            spans += [(*m.span(), "test skipped") for m in found]
        if new is None or new in on_master:
            continue
        code, pattern = text, TOLERANCE
        if path.endswith(".rs"):
            code = rust_code(text)
            if path.startswith(HARNESS_TESTS):
                pattern = HARNESS_TOLERANCE
                found = TOLERANCE_KEY.finditer(rust_code(text, literals=True))
                found = [*(m.span() for m in found), *helper_calls(code)]
                spans += [(*span, "tolerance set") for span in found]
        spans += [(*span, "tolerance set") for span in tolerance_spans(pattern, code)]
        added = added_lines(old, new, blobs[new]) if spans else ()
        for start, end, what in spans:
            lines = range(code.count("\n", 0, start) + 1, code.count("\n", 0, end) + 2)
            line = next((n for n in lines if n in added), None)
            if line:
                yield "%s: %s:%d" % (what, shown(path), line)
    yield from edit_findings(files, blobs)
    yield from module_findings(files, before, after)

    # Names over all files: a test that only moved is still there.
    names, left = (Counter(name for name, _on in side.elements()) for side in tests)
    gone = names - left
    for _crates, name in gone:
        yield "test removed or renamed: %s" % shown(name)
    changed = {name for name, _on in tests[0] - tests[1]}
    for name, on in tests[1] - tests[0]:
        if on and name in changed and name not in gone:
            yield "test under a new condition: %s" % shown(name[1])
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
    before = [tree_entries(merge_base) for merge_base in merge_bases]
    after = tree_entries(head)
    on_master = {oid for tree in before for _mode, oid in tree.values()}
    wanted = {oid for mode, oid in after.values() if mode != "160000"}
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
        # What an ordinary commit adds was checked there.
        seen = on_master | {
            oid
            for commit, *parents in commits
            if len(parents) < 2
            for _old, _mode, oid in own[commit].values()
        }
        for tree, files in zip(before, nets):
            blobs = read_blobs(
                oid
                for old, mode, new in files.values()
                for oid in (old, new)
                if oid and mode != "160000"
            )
            # A merge can also bring back a file from before, which no commit here adds.
            others = {path: ([old], mode, new) for path, (old, mode, new) in files.items()}
            problems += header_problems(head, others, blobs, seen)
            gated += test_findings(files, blobs, on_master, tree, after)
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
