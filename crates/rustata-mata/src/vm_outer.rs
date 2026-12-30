//! Loops outside of functions: `mata: for (i=1; i<=n; i++) ...`.
//!
//! Only functions have bytecode, so such a loop walks the syntax tree, several times slower than the
//! same loop in a function. Once it has made many passes, the rest of it runs as a function without a
//! name. That gets the global variables it uses by reference, as every function gets its arguments,
//! and so leaves in them what the loop would.

use std::collections::HashMap;
use std::sync::Arc;

use crate::ast::{Block, FunctionDef, Ident, Param, Stmt, StmtKind};
use crate::bytecode::{BcOp, compile_bytecode, variables_in};
use crate::effects::BuiltinEffects;
use crate::error::MataResult;
use crate::host::MataHost;
use crate::stdlib::lookup_builtin;
use crate::value::MataValue;

use super::{Arg, MataEngineMode, MataVm, UserFunction};

/// How many passes the loops of one statement make before: a translation takes as long as some
/// hundred of them.
const PASSES_BEFORE: u64 = 500;

/// The loops of the statement that runs now, outside of functions.
#[derive(Debug, Clone, Default)]
pub(super) struct OuterLoops {
    passes: u64,
    /// By the address of the loop, which stays where it is as long as the statement runs.
    found: HashMap<usize, Found>,
}

#[derive(Debug, Clone)]
enum Found {
    /// The passes of the loop, with a parameter for each of its variables.
    Function(Arc<UserFunction>),
    /// There is none, at least until this many passes are made: a variable may not exist yet.
    NothingUntil(u64),
}

impl OuterLoops {
    /// Forget the loops that became functions: their calls may mean another function now.
    pub(super) fn forget_functions(&mut self) {
        self.found.clear();
    }
}

impl MataVm {
    /// Makes all other passes of `stmt`, a loop that is at the start of one, if it stands outside of
    /// functions and is worth it. None if it has to go on as before.
    #[inline]
    pub(super) fn finish_outer_loop(
        &mut self,
        host: &mut dyn MataHost,
        stmt: &Stmt,
    ) -> Option<MataResult<()>> {
        if !self.frames.is_empty() {
            return None;
        }
        self.outer_loops.passes += 1;
        if self.outer_loops.passes < PASSES_BEFORE {
            return None;
        }
        self.run_outer_loop(host, stmt)
    }

    #[inline(never)]
    fn run_outer_loop(&mut self, host: &mut dyn MataHost, stmt: &Stmt) -> Option<MataResult<()>> {
        let passes = self.outer_loops.passes;
        let place = std::ptr::from_ref(stmt) as usize;
        let function = match self.outer_loops.found.get(&place) {
            Some(Found::Function(function)) => Arc::clone(function),
            Some(&Found::NothingUntil(later)) if passes < later => return None,
            _ => {
                let function = self.outer_loop_as_function(stmt).map(Arc::new);
                let found = function.clone().map_or(
                    Found::NothingUntil(passes.saturating_mul(4)),
                    Found::Function,
                );
                self.outer_loops.found.insert(place, found);
                function?
            }
        };
        let params = function.def.params.iter();
        let args: Option<Vec<_>> = params.map(|p| self.outer_variable(&p.name.name)).collect();
        let end = self.call_user(host, &function, args?, None);
        Some(end.map(|_| ()))
    }

