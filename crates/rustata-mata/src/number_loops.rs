//! Loops over real scalars and cells of real matrices, run on a list of plain numbers.
//!
//! The bytecode of `for (i=1; i<=n; i++) z = z + x[i]` checks on every pass what each register
//! holds, and it takes and clears temporary values. Such a loop is translated once more here, into
//! [`Do`] steps on a list of numbers: its scalar variables, its temporary values and its constants.
//! All that is checked once per loop (each variable is a real scalar or a real matrix) needs no
//! check per pass.
//!
//! Whatever else a loop contains leads out of it: an instruction that is not a [`Do`], a subscript
//! that no cell has, a missing argument of `sqrt()`. [`Stop`] then names an instruction before which
//! nothing of its statement has happened, and the bytecode goes on from there. So every error, view,
//! string, struct and function call is as without this module.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::ast::{BinaryOp, UnaryOp};
use crate::bytecode::{BcLoopMeta, BcOp, BytecodeFunc};
use crate::stdlib::{OfReals, of_reals};
use crate::value::MataReal;
use crate::vm::{arith, real_bool, scalar_binary_real, truth, unary_real};

/// Place of a number in the list.
type Place = u16;

/// The passes that the bytecode makes before a loop is translated.
const PASSES_BEFORE: u8 = 3;

/// A loop that stops at once this often is left to the bytecode for good.
const MOST_FAILURES: u8 = 12;

/// Longer loops are left to the bytecode.
const MOST_INSTRUCTIONS: usize = 4_000;

/// The most built-in functions in a loop: [`Stop::called`] has one bit for each.
const MOST_CALLS: usize = 64;

/// How many passes there are between two looks for the Break key.
const PASSES_PER_LOOK: u64 = 256;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Compare {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    Unequal,
}

/// What a built-in function says about the shape of a matrix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Size {
    Rows,
    Cols,
    Length,
}

/// One step. `matrix` counts the matrices of a [`Plan`]: `Cell` and `Item` read one that the loop
/// only reads, the others one that it changes. `exit` is where the loop stops if there is no result.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Do {
    Copy {
        dst: Place,
        from: Place,
    },
    Add {
        dst: Place,
        a: Place,
        b: Place,
    },
    Subtract {
        dst: Place,
        a: Place,
        b: Place,
    },
    Multiply {
        dst: Place,
        a: Place,
        b: Place,
    },
    Divide {
        dst: Place,
        a: Place,
        b: Place,
    },
    /// Any other operator on two scalars.
    Other {
        op: BinaryOp,
        dst: Place,
        a: Place,
        b: Place,
    },
    Compare {
        how: Compare,
        dst: Place,
        a: Place,
        b: Place,
    },
    Negate {
        dst: Place,
        from: Place,
    },
    Not {
        dst: Place,
        from: Place,
    },
    AddOne {
        place: Place,
    },
    SubtractOne {
        place: Place,
    },
    /// `x[row, col]`
    Cell {
        dst: Place,
        matrix: u16,
        row: Place,
        col: Place,
        exit: u16,
    },
    /// `x[at]` of a vector
    Item {
        dst: Place,
        matrix: u16,
        at: Place,
        exit: u16,
    },
    OwnCell {
        dst: Place,
        matrix: u16,
        row: Place,
        col: Place,
        exit: u16,
    },
    OwnItem {
        dst: Place,
        matrix: u16,
        at: Place,
        exit: u16,
    },
    SetCell {
        from: Place,
        matrix: u16,
        row: Place,
        col: Place,
        exit: u16,
    },
    SetItem {
        from: Place,
        matrix: u16,
        at: Place,
        exit: u16,
    },
    Size {
        dst: Place,
        /// The number of its use in [`Plan::sizes`].
        which: u16,
        exit: u16,
    },
    CallOne {
        dst: Place,
        call: u16,
        x: Place,
        exit: u16,
    },
    CallTwo {
        dst: Place,
        call: u16,
        x: Place,
        y: Place,
        exit: u16,
    },
    Jump {
        to: u32,
    },
    /// To the start of a pass.
    Back {
        to: u32,
        exit: u16,
    },
    Unless {
        condition: Place,
        to: u32,
    },
    UnlessCompare {
        how: Compare,
        a: Place,
        b: Place,
        to: u32,
    },
    Leave {
        exit: u16,
    },
}

/// Where the bytecode goes on, and which temporary registers it needs there.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Exit {
    pub(crate) pc: u32,
    pub(crate) temporaries: Vec<(u16, Place)>,
}

/// What stands at a place of the list when the loop starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Holds {
    Local(u16),
    Constant(u16),
    Temporary,
}

/// A built-in function of a loop.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Call {
    pub(crate) callee_idx: u16,
    /// The function of a shape, or `None` for one of real scalars.
    pub(crate) size: Option<Size>,
}

/// A translated loop.
#[derive(Debug, Clone, Default)]
pub(crate) struct Plan {
    code: Vec<Do>,
    pub(crate) numbers: Vec<Holds>,
    pub(crate) exits: Vec<Exit>,
    /// The scalar variables that the loop changes.
    pub(crate) changed: Vec<(u16, Place)>,
    /// The matrices that it only reads, and those that it changes.
    pub(crate) read: Vec<u16>,
    pub(crate) own: Vec<u16>,
    pub(crate) calls: Vec<Call>,
    /// The function in `calls`, whether the matrix is one of `own`, and its number there.
    pub(crate) sizes: Vec<(u16, bool, u16)>,
}

/// The cells of a matrix during a loop.
#[derive(Debug)]
pub(crate) struct Cells<T> {
    cells: T,
    rows: usize,
    cols: usize,
    /// The first subscripts too large for a row, a column, and an element of a vector.
    row_end: f64,
    col_end: f64,
    item_end: f64,
}

impl<T> Cells<T> {
    pub(crate) fn new(cells: T, (rows, cols): (usize, usize)) -> Self {
        let is_vector = rows == 1 || cols == 1;
        Self {
            cells,
            rows,
            cols,
            row_end: (rows + 1) as f64,
            col_end: (cols + 1) as f64,
            item_end: if is_vector {
                (rows * cols + 1) as f64
            } else {
                0.0
            },
        }
    }

    #[inline(always)]
    fn cell(&self, row: MataReal, col: MataReal) -> Option<usize> {
        Some(before(row, self.row_end)? * self.cols + before(col, self.col_end)?)
    }

    fn size(&self, which: Size) -> MataReal {
        MataReal::new(match which {
            Size::Rows => self.rows as f64,
            Size::Cols => self.cols as f64,
            Size::Length => (self.rows * self.cols) as f64,
        })
    }
}

