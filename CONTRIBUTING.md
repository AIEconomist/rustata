# Contributing to Rustata

The most useful thing you can send is a do-file that works in Stata and fails in Rustata, or gives different numbers. You don't need to know Rust to do that.

If you want to fix the gap yourself, you can, and you can use a coding agent to do it. The one condition is that every fix is checked against real Stata.

This guide assumes you know Stata and econometrics. It doesn't assume you know Rust.

## What you can do from your machine

| You have | You can |
|---|---|
| A do-file that breaks, on any computer | [Report the gap](#report-a-gap) |
| Rust, but no Stata, or Stata on a Mac or Windows | [Fix the gap](#fix-a-gap) and write the test. A maintainer records the Stata reference for you. |
| Linux, StataNow 19.5 and `bubblewrap` | Do all of it, including recording the reference |

Recording is Linux-only because the test harness runs both programs inside a `bubblewrap` sandbox. If you have Stata on a Mac or Windows, you can still run your do-file there by hand and put the numbers in your pull request.

## The clean-room rule

Rustata reproduces what Stata does. It never copies how StataCorp wrote it. You find out how a command behaves by running it, reading the published manuals, and reading the papers behind the estimator.

This rule is easy to break by accident. Stata installs many of its own commands as readable text files, and a coding agent looking for an answer may open them.

So please don't:

- open, search, quote or translate StataCorp's `.ado`, `.mata` or `.mlib` files
- use `viewsource`, `which` or `set trace on` to see how a command works
- commit or paste a Stata `.log` or `.smcl` file, since the header can include your name and serial number
- commit a Stata license file
- commit data or code from someone else's replication package

If you have already read StataCorp's source for a command, please don't write Rustata's version of that command. You can still report the gap and suggest test cases.

Community packages from SSC or GitHub have their own licenses, and some are GPL. Rustata is MIT/Apache-2.0, so don't copy or translate their code either. Run the package in Stata and match the results.

## Report a gap

Open a GitHub issue with a short do-file that anyone can run. Make the data inside the do-file, so it doesn't depend on a file only you have:

```stata
clear all
set obs 40
gen byte g = mod(_n, 3)
gen double x = mod(_n * 7, 11) + 0.25
gen double w = 1 + mod(_n, 4)
collapse (p50) x [aw=w], by(g)
list
```

Formulas like these are better than `runiform()`, because everyone gets the same data without worrying about seeds.

Then cut it down. Delete lines until removing one more makes the problem go away. Run what's left in Rustata:

```bash
rustata-cli run repro.do
```

In the issue, include:

1. The do-file.
2. What Stata gives: the return code, and the few numbers that matter. `display %21.0g e(rmse)` shows enough digits to compare.
3. What Rustata gives for the same lines.
4. Your versions. In Stata, run `display c(stata_version)`. For Rustata, run `rustata-cli --version`. Don't paste the output of `about`, which shows your license details.

Paste the numbers, not the log.

## Fix a gap

### 1. Set up

Install Rust with [rustup](https://rustup.rs). Fork the repository, clone your fork, and from inside it run:

```bash
git config core.hooksPath .githooks
cargo build --release --locked -p rustata-cli
```

The first line turns on the checks that run before each push. The second builds the command-line program at `target/release/rustata-cli`. The first build is slow. Later ones only rebuild what changed.

We run the test suite on Linux. On Windows, use WSL.

### 2. Write the test before the fix

A test is a short do-file plus a list of what to compare. Rustata runs it and checks the results against a **golden**, which is a saved copy of what Stata produced.

Add your test to the suite that fits, under `crates/rustata-stata-test/tests/`:

| Suite | What goes there |
|---|---|
| `data_parity` | Data cleaning, `merge`, `reshape`, `egen`, import and export |
| `estimation_parity` | Estimators, standard errors, postestimation |
| `graphics_parity` | Graphs |
| `mata_lang_parity` | Mata, programs, macros and control flow |
| `community_parity` | Community packages |

Here is a complete test for the example above:

```rust
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

#[test]
fn collapse_weighted_median_by_group() {
    let script = r#"
clear all
set obs 40
gen byte g = mod(_n, 3)
gen double x = mod(_n * 7, 11) + 0.25
gen double w = 1 + mod(_n, 4)
collapse (p50) x [aw=w], by(g)
* @OBSERVE
"#;
    let case = DiffCase::new("collapse_weighted_median_by_group", script).compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed: {e:?}"));
}
```

`* @OBSERVE` marks the point where the two programs are compared. The name passed to `DiffCase::new` becomes the golden's file name, so it has to be unique.

`compare_dataset(true)` compares the data in memory. For an estimator, compare the stored results instead:

```rust
let case = DiffCase::new("areg_cluster_example", script)
    .require_scalars(["e(N)", "e(df_r)", "e(r2)", "e(rmse)"])
    .require_matrices(["e(b)", "e(V)"])
    .require_sample(true);
```

With the two functions of `crates/rustata-stata-test/tests/common/`, a test with many scalars can take their names from the do-file: `.require_scalars(counted(167, script_scalars(script)))`, where the number is the exact count of scalars you compare, so that a deleted `scalar` line fails the test instead of dropping a comparison unnoticed.

If the correct behavior is an error, test for the error. Add `.expected_rc(198)`, for example.

### 3. Record what Stata does

You need Linux, StataNow 19.5 and `bubblewrap` for this step. Without them, skip it, put the numbers from your own Stata in the pull request, and tick the box asking a maintainer to record the golden.

```bash
RUSTATA_STATA_MODE=live RUSTATA_UPDATE_GOLDEN=1 \
  cargo test -p rustata-stata-test --test data_parity collapse_weighted_median_by_group
```

If Stata isn't at `/usr/local/stata19/stata-se` or on your `PATH` as `stata-se`, set `RUSTATA_STATA_BIN` to its full path.

Always put your test's name at the end of that command. Without it, you re-record every golden in the suite.

The golden is saved to `tests/differential/golden/`. It's written even when Rustata gets the answer wrong, so at this point the test should fail, and the message tells you what differs. Commit the golden with your test. Never edit one by hand.

Existing goldens come from StataNow/SE 19.5. If you recorded with another version, say so and a maintainer will record it again.

### 4. Fix it

Most commands live in `crates/rustata-kernel/src/`. Estimators are in `estimation/`, data commands are in `commands/`, and the code that decides which command to run is in `runtime/mod.rs`. Mata has its own crate, `crates/rustata-mata/`.

Run your test without Stata as often as you like:

```bash
cargo test -p rustata-stata-test --test data_parity collapse_weighted_median_by_group
```

If an option still isn't supported when you finish, Rustata should stop with a clear error. A wrong number is much worse than a missing feature.

### 5. Try to break your own fix

The most common problem we find in review is a fix that works for the example in the issue and nothing else. Before you open the pull request, try inputs that look different from yours:

- missing values, including `.a` to `.z`
- `if` and `in`, and a sample with no observations
- each weight type the command accepts, and one it doesn't
- factor variables, collinear regressors and groups with one observation
- string variables where numbers are expected
- the option combined with the command's other common options

Add a test for anything that turned up a difference.

Don't loosen a tolerance to make a test pass. The defaults are `1e-8` absolute and `1e-7` relative. If a result can't match that closely, for example because an optimizer stops at a slightly different point, set a wider tolerance on that one test and explain why in the pull request.

### 6. Run the full check

```bash
.githooks/pre-push
```

This checks for forbidden files, formatting and compiler warnings, then runs every test offline. It has to finish with no failures. Don't skip it with `--no-verify`.

## Using a coding agent

Agents are welcome here, and most of Rustata was written with them. They work well on this project because Stata gives a clear right answer to check against. The risk is that your machine has Stata installed, so the agent can reach files it must not read.

Paste this at the start of the session, along with your do-file:

```text
You are fixing a gap in Rustata, a Stata-compatible engine written in Rust.
Read AGENTS.md and CONTRIBUTING.md first.

Clean-room rule: learn how Stata behaves only by running do-files, or from
published manuals and papers. Never open, search, list or quote anything in the
Stata installation folder or in any StataCorp .ado, .mata or .mlib file. Never
use viewsource, which or set trace. Never read or commit Stata .log or .smcl
files. Don't look for StataCorp source online. Don't copy or translate code from
community packages.

Work in this order:
1. Write a small do-file with made-up data that shows the gap.
2. Add a differential test for it.
3. If this machine has Linux, StataNow 19.5 and bubblewrap, record the golden
   from live Stata. Otherwise stop and tell me which numbers you need from Stata.
4. Fix the engine until the test passes.
5. Try inputs that differ in structure from the example, and add tests for any
   that fail.
6. Run .githooks/pre-push and show me the result.

Never edit a golden by hand, loosen a tolerance, or delete or skip a test to get
a pass. Tell me about anything you could not check against Stata.
```

**Which model.** Use the strongest coding model you have, with its reasoning setting turned up. Current Claude Opus and GPT models are both good choices. Small, fast models tend to produce fixes that only handle the example.

**Get a second review.** Have a different model review the change before you open the pull request, or at least a new session that hasn't seen the first one's reasoning. Give it the diff and this request:

```text
Review this change to Rustata. Assume it only works for the example it was
written for. Find Stata inputs where Rustata would still give a different number,
a different return code or a different stored result. Check missing values,
if/in, weights, factor variables, collinearity and empty samples. Check that no
tolerance was loosened, no golden was edited by hand and no test was removed.
Check that nothing in it comes from StataCorp or community package source.
Give me a do-file for each problem you find.
```

Run the do-files it gives you in both programs. Reviewers can be wrong too, and Stata settles it.

You're responsible for what you submit. You should be able to say what changed and how you know it matches Stata.

## Open the pull request

Keep each pull request to one command, or one closely related group of options. The template asks for the do-file, how you checked it, and whether an agent helped.

If you want to add a whole command or package, open an issue first so we can tell you whether someone is already working on it.

## License

Rustata is licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at the user's choice. By contributing, you agree that your contribution is licensed the same way and that you have the right to submit it.
