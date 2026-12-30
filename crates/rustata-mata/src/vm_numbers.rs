//! Moves the variables of a loop into the list of numbers of [`crate::number_loops`], and back.

use crate::bytecode::BytecodeFunc;
use crate::error::MataResult;
use crate::host::MataHost;
use crate::number_loops::{Call, Cells, Function, Holds, Plan, Stop, Surroundings};
use crate::value::{MataReal, MataValue, Matrix, RealMatrix};

use super::{BcExecScratch, BcReg, CachedCallee, MataVm};

impl MataVm {
    /// Make the next passes of the loop that the instruction at `pc` leads back to the start of, if
    /// its translation is due and its variables are what that needs. Returns the instruction that
    /// goes on.
    #[inline]
    pub(super) fn bc_number_loop(
        &mut self,
        host: &mut dyn MataHost,
        fn_id: u32,
        bf: &BytecodeFunc,
        sc: &mut BcExecScratch,
        pc: usize,
    ) -> MataResult<Option<usize>> {
        let Some(number_loop) = bf.number_loops.at(pc) else {
            return Ok(None);
        };
        if !number_loop.is_due() {
            return Ok(None);
        }
        let Some(plan) = number_loop.plan(bf) else {
            return Ok(None);
        };
        let stop = self.bc_run_plan(host, fn_id, bf, sc, plan)?;
        number_loop.has_made(stop.map_or(0, |stop| stop.passes));
        Ok(stop.map(|stop| plan.exits[stop.exit as usize].pc as usize))
    }

    #[inline(never)]
    fn bc_run_plan(
        &mut self,
        host: &mut dyn MataHost,
        fn_id: u32,
        bf: &BytecodeFunc,
        sc: &mut BcExecScratch,
        plan: &Plan,
    ) -> MataResult<Option<Stop>> {
        if !self.bc_are_separate(sc, plan) {
            return Ok(None);
        }
        let mut numbers = std::mem::take(&mut self.loop_numbers);
        numbers.clear();
        for holds in &plan.numbers {
            let number = match *holds {
                Holds::Local(local) => match self.bc_reg_as_real(&sc.regs, local) {
                    Some(number) => number,
                    None => break,
                },
                Holds::Constant(k) => bf.const_reals[k as usize],
                Holds::Temporary => MataReal::ZERO,
            };
            numbers.push(number);
        }
        let is_ready = numbers.len() == plan.numbers.len();
        let read = is_ready.then(|| self.bc_matrices_to_read(sc, &plan.read));
        let own = match &read {
            Some(Some(_)) => self.bc_take_matrices(sc, &plan.own)?,
            _ => None,
        };
        let (Some(Some(read)), Some(mut own)) = (read, own) else {
            self.loop_numbers = numbers;
            return Ok(None);
        };

        let missing: Vec<_> = own.iter().map(RealMatrix::missing_state).collect();
        let shapes: Vec<_> = own.iter().map(RealMatrix::shape).collect();
        let changeable: MataResult<Vec<_>> = own.iter_mut().map(RealMatrix::try_make_mut).collect();
        // Without memory for a copy of a shared matrix, the assignment fails as it does otherwise.
        let stop = changeable.ok().map(|changeable| {
            let mut around = Surroundings {
                read: (read.iter())
                    .map(|m| Cells::new(m.as_slice(), m.shape()))
                    .collect(),
                own: (changeable.into_iter().zip(shapes))
                    .map(|(cells, shape)| Cells::new(cells, shape))
                    .collect(),
                calls: (plan.calls.iter())
                    .map(|call| self.bc_function_of(fn_id, bf, call))
                    .collect(),
            };
            plan.run(&mut numbers, &mut around, &|| host.is_interrupted())
        });
        for ((m, before), &local) in own.into_iter().zip(missing).zip(&plan.own) {
            if stop.is_some_and(|stop| !stop.wrote_missing) {
                m.keep_missing_state(before);
            }
            self.bc_give_matrix(sc, local, m)?;
        }
        let Some(stop) = stop else {
            self.loop_numbers = numbers;
            return Ok(None);
        };

        for &(local, place) in &plan.changed {
            let number = numbers[place as usize];
            if let BcReg::Slot(id) = sc.regs[local as usize] {
                if !self.slots.try_set_real_scalar_in_place(id, number)? {
                    self.write_local_slot(id, MataValue::RealMatrix(Matrix::scalar(number)))?;
                }
            } else {
                sc.regs[local as usize] = BcReg::Real(number);
            }
        }
        for &(reg, place) in &plan.exits[stop.exit as usize].temporaries {
            let number = BcReg::Real(numbers[place as usize]);
            let old = std::mem::replace(&mut sc.regs[reg as usize], number);
            self.bc_recycle_reg(old);
        }
        self.loop_numbers = numbers;
        for (i, call) in plan.calls.iter().enumerate() {
            if stop.called & (1 << i) != 0
                && let Some(entry) = self.bc_known_builtin(fn_id, call.callee_idx)
            {
                self.trace_builtin_call(host, entry.id, entry.name);
            }
        }
        Ok(Some(stop))
    }

