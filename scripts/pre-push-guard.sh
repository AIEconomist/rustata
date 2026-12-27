#!/usr/bin/env bash
# Clean-room + replication-corpus data guard for pushes (called by .githooks/pre-push on EVERY push;
# the cargo gates follow, unless scripts/pre-push-receipt.sh finds that they already passed on the
# same inputs. There is no guard-only bypass).
#
# Usage (from .githooks/pre-push): pre-push-guard.sh --remote <destination-remote> [<name> <url>]
# (a bare positional <name> -- git's pre-push contract -- is accepted too).
#
# As a pre-push hook it consumes the ref updates git writes on stdin
#   <local_ref> <local_sha> <remote_ref> <remote_sha>
# and inspects, with git plumbing (NUL-delimited), EVERY commit being pushed (not only the tip):
# every blob a pushed commit introduces plus the full tree of every pushed tip. For an existing
# remote ref the pushed commits are <remote_sha>..<local_sha>. For a NEW remote ref (all-zero
# remote_sha) only commits already reachable from the DESTINATION remote's own tracking refs
# (refs/remotes/<destination>/*) are excluded -- never commits that merely exist on some other,
# unrelated remote; when the destination is empty, is a URL / not a configured remote, or has no
# local tracking refs, EVERY commit reachable from the pushed tip is inspected. Run directly (no
# ref updates on stdin) it inspects HEAD's tree, the commits of HEAD not on the given remote (any
# remote when none is given), and the index. The ref-update lines are parsed as RAW BYTES (split
# on "\n" and the ASCII space only, so a refname holding U+2028 / U+0085 is never split), and
# every exclusion -- the destination's tracking refs, or in direct mode without a destination
# every DIRECT ref under refs/remotes/ -- is passed to rev-list as a verified commit id, never as
# a refname or `--remotes` (which would re-resolve symbolic refs).
#
# Phase 1 (paths only, NO blob content is read): every inspected path is checked first and the
# guard exits non-zero IMMEDIATELY when any path is forbidden, before `git cat-file` touches a
# single blob, so the content of a file already identified as forbidden is never read.
#
# Rules (paths are matched case-insensitively for suffixes):
#   1. no Stata `.ado` / `.mata` / `.mlib` / `.lic` / `stata.lic*` / `.log` / `.smcl` file;
#   2. only candidates_frozen.json, manifest.json, denominator_log.json under
#      tests/replication_bundles/; nothing under .rustata-corpus-cache/;
#   3. tabular / archive data (.dta .xlsx .xls .ods .zip .tsv .csv) only in the fixture allowlist;
#
# Phase 2 (content): the pinned payload digests are the union of every `*sha256` recorded in
# candidates_frozen.json / manifest.json of EVERY inspected commit (plus the pushed tips and,
# in direct mode, the index), so a payload and its only pin that are both added in commit N-1
# and deleted again in commit N are still detected. ALL declared digests are protected (none is
# subtracted because the metadata happens to record the matching string verbatim).
#   4. no blob whose SHA-256 is a pinned replication-corpus payload digest (deposit file, ZIP
#      archive, ZIP member, dependency file, staged/normalized input, expected output, disk ado);
#   5. no JSON file (golden snapshots included) embedding such a payload as a byte array or a
#      string value. The ONLY exemption: the tracked bundle metadata files themselves
#      (tests/replication_bundles/{candidates_frozen,manifest,denominator_log}.json) may carry
#      the self-describing strings they pin (root-normalization lines, wrapper templates).
#   6. no golden snapshot under tests/differential/golden/ recording a listing of an installed
#      Stata file: an `.ado` header line (`*!`, which `which` and `cscript, adofile` print) or the
#      path of a file inside a Stata installation. The bare ado directories that `adopath`
#      prints are allowed;
#   7. no Crater split salt in source: crates/rustata-stata-test/ may not define
#      DEFAULT_SPLIT_SALT (a compiled-in default), and any other const/static named *SALT* there
#      may only hold the environment-variable name, the config-file path or a `test-synthetic-`
#      value. The failure names the constant, never its value.
set -euo pipefail

if ! command -v python3 >/dev/null 2>&1; then
  echo "PRE-PUSH-GUARD: python3 is required" >&2
  exit 1
fi

read -r -d '' GUARD_PY <<'PY' || true
import fnmatch
import hashlib
import json
import os
import re
import subprocess
import sys