/// Subscript `k`, counted from 0, if it is at least 1 and less than `end`. Decimals do not count,
/// and a missing value is larger than any `end`.
#[inline(always)]
fn before(k: MataReal, end: f64) -> Option<usize> {
    let k = k.to_stata_double();
    (k >= 1.0 && k < end).then(|| k as usize - 1)
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Function {
    Size(Size),
    OfReals(OfReals),
}

/// The matrices and functions of a loop.
pub(crate) struct Surroundings<'a> {
    pub(crate) read: Vec<Cells<&'a [MataReal]>>,
    pub(crate) own: Vec<Cells<&'a mut [MataReal]>>,
    /// `None` for one that is not known yet, or not the built-in function.
    pub(crate) calls: Vec<Option<Function>>,
}

/// How a loop stopped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Stop {
    /// Number in [`Plan::exits`].
    pub(crate) exit: u16,
    pub(crate) passes: u64,
    /// A bit for each of [`Plan::calls`] that was called.
    pub(crate) called: u64,
    /// A missing value was written to a matrix.
    pub(crate) wrote_missing: bool,
}

#[inline]
fn of_reals_there(
    around: &Surroundings<'_>,
    call: u16,
    x: MataReal,
    y: Option<MataReal>,
) -> Option<MataReal> {
    match around.calls[call as usize] {
        Some(Function::OfReals(function)) => function.call(x, y),
        _ => None,
    }
}

impl Compare {
    fn of(op: BinaryOp) -> Option<Self> {
        Some(match op {
            BinaryOp::Lt | BinaryOp::ColonLt => Self::Less,
            BinaryOp::Le | BinaryOp::ColonLe => Self::LessEqual,
            BinaryOp::Gt | BinaryOp::ColonGt => Self::Greater,
            BinaryOp::Ge | BinaryOp::ColonGe => Self::GreaterEqual,
            BinaryOp::Eq | BinaryOp::ColonEq => Self::Equal,
            BinaryOp::Ne | BinaryOp::ColonNe => Self::Unequal,
            _ => return None,
        })
    }

    /// Missing values are the largest numbers.
    #[inline(always)]
    fn holds(self, a: MataReal, b: MataReal) -> bool {
        let (a, b) = (a.to_stata_double(), b.to_stata_double());
        match self {
            Self::Less => a < b,
            Self::LessEqual => a <= b,
            Self::Greater => a > b,
            Self::GreaterEqual => a >= b,
            Self::Equal => a == b,
            Self::Unequal => a != b,
        }
    }
}

impl Size {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "rows" => Self::Rows,
            "cols" => Self::Cols,
            "length" => Self::Length,
            _ => return None,
        })
    }
}

impl Plan {
    /// Run the loop from the start of a pass until it ends or stops.
    pub(crate) fn run(
        &self,
        numbers: &mut [MataReal],
        around: &mut Surroundings<'_>,
        is_interrupted: &dyn Fn() -> bool,
    ) -> Stop {
        let code = self.code.as_slice();
        let numbers = &mut numbers[..self.numbers.len()];
        let mut at = 0;
        let mut stop = Stop {
            exit: 0,
            passes: 0,
            called: 0,
            wrote_missing: false,
        };
        macro_rules! number {
            ($place:expr) => {
                numbers[$place as usize]
            };
        }
        macro_rules! or_leave {
            ($value:expr, $exit:expr) => {
                match $value {
                    Some(value) => value,
                    None => {
                        stop.exit = $exit;
                        return stop;
                    }
                }
            };
        }
        loop {
            let step = code[at];
            at += 1;
            match step {
                Do::Copy { dst, from } => number!(dst) = number!(from),
                Do::Add { dst, a, b } => {
                    number!(dst) = arith(number!(a), number!(b), |a, b| a + b);
                }
                Do::Subtract { dst, a, b } => {
                    number!(dst) = arith(number!(a), number!(b), |a, b| a - b);
                }
                Do::Multiply { dst, a, b } => {
                    number!(dst) = arith(number!(a), number!(b), |a, b| a * b);
                }
                Do::Divide { dst, a, b } => {
                    let divide = |a, b| if b == 0.0 { f64::NAN } else { a / b };
                    number!(dst) = arith(number!(a), number!(b), divide);
                }
                Do::Other { op, dst, a, b } => {
                    let value = scalar_binary_real(op, number!(a), number!(b));
                    number!(dst) = value.expect("an operator on scalars");
                }
                Do::Compare { how, dst, a, b } => {
                    number!(dst) = real_bool(how.holds(number!(a), number!(b)));
                }
                Do::Negate { dst, from } => number!(dst) = unary_real(number!(from), |x| -x),
                Do::Not { dst, from } => number!(dst) = real_bool(!truth(number!(from))),
                Do::AddOne { place } => number!(place) = unary_real(number!(place), |x| x + 1.0),
                Do::SubtractOne { place } => {
                    number!(place) = unary_real(number!(place), |x| x + -1.0);
                }
                Do::Cell {
                    dst,
                    matrix,
                    row,
                    col,
                    exit,
                } => {
                    let m = &around.read[matrix as usize];
                    let cell = or_leave!(m.cell(number!(row), number!(col)), exit);
                    number!(dst) = m.cells[cell];
                }
                Do::Item {
                    dst,
                    matrix,
                    at,
                    exit,
                } => {
                    let m = &around.read[matrix as usize];
                    number!(dst) = m.cells[or_leave!(before(number!(at), m.item_end), exit)];
                }
                Do::OwnCell {
                    dst,
                    matrix,
                    row,
                    col,
                    exit,
                } => {
                    let m = &around.own[matrix as usize];
                    let cell = or_leave!(m.cell(number!(row), number!(col)), exit);
                    number!(dst) = m.cells[cell];
                }
                Do::OwnItem {
                    dst,
                    matrix,
                    at,
                    exit,
                } => {
                    let m = &around.own[matrix as usize];
                    number!(dst) = m.cells[or_leave!(before(number!(at), m.item_end), exit)];
                }
                Do::SetCell {
                    from,
                    matrix,
                    row,
                    col,
                    exit,
                } => {
                    let m = &mut around.own[matrix as usize];
                    let cell = or_leave!(m.cell(number!(row), number!(col)), exit);
                    let value = number!(from);
                    stop.wrote_missing |= value.is_missing();
                    m.cells[cell] = value;
                }
                Do::SetItem {
                    from,
                    matrix,
                    at,
                    exit,
                } => {
                    let m = &mut around.own[matrix as usize];
                    let item = or_leave!(before(number!(at), m.item_end), exit);
                    let value = number!(from);
                    stop.wrote_missing |= value.is_missing();
                    m.cells[item] = value;
                }
                Do::Size { dst, which, exit } => {
                    let (call, is_own, matrix) = self.sizes[which as usize];
                    let Some(Function::Size(size)) = around.calls[call as usize] else {
                        stop.exit = exit;
                        return stop;
                    };
                    number!(dst) = if is_own {
                        around.own[matrix as usize].size(size)
                    } else {
                        around.read[matrix as usize].size(size)
                    };
                    stop.called |= 1 << call;
                }
                Do::CallOne { dst, call, x, exit } => {
                    let value = of_reals_there(around, call, number!(x), None);
                    number!(dst) = or_leave!(value, exit);
                    stop.called |= 1 << call;
                }
                Do::CallTwo {
                    dst,
                    call,
                    x,
                    y,
                    exit,
                } => {
                    let value = of_reals_there(around, call, number!(x), Some(number!(y)));
                    number!(dst) = or_leave!(value, exit);
                    stop.called |= 1 << call;
                }
                Do::Jump { to } => at = to as usize,
                Do::Back { to, exit } => {
                    stop.passes += 1;
                    if stop.passes.is_multiple_of(PASSES_PER_LOOK) && is_interrupted() {
                        stop.exit = exit;
                        return stop;
                    }
                    at = to as usize;
                }
                Do::Unless { condition, to } => {
                    if !truth(number!(condition)) {
                        at = to as usize;
                    }
                }
                Do::UnlessCompare { how, a, b, to } => {
                    if !how.holds(number!(a), number!(b)) {
                        at = to as usize;
                    }
                }
                Do::Leave { exit } => {
                    stop.exit = exit;
                    return stop;
                }
            }
        }
    }