    /// Whether nothing that the loop changes has a second name in it, as `x` has in `f(x, x)`.
    fn bc_are_separate(&self, sc: &BcExecScratch, plan: &Plan) -> bool {
        let locals = plan.numbers.iter().filter_map(|holds| match *holds {
            Holds::Local(local) => Some(local),
            _ => None,
        });
        let mut slots = Vec::new();
        for local in locals.chain(plan.read.iter().chain(&plan.own).copied()) {
            if let BcReg::Slot(id) = sc.regs[local as usize] {
                let changes =
                    plan.own.contains(&local) || plan.changed.iter().any(|&(of, _)| of == local);
                let is_shared = |&(other, also_changes)| other == id && (changes || also_changes);
                if self.attached_member_loc(id).is_some() || slots.iter().any(is_shared) {
                    return false;
                }
                slots.push((id, changes));
            }
        }
        true
    }

    /// The matrices in these variables, which share their cells with them. `None` if one of them
    /// holds something else.
    fn bc_matrices_to_read(&self, sc: &BcExecScratch, locals: &[u16]) -> Option<Vec<RealMatrix>> {
        let matrix = |&local: &u16| self.bc_real_matrix(sc, local).cloned();
        locals.iter().map(matrix).collect()
    }

    fn bc_real_matrix<'a>(&'a self, sc: &'a BcExecScratch, local: u16) -> Option<&'a RealMatrix> {
        let value = match &sc.regs[local as usize] {
            BcReg::Value(value) => value,
            BcReg::Slot(id) => self.slots.get(*id).ok()?,
            BcReg::Real(_) | BcReg::Uninit => return None,
        };
        match value {
            MataValue::RealMatrix(m) => Some(m),
            _ => None,
        }
    }

    /// The matrices in these variables, which are empty until [`Self::bc_give_matrix`]. `None`, and
    /// nothing is taken, if one of them holds something else.
    fn bc_take_matrices(
        &mut self,
        sc: &mut BcExecScratch,
        locals: &[u16],
    ) -> MataResult<Option<Vec<RealMatrix>>> {
        let is_matrix = |&local: &u16| self.bc_real_matrix(sc, local).is_some();
        if !locals.iter().all(is_matrix) {
            return Ok(None);
        }
        let mut taken = Vec::with_capacity(locals.len());
        for &local in locals {
            let value = match &mut sc.regs[local as usize] {
                BcReg::Value(value) => value,
                BcReg::Slot(id) => self.slots.get_mut(*id)?,
                BcReg::Real(_) | BcReg::Uninit => unreachable!("a matrix, as seen above"),
            };
            let MataValue::RealMatrix(m) = std::mem::take(value) else {
                unreachable!("a matrix, as seen above");
            };
            taken.push(m);
        }
        Ok(Some(taken))
    }

    fn bc_give_matrix(
        &mut self,
        sc: &mut BcExecScratch,
        local: u16,
        m: RealMatrix,
    ) -> MataResult<()> {
        let value = match &mut sc.regs[local as usize] {
            BcReg::Slot(id) => self.slots.get_mut(*id)?,
            BcReg::Value(value) => value,
            BcReg::Real(_) | BcReg::Uninit => unreachable!("the matrix was taken from there"),
        };
        *value = MataValue::RealMatrix(m);
        Ok(())
    }

    fn bc_known_builtin(
        &self,
        fn_id: u32,
        callee_idx: u16,
    ) -> Option<&crate::stdlib::BuiltinEntry> {
        let callees = self.resolved_callees.get(fn_id as usize)?;
        match callees.get(callee_idx as usize)? {
            Some(CachedCallee::Builtin(entry)) => Some(entry),
            _ => None,
        }
    }

    /// The function that a loop means by `call`. Before the bytecode has called it once, nobody
    /// knows whether there is one of the user with this name.
    fn bc_function_of(&self, fn_id: u32, bf: &BytecodeFunc, call: &Call) -> Option<Function> {
        let entry = self.bc_known_builtin(fn_id, call.callee_idx)?;
        match call.size {
            Some(size) => {
                let name = bf.callee_names[call.callee_idx as usize].as_ref();
                (entry.name == name).then_some(Function::Size(size))
            }
            None => entry.of_reals.map(Function::OfReals),
        }
    }
}