ZERO_CHARS = set("0")
BUNDLES_DIR = "tests/replication_bundles/"
BUNDLE_METADATA = {
    "tests/replication_bundles/candidates_frozen.json",
    "tests/replication_bundles/manifest.json",
    "tests/replication_bundles/denominator_log.json",
}
MANIFESTS = (
    "tests/replication_bundles/candidates_frozen.json",
    "tests/replication_bundles/manifest.json",
)
FORBIDDEN_SUFFIXES = (".ado", ".mata", ".mlib", ".lic", ".log", ".smcl")
DATA_SUFFIXES = (".dta", ".xlsx", ".xls", ".ods", ".zip", ".tsv", ".csv")
DATA_ALLOWLIST = (
    "tests/differential/fixtures/stata_rich_types.dta",
    "tests/fixtures/projects/fe_reporting_runtime_workspace/data/public/analysis_input.csv",
    "tests/fixtures/projects/fe_reporting_workspace/data/public/analysis_input.csv",
    "tests/differential/fixtures/*",
    "crates/*/tests/fixtures/*",
)
TOP_LEVEL_FREEZE_KEYS = {"candidates_frozen_sha256", "initial_freeze_sha256"}
LICENSE_BANNER_MARKERS = (
    b"serial number:",
    b"licensed to:",
    b"single-user stata",
    b"multi-user stata",
    b"site-licensed stata",
    b"license expires",
)
GOLDEN_DIR = "tests/differential/golden/"
INSTALLED_FILE_LISTINGS = (
    ("an `.ado` header line (`*!`)", re.compile(r"^[ \t.>]*\*!|\*![ \t]*version\b", re.I | re.M)),
    (
        "the path of a file in a Stata installation",
        re.compile(
            r"\bado[/\\]+(?:base|updates|site)[/\\]+\w"
            r"|(?:/usr/local|/opt|/Applications|\b[A-Z]:[/\\]+Program Files(?: \(x86\))?)"
            r"[/\\]+Stata(?:Now)? ?\d*[/\\]+(?!ado\b)\w",
            re.I,
        ),
    ),
)
HARNESS_CRATE_DIR = "crates/rustata-stata-test/"
# Literals are matched first so that a `//` or `/*` inside one is not taken for a comment.
RUST_LITERAL_OR_COMMENT = re.compile(
    r"""\bb?r(#*)".*?"\1|'\\?"'|"(?:\\.|[^"\\])*"|//[^\n]*|/\*.*?\*/""", re.S
)
SALT_CONSTANT = re.compile(
    r"\b(?:const|static)\s+(?:mut\s+)?(\w*SALT\w*)\s*:[^=]*=\s*([^;]*)", re.I
)
PUBLIC_SALT_VALUE = re.compile(
    r'"(?:RUSTATA_CRATER_SPLIT_SALT|rustata/crater-split-salt|test-synthetic-[\w-]*)"'
)


def git(*args, data=None):
    proc = subprocess.run(["git", *args], input=data, capture_output=True)
    if proc.returncode != 0:
        raise RuntimeError(
            "git %s failed: %s"
            % (
                " ".join(a if isinstance(a, str) else a.decode("utf-8", "replace") for a in args),
                proc.stderr.decode("utf-8", "replace").strip(),
            )
        )
    return proc.stdout


def is_commit(rev):
    """Commit existence WITHOUT reading any blob (`rev-parse`, never `cat-file`)."""
    proc = subprocess.run(
        ["git", "rev-parse", "--verify", "--quiet", rev + "^{commit}"], capture_output=True
    )
    return proc.returncode == 0


def is_zero(sha):
    return set(sha) <= ZERO_CHARS


def is_sha256_hex(text):
    return len(text) == 64 and all(c in "0123456789abcdef" for c in text.lower())


def collect_digests(node, top, out):
    if isinstance(node, dict):
        for key, value in node.items():
            if top and key in TOP_LEVEL_FREEZE_KEYS:
                continue
            if key.lower().endswith("sha256") and isinstance(value, str) and is_sha256_hex(value.strip()):
                out.add(value.strip().lower())
            collect_digests(value, False, out)
    elif isinstance(node, list):
        for item in node:
            collect_digests(item, False, out)


def rev_list(*args):
    out = git("rev-list", *args).decode().split()
    return [c for c in out if c]