    /// Translate the loop `lp` of `func`. `None` if no pass can stay in the translation.
    pub(crate) fn of(func: &BytecodeFunc, lp: &BcLoopMeta) -> Option<Self> {
        let pcs = lp.header_pc as usize..lp.exit_pc as usize;
        if pcs.len() > MOST_INSTRUCTIONS {
            return None;
        }
        let mut reader = Reader::new(func, pcs.start);
        for pc in pcs {
            reader.read(pc);
        }
        reader.finish(lp.exit_pc)
    }
}

/// A subscripted matrix, or a function, whose arguments are being read.
#[derive(Debug, Clone)]
enum Waiting {
    Cell {
        local: u16,
        is_vector: bool,
        subscripts: Vec<Place>,
    },
    Call {
        callee_idx: u16,
        arguments: Vec<Place>,
        matrix: Option<u16>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Scalar(Place),
    /// A matrix, and whether the loop changes it.
    Matrix(bool),
}

/// What was known before the statement part that is being read.
#[derive(Debug, Clone, Default)]
struct Before {
    pc: u32,
    steps: usize,
    kinds: BTreeMap<u16, Kind>,
    held: BTreeMap<u16, Place>,
    homes: BTreeMap<u16, Place>,
    exit: Option<u16>,
}

struct Reader<'a> {
    func: &'a BytecodeFunc,
    first: usize,
    /// Whether a jump leads to the instruction, for all from `first` on.
    is_target: Vec<bool>,
    /// The step that each instruction from `first` on begins with.
    starts: Vec<u32>,
    code: Vec<Do>,
    numbers: Vec<Holds>,
    kinds: BTreeMap<u16, Kind>,
    changed: BTreeSet<u16>,
    exits: Vec<Exit>,
    calls: Vec<Call>,
    /// The function and the variable of each [`Do::Size`].
    sizes: Vec<(u16, u16)>,
    /// Where the value of a temporary register is: at its home, or still in a variable or constant.
    held: BTreeMap<u16, Place>,
    homes: BTreeMap<u16, Place>,
    waiting: Vec<Waiting>,
    before: Before,
    /// Steps can be reached here.
    is_reached: bool,
}

impl<'a> Reader<'a> {
    fn new(func: &'a BytecodeFunc, first: usize) -> Self {
        let mut is_target = vec![false; func.ops.len() + 1 - first];
        is_target[0] = true;
        for op in &func.ops {
            if let BcOp::Jump { target }
            | BcOp::JumpBack { target }
            | BcOp::JumpIfFalse { target, .. }
            | BcOp::JumpIfNotOptBuiltin { target, .. } = *op
                && let Some(is_target) = (target as usize)
                    .checked_sub(first)
                    .and_then(|i| is_target.get_mut(i))
            {
                *is_target = true;
            }
        }
        Self {
            func,
            first,
            is_target,
            starts: Vec::new(),
            code: Vec::new(),
            numbers: Vec::new(),
            kinds: BTreeMap::new(),
            changed: BTreeSet::new(),
            exits: Vec::new(),
            calls: Vec::new(),
            sizes: Vec::new(),
            held: BTreeMap::new(),
            homes: BTreeMap::new(),
            waiting: Vec::new(),
            before: Before::default(),
            is_reached: false,
        }
    }

    fn read(&mut self, pc: usize) {
        if self.is_target[pc - self.first] {
            if self.is_reached && !self.waiting.is_empty() {
                self.give_up();
            }
            if self.is_reached {
                self.settle();
            }
            self.held.clear();
            self.is_reached = true;
        }
        self.starts.push(self.code.len() as u32);
        if !self.is_reached {
            return;
        }
        if self.waiting.is_empty() {
            self.before = Before {
                pc: pc as u32,
                steps: self.code.len(),
                kinds: self.kinds.clone(),
                held: self.held.clone(),
                homes: self.homes.clone(),
                exit: None,
            };
        }
        if self.instruction(pc).is_none() {
            self.give_up();
        }
    }

    /// Leave the loop before the statement part that is being read.
    fn give_up(&mut self) {
        self.waiting.clear();
        self.code.truncate(self.before.steps);
        self.kinds = std::mem::take(&mut self.before.kinds);
        let exit = self.exit();
        self.code.push(Do::Leave { exit });
        self.is_reached = false;
    }

    /// The exit before the statement part that is being read.
    fn exit(&mut self) -> u16 {
        if let Some(exit) = self.before.exit {
            return exit;
        }
        // A register that nothing reads any more can hold anything.
        let mut temporaries = self.before.homes.clone();
        temporaries.extend(&self.before.held);
        let exit = self.new_exit(self.before.pc, temporaries);
        self.before.exit = Some(exit);
        exit
    }

    fn new_exit(&mut self, pc: u32, temporaries: BTreeMap<u16, Place>) -> u16 {
        self.exits.push(Exit {
            pc,
            temporaries: temporaries.into_iter().collect(),
        });
        // More than 65,535 exits do not fit into `MOST_INSTRUCTIONS`.
        (self.exits.len() - 1) as u16
    }

    fn new_place(&mut self, holds: Holds) -> Option<Place> {
        let place = Place::try_from(self.numbers.len()).ok()?;
        self.numbers.push(holds);
        Some(place)
    }

    fn is_temporary(&self, reg: u16) -> bool {
        reg >= self.func.num_locals
    }

