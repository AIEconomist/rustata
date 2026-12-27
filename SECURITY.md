# Security

If you find a security problem in Rustata or on rustata.org, please email
[aniket@rustata.org](mailto:aniket@rustata.org) rather than opening a public issue. Say what you did,
what happened and which version you used.

These are the kinds of problem that matter most:

- a file that takes control of your computer when Rustata opens it, such as a `.dta` file, a graph or
  a spreadsheet
- a web page or another user on the same machine that reaches a running `rustata serve` session
- an app update that installs without a valid signature
- a usage report that contains your data, file names or variable names

A do-file is a program. It can read and write your files, as it can in Stata, so only run do-files you
trust. That alone isn't a security problem.

Fixes go into the next release. Older betas don't get separate fixes.