def parse_ls_tree(raw):
    out = []
    for entry in raw.split(b"\0"):
        if not entry:
            continue
        meta, path = entry.split(b"\t", 1)
        mode, kind, sha = meta.decode().split()
        if kind == "blob":
            out.append((path.decode("utf-8", "surrogateescape"), sha, mode))
    return out


def changed_blobs(commit):
    """(path, blob sha, mode) for every blob a commit adds or modifies (vs. each parent)."""
    raw = git("diff-tree", "-r", "-z", "--root", "-m", "--no-commit-id", "--no-renames", commit)
    fields = raw.split(b"\0")
    out = []
    i = 0
    while i < len(fields):
        meta = fields[i].decode("utf-8", "replace")
        if not meta.startswith(":"):
            i += 1
            continue
        parts = meta[1:].split()
        path = fields[i + 1].decode("utf-8", "surrogateescape")
        i += 2
        if len(parts) < 5:
            continue
        new_mode, new_sha, status = parts[1], parts[3], parts[4]
        if status.startswith("D") or is_zero(new_sha) or new_mode == "160000":
            continue
        out.append((path, new_sha, new_mode))
    return out


def tree_blobs(rev):
    return parse_ls_tree(git("ls-tree", "-r", "-z", rev))


def index_blobs():
    raw = git("ls-files", "-s", "-z")
    out = []
    for entry in raw.split(b"\0"):
        if not entry:
            continue
        meta, path = entry.split(b"\t", 1)
        mode, sha, _stage = meta.decode().split()
        if mode != "160000":
            out.append((path.decode("utf-8", "surrogateescape"), sha, mode))
    return out


def manifest_blobs(rev):
    """Blob shas of the tracked bundle manifests in commit `rev` (or the index for None),
    located with tree plumbing only."""
    if rev is None:
        raw = git("ls-files", "-s", "-z", "--", *MANIFESTS)
        out = []
        for entry in raw.split(b"\0"):
            if entry:
                meta, path = entry.split(b"\t", 1)
                out.append((path.decode("utf-8", "surrogateescape"), meta.decode().split()[1]))
        return out
    return [(path, sha) for path, sha, _mode in parse_ls_tree(git("ls-tree", "-z", rev, "--", *MANIFESTS))]


def read_blobs(shas):
    """Content of every blob (git cat-file --batch)."""
    shas = sorted(set(shas))
    if not shas:
        return {}
    proc = subprocess.run(
        ["git", "cat-file", "--batch"],
        input=("\n".join(shas) + "\n").encode(),
        capture_output=True,
    )
    if proc.returncode != 0:
        raise RuntimeError("git cat-file --batch failed")
    data = proc.stdout
    out = {}
    pos = 0
    for _ in shas:
        nl = data.index(b"\n", pos)
        header = data[pos:nl].decode().split()
        pos = nl + 1
        if len(header) < 3 or header[1] == "missing":
            continue
        size = int(header[2])
        out[header[0]] = data[pos:pos + size]
        pos += size + 1
    return out


def path_problems(path):
    lower = path.lower()
    base = lower.rsplit("/", 1)[-1]
    problems = []
    if lower.endswith(FORBIDDEN_SUFFIXES) or "stata.lic" in base:
        problems.append("forbidden Stata .ado/.mata/.mlib/.lic/.log/.smcl file")
    if lower.startswith(BUNDLES_DIR) and path not in BUNDLE_METADATA:
        problems.append(
            "only candidates_frozen.json, manifest.json, denominator_log.json may be tracked under tests/replication_bundles/"
        )
    if lower.startswith(".rustata-corpus-cache/"):
        problems.append(".rustata-corpus-cache/ must track zero files")
    if lower.endswith(DATA_SUFFIXES) and not any(
        fnmatch.fnmatchcase(path, pattern) for pattern in DATA_ALLOWLIST
    ):
        problems.append("tabular/archive data file outside the fixture allowlist")
    return problems


def json_leaves(blob):
    """`(keys, strings, byte arrays)` of a JSON blob, each distinct value once, or None when the
    blob is not JSON. A byte array is a non-empty list holding only integers 0..=255 (a boolean is
    not an integer here); any other list is walked."""
    try:
        stack = [json.loads(blob)]
    except ValueError:
        return None
    keys, strings, arrays = set(), set(), set()
    while stack:
        node = stack.pop()
        if isinstance(node, str):
            strings.add(node)
        elif isinstance(node, dict):
            keys.update(node)
            stack.extend(node.values())
        elif isinstance(node, list) and node:
            if set(map(type, node)) == {int} and min(node) >= 0 and max(node) <= 255:
                arrays.add(bytes(node))
            else:
                stack.extend(node)
    return keys, strings, arrays