    /// Where the scalar in `reg` is.
    fn number(&mut self, reg: u16) -> Option<Place> {
        if self.is_temporary(reg) {
            return (self.held.get(&reg)).or(self.homes.get(&reg)).copied();
        }
        match self.kinds.get(&reg) {
            Some(Kind::Scalar(place)) => Some(*place),
            Some(Kind::Matrix(_)) => None,
            None => {
                let known = self.numbers.iter().position(|&n| n == Holds::Local(reg));
                let place = match known {
                    Some(place) => place as Place,
                    None => self.new_place(Holds::Local(reg))?,
                };
                self.kinds.insert(reg, Kind::Scalar(place));
                Some(place)
            }
        }
    }

    /// [`Self::number`], which may be the last that is needed of a temporary register.
    fn operand(&mut self, reg: u16, is_last: bool) -> Option<Place> {
        let place = self.number(reg)?;
        if is_last {
            self.held.remove(&reg);
        }
        Some(place)
    }

    fn matrix(&mut self, local: u16, is_changed: bool) -> Option<()> {
        if self.is_temporary(local) {
            return None;
        }
        match self.kinds.entry(local).or_insert(Kind::Matrix(is_changed)) {
            Kind::Matrix(was_changed) => *was_changed |= is_changed,
            Kind::Scalar(_) => return None,
        }
        Some(())
    }

    fn constant(&mut self, k: u16) -> Option<Place> {
        let known = self.numbers.iter().position(|&n| n == Holds::Constant(k));
        match known {
            Some(place) => Some(place as Place),
            None => self.new_place(Holds::Constant(k)),
        }
    }

    /// A place for a new value of the temporary register `reg`.
    fn result(&mut self, reg: u16) -> Option<Place> {
        if !self.is_temporary(reg) {
            return None;
        }
        let home = match self.homes.get(&reg) {
            Some(&home) => home,
            None => {
                let home = self.new_place(Holds::Temporary)?;
                self.homes.insert(reg, home);
                home
            }
        };
        // A subscript or an argument may still need the value there, or the exit of this part.
        let is_needed = self.waiting.iter().any(|waiting| match waiting {
            Waiting::Cell { subscripts, .. } => subscripts.contains(&home),
            Waiting::Call { arguments, .. } => arguments.contains(&home),
        }) || (!self.waiting.is_empty() || self.before.exit.is_some())
            && self.before.held.values().any(|&held| held == home);
        let place = if is_needed {
            self.new_place(Holds::Temporary)?
        } else {
            home
        };
        self.held.insert(reg, place);
        Some(place)
    }

    /// Put the temporary values that are still elsewhere to their homes: other steps lead to the
    /// next one, too.
    fn settle(&mut self) {
        let held = std::mem::take(&mut self.held);
        for (reg, place) in held {
            self.bring_home(reg, place);
        }
    }

    fn bring_home(&mut self, reg: u16, from: Place) {
        let home = match self.homes.get(&reg) {
            Some(&home) => home,
            None => {
                // Without a place left, the plan is dropped (see `finish`).
                let home = self.new_place(Holds::Temporary).unwrap_or(Place::MAX);
                self.homes.insert(reg, home);
                home
            }
        };
        if home != from {
            self.code.push(Do::Copy { dst: home, from });
        }
    }

    /// The place of the scalar variable `local`, which gets a new value. What else is read from it
    /// has to be copied before.
    fn changed(&mut self, local: u16) -> Option<Place> {
        if self.is_temporary(local) || !self.waiting.is_empty() {
            return None;
        }
        let place = self.number(local)?;
        let copies: Vec<u16> = (self.held.iter())
            .filter(|&(_, &held)| held == place)
            .map(|(&reg, _)| reg)
            .collect();
        for reg in copies {
            self.held.remove(&reg);
            self.bring_home(reg, place);
        }
        self.changed.insert(local);
        Some(place)
    }

    fn binary(&mut self, op: BinaryOp, dst: Place, a: Place, b: Place) -> Option<()> {
        use BinaryOp as B;
        let step = match op {
            B::Add | B::ColonAdd => Do::Add { dst, a, b },
            B::Sub | B::ColonSub => Do::Subtract { dst, a, b },
            B::Mul | B::ColonMul => Do::Multiply { dst, a, b },
            B::Div | B::ColonDiv => Do::Divide { dst, a, b },
            B::Pow | B::ColonPow | B::And | B::ColonAnd | B::Or | B::ColonOr | B::Kron => {
                Do::Other { op, dst, a, b }
            }
            B::ColJoin | B::RowJoin | B::RowRange | B::ColRange => return None,
            _ => Do::Compare {
                how: Compare::of(op)?,
                dst,
                a,
                b,
            },
        };
        self.code.push(step);
        Some(())
    }

