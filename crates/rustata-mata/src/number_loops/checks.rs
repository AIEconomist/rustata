//! What the reader of the loops takes for granted. Debug and test builds check it while they read a
//! loop, so a fault shows as soon as such a loop is translated, and not only where a number is wrong.

use super::{Before, Do, Exit, Holds, Place, Reader, Waiting};
use crate::bytecode::{BcOp, BytecodeFunc, op_use_def};
use crate::number_order::checks::{Needs, check_steps};

impl Reader<'_> {
    /// Every place that somebody reads later, and the register if that is one.
    fn in_use(&self) -> Vec<(Option<u16>, Place)> {
        let held = self.held.iter().map(|(&reg, &place)| (Some(reg), place));
        let waiting = self.waiting.iter().flat_map(|waiting| match waiting {
            Waiting::Cell { subscripts, .. } => subscripts.as_slice(),
            Waiting::Call { arguments, .. } => arguments.as_slice(),
            Waiting::Part { .. } => &[],
        });
        let pairs = self.pairs.values().flat_map(|pair| [pair.a, pair.b]);
        let others = waiting.copied().chain(pairs);
        held.chain(others.map(|place| (None, place))).collect()
    }

    /// The size of a matrix is the same each time, so its place can get it again.
    fn is_size(&self, step: &Do) -> bool {
        matches!(step, Do::Size { dst, .. } if self.size_places.contains(dst))
    }

    /// A step may give a place another number only if nobody reads the one before later, and if no
    /// step is known that has read it or put its result there.
    pub(super) fn check_change(&self, step: &Do) {
        let Some(place) = step.changes() else {
            return;
        };
        if self.is_size(step) {
            return;
        }
        let is_used = self.in_use().iter().any(|&(_, used)| used == place);
        let is_known = (self.known.iter())
            .any(|&(step, result)| result == place || step.reads().any(|read| read == place));
        assert!(
            !is_used && !is_known,
            "{step:?} changes a number that is in use: {:?} {:?} {:?} {:?}",
            self.held,
            self.waiting,
            self.pairs,
            self.known,
        );
    }

    /// After the instruction `pc`, wherever it leads:
    ///
    /// - The steps that belong to only one of the ways to the last meeting are still there.
    /// - A home stands for its own register only. Only a cell is known to have got its number from there.
    /// - What somebody still reads was made by a step that nobody has taken back.
    pub(super) fn check_state(&self, pc: usize) {
        let op = &self.func.ops[pc];
        assert!(
            self.code.get(..self.since_target) == Some(&self.facts.ways),
            "{op:?} took back a step of one way",
        );
        if !self.is_reached {
            return;
        }
        let in_use = self.in_use();
        for &(reg, place) in &in_use {
            let owner = self.homes.iter().find(|&(_, &home)| home == place);
            assert!(
                owner.is_none_or(|(owner, _)| Some(*owner) == reg),
                "after {op:?}: register {reg:?} or another value stands for the home of {owner:?}",
            );
        }
        for &(step, place) in &self.known {
            let is_cell = matches!(step, Do::Cell { .. } | Do::Item { .. });
            assert!(
                is_cell || !self.is_home(place),
                "after {op:?}: {step:?} is known to be at a home",
            );
        }
        let places = in_use.iter().map(|&(_, place)| place);
        for place in places.chain(self.known.iter().map(|&(_, place)| place)) {
            assert!(
                self.numbers[place as usize] != Holds::Temporary
                    || self.is_home(place)
                    || (self.code.iter().rev()).any(|step| step.changes() == Some(place)),
                "after {op:?}: nothing writes place {place} any more",
            );
        }
    }

    /// At an exit, the bytecode carries out the statement part that is being read from its start. So
    /// no step of it until here has changed a variable or a cell, or a register that the bytecode
    /// still reads.
    pub(super) fn check_exit(&self) {
        let made = self.code.get(self.before.steps..).unwrap_or_default();
        let registers: Vec<Option<Place>> = (self.facts.needed(self.before.pc))
            .map(|reg| self.before.place(reg))
            .collect();
        for step in made.iter().filter(|step| !self.is_size(step)) {
            let is_visible = match step.changes() {
                Some(place) => {
                    matches!(self.numbers[place as usize], Holds::Local(_))
                        || registers.contains(&Some(place))
                }
                None => matches!(step, Do::SetCell { .. } | Do::SetItem { .. }),
            };
            assert!(!is_visible, "{step:?} would be made twice after an exit");
        }
    }

    /// The step number `at`, which has just been taken back, was for nobody else.
    pub(super) fn check_taken(&self, step: &Do, at: usize) {
        let place = step.changes();
        let is_used =
            (self.code[at..].iter()).any(|step| step.reads().any(|read| Some(read) == place));
        let is_known = (self.known.iter()).any(|&(known, result)| {
            Some(result) == place || known.reads().any(|read| Some(read) == place)
        });
        assert!(
            at >= self.since_target
                && place.is_some_and(|place| !self.is_home(place)
                    && self.numbers[place as usize] == Holds::Temporary)
                && self.in_use().iter().all(|&(_, used)| Some(used) != place)
                && !is_used
                && !is_known,
            "{step:?} was taken back, but it is still needed",
        );
    }

    /// The registers that the bytecode reads after each exit.
    pub(super) fn needs(&self) -> Needs {
        let place = |exit: &Exit, reg: u16| {
            let found = exit.temporaries.iter().find(|&&(of, _)| of == reg);
            found.map(|&(_, place)| place)
        };
        (self.exits.iter())
            .map(|exit| {
                (self.facts.needed(exit.pc))
                    .map(|reg| (reg, place(exit, reg)))
                    .collect()
            })
            .collect()
    }

    /// The jumps of the steps lead to steps now.
    ///
    /// - Each place gets its number from one step, unless it is a home, a variable, or a size. No step
    ///   changes a constant.
    /// - See [`check_steps`].
    pub(super) fn check_code(&self) {
        let mut writes = vec![0_usize; self.numbers.len()];
        for place in self.code.iter().filter_map(Do::changes) {
            writes[place as usize] += 1;
        }
        for (at, &count) in writes.iter().enumerate() {
            let place = at as Place;
            let most = match self.numbers[at] {
                Holds::Temporary if self.size_places.contains(&place) => usize::MAX,
                Holds::Temporary if self.is_home(place) => usize::MAX,
                Holds::Temporary => 1,
                Holds::Local(_) => usize::MAX,
                Holds::Constant(_) | Holds::Column => 0,
            };
            assert!(count <= most, "{count} steps write place {place}");
        }
        check_steps(&self.code, &[], &self.numbers, &self.needs());
    }
}