def json_payload_hits(leaves, digests, strings_exempt):
    if leaves is None:
        return []
    _keys, strings, arrays = leaves
    found = [("byte array", hashlib.sha256(raw).hexdigest()) for raw in arrays]
    if not strings_exempt:
        found += [
            ("string value", hashlib.sha256(text.encode("utf-8", "surrogatepass")).hexdigest())
            for text in strings
        ]
    return sorted(hit for hit in found if hit[1] in digests)


def golden_text(blob, leaves):
    """Every text of a golden snapshot, one per line: its JSON keys, strings and byte arrays
    (captured output files; those holding a NUL are binary and skipped), or the raw blob when it
    is not JSON. No INSTALLED_FILE_LISTINGS pattern can match a newline, so one search of the
    joined text finds exactly what a search of each text would."""
    if leaves is None:
        return blob.decode("utf-8", "replace")
    keys, strings, arrays = leaves
    outputs = [raw.decode("utf-8", "replace") for raw in arrays if 0 not in raw]
    return "\n".join([*keys, *strings, *outputs])


def content_problems(path, blob, leaves):
    """Rules 6 and 7. The offending text itself is never part of a reported problem."""
    if path.lower().startswith(GOLDEN_DIR):
        text = golden_text(blob, leaves)
        return [
            "golden snapshot records %s" % what
            for what, pattern in INSTALLED_FILE_LISTINGS
            if pattern.search(text)
        ]
    if path.startswith(HARNESS_CRATE_DIR) and path.endswith(".rs"):
        code = RUST_LITERAL_OR_COMMENT.sub(
            lambda m: " " if m[0].startswith("/") else m[0], blob.decode("utf-8", "replace")
        )
        return [
            "constant %s hardcodes a Crater split salt" % name
            for name, value in SALT_CONSTANT.findall(code)
            if name.upper() == "DEFAULT_SPLIT_SALT"
            or not PUBLIC_SALT_VALUE.fullmatch(value.strip())
        ]
    return []


def destination_remote(argv):
    """Destination remote from `--remote <name>` (the hook) or git's positional `<name> <url>`."""
    if len(argv) >= 2 and argv[0] == "--remote":
        return argv[1]
    if argv and not argv[0].startswith("-"):
        return argv[0]
    return ""


def refspec_matches(pattern, ref):
    """`ref` matches the destination side of a fetch refspec: exactly, or with its single `*`
    matching any (possibly `/`-containing) string, like git's refspec globbing. Both are RAW
    BYTES (never decoded: a refname may hold any non-ASCII byte sequence)."""
    if b"*" not in pattern:
        return ref == pattern
    head, _, tail = pattern.partition(b"*")
    return len(ref) >= len(head) + len(tail) and ref.startswith(head) and ref.endswith(tail)


def configured_remotes():
    """Configured remote names as RAW BYTES. `git remote` prints one name per line and a remote
    name is a refname component (it can never hold a newline or NUL), so splitting on b"\\n" is
    exact; nothing is decoded, and no Unicode line or space separator (U+2028, U+0085, U+00A0,
    ...) splits a name."""
    return [name for name in git("remote").split(b"\n") if name]


def fetch_destinations(remote):
    """Destination patterns (raw bytes) of `remote`'s fetch refspecs (negative refspecs
    skipped); a remote without any fetch refspec maps nothing. `git config -z` terminates every
    value with NUL, so values are split exactly."""
    proc = subprocess.run(
        ["git", "config", "-z", "--get-all", b"remote." + remote + b".fetch"],
        capture_output=True,
    )
    out = []
    for spec in proc.stdout.split(b"\0"):
        spec = spec.lstrip(b"+")
        if not spec or spec.startswith(b"^") or b":" not in spec:
            continue
        dst = spec.split(b":", 1)[1]
        if dst:
            out.append(dst)
    return out


OBJECT_ID_LENGTHS = (40, 64)
HEX_DIGITS = frozenset(b"0123456789abcdef")


def is_object_id(oid):
    """A full lowercase SHA-1 (40) or SHA-256 (64) object name, as raw bytes."""
    return len(oid) in OBJECT_ID_LENGTHS and all(byte in HEX_DIGITS for byte in oid)