    /// Translate one instruction. `None`, whatever was changed: [`Self::give_up`].
    fn instruction(&mut self, pc: usize) -> Option<()> {
        match self.func.ops[pc] {
            BcOp::LoadReal { dst, k } => {
                let place = self.constant(k)?;
                self.hold(dst, place)?;
            }
            BcOp::LoadLocal { dst, local } => {
                let place = self.number(local)?;
                self.hold(dst, place)?;
            }
            BcOp::StoreLocal {
                local,
                src,
                consume_src,
                expr_dst,
                ..
            } => {
                let is_plain = expr_dst.is_none_or(|reg| self.is_temporary(reg));
                if self.is_temporary(local) || !self.waiting.is_empty() || !is_plain {
                    return None;
                }
                let from = self.operand(src, consume_src)?;
                let dst = self.changed(local)?;
                // The step before gave the value: it can give it to the variable at once.
                let is_direct = consume_src
                    && self.numbers[from as usize] == Holds::Temporary
                    && !self.is_target[pc - self.first]
                    && self.code.last().and_then(Do::result) == Some(from);
                match is_direct.then(|| self.code.pop()).flatten() {
                    Some(step) => self.code.push(step.with_result(dst)),
                    None if from != dst => self.code.push(Do::Copy { dst, from }),
                    None => {}
                }
                if let Some(reg) = expr_dst {
                    self.hold(reg, dst)?;
                }
            }
            BcOp::AssignLocalCompound {
                local,
                op,
                cur,
                rhs,
                consume_cur,
                consume_rhs,
                expr_dst,
            } => {
                let a = self.operand(cur, consume_cur)?;
                let b = self.operand(rhs, consume_rhs)?;
                let dst = self.changed(local)?;
                self.binary(op, dst, a, b)?;
                if let Some(reg) = expr_dst {
                    self.hold(reg, dst)?;
                }
            }
            BcOp::IncDecLocal { dst, local, op } => {
                let place = self.changed(local)?;
                if let Some(reg) = dst.filter(|_| !op.is_prefix()) {
                    let old = self.result(reg)?;
                    self.code.push(Do::Copy {
                        dst: old,
                        from: place,
                    });
                }
                self.code.push(Do::add_one(place, op.is_increment()));
                if let Some(reg) = dst.filter(|_| op.is_prefix()) {
                    self.hold(reg, place)?;
                }
            }
            BcOp::Unary {
                dst,
                op,
                src,
                consume_src,
            } => {
                let from = self.operand(src, consume_src)?;
                let step = |dst| match op {
                    UnaryOp::Neg => Some(Do::Negate { dst, from }),
                    UnaryOp::Not => Some(Do::Not { dst, from }),
                    _ => None,
                };
                step(from)?;
                let dst = self.result(dst)?;
                self.code.extend(step(dst));
            }
            BcOp::Binary {
                dst,
                op,
                lhs,
                rhs,
                consume_lhs,
                consume_rhs,
            } => {
                let a = self.operand(lhs, consume_lhs)?;
                let b = self.operand(rhs, consume_rhs)?;
                let dst = self.result(dst)?;
                self.binary(op, dst, a, b)?;
            }
            BcOp::FusedElemTernary {
                dst,
                a,
                b,
                c,
                op1,
                op2,
                stage1_on_left,
                consume_a,
                consume_b,
                consume_c,
            } => {
                let a = self.operand(a, consume_a)?;
                let b = self.operand(b, consume_b)?;
                let c = self.operand(c, consume_c)?;
                let first = self.new_place(Holds::Temporary)?;
                self.binary(op1, first, a, b)?;
                let dst = self.result(dst)?;
                if stage1_on_left {
                    self.binary(op2, dst, first, c)?;
                } else {
                    self.binary(op2, dst, c, first)?;
                }
            }
            // Two scalars always go together, and other values lead out of the loop later.
            BcOp::ValidateElemConform { lhs, rhs, .. } => {
                self.number(lhs)?;
                self.number(rhs)?;
            }
            BcOp::TryParallelFor { .. } if self.waiting.is_empty() => {}
            BcOp::Jump { target } if self.waiting.is_empty() => {
                self.settle();
                self.code.push(Do::Jump { to: target });
                self.is_reached = false;
            }
            BcOp::JumpBack { target } if self.waiting.is_empty() => {
                self.settle();
                let exit = self.exit();
                self.code.push(Do::Back { to: target, exit });
                self.is_reached = false;
            }
            BcOp::JumpIfFalse {
                cond,
                consume_cond,
                target,
            } if self.waiting.is_empty() => {
                let condition = self.operand(cond, consume_cond)?;
                let is_only_use =
                    consume_cond && self.numbers[condition as usize] == Holds::Temporary;
                // Copies that come from here stand between the comparison and the jump.
                self.settle();
                let compared = match self.code.last() {
                    Some(&Do::Compare { how, dst, a, b })
                        if is_only_use && dst == condition && !self.is_target[pc - self.first] =>
                    {
                        self.code.pop();
                        Some((how, a, b))
                    }
                    _ => None,
                };
                self.code.push(match compared {
                    Some((how, a, b)) => Do::UnlessCompare {
                        how,
                        a,
                        b,
                        to: target,
                    },
                    None => Do::Unless {
                        condition,
                        to: target,
                    },
                });
            }
            BcOp::PushLocalShape { local } => self.subscripted(local, false)?,
            BcOp::PushLocalShapeForAssign { local, .. } => self.subscripted(local, true)?,
            BcOp::RequireVectorShape => match self.waiting.last_mut()? {
                Waiting::Cell { is_vector, .. } => *is_vector = true,
                Waiting::Call { .. } => return None,
            },
            BcOp::DimSelReg {
                reg, consume_reg, ..
            } => {
                let place = self.operand(reg, consume_reg)?;
                match self.waiting.last_mut()? {
                    Waiting::Cell { subscripts, .. } => subscripts.push(place),
                    Waiting::Call { .. } => return None,
                }
            }
            BcOp::IndexLocalRead { dst, .. } => {
                let at = self.waiting.pop()?;
                self.read_cell(&at, dst)?;
            }
            BcOp::IndexLocalPeekRead { dst, .. } => {
                let at = self.waiting.last()?.clone();
                self.read_cell(&at, dst)?;
            }
            BcOp::AssignIndexLocal {
                rhs, consume_rhs, ..
            } => {
                let from = self.operand(rhs, consume_rhs)?;
                let at = self.waiting.pop()?;
                // More would have to happen again if this one leads out of the loop.
                if !self.waiting.is_empty() {
                    return None;
                }
                let exit = self.exit();
                let Waiting::Cell {
                    local,
                    is_vector,
                    subscripts,
                } = at
                else {
                    return None;
                };
                self.code.push(match (is_vector, subscripts.as_slice()) {
                    (true, &[at]) => Do::SetItem {
                        from,
                        matrix: local,
                        at,
                        exit,
                    },
                    (false, &[row, col]) => Do::SetCell {
                        from,
                        matrix: local,
                        row,
                        col,
                        exit,
                    },
                    _ => return None,
                });
            }
            BcOp::CallDirectBegin {
                callee_idx,
                has_member_arg: false,
                ..
            } => self.waiting.push(Waiting::Call {
                callee_idx,
                arguments: Vec::new(),
                matrix: None,
            }),
            BcOp::CallPushLocal { local } => {
                let Some(Waiting::Call { callee_idx, .. }) = self.waiting.last() else {
                    return None;
                };
                let is_size = Size::of(self.func.callee_names[*callee_idx as usize].as_ref());
                if is_size.is_some() {
                    self.matrix(local, false)?;
                    let Some(Waiting::Call { matrix, .. }) = self.waiting.last_mut() else {
                        return None;
                    };
                    return matrix.replace(local).is_none().then_some(());
                }
                let place = self.number(local)?;
                self.argument(place)?;
            }
            BcOp::CallPushTemp { src, consume_src } => {
                let place = self.operand(src, consume_src)?;
                self.argument(place)?;
            }
            BcOp::CallExec { dst: Some(dst), .. } => self.call(dst)?,
            _ => return None,
        }
        Some(())
    }

    /// The temporary register `reg` stands for the number at `place`, which stays there.
    fn hold(&mut self, reg: u16, place: Place) -> Option<()> {
        if !self.is_temporary(reg) {
            return None;
        }
        self.held.insert(reg, place);
        Some(())
    }

    fn subscripted(&mut self, local: u16, is_changed: bool) -> Option<()> {
        self.matrix(local, is_changed)?;
        self.waiting.push(Waiting::Cell {
            local,
            is_vector: false,
            subscripts: Vec::new(),
        });
        Some(())
    }

    fn read_cell(&mut self, at: &Waiting, dst: u16) -> Option<()> {
        let Waiting::Cell {
            local,
            is_vector,
            subscripts,
        } = at
        else {
            return None;
        };
        let exit = self.exit();
        let dst = self.result(dst)?;
        let matrix = *local;
        self.code.push(match (is_vector, subscripts.as_slice()) {
            (true, &[at]) => Do::Item {
                dst,
                matrix,
                at,
                exit,
            },
            (false, &[row, col]) => Do::Cell {
                dst,
                matrix,
                row,
                col,
                exit,
            },
            _ => return None,
        });
        Some(())
    }