impl Before {
    /// Where the bytecode finds a register after the exit.
    fn place(&self, reg: u16) -> Option<Place> {
        self.held.get(&reg).or(self.homes.get(&reg)).copied()
    }
}

/// What the checks know besides the reader.
#[derive(Debug, Default)]
pub(super) struct Facts {
    /// The steps before the last instruction at which ways met.
    pub(super) ways: Vec<Do>,
    /// For each instruction, so many `words` with a bit for each register that it or a later one
    /// reads before another value is there.
    needed: Vec<u64>,
    words: usize,
    num_locals: u16,
}

impl Facts {
    pub(super) fn of(func: &BytecodeFunc) -> Self {
        let words = (func.num_regs as usize).div_ceil(64);
        // Nothing is needed after the last instruction.
        let mut needed = vec![0; words * (func.ops.len() + 1)];
        let mut here = vec![0; words];
        let mut is_done = false;
        while !std::mem::replace(&mut is_done, true) {
            for (pc, op) in func.ops.iter().enumerate().rev() {
                let (next, target) = match *op {
                    BcOp::Jump { target } | BcOp::JumpBack { target } => (None, Some(target)),
                    BcOp::JumpIfFalse { target, .. } | BcOp::JumpIfNotOptBuiltin { target, .. } => {
                        (Some(pc + 1), Some(target))
                    }
                    BcOp::Return { .. } => (None, None),
                    _ => (Some(pc + 1), None),
                };
                here.fill(0);
                for to in next.into_iter().chain(target.map(|to| to as usize)) {
                    let there = needed.iter().skip(to * words);
                    here.iter_mut()
                        .zip(there)
                        .for_each(|(here, there)| *here |= there);
                }
                let (mut uses, mut use_count) = ([0; 5], 0);
                let (mut defs, mut def_count) = ([0; 2], 0);
                op_use_def(op, &mut uses, &mut use_count, &mut defs, &mut def_count);
                for &reg in &defs[..def_count] {
                    here[reg as usize / 64] &= !(1 << (reg % 64));
                }
                for &reg in &uses[..use_count] {
                    here[reg as usize / 64] |= 1 << (reg % 64);
                }
                let before = &mut needed[pc * words..][..words];
                if before != here {
                    before.copy_from_slice(&here);
                    is_done = false;
                }
            }
        }
        Self {
            ways: Vec::new(),
            needed,
            words,
            num_locals: func.num_locals,
        }
    }

    /// The temporary registers that the bytecode reads if it goes on with the instruction `pc`.
    fn needed(&self, pc: u32) -> impl Iterator<Item = u16> {
        let bits = &self.needed[pc as usize * self.words..][..self.words];
        (self.num_locals..(bits.len() * 64) as u16)
            .filter(|&reg| bits[reg as usize / 64] >> (reg % 64) & 1 != 0)
    }
}
