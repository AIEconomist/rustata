//! Runs of bytecode that read or write one cell, or call `floor()` and its like on scalars, and can
//! be done in one step.
//!
//! `this.X[i, 1] = z` takes eight instructions, and a loop over the cells of a matrix spends its
//! time between them. The run stays as it is. Its first instruction asks for a [`Shortcut`], which
//! does all of the run if every value is what it nearly always is (a real scalar as subscript, a
//! real matrix with that cell, a member that the inline cache knows) and otherwise nothing at all:
//! then the run goes on from its first instruction, and views, structs, strings, missing or wrong
//! subscripts and every error are as without the shortcut.

use crate::ast::{BinaryOp, IncDecOp};
use crate::bytecode::{BcOp, BytecodeFunc};

/// A scalar that is known without side effects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Leaf {
    Reg(u16),
    Const(u16),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Operand {
    Leaf(Leaf),
    Binary(BinaryOp, Leaf, Leaf),
}

/// `[i, j]`, or `[i]` of a vector.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CellAt {
    pub(crate) row: Operand,
    pub(crate) col: Option<Operand>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Step {
    /// The member that this inline cache knows.
    Member {
        ic_idx: u16,
    },
    Element(CellAt),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CellUse {
    Read { dst: u16 },
    Write { src: u16, expr_dst: Option<u16> },
    IncDec { op: IncDecOp, dst: Option<u16> },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Work {
    /// One cell of a part of `local`. `at` is `None` if the part itself is the scalar.
    Cell {
        local: u16,
        steps: Vec<Step>,
        at: Option<CellAt>,
        purpose: CellUse,
    },
    /// A built-in function of one or two real scalars.
    Call {
        callee_idx: u16,
        args: (Operand, Option<Operand>),
        dst: Option<u16>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shortcut {
    pub(crate) work: Work,
    /// The instruction after the run.
    pub(crate) after: u32,
}

/// Longest path of members and elements in a shortcut.
pub(crate) const MAX_STEPS: usize = 4;

/// The shortcuts of a function by the instruction their run starts with.
#[derive(Debug, Clone, Default)]
pub(crate) struct Shortcuts {
    list: Vec<Shortcut>,
    /// Place in `list` plus one, or 0, for each instruction.
    at: Vec<u16>,
}

impl Shortcuts {
    #[inline]
    pub(crate) fn at(&self, pc: usize) -> Option<&Shortcut> {
        let place = *self.at.get(pc)?;
        self.list.get((place as usize).wrapping_sub(1))
    }

    pub(crate) fn find(func: &BytecodeFunc) -> Self {
        let mut found = Self {
            list: Vec::new(),
            at: vec![0; func.ops.len()],
        };
        for start in 0..func.ops.len() {
            let mut run = Run {
                ops: &func.ops,
                pc: start,
                num_locals: func.num_locals,
            };
            let Some(work) = run.work() else {
                continue;
            };
            let after = run.pc as u32;
            found.list.push(Shortcut { work, after });
            if found.list.len() > u16::MAX as usize {
                break;
            }
            found.at[start] = found.list.len() as u16;
        }
        if found.list.is_empty() {
            return Self::default();
        }
        found
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.list.len()
    }
}

/// Reads instructions from `pc` on. `None`: not a run for a shortcut.
struct Run<'a> {
    ops: &'a [BcOp],
    pc: usize,
    num_locals: u16,
}

impl<'a> Run<'a> {
    fn next(&mut self) -> Option<&'a BcOp> {
        let op = self.ops.get(self.pc)?;
        self.pc += 1;
        Some(op)
    }

    fn work(&mut self) -> Option<Work> {
        let mut steps = Vec::new();
        let (local, at, purpose) = match *self.next()? {
            BcOp::PushLocalShape { local } => {
                let at = self.cell()?;
                match *self.next()? {
                    BcOp::IndexLocalRead { dst, local: l } if l == local => {
                        (local, Some(at), CellUse::Read { dst })
                    }
                    _ => return None,
                }
            }
            BcOp::PushLocalShapeForAssign { local, .. } => {
                let at = self.cell()?;
                match *self.next()? {
                    BcOp::AssignIndexLocal { local: l, rhs, .. } if l == local && rhs != l => {
                        let (src, expr_dst) = (rhs, None);
                        (local, Some(at), CellUse::Write { src, expr_dst })
                    }
                    _ => return None,
                }
            }
            BcOp::PushFieldLocalShape { local, ic_idx, .. } => {
                steps.push(Step::Member { ic_idx });
                let at = self.cell()?;
                match *self.next()? {
                    BcOp::GetFieldElemLocal {
                        dst,
                        local: l,
                        ic_idx: ic,
                        ..
                    } if l == local && ic == ic_idx => (local, Some(at), CellUse::Read { dst }),
                    _ => return None,
                }
            }
            BcOp::EolPushLocal { local, .. } => {
                let (at, dst) = self.read_part(&mut steps)?;
                (local, at, CellUse::Read { dst })
            }
            BcOp::PlacePushLocal { local, .. } => {
                let (at, purpose) = self.changed_part(&mut steps)?;
                (local, at, purpose)
            }
            BcOp::CallDirectBegin {
                callee_idx,
                argc: 1..=2,
                ..
            } => return self.call(callee_idx),
            _ => return None,
        };
        let is_part = at.is_some() || !steps.is_empty();
        (is_part && steps.len() <= MAX_STEPS).then_some(Work::Cell {
            local,
            steps,
            at,
            purpose,
        })
    }

    fn read_part(&mut self, steps: &mut Vec<Step>) -> Option<(Option<CellAt>, u16)> {
        loop {
            match *self.next()? {
                BcOp::EolStepField {
                    ic_idx,
                    arrow: false,
                    ..
                } => steps.push(Step::Member { ic_idx }),
                BcOp::EolPushShape => {
                    let at = self.cell()?;
                    match *self.next()? {
                        BcOp::EolStepIndex => steps.push(Step::Element(at)),
                        BcOp::EolReadIndex { dst } => return Some((Some(at), dst)),
                        _ => return None,
                    }
                }
                BcOp::EolToReg { dst } => return Some((None, dst)),
                _ => return None,
            }
        }
    }

    fn changed_part(&mut self, steps: &mut Vec<Step>) -> Option<(Option<CellAt>, CellUse)> {
        let mut at = None;
        loop {
            match *self.next()? {
                BcOp::PlaceStepField { ic_idx, .. } => {
                    steps.extend(at.take().map(Step::Element));
                    steps.push(Step::Member { ic_idx });
                }
                BcOp::PlacePushShape if at.is_none() => {
                    at = Some(self.cell()?);
                    let BcOp::PlaceStepIndex = *self.next()? else {
                        return None;
                    };
                }
                BcOp::PlaceWritePop {
                    src,
                    expr_dst,
                    keep_place: false,
                    ..
                } => return Some((at, CellUse::Write { src, expr_dst })),
                BcOp::PlaceIncDecPop { dst, op } => {
                    return Some((at, CellUse::IncDec { op, dst }));
                }
                _ => return None,
            }
        }
    }

    fn call(&mut self, callee_idx: u16) -> Option<Work> {
        let first = self.argument()?;
        let second = match self.ops.get(self.pc)? {
            BcOp::CallExec { .. } => None,
            _ => Some(self.argument()?),
        };
        let BcOp::CallExec { dst, .. } = *self.next()? else {
            return None;
        };
        Some(Work::Call {
            callee_idx,
            args: (first, second),
            dst,
        })
    }

    fn argument(&mut self) -> Option<Operand> {
        if let BcOp::CallPushLocal { local } = *self.ops.get(self.pc)? {
            self.pc += 1;
            return Some(Operand::Leaf(Leaf::Reg(local)));
        }
        let (operand, reg) = self.temporary()?;
        matches!(*self.next()?, BcOp::CallPushTemp { src, .. } if src == reg).then_some(operand)
    }

    fn cell(&mut self) -> Option<CellAt> {
        if matches!(self.ops.get(self.pc)?, BcOp::RequireVectorShape) {
            self.pc += 1;
            let row = self.subscript(2)?;
            return Some(CellAt { row, col: None });
        }
        let row = self.subscript(0)?;
        let col = Some(self.subscript(1)?);
        Some(CellAt { row, col })
    }

    fn subscript(&mut self, wanted: u8) -> Option<Operand> {
        let known = match *self.ops.get(self.pc)? {
            BcOp::DimSelReg { reg, .. } if reg < self.num_locals => {
                (Operand::Leaf(Leaf::Reg(reg)), reg)
            }
            _ => self.temporary()?,
        };
        let (operand, held_by) = known;
        matches!(*self.next()?, BcOp::DimSelReg { reg, axis, .. } if reg == held_by && axis == wanted)
            .then_some(operand)
    }

    /// A constant, or two leaves and an operator, and the register it goes to.
    fn temporary(&mut self) -> Option<(Operand, u16)> {
        let mut constant = None;
        if let BcOp::LoadReal { dst, k } = *self.ops.get(self.pc)? {
            self.pc += 1;
            constant = Some((k, dst));
        }
        let is_constant = |reg: u16| constant.is_some_and(|(_, held_by)| held_by == reg);
        let leaf = |reg: u16| match constant {
            Some((k, _)) if is_constant(reg) => Some(Leaf::Const(k)),
            _ => (reg < self.num_locals).then_some(Leaf::Reg(reg)),
        };
        if let BcOp::Binary {
            dst, op, lhs, rhs, ..
        } = *self.ops.get(self.pc)?
            && let (Some(a), Some(b)) = (leaf(lhs), leaf(rhs))
            && (constant.is_none() || is_constant(lhs) || is_constant(rhs))
        {
            self.pc += 1;
            return (dst >= self.num_locals).then_some((Operand::Binary(op, a, b), dst));
        }
        constant.map(|(k, dst)| (Operand::Leaf(Leaf::Const(k)), dst))
    }
}

#[cfg(test)]
mod tests {
    use crate::host::MataHost;
    use crate::vm::tests::TestHost;
    use crate::vm::{MataEngineMode, MataVm, RunOptions};

    const TYPES: &str = r#"
struct In {
real matrix M
}
struct S {
real matrix A
real scalar k
struct In scalar in
}
class Box {
real matrix X
real scalar n
static real scalar count
void bare()
void own()
}
class Kid extends Box {
real matrix X
void kid()
}
void Box::bare(real scalar i) {
X[i, 1] = X[i, 1] + 10
n = n + X[i, 2]
count = count + 1
}
void Box::own(real scalar i) {
this.X[i, 1] = this.X[i, 1] + 10
this.n = this.n + this.X[i, 2]
this.count = this.count + 1
}
void Kid::kid(real scalar i) {
X[i, 1] = 7
this.X[i, 2] = X[i, 1] + 1
}
real scalar smaller(struct S scalar s) {
s.A = (8, 9)
return(1)
}
real scalar next(real scalar x) {
x = x + 1
return(x)
}
void both(struct S scalar s, real matrix A, real scalar i) {
A[i, 1] = 20
s.A[i, 2] = A[i, 1] + 1
s.A = J(2, 2, 3)
A[i, 1] = 30
}
"#;

    const VARIABLES: &str = r"
struct S scalar s
struct S vector v
class Box scalar b
class Kid scalar d
real matrix A
real scalar i, j, z
pointer(real matrix) scalar p
v = S(2)
s.A = v[1].A = v[2].A = A = (1, 2 \ 3, 4)
s.k = v[1].k = v[2].k = 2
s.in.M = v[2].in.M = (5, 6 \ 7, 8)
b.X = (1, 2 \ 3, 4)
d.X = (5, 6 \ 7, 8)
b.n = d.n = 1
b.count = 0
i = 2
j = 1
z = 1
p = &(s.A)
";

    const HELD: &str = r#"
st_matrix("A", A)
st_matrix("sA", s.A)
st_matrix("sM", s.in.M)
st_matrix("v1", v[1].A)
st_matrix("v2", v[2].A)
st_matrix("vM", v[2].in.M)
st_matrix("bX", b.X)
st_matrix("dX", d.X)
st_matrix("rest", (s.k, v[1].k, v[2].k, b.n, d.n, b.count, i, j, z))
"#;

    /// Run `body` in a function with the variables above: the return code, what they hold in the
    /// end, and the number of shortcuts in the function.
    fn end_of(engine: MataEngineMode, body: &str) -> (i32, String, usize) {
        let mut vm = MataVm::new();
        vm.set_engine_mode(engine);
        let mut host = TestHost::default();
        let function = format!("void f() {{{VARIABLES}{body}{HELD}}}\n");
        for text in [TYPES, &function] {
            vm.run(&mut host, text.as_bytes(), &RunOptions::abort())
                .unwrap_or_else(|e| panic!("{body}: {e}"));
        }
        let function = vm.lookup_function_in_scope("f", None).unwrap();
        let found = function.bytecode.as_ref().unwrap().shortcuts.len();
        let end = vm.run(&mut host, &b"f()"[..], &RunOptions::abort());
        let held: Vec<String> = ["A", "sA", "sM", "v1", "v2", "vM", "bX", "dX", "rest"]
            .iter()
            .map(|name| match host.st_matrix(name) {
                Ok(Some(m)) => format!("{name} {:?} {:?}", m.shape(), m.as_slice()),
                _ => format!("no {name}"),
            })
            .collect();
        (
            end.map_or_else(|e| e.stata_rc(), |_| 0),
            held.join("\n"),
            found,
        )
    }

    /// Statement, return code, and whether there must be a shortcut for a part of it.
    #[test]
    fn a_shortcut_does_what_the_statement_means() {
        let (_, _, without) = end_of(MataEngineMode::Bytecode, "");
        let mut wrong = Vec::new();
        for (body, rc, is_short) in [
            ("z = s.A[i, j]", 0, true),
            ("z = s.A[i - 1, 2]", 0, true),
            ("z = s.A[2.9, j]", 0, true),
            ("z = s.in.M[i, 1]", 0, true),
            ("z = v[i].A[j, 2]", 0, true),
            ("z = v[2].in.M[j, i]", 0, true),
            ("z = v[2].k", 0, true),
            ("z = b.X[i, 1]", 0, true),
            ("z = d.X[i, 1]", 0, true),
            ("z = s.A[i, 3]", 3301, true),
            ("z = s.A[0, 1]", 3301, true),
            ("z = v[3].A[1, 1]", 3301, true),
            ("z = s.k[1, 1]", 0, true),
            ("z = s.A[i]", 3201, true),
            ("z = s.in[1, 1].M[2, 2]", 0, true),
            ("z = s.A[smaller(s), i]", 0, false),
            ("z = v[smaller(v[1])].A[1, 1]", 0, false),
            ("z = s.A[next(i), 1]", 3301, false),
            ("s.A[i, j] = 9", 0, true),
            ("s.A[i, j] = s.A[j, i] + 1", 0, true),
            ("s.A[i, j] = A", 3200, true),
            ("s.A[i, j] = \"a\"", 3253, true),
            ("s.A[3, j] = 9", 3301, true),
            ("s.A[1.5, j] = -0", 0, true),
            ("s.A[i, j] = .b", 0, true),
            ("s.in.M[i, 1] = 9", 0, true),
            ("v[i].A[j, 2] = v[j].A[i, 2]", 0, true),
            ("v[2].in.M[j, i] = z", 0, true),
            ("v[2].k = s.k + 1", 0, true),
            ("s.A = 5", 0, false),
            ("A = s.A; s.A[i, j] = 9", 0, true),
            ("s.A = A; A[i, j] = 9; s.A[j, i] = 8", 0, true),
            (
                "v[1] = v[2]; v[1].A[1, 1] = 9; v[2].in.M[1, 1] = 8",
                0,
                true,
            ),
            ("z = (s.A[i, j] = 9)", 0, true),
            ("(*p)[i, j] = 9; s.A[j, j] = (*p)[i, j]", 0, true),
            ("s.A[smaller(s), i] = 7", 0, false),
            ("both(s, s.A, 2)", 0, false),
            ("both(v[2], v[2].A, 1); v[2].A[2, 2] = 6", 0, true),
            ("b.X[i, 1] = 9; b.n = b.n + 1", 0, true),
            ("d.X[i, 1] = 9; d.kid(1); d.own(2)", 0, true),
            (
                "b.bare(1); b.own(2); b.own(1); b.count = b.count + 1",
                0,
                false,
            ),
            ("b.bare(3)", 3301, false),
            ("z = mod(i, 2) + abs(-3)", 0, true),
            ("z = floor(i / 3)", 0, true),
            ("z = abs(A)[1, 1]", 0, true),
            ("z = abs(\"a\")", 3251, false),
        ] {
            let tree = end_of(MataEngineMode::Ast, body);
            let run = end_of(MataEngineMode::Bytecode, body);
            if run != tree {
                wrong.push(format!("{body}\n  {tree:?}\n  {run:?}"));
            } else if tree.0 != rc || is_short && run.2 <= without {
                wrong.push(format!("{body}: r({}), {} shortcuts", tree.0, run.2));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A function of numbers gives the bits that it gives for a matrix, however it is called.
    #[test]
    fn functions_of_numbers_give_the_bits_of_functions_of_matrices() {
        let calls = |of: &str, y: &str, element: &str| -> String {
            let one = [
                "abs", "sqrt", "exp", "ln", "log", "floor", "ceil", "trunc", "sign",
            ];
            let two = ["mod", "round", "reldif"];
            let one = one.iter().map(|f| format!("{f}({of}){element}"));
            let two = two.iter().map(|f| format!("{f}({of}, {y}){element}"));
            one.chain(two).collect::<Vec<_>>().join(", ")
        };
        let text = format!(
            r#"
void f() {{
real scalar i, j, x, y, n
real rowvector X, M
real matrix R, S, T
X = (0, -0, 1, -1, .5, -.5, 2.5, -2.5, 3, 7.3, 1e-320, 1e300, -1e300, 1e17, 4503599627370497.5, 710, -750, ., .a, .z)
n = cols(X)
R = S = T = J(n * n, 12, 0)
for (i = 1; i <= n; i++) {{
for (j = 1; j <= n; j++) {{
x = X[i]
y = X[j]
M = J(1, 2, x)
R[(i - 1) * n + j, .] = ({})
S[(i - 1) * n + j, .] = ({})
T[(i - 1) * n + j, .] = ({})
}}
}}
st_matrix("R", R)
st_matrix("S", S)
st_matrix("T", T)
}}
f()
"#,
            calls("x", "y", ""),
            calls("(j > 0 ? x : y)", "y", ""),
            calls("M", "J(1, 2, y)", "[1]"),
        );
        for engine in [MataEngineMode::Ast, MataEngineMode::Bytecode] {
            let mut vm = MataVm::new();
            vm.set_engine_mode(engine);
            let mut host = TestHost::default();
            vm.run(&mut host, text.as_bytes(), &RunOptions::abort())
                .unwrap_or_else(|e| panic!("{engine:?}: {e}"));
            let bits = |name: &str| -> Vec<String> {
                let m = host.st_matrix(name).unwrap().unwrap();
                let bits = |x: &crate::MataReal| match x.value() {
                    Some(value) => format!("{:x}", value.to_bits()),
                    None => format!("{x:?}"),
                };
                m.as_slice().iter().map(bits).collect()
            };
            let one_way = bits("R");
            assert_eq!(one_way.len(), 400 * 12);
            for (i, (a, b)) in one_way.iter().zip(bits("S")).enumerate() {
                assert_eq!(*a, b, "{engine:?}: row {}, call {}", i / 12, i % 12);
            }
            for (i, (a, b)) in one_way.iter().zip(bits("T")).enumerate() {
                assert_eq!(*a, b, "{engine:?}: row {}, call {} of M", i / 12, i % 12);
            }
        }
    }
}