    fn argument(&mut self, place: Place) -> Option<()> {
        match self.waiting.last_mut()? {
            Waiting::Call { arguments, .. } => arguments.push(place),
            Waiting::Cell { .. } => return None,
        }
        Some(())
    }

    fn call(&mut self, dst: u16) -> Option<()> {
        let Waiting::Call {
            callee_idx,
            arguments,
            matrix,
        } = self.waiting.pop()?
        else {
            return None;
        };
        let name = self.func.callee_names[callee_idx as usize].as_ref();
        let size = Size::of(name);
        if size.is_none() {
            of_reals(name)?;
        }
        let call = Call { callee_idx, size };
        let known = self.calls.iter().position(|known| *known == call);
        let call = match known {
            Some(call) => call,
            None if self.calls.len() == MOST_CALLS => return None,
            None => {
                self.calls.push(call);
                self.calls.len() - 1
            }
        } as u16;
        let exit = self.exit();
        let dst = self.result(dst)?;
        self.code.push(match (size, matrix, arguments.as_slice()) {
            (Some(_), Some(local), []) => {
                self.sizes.push((call, local));
                let which = u16::try_from(self.sizes.len() - 1).ok()?;
                Do::Size { dst, which, exit }
            }
            (None, None, &[x]) => Do::CallOne { dst, call, x, exit },
            (None, None, &[x, y]) => Do::CallTwo {
                dst,
                call,
                x,
                y,
                exit,
            },
            _ => return None,
        });
        Some(())
    }

    /// Put steps for the ends of the loop behind it, and let the jumps lead to steps.
    fn finish(mut self, end: u32) -> Option<Plan> {
        if self.is_reached || self.numbers.len() >= Place::MAX as usize {
            return None;
        }
        let homes = self.homes.clone();
        let mut ends = BTreeMap::new();
        for at in 0..self.code.len() {
            let mut step = self.code[at];
            if let Some(to) = step.target() {
                let inside = (*to >= self.first as u32 && *to < end)
                    .then(|| self.starts[*to as usize - self.first]);
                *to = match inside {
                    Some(start) => start,
                    None => match ends.get(to) {
                        Some(&step) => step,
                        None => {
                            let exit = self.new_exit(*to, homes.clone());
                            self.code.push(Do::Leave { exit });
                            let step = (self.code.len() - 1) as u32;
                            ends.insert(*to, step);
                            step
                        }
                    },
                };
                self.code[at] = step;
            }
        }
        if !self.can_stay() {
            return None;
        }
        let mut read = Vec::new();
        let mut own = Vec::new();
        let mut numbered = BTreeMap::new();
        for (&local, kind) in &self.kinds {
            if let Kind::Matrix(is_changed) = *kind {
                let list = if is_changed { &mut own } else { &mut read };
                numbered.insert(local, (is_changed, list.len() as u16));
                list.push(local);
            }
        }
        for step in &mut self.code {
            step.number_matrix(&numbered);
        }
        let sizes = (self.sizes.iter())
            .map(|(call, local)| {
                // A size that was given up again has no matrix, and no step either.
                let (is_own, matrix) = numbered.get(local).copied().unwrap_or_default();
                (*call, is_own, matrix)
            })
            .collect();
        let place = |&local: &u16| match self.kinds.get(&local) {
            Some(Kind::Scalar(place)) => Some((local, *place)),
            _ => None,
        };
        let changed = self.changed.iter().filter_map(place).collect();
        // Variables of a part that was given up need not be scalars.
        let numbers = (self.numbers.iter())
            .map(|&holds| match holds {
                Holds::Local(local) if !matches!(self.kinds.get(&local), Some(Kind::Scalar(_))) => {
                    Holds::Temporary
                }
                holds => holds,
            })
            .collect();
        Some(Plan {
            code: self.code,
            numbers,
            exits: self.exits,
            changed,
            read,
            own,
            calls: self.calls,
            sizes,
        })
    }

    /// Whether steps lead from the start of a pass to the next pass.
    fn can_stay(&self) -> bool {
        let mut seen = vec![false; self.code.len()];
        let mut next = vec![0];
        while let Some(at) = next.pop() {
            if std::mem::replace(&mut seen[at], true) {
                continue;
            }
            match self.code[at] {
                Do::Back { to: 0, .. } => return true,
                Do::Leave { .. } => {}
                Do::Jump { to } | Do::Back { to, .. } => next.push(to as usize),
                Do::Unless { to, .. } | Do::UnlessCompare { to, .. } => {
                    next.extend([to as usize, at + 1]);
                }
                _ => next.push(at + 1),
            }
        }
        false
    }
}

impl Do {
    fn add_one(place: Place, is_more: bool) -> Self {
        if is_more {
            Self::AddOne { place }
        } else {
            Self::SubtractOne { place }
        }
    }

    /// Where the step puts its value.
    fn result(&self) -> Option<Place> {
        match *self {
            Self::Copy { dst, .. }
            | Self::Add { dst, .. }
            | Self::Subtract { dst, .. }
            | Self::Multiply { dst, .. }
            | Self::Divide { dst, .. }
            | Self::Other { dst, .. }
            | Self::Compare { dst, .. }
            | Self::Negate { dst, .. }
            | Self::Not { dst, .. }
            | Self::Cell { dst, .. }
            | Self::Item { dst, .. }
            | Self::Size { dst, .. }
            | Self::CallOne { dst, .. }
            | Self::CallTwo { dst, .. } => Some(dst),
            _ => None,
        }
    }

    fn with_result(mut self, place: Place) -> Self {
        match &mut self {
            Self::Copy { dst, .. }
            | Self::Add { dst, .. }
            | Self::Subtract { dst, .. }
            | Self::Multiply { dst, .. }
            | Self::Divide { dst, .. }
            | Self::Other { dst, .. }
            | Self::Compare { dst, .. }
            | Self::Negate { dst, .. }
            | Self::Not { dst, .. }
            | Self::Cell { dst, .. }
            | Self::Item { dst, .. }
            | Self::Size { dst, .. }
            | Self::CallOne { dst, .. }
            | Self::CallTwo { dst, .. } => *dst = place,
            _ => {}
        }
        self
    }

    fn target(&mut self) -> Option<&mut u32> {
        match self {
            Self::Jump { to }
            | Self::Back { to, .. }
            | Self::Unless { to, .. }
            | Self::UnlessCompare { to, .. } => Some(to),
            _ => None,
        }
    }

    /// Replace the variable of a matrix with its number in one of the two lists.
    fn number_matrix(&mut self, numbered: &BTreeMap<u16, (bool, u16)>) {
        let (Self::Cell { matrix, .. }
        | Self::Item { matrix, .. }
        | Self::SetCell { matrix, .. }
        | Self::SetItem { matrix, .. }) = self
        else {
            return;
        };
        let (is_own, number) = numbered[matrix];
        *matrix = number;
        if !is_own {
            return;
        }
        *self = match *self {
            Self::Cell {
                dst,
                matrix,
                row,
                col,
                exit,
            } => Self::OwnCell {
                dst,
                matrix,
                row,
                col,
                exit,
            },
            Self::Item {
                dst,
                matrix,
                at,
                exit,
            } => Self::OwnItem {
                dst,
                matrix,
                at,
                exit,
            },
            other => other,
        };
    }
}

