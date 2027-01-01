//! `preserve` and `restore` with several data frames: each snapshot belongs to the data frame that
//! was the current one, and comes back there at the end of the program.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn check(case_id: &str, script: &str) {
    let do_file = "preserve\nquietly replace x = 9\nframe change b\nquietly replace y = 8\n";
    let case = DiffCase::new(case_id, script)
        .with_input_file("sub.do", do_file.into())
        .compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{case_id}: {err}"));
}

/// Black-box Stata 19.5: programs that end in another data frame, `restore` there, frames that are
/// renamed, replaced, dropped or made again, and the same outside of programs.
#[test]
fn snapshots_belong_to_their_data_frame() {
    let script = r#"
clear all
file open o using out.txt, write text replace
program say
file write o `"`0'"' _n
end
* every frame: names, rows, sum of the first variable, changed flag
program all
local now `c(frame)'
local text `0' now `now'
foreach f in default b c {
capture confirm frame `f'
if _rc {
local text `text' | `f' none
continue
}
frame `f' {
local n = _N
local names
capture unab names : _all
local first : word 1 of `names'
local s .
if "`first'" != "" & `n' > 0 {
quietly summarize `first'
local s = r(sum)
}
local text `text' | `f' `n' <`names'> `s' `=c(changed)'
}
}
file write o `"`text'"' _n
end
program fresh
frame change default
capture restore, not
capture frame drop b
capture frame drop c
clear
quietly set obs 6
generate x = _n
frame create b
frame b: quietly set obs 2
frame b: generate y = 1
end

program g1
preserve
generate new = 1
frame change b
end
fresh
g1
all g1
program g2
frame change b
preserve
drop y
generate z = 3
frame change default
drop x
end
fresh
g2
all g2
program g3
preserve
generate new = 1
frame change b
capture restore
say g3 restore in the other `=_rc'
all g3 inside
frame change default
capture restore
say g3 restore at home `=_rc'
all g3 home
end
fresh
g3
all g3
program g4
preserve
quietly replace x = 5
frame change b
preserve
quietly replace y = 5
frame change default
all g4 inside
end
fresh
g4
all g4
program g5
frame create c
frame change c
quietly set obs 3
generate w = 2
preserve
quietly replace w = 7
frame change default
frame drop c
end
fresh
capture g5
say g5 `=_rc'
all g5
program g6
frame b: preserve
frame b: quietly replace y = 9
quietly replace x = 9
all g6 inside
frame b: capture restore
say g6 `=_rc'
all g6 after
capture restore
say g6 other `=_rc'
end
fresh
capture noisily g6
all g6
program g7
preserve
quietly replace x = 9
capture frame rename default d2
say g7 rename `=_rc' `c(frame)'
end
fresh
frame change b
program g8
preserve
quietly replace y = 9
frame rename b c
say g8 `c(frame)'
end
g8
all g8
* the frame is replaced or dropped and made again
program g9
frame b: preserve
frame copy default b, replace
all g9 inside
end
fresh
capture noisily g9
say g9 `=_rc'
all g9
program g10
frame change b
preserve
frame change default
frame drop b
frame create b
frame b: quietly set obs 4
frame b: generate q = 1
all g10 inside
end
fresh
capture noisily g10
say g10 `=_rc'
all g10
* restore options and the program around it
program inner
capture restore
say inner restore `=_rc'
capture preserve
say inner preserve `=_rc'
quietly replace x = -1
end
program g11
preserve
quietly replace x = 9
inner
all g11 after inner
end
fresh
g11
all g11
program g12
preserve
quietly replace x = 9
frame change b
capture restore, not
say g12 not in the other `=_rc'
capture restore, preserve
say g12 preserve in the other `=_rc'
frame change default
quietly replace x = 8
restore, preserve
quietly replace x = 7
all g12 inside
end
fresh
g12
all g12
program g13
preserve
frame change b
quietly replace y = 4
restore, not
end
fresh
capture g13
say g13 `=_rc'
all g13
program g14
preserve
quietly replace x = 9
frame change b
error 7
end
fresh
capture g14
say g14 `=_rc'
all g14
* outside of programs
fresh
preserve
quietly replace x = 9
frame change b
capture restore
say top `=_rc'
capture preserve
say top second `=_rc'
quietly replace y = 9
all top
frame change default
restore
all top restored
frame change b
restore
all top both
* clear and frames reset
fresh
preserve
quietly replace x = 9
frame change b
clear
capture frames reset
say reset `=_rc'
capture restore
say restore after reset `=_rc' `c(frame)' `=_N'
fresh
preserve
capture clear frames
say clear frames `=_rc'
capture restore
say then `=_rc'
file close o
clear all
import delimited using out.txt, delimiters("^") varnames(nonames) stringcols(_all)
* @OBSERVE
"#;
    check("snapshots_belong_to_their_data_frame", script);
}