def tracking_ref_records(own_prefix):
    """`(symref, objecttype, objectname, refname)` RAW-BYTE records of every ref under
    `own_prefix`. Each field is terminated by NUL (`%00`; no symref, object type, object name
    or refname can contain NUL or a newline) and git ends each record with a newline, so the
    output splits exactly on b"\\0\\n" into records and each record on b"\\0" into exactly
    four fields. Nothing is decoded and nothing is split on Unicode line separators (U+2028 /
    U+2029 / U+0085 are legal inside a refname); any record that does not split exactly aborts
    the guard (fail closed)."""
    listing = git(
        "for-each-ref",
        "--format=%(symref)%00%(objecttype)%00%(objectname)%00%(refname)%00",
        own_prefix,
    )
    records = []
    if not listing:
        return records
    if not listing.endswith(b"\0\n"):
        raise RuntimeError("unexpected for-each-ref output framing: %r" % listing[-16:])
    for record in listing[: -len(b"\0\n")].split(b"\0\n"):
        fields = record.split(b"\0")
        if len(fields) != 4:
            raise RuntimeError("malformed for-each-ref record: %r" % record)
        records.append(tuple(fields))
    return records


def destination_tracking_refs(remote):
    """EXACT remote-tracking refs of the configured remote `remote` (raw bytes), as
    `(refname, commit_id)` pairs: DIRECT (non-symbolic) refs under `refs/remotes/<remote>/`
    whose object is a commit with a verified full object id, matching one of its own fetch
    refspec destinations (a symbolic ref such as `refs/remotes/<remote>/HEAD` never is one),
    minus every ref under a MORE SPECIFIC remote's `refs/remotes/<other>/` prefix or matching
    ANY other remote's fetch refspec (remote `team` never claims `refs/remotes/team/archive/*`
    of remote `team/archive`, which a `refs/remotes/team/*` glob would). A ref two remotes could
    have written is ambiguous and excluded for both: its commits are inspected, never skipped.
    Every comparison is on raw refname bytes."""
    if (
        not remote
        or remote.startswith(b"-")
        or any(c in remote for c in b"*?[\\")
        or b"\0" in remote
        or b"\n" in remote
    ):
        return []
    remotes = configured_remotes()
    if remote not in remotes:
        return []
    own_prefix = b"refs/remotes/" + remote + b"/"
    own = [d for d in fetch_destinations(remote) if d.startswith(own_prefix)]
    if not own:
        return []
    others = [r for r in remotes if r != remote]
    other_prefixes = [
        b"refs/remotes/" + r + b"/"
        for r in others
        if (b"refs/remotes/" + r + b"/").startswith(own_prefix)
    ]
    other_patterns = [d for r in others for d in fetch_destinations(r)]
    # `%(symref)` is the target of a SYMBOLIC ref (`refs/remotes/team/HEAD ->
    # refs/remotes/team/archive/main`) and empty for a direct ref. A symbolic ref resolves to
    # whatever ref it points to (another remote's, or no tracking ref at all), so it never
    # contributes an exclusion: only DIRECT tracking refs of this remote can exclude commits,
    # and only by their verified commit id (never by a refname git would re-resolve).
    out = []
    for symref, objecttype, objectname, refname in tracking_ref_records(own_prefix):
        if symref or objecttype != b"commit" or not is_object_id(objectname) or not refname:
            continue
        if (
            any(refspec_matches(d, refname) for d in own)
            and not any(refname.startswith(prefix) for prefix in other_prefixes)
            and not any(refspec_matches(d, refname) for d in other_patterns)
        ):
            out.append((refname, objectname))
    return sorted(out)


def destination_exclusions(remote):
    """rev-list exclusion of commits ALREADY on the destination remote: `--not <commit-id>...`
    over the verified commit ids of its EXACT tracking refs (`destination_tracking_refs`) when
    `remote` is a configured remote with local tracking refs, else nothing (every commit
    reachable from the pushed tip is inspected). Only full hexadecimal commit ids ever follow
    `--not` (never a refname, which git would resolve again, symbolic refs included). Commits
    that exist only on OTHER remotes (including a remote whose name extends this one,
    `team/archive` for `team`) are never excluded."""
    refs = destination_tracking_refs(os.fsencode(remote))
    return ["--not", *(oid.decode("ascii") for _, oid in refs)] if refs else []