    /// The global variable `name`, if it exists and is no structure, whose members a function finds by
    /// the type that it declares.
    fn outer_variable(&self, name: &str) -> Option<Arg<'static>> {
        let id = *self.globals.get(name)?;
        let value = self.slots.get(id).ok()?;
        (!matches!(value, MataValue::Struct(_))).then_some(Arg::Slot(id))
    }

    /// The passes of `stmt` as a function of the global variables in it.
    fn outer_loop_as_function(&mut self, stmt: &Stmt) -> Option<UserFunction> {
        // Code of a file has private functions, and leaves a trace of what it calls.
        let is_own_code = self.scope.is_none() && self.source_sha256.is_none();
        if self.engine_mode != MataEngineMode::Bytecode || !is_own_code || !stays_inside(stmt) {
            return None;
        }
        let kind = match &stmt.kind {
            StmtKind::For {
                cond, step, body, ..
            } => StmtKind::For {
                init: None,
                cond: cond.clone(),
                step: step.clone(),
                body: body.clone(),
            },
            other => other.clone(),
        };
        let span = stmt.span;
        let body = Block {
            stmts: vec![Stmt { kind, span }],
            span,
        };
        let variables = variables_in(&body);
        if !(variables.iter()).all(|name| self.outer_variable(name).is_some()) {
            return None;
        }
        let param = |name: String| Param {
            ty: None,
            name: Ident::new(name, span),
            optional: false,
            span,
        };
        let def = FunctionDef {
            return_type: None,
            function_keyword: false,
            class: None,
            name: Ident::new("", span),
            params: variables.into_iter().map(param).collect(),
            body,
            span,
        };
        let bytecode = compile_bytecode(&def)?;
        // A call through a pointer can reach every function.
        let calls_a_pointer = |op: &BcOp| matches!(op, BcOp::CallIndirectBegin { .. });
        let callees = &bytecode.callee_names;
        if !bytecode.field_names.is_empty()
            || bytecode.ops.iter().any(calls_a_pointer)
            || !callees.iter().all(|f| self.leaves_variables(f))
        {
            return None;
        }
        let id = self.next_fn_id;
        self.next_fn_id = self.next_fn_id.wrapping_add(1);
        Some(UserFunction {
            def,
            scope: None,
            scope_arc: None,
            source_sha256: None,
            id,
            source_sha_id: None,
            has_static_type_err: false,
            has_param_type_checks: false,
            hoisted_decls: Vec::new(),
            bytecode: Some(Arc::new(bytecode)),
            native_method: None,
        })
    }

    /// Whether `name()` is a built-in function that neither drops or makes a global variable nor asks
    /// for the function that calls it.
    fn leaves_variables(&self, name: &str) -> bool {
        let is_defined = self.lookup_function_in_scope(name, None).is_some()
            || self.is_struct_or_class_in_scope(name, None);
        let reaches_further = |effects: BuiltinEffects| {
            [
                BuiltinEffects::REENTERS_STATA,
                BuiltinEffects::INVOKES_CALLBACK,
                BuiltinEffects::STATEFUL_RUNTIME,
            ]
            .into_iter()
            .any(|effect| effects.contains(effect))
        };
        !is_defined && lookup_builtin(name).is_some_and(|f| !reaches_further(f.meta.effects))
    }
}