/// A loop of a function, and how its translation has done so far.
#[derive(Debug)]
pub(crate) struct NumberLoop {
    meta: BcLoopMeta,
    plan: OnceLock<Option<Box<Plan>>>,
    /// The passes that the bytecode makes before the next try, or `u8::MAX`: no more tries.
    wait: AtomicU8,
    failures: AtomicU8,
}

impl NumberLoop {
    fn new(meta: BcLoopMeta) -> Self {
        Self {
            meta,
            plan: OnceLock::new(),
            wait: AtomicU8::new(PASSES_BEFORE),
            failures: AtomicU8::new(0),
        }
    }

    /// Counts a pass. True if the translation is to run the next one.
    #[inline]
    pub(crate) fn is_due(&self) -> bool {
        match self.wait.load(Ordering::Relaxed) {
            0 => true,
            u8::MAX => false,
            wait => {
                self.wait.store(wait - 1, Ordering::Relaxed);
                false
            }
        }
    }

    pub(crate) fn plan(&self, func: &BytecodeFunc) -> Option<&Plan> {
        let plan = self
            .plan
            .get_or_init(|| Plan::of(func, &self.meta).map(Box::new));
        if plan.is_none() {
            self.wait.store(u8::MAX, Ordering::Relaxed);
        }
        plan.as_deref()
    }

    /// The translation has made `passes`, or could not start: the next try waits longer after each
    /// that was too short to be worth its start.
    pub(crate) fn has_made(&self, passes: u64) {
        if passes >= 4 {
            self.failures.store(0, Ordering::Relaxed);
            return;
        }
        let failures = self.failures.load(Ordering::Relaxed) + 1;
        self.failures.store(failures, Ordering::Relaxed);
        let wait = match failures {
            MOST_FAILURES.. => u8::MAX,
            _ => (2u8 << failures.min(6)) - 1,
        };
        self.wait.store(wait, Ordering::Relaxed);
    }
}

/// The loops of a function, by the instruction that leads back to their start.
#[derive(Debug, Default)]
pub(crate) struct NumberLoops {
    list: Vec<NumberLoop>,
    /// Number in `list` plus one, or 0, for each instruction.
    at: Vec<u16>,
}

/// A copy of a function starts anew.
impl Clone for NumberLoops {
    fn clone(&self) -> Self {
        let list = self.list.iter().map(|lp| NumberLoop::new(lp.meta));
        Self {
            list: list.collect(),
            at: self.at.clone(),
        }
    }
}

impl NumberLoops {
    pub(crate) fn find(func: &BytecodeFunc) -> Self {
        let mut found = Self::default();
        if func.loops.is_empty() || func.loops.len() >= u16::MAX as usize {
            return found;
        }
        found.at = vec![0; func.ops.len()];
        for &meta in &func.loops {
            let back = meta.exit_pc as usize - 1;
            if matches!(func.ops.get(back), Some(BcOp::JumpBack { target }) if *target == meta.header_pc)
            {
                found.list.push(NumberLoop::new(meta));
                found.at[back] = found.list.len() as u16;
            }
        }
        found
    }