def any_remote_exclusions():
    """Direct mode without a destination: `--not <commit-id>...` over the verified commit ids
    of EVERY direct remote-tracking ref under `refs/remotes/`, read with the same raw-byte,
    NUL-framed `for-each-ref` collector as `destination_tracking_refs` (never git's
    `--remotes`, which re-resolves symbolic refs such as `refs/remotes/x/HEAD -> refs/heads/y`
    to a LOCAL commit). Symbolic refs, non-commit objects and anything that is not a full
    40/64-hex object id are skipped, so only commits a remote-tracking ref really points at are
    excluded."""
    oids = sorted(
        {
            objectname
            for symref, objecttype, objectname, refname in tracking_ref_records(b"refs/remotes/")
            if not symref and objecttype == b"commit" and is_object_id(objectname) and refname
        }
    )
    return ["--not", *(oid.decode("ascii") for oid in oids)] if oids else []


def parse_ref_updates(raw):
    """Pre-push ref-update lines `<local ref> SP <local oid> SP <remote ref> SP <remote oid>`,
    parsed as RAW BYTES: records split on b"\\n" only (an optional trailing b"\\r" is
    dropped) and fields on the ASCII space only. Nothing is decoded and no Unicode line or
    space separator (U+2028, U+2029, U+0085, U+00A0, ...) splits a refname, which git allows
    (a refname can never hold an ASCII space or newline). Both object ids must be full
    40/64-hex ids. Returns `(updates, None)` or `(None, offending line)`."""
    updates = []
    for line in raw.split(b"\n"):
        if line.endswith(b"\r"):
            line = line[:-1]
        if not line:
            continue
        parts = line.split(b" ")
        if (
            len(parts) != 4
            or not all(parts)
            or not is_object_id(parts[1])
            or not is_object_id(parts[3])
        ):
            return None, line
        updates.append(
            (parts[0], parts[1].decode("ascii"), parts[2], parts[3].decode("ascii"))
        )
    return updates, None