/// Black-box Stata 19.5: temporary data frames, `sortpreserve`, do-files, programs of each other,
/// `preserve, changed`, `e(sample)`, `clear` and programs under `by`.
#[test]
fn snapshots_of_data_frames_at_the_end_of_programs() {
    let script = r#"
clear all
file open o using out.txt, write text replace
program say
file write o `"`0'"' _n
end
program all
local now `c(frame)'
local text `0' now `now'
quietly frame dir
local every `r(frames)'
foreach f of local every {
frame `f' {
local n = _N
local names
capture unab names : _all
local first : word 1 of `names'
local s .
if "`first'" != "" & `n' > 0 {
quietly summarize `first'
local s = r(sum)
}
local text `text' | `f' `n' <`names'> `s' `: sortedby'
}
}
file write o `"`text'"' _n
end
program fresh
frame change default
capture restore, not
capture frame drop b
capture frame drop c
clear
quietly set obs 6
generate x = _n
frame create b
frame b: quietly set obs 2
frame b: generate y = 1
end
* a frame with a temporary name
program h1
tempname f
frame copy default `f'
frame change `f'
preserve
quietly drop in 1/2
frame change default
end
fresh
capture noisily h1
say h1 `=_rc'
all h1
program h2
tempname f
frame copy default `f'
frame change `f'
preserve
quietly drop in 1/2
end
fresh
capture noisily h2
say h2 `=_rc'
all h2
program h3
tempname f
preserve
quietly drop in 1/2
frame copy default `f'
frame change `f'
quietly drop in 1/2
end
fresh
capture noisily h3
say h3 `=_rc'
all h3
program h4
tempname f
frame create `f'
frame `f' {
quietly set obs 3
generate q = 1
preserve
quietly replace q = 2
}
error 9
end
fresh
capture noisily h4
say h4 `=_rc'
all h4
* frames made again, current frame afterwards
program h5
frame change b
preserve
quietly replace y = 3
frame change default
frame drop b
end
fresh
h5
all h5
program h6
frame create c
frame change c
quietly set obs 3
generate w = 2
preserve
quietly replace w = 7
frame change default
frame rename c d
frame d: preserve
frame change d
end
fresh
capture noisily h6
say h6 `=_rc'
all h6
capture frame drop d
program h7
preserve
quietly replace x = 9
frame rename default zz
frame rename b default
end
fresh
capture noisily h7
say h7 `=_rc'
all h7
capture frame change default
capture frame drop zz
* sortpreserve and another frame
program h8, sortpreserve
gsort -x
frame change b
gsort -y
end
fresh
sort x
frame b: quietly replace y = _n
frame b: sort y
h8
all h8
program h9, sortpreserve
gsort -x
preserve
quietly drop in 1/2
frame change b
end
fresh
sort x
h9
all h9
* do-files
fresh
run sub
all h10
* programs of each other
program inner
frame change b
preserve
quietly replace y = 5
end
program h11
preserve
quietly replace x = 9
inner
all h11 inside
frame change default
inner
frame change b
preserve
quietly replace y = 6
frame b: capture preserve
say h11 twice `=_rc'
end
fresh
h11
all h11
* changed only
program h12
frame b: preserve, changed
frame b: quietly replace y = 5
frame b: capture preserve
say h12 second `=_rc'
preserve
quietly replace x = 5
end
fresh
h12
all h12
* the sample of a fit
program h13
preserve
quietly regress x in 1/4
quietly replace x = 9
frame change b
end
fresh
generate z = mod(_n, 3)
h13
frame default: count if e(sample)
say h13 `r(N)' of default
frame b: capture count if e(sample)
say h13 `=_rc' `r(N)' of b
all h13
program h14
quietly regress x in 1/4
preserve
quietly replace x = 9
frame change b
end
fresh
h14
frame default: count if e(sample)
say h14 `r(N)' of default
* clear in between
program h15
preserve
clear
frame change b
preserve
clear
end
fresh
h15
all h15
program h16
preserve
quietly replace x = 9
clear frames
say h16 `c(frame)' `=_N'
end
fresh
capture noisily h16
say h16 `=_rc'
all h16
program h17
preserve
frame change b
frames reset
say h17 `c(frame)' `=_N'
capture restore
say h17 restore `=_rc' `=_N'
end
fresh
capture noisily h17
say h17 `=_rc'
all h17
program h18
frame b: preserve
quietly replace x = 9
frames reset
end
fresh
capture noisily h18
say h18 `=_rc'
all h18
* by and frames
program h19, byable(recall)
marksample t
preserve
quietly keep if `t'
frame b: quietly replace y = y + _byindex()
end
fresh
generate g = ceil(_n / 2)
bysort g: h19
all h19
file close o
clear all
import delimited using out.txt, delimiters("^") varnames(nonames) stringcols(_all)
* @OBSERVE
"#;
    check("snapshots_of_data_frames_at_the_end_of_programs", script);
}

/// Black-box Stata 19.5: Snapshots of data frames that are dropped or renamed when the program ends.
#[test]
fn dropped_data_frames_come_back() {
    let script = r#"
clear all
file open o using out.txt, write text replace
program say
local text `c(frame)'
foreach f in default f1 f2 {
capture confirm frame `f'
if _rc == 0 {
frame `f' {
local names
capture unab names : _all
local text `text' `f'[`names' `=_N']
}
}
}
file write o `"`0': `text'"' _n
end
program fresh
frames reset
quietly set obs 5
generate x = _n
generate y = x^2
frame create f1
frame f1: quietly set obs 2
frame f1: generate x = _n
frame f1: generate y = 2
end
program a1
preserve
frame change f1
frame drop default
say in a1
end
program a2
preserve, changed
frame change f1
frame drop default
say in a2
end
program a3
preserve
frame change f1
frame drop default
frame create default
say in a3
end
program a4
frame change f1
preserve
frame change default
frame drop f1
say in a4
end
program a5
preserve
frame change f1
preserve
frame drop default
say in a5
end
program a6
preserve
frame change f1
frame rename default f2
say in a6
end
program a7
preserve
frame change f1
frame drop default
restore, not
end
program inner
preserve
frame change f1
end
program a8
preserve
inner
frame change f1
frame drop default
say in a8
end
program inner9
frame change f1
frame drop default
end
program a9
preserve
inner9
say in a9
end
program b1
preserve
drop y
frame change f1
frame drop default
end
program b2
preserve, changed
drop y
frame change f1
frame drop default
end
program b3
preserve, changed
frame change f1
end
foreach p in a1 a2 a3 a4 a5 a6 a7 a8 a9 b1 b2 b3 {
fresh
capture noisily `p'
say `p' `=_rc'
capture frame change default
capture noisily restore
say `p' restore `=_rc'
capture frame change f1
}
file close o
clear all
import delimited using out.txt, delimiters("^") varnames(nonames) stringcols(_all)
* @OBSERVE
"#;
    check("dropped_data_frames_come_back", script);
}