/// Whether `stmt` consists of loops, conditions and expressions, and never leaves the outermost loop
/// for another place than its end.
fn stays_inside(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Expr(_) | StmtKind::Break | StmtKind::Continue | StmtKind::Empty => true,
        StmtKind::Block(block) => block.stmts.iter().all(stays_inside),
        StmtKind::If {
            then_branch,
            else_branch,
            ..
        } => stays_inside(then_branch) && else_branch.as_deref().is_none_or(stays_inside),
        StmtKind::For { body, .. }
        | StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. } => stays_inside(body),
        StmtKind::Decl(_)
        | StmtKind::Return(_)
        | StmtKind::Goto(_)
        | StmtKind::Label(_)
        | StmtKind::Pragma { .. }
        | StmtKind::Version(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use crate::host::MataHost;
    use crate::vm::tests::TestHost;
    use crate::vm::{MataEngineMode, MataVm, RunOptions};

    const VARIABLES: &str = r#"
real scalar next(real scalar x) {
x = x + 1
return(x)
}
struct pair {
real scalar one
}
struct pair scalar make() {
struct pair scalar q
q.one = 5
return(q)
}
a = b = z = i = j = k = 0
n = 3000
x = (1::3000) :/ 4
r = (3, 1, 4, 1, 5, 9, 2, 6)
A = J(60, 50, 2)
s = ""
q = make()
p = &z
none = &args()
again = &next()
"#;

    const HELD: &str = r#"
st_matrix("A", A)
st_matrix("x", x)
st_matrix("rest", (a, b, i, j, k, n, strlen(s), missing(x), rows(x), sum(x), sum(A), r, q.one))
st_matrix("z", z)
"#;

    /// Run `body` outside of functions: its return code, what the variables hold in the end, and how
    /// many loops became a function.
    fn end_of(engine: MataEngineMode, body: &str) -> (i32, String, u32) {
        let mut vm = MataVm::new();
        vm.set_engine_mode(engine);
        let mut host = TestHost::default();
        let mut run = |vm: &mut MataVm, text: &str| {
            let end = vm.run(&mut host, text.as_bytes(), &RunOptions::abort());
            end.map_or_else(|e| e.stata_rc(), |_| 0)
        };
        assert_eq!(run(&mut vm, VARIABLES), 0);
        let defined = vm.next_fn_id;
        let rc = run(&mut vm, body);
        let translated = vm.next_fn_id - defined;
        assert_eq!(run(&mut vm, HELD), 0, "{body}");
        let held: Vec<String> = ["A", "x", "rest", "z"]
            .iter()
            .map(|name| match host.st_matrix(name) {
                Ok(Some(m)) => format!("{name} {:?} {:?}", m.shape(), m.as_slice()),
                _ => format!("no {name}"),
            })
            .collect();
        (rc, held.join("\n"), translated)
    }

    /// Statements, return code, and how many loops have to become a function.
    #[test]
    fn a_loop_outside_of_functions_ends_as_its_syntax_tree_does() {
        let mut wrong = Vec::new();
        for (body, rc, translated) in [
            ("for (i = 1; i <= n; i++) z = z + x[i]", 0, 1),
            (
                "for (i = 1; i <= n; i++) {\nx[i] = x[i] ^ 2\nif (i > 2000) break\n}",
                0,
                1,
            ),
            (
                "i = 0\nwhile (i < n) {\ni++\nif (mod(i, 3)) continue\nz = z + x[i]\n}",
                0,
                1,
            ),
            ("i = 0\ndo {\ni++\nz = z * .5 + x[i]\n} while (i < n)", 0, 1),
            ("for (i = 1; i <= 100; i++) z = z + i", 0, 0),
            // The inner loop first, then the outer one with all that is left.
            (
                "for (i = 1; i <= rows(A); i++) for (j = 1; j <= cols(A); j++) A[i, j] = i / j",
                0,
                2,
            ),
            // `y` begins to exist on the way.
            (
                "for (i = 1; i <= n; i++) {\nif (i == 900) y = i\nz = z + 1\n}",
                0,
                1,
            ),
            (
                "for (i = 1; i <= n; i++) {\nif (i == 2900) z = nothing\nz = z + 1\n}",
                3499,
                0,
            ),
            ("for (i = 1; i <= n; i++) z = z + x[i + 1]", 3301, 1),
            ("for (i = 1; i <= n; i++) if (i == 700) x = x \\ i", 0, 1),
            ("for (i = 1; i <= n; i++) if (i > 2990) s = s + \"a\"", 0, 1),
            ("for (i = 1; i <= n; i++) *p = *p + i", 0, 1),
            ("for (i = 1; i <= n; i++) p = &x[1]\nz = *p", 0, 1),
            (
                "for (i = 1; i <= n; i++) st_matrix(\"w\", i)\nz = st_matrix(\"w\")",
                0,
                1,
            ),
            ("for (i = 1; i <= n; i++) z = next(i)", 0, 0),
            ("for (i = 1; i <= n; i++) z = z + args()", 0, 0),
            ("for (i = 1; i <= n; i++) q.one = q.one + 1", 0, 0),
            // Through a pointer: the function that counts its arguments, and one of this code.
            ("for (i = 1; i <= n; i++) z = z + (*none)()", 0, 0),
            (
                "for (i = 1; i <= n; i++) if (mod(i, 2)) z = (*again)(i)",
                0,
                0,
            ),
            (
                "for (i = 1; i <= n; i++) z = (i > 2000 ? \"text\" : i)\nz = strlen(z)",
                0,
                1,
            ),
        ] {
            let tree = end_of(MataEngineMode::Ast, body);
            let run = end_of(MataEngineMode::Bytecode, body);
            if (run.0, &run.1) != (tree.0, &tree.1) {
                wrong.push(format!(
                    "{body}: another end, r({}) and r({})",
                    tree.0, run.0
                ));
            } else if (run.0, run.2) != (rc, translated) || tree.2 != 0 {
                wrong.push(format!("{body}: r({}), translated: {}", run.0, run.2));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_loop_outside_of_functions_can_be_stopped() {
        let mut vm = MataVm::new();
        let mut host = TestHost {
            interrupt_after: Some(2000),
            ..TestHost::default()
        };
        let text = &b"z = 0\nwhile (1) z = z + 1"[..];
        let end = vm.run(&mut host, text, &RunOptions::abort());
        assert_eq!(end.map_or_else(|e| e.stata_rc(), |_| 0), 1);
        assert!(vm.outer_loops.found.is_empty());
    }
}
