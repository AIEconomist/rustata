## What this changes

<!-- Which command or option, and what a user can do now that they couldn't before. -->

Fixes #

## Do-file that shows it

<!-- Short, with made-up data. Paste numbers below, not a Stata log. -->

```stata

```

| | Before | Now | Stata |
|---|---|---|---|
| Return code | | | |
| Key result | | | |

## How it was checked against Stata

- Stata version and edition:
- New or changed tests:

Pick one:

- [ ] I recorded the goldens from live Stata.
- [ ] Please record the goldens for me. The Stata numbers above are from my own copy.
- [ ] This change doesn't affect results, so it needs no golden.

## Checklist

- [ ] I followed the [clean-room rule](https://github.com/AIEconomist/rustata/blob/HEAD/CONTRIBUTING.md#the-clean-room-rule). Nothing here comes from StataCorp or community package source, a Stata log, or someone else's replication package.
- [ ] I tried inputs that differ in structure from my example, and added tests for what I found.
- [ ] I didn't edit a golden by hand, or remove or skip a test.
- [ ] Any tolerance wider than the default is explained above.
- [ ] `.githooks/pre-push` passes, apart from any golden I've asked you to record.

## Coding agents

- [ ] No agent was used.
- [ ] An agent helped. Model:
- [ ] A different model, or a new session, reviewed the change. Model:

<!-- What did the review find, and what did you do about it? -->

## Not covered

<!-- Options that still fail, or anything you couldn't check against Stata. -->