def main():
    remote = destination_remote(sys.argv[1:])
    updates = []
    if not sys.stdin.isatty():
        updates, bad_line = parse_ref_updates(sys.stdin.buffer.read())
        if bad_line is not None:
            print("PRE-PUSH-GUARD: malformed ref update line: %r" % bad_line, file=sys.stderr)
            return 1

    tips = []
    commits = []
    use_index = False
    if updates:
        exclusions = destination_exclusions(remote)
        mode = "push to %r (%d ref update(s); new refs exclude %s)" % (
            remote,
            len(updates),
            "only the %d tracking ref(s) of remote %r" % (len(exclusions) - 1, remote)
            if exclusions
            else "nothing",
        )
        for local_ref, local_sha, remote_ref, remote_sha in updates:
            if is_zero(local_sha):
                continue
            tips.append(local_sha)
            if not is_zero(remote_sha) and is_commit(remote_sha):
                commits += rev_list("%s..%s" % (remote_sha, local_sha))
            else:
                commits += rev_list(local_sha, *exclusions)
    else:
        exclusions = destination_exclusions(remote) if remote else any_remote_exclusions()
        mode = "direct (HEAD + unpushed commits + index; excludes %d verified commit id(s) of %s)" % (
            max(len(exclusions) - 1, 0),
            "remote %r" % remote if remote else "direct refs/remotes/ tracking refs",
        )
        if is_commit("HEAD"):
            tips.append(git("rev-parse", "HEAD").decode().strip())
            commits += rev_list("HEAD", *exclusions)
        use_index = True
    seen = set()
    commits = [c for c in commits if not (c in seen or seen.add(c))]

    # (path, blob, where) entries to inspect (tree plumbing only: no blob content yet).
    entries = []
    for commit in commits:
        for path, sha, _mode in changed_blobs(commit):
            entries.append((path, sha, "commit %s" % commit[:12]))
    for tip in tips:
        for path, sha, _mode in tree_blobs(tip):
            entries.append((path, sha, "tree of %s" % tip[:12]))
    if use_index:
        for path, sha, _mode in index_blobs():
            entries.append((path, sha, "index"))

    # Phase 1: path rules on EVERY inspected path; any forbidden path fails the push NOW,
    # before any blob (forbidden or not) is read.
    path_failures = []
    reported = set()
    for path, _sha, where in entries:
        for problem in path_problems(path):
            key = (path, problem)
            if key not in reported:
                reported.add(key)
                path_failures.append("%s: %s (%s)" % (problem, path, where))
    if path_failures:
        print(
            "PRE-PUSH-GUARD: %s: inspected %d commit(s), %d tip tree(s) (paths only)"
            % (mode, len(commits), len(tips))
        )
        for problem in path_failures:
            print("PRE-PUSH-GUARD: " + problem, file=sys.stderr)
        print(
            "PRE-PUSH-GUARD: FAILED (%d forbidden path(s); no blob content was read)" % len(path_failures),
            file=sys.stderr,
        )
        return 1

    # Phase 2: pinned payload digests from the manifests of EVERY inspected commit, every
    # pushed tip and (direct mode) the index.
    problems = []
    manifest_specs = {}
    for rev in commits + tips:
        for path, sha in manifest_blobs(rev):
            manifest_specs.setdefault(sha, "%s at %s" % (path, rev[:12]))
    if use_index:
        for path, sha in manifest_blobs(None):
            manifest_specs.setdefault(sha, "%s at index" % path)
    digests = set()
    manifest_contents = read_blobs(manifest_specs.keys())
    for sha, label in sorted(manifest_specs.items()):
        blob = manifest_contents.get(sha)
        if blob is None:
            problems.append("cannot read %s" % label)
            continue
        try:
            collect_digests(json.loads(blob), True, digests)
        except ValueError as err:
            problems.append("cannot parse %s: %s" % (label, err))

    # Phase 3: content of every inspected blob.
    blobs = read_blobs(sha for _p, sha, _w in entries)
    hashed = {}
    inspected = set()
    for path, sha, where in entries:
        blob = blobs.get(sha)
        # The same blob at the same path (a commit and its tip tree, or HEAD and the index) can only
        # repeat the problems already reported for it.
        if blob is None or (path, sha) in inspected:
            continue
        inspected.add((path, sha))
        is_json = path.lower().endswith(".json")
        leaves = json_leaves(blob) if is_json or path.lower().startswith(GOLDEN_DIR) else None
        if sha not in hashed:
            hashed[sha] = hashlib.sha256(blob).hexdigest()
        digest = hashed[sha]
        if digest in digests:
            key = (path, "payload", digest)
            if key not in reported:
                reported.add(key)
                problems.append(
                    "blob matches pinned replication-corpus payload %s: %s (%s)" % (digest, path, where)
                )
        if path != "scripts/pre-push-guard.sh":
            lower_blob = blob.lower()
            for marker in LICENSE_BANNER_MARKERS:
                if marker in lower_blob:
                    key = (path, "license-banner", marker)
                    if key not in reported:
                        reported.add(key)
                        problems.append(
                            "blob contains forbidden Stata license/serial banner marker %r: %s (%s)"
                            % (marker.decode("ascii"), path, where)
                        )
        for problem in content_problems(path, blob, leaves):
            key = (path, "content", problem)
            if key not in reported:
                reported.add(key)
                problems.append("%s: %s (%s)" % (problem, path, where))
        if is_json and digests:
            # Exemption scoped to the tracked bundle metadata files ONLY: they record their own
            # self-describing strings verbatim. Every other JSON (goldens included) is checked
            # against the full digest set.
            strings_exempt = path in BUNDLE_METADATA
            for kind, hit in json_payload_hits(leaves, digests, strings_exempt):
                key = (path, kind, hit)
                if key not in reported:
                    reported.add(key)
                    problems.append(
                        "JSON %s embeds pinned replication-corpus payload %s: %s (%s)" % (kind, hit, path, where)
                    )

    print(
        "PRE-PUSH-GUARD: %s: inspected %d commit(s), %d tip tree(s), %d manifest blob(s), %d pinned payload digest(s)"
        % (mode, len(commits), len(tips), len(manifest_specs), len(digests))
    )
    if problems:
        for problem in problems:
            print("PRE-PUSH-GUARD: " + problem, file=sys.stderr)
        print("PRE-PUSH-GUARD: FAILED (%d problem(s))" % len(problems), file=sys.stderr)
        return 1
    print("PRE-PUSH-GUARD: passed")
    return 0


try:
    sys.exit(main())
except RuntimeError as err:
    print("PRE-PUSH-GUARD: %s" % err, file=sys.stderr)
    sys.exit(1)
PY

exec python3 -I -c "$GUARD_PY" "$@"