    #[inline]
    pub(crate) fn at(&self, pc: usize) -> Option<&NumberLoop> {
        let place = *self.at.get(pc)?;
        self.list.get((place as usize).wrapping_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use crate::host::MataHost;
    use crate::vm::tests::TestHost;
    use crate::vm::{MataEngineMode, MataVm, RunOptions};

    const FUNCTIONS: &str = r#"
real scalar next(real scalar x) {
x = x + 1
return(x)
}
void add(a, b) {
real scalar i
for (i = 1; i <= 20; i++) b = b + a
}
void fill(real matrix M, real matrix N) {
real scalar i
for (i = 1; i <= 20; i++) M[i] = N[21 - i] + 1
}
real scalar product(real matrix M, real matrix N) {
real scalar i, s
s = 0
for (i = 1; i <= 20; i++) s = s + M[i] * N[21 - i]
return(s)
}
"#;

    const VARIABLES: &str = r#"
real scalar a, b, i, j, k, n, z
real matrix A, B, E
real colvector x
real rowvector r
string scalar s
pointer(real scalar) scalar p
external g
a = b = z = 0
k = 1
n = 20
g = 3
x = (1::20) :/ 4
r = (3, 1, 4, 1, 5, 9, 2, 6)
A = (1, 2, 3 \ 4, 5, 6 \ 7, 8, 9 \ 10, 11, 12)
B = x
E = J(0, 3, 1)
s = ""
p = &z
i = j = 0
"#;

    const HELD: &str = r#"
st_matrix("A", A)
st_matrix("B", B)
st_matrix("x", x)
st_matrix("r", r)
st_matrix("rest", (a, b, i, j, k, n, g, strlen(s), missing(x), hasmissing(x), sum(x), sum(A)))
st_matrix("z", z)
"#;

    /// Run `body` in a function with the variables above: the return code, what they hold in the
    /// end, the functions that were noted for the trace, and whether a translated loop has made
    /// passes in the end.
    fn end_of(engine: MataEngineMode, body: &str) -> (i32, String, bool) {
        let mut vm = MataVm::new();
        vm.set_engine_mode(engine);
        let mut host = TestHost::default();
        let function = format!("void f() {{{VARIABLES}{body}{HELD}}}\n");
        for text in [FUNCTIONS, &function] {
            vm.run(&mut host, text.as_bytes(), &RunOptions::abort())
                .unwrap_or_else(|e| panic!("{body}: {e}"));
        }
        let end = vm.run(&mut host, &b"f()"[..], &RunOptions::abort());
        let has_run = ["f", "product"].into_iter().any(|name| {
            let function = vm.lookup_function_in_scope(name, None).unwrap();
            let loops = function.bytecode.as_ref().map(|code| &code.number_loops);
            loops.into_iter().flat_map(|loops| &loops.list).any(|lp| {
                matches!(lp.plan.get(), Some(Some(_))) && lp.failures.load(Ordering::Relaxed) == 0
            })
        });
        let held: Vec<String> = ["A", "B", "x", "r", "rest", "z"]
            .iter()
            .map(|name| match host.st_matrix(name) {
                Ok(Some(m)) => format!("{name} {:?} {:?}", m.shape(), m.as_slice()),
                _ => format!("no {name}"),
            })
            .collect();
        let held = format!("{}\n{:?}", held.join("\n"), host.trace);
        (end.map_or_else(|e| e.stata_rc(), |_| 0), held, has_run)
    }

    /// Statements, return code, and whether there must be a translated loop.
    #[test]
    fn a_loop_does_what_its_statements_mean() {
        let mut wrong = Vec::new();
        for (body, rc, is_fast) in [
            ("for (i = 1; i <= n; i++) z = z + x[i]", 0, true),
            (
                "for (i = 1; i <= n; i++) z = z + x[i, 1] * i - 1 / i",
                0,
                true,
            ),
            ("for (i = n; i >= 1; i--) z = z * 2 + x[i]", 0, true),
            (
                "for (i = 1; i <= length(x); i = i + 1.5) z = z + x[i]",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) x[i] = x[i] ^ 2 + (i > 5 & i != 7)",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) x[i] = -x[i] + !mod(i, 3)",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) z = z + sqrt(abs(x[i] - 2)) + floor(x[i])",
                0,
                true,
            ),
            ("for (i = 1; i <= n; i++) z = sqrt(5 - i)", 0, true),
            ("for (i = 1; i <= n; i++) z = (i > 7 ? x[i] : -i)", 0, true),
            (
                "for (i = 1; i <= n; i++) z = z + (i > 3 && x[i] < 4 || i == 2)",
                0,
                true,
            ),
            ("while (i < n) z = z + i++ * 2", 0, true),
            ("while (i++ < n) z = z + i * 2", 0, true),
            (
                "while (++i < n) { a = b = i; k = ++j + j-- - z--; }",
                0,
                true,
            ),
            ("do { i++; z = z + 1 / x[i]; } while (i < n)", 0, true),
            (
                "for (i = 1; i <= n; i++) { a = a + i; b = b - x[i]; k = k * 1.5; z = z / 3 + a; }",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) { if (i == 3) continue; if (i > 11) break; z = z + i; }",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) { if (mod(i, 2)) z = z + i; else { a = a + 1; b = b - i; } }",
                0,
                true,
            ),
            (
                "for (i = 1; i <= rows(A); i++) { for (j = 1; j <= cols(A); j++) A[i, j] = A[i, j] / 3 + i * 10 + j; }",
                0,
                false,
            ),
            (
                "for (k = 1; k <= 9; k++) { for (i = 1; i <= 4; i++) { for (j = 1; j <= 3; j++) { if (j > i) break; z = z + A[i, j] * r[j]; } a = a + z; } }",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n / 2; i++) { a = x[i]; x[i] = x[n - i + 1]; x[n - i + 1] = a; }",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) x[r[mod(i, 8) + 1]] = A[mod(i, 4) + 1, 2.9]",
                0,
                true,
            ),
            ("for (i = 1; i <= n; i++) z = z + x[i + 1]", 3301, true),
            (
                "for (i = 1; i <= n; i++) x[21 - i - (i > 15) * 5] = i",
                3301,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) z = z + x[(i == 12 ? . : i)]",
                3200,
                false,
            ),
            ("for (i = 1; i <= n; i++) z = z + A[i]", 3201, false),
            ("for (i = 1; i <= n; i++) x[i] = (i > 9 ? .b : i)", 0, true),
            (
                "x[4] = .a; for (i = 1; i <= n; i++) z = z + (x[i] < .)",
                0,
                true,
            ),
            (
                "x[4] = .a; for (i = 1; i <= n; i++) if (x[i] >= .) x[i] = 5",
                0,
                true,
            ),
            ("x[4] = .a; for (i = 1; i <= n; i++) z = x[i] + z", 0, true),
            ("for (i = 1; i <= n; i++) z = z * 1e40 + 1", 0, true),
            (
                "for (i = 1; i <= n; i++) if (i == 15) s = s + \"hit\"; else z = z + i",
                0,
                true,
            ),
            ("for (i = 1; i <= n; i++) s = s + \"a\"", 0, false),
            ("for (i = 1; i <= n; i++) z = z + next(i)", 0, false),
            (
                "for (i = 1; i <= n; i++) { if (i == 10) z = next(i) + z; z = z + i; }",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) { if (i == 10) z = (1, 2); a = i; }",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) { z = z + 1; if (i == 7) *p = 100; }",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) { if (i == 7) x = x \\ 1; x[i] = z = z + x[i]; }",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) { g = g + 1; z = z + g; }",
                0,
                true,
            ),
            ("for (i = 1; i <= n; i++) x[i] = 0", 0, true),
            (
                "for (i = 1; i <= n; i++) for (j = 1; j <= rows(E); j++) z = z + 1",
                0,
                true,
            ),
            ("for (i = 1; i <= n; i++) z = z + E[i, 1]", 3301, false),
            ("for (i = 1; i <= n; i++) z = z + (i, 2)[1]", 0, false),
            (
                "for (i = 1; i <= n; i++) { n = n - 1; i = i + (n > 15); }",
                0,
                true,
            ),
            // An assignment within an expression changes what is read after it, not before.
            ("for (i = 1; i <= n; i++) b = (a = a + i) * 2 - a", 0, true),
            (
                "for (i = 1; i <= n; i++) a = a + (a = i * 2) * (b = a + 1) - b",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) if ((a = a + 1) > b) b = a + (a = 0)",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) z = z + (a = (b = i) + a) * (a > 3 ? (a = a - 7) : b)",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) { a = i; b = a + a++ * a - --a; k = (a = b) + a; }",
                0,
                true,
            ),
            (
                "for (i = 1; i <= n; i++) x[(j = mod(i, 5)) + 1] = (j = j + x[j + 1]) - j++",
                0,
                false,
            ),
            ("add(2, z); add(z, z); add(x[3], a)", 0, false),
            ("fill(x, B); fill(x, x)", 0, false),
            // Two names for one matrix do no harm while the loop only reads it.
            ("z = product(x, x)", 0, true),
        ] {
            let tree = end_of(MataEngineMode::Ast, body);
            let run = end_of(MataEngineMode::Bytecode, body);
            if (run.0, &run.1) != (tree.0, &tree.1) {
                wrong.push(format!("{body}\n  {tree:?}\n  {run:?}"));
            } else if (run.0, run.2) != (rc, is_fast) {
                wrong.push(format!("{body}: r({}), translated: {}", run.0, run.2));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The Break key stops a loop that never ends.
    #[test]
    fn a_loop_without_an_end_can_be_stopped() {
        for body in [
            "while (1) z = z + 1",
            "while (1) for (i = 1; i <= 9; i++) x[i] = i",
        ] {
            let mut vm = MataVm::new();
            let mut host = TestHost {
                interrupt_after: Some(40),
                ..TestHost::default()
            };
            let text = format!("void f() {{{VARIABLES}{body}\n}}\nf()\n");
            let end = vm.run(&mut host, text.as_bytes(), &RunOptions::abort());
            assert_eq!(end.map_or_else(|e| e.stata_rc(), |_| 0), 1, "{body}");
        }
    }
}
