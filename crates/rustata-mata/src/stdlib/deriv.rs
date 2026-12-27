//! `deriv()`: numerical derivatives of a user-written Mata function.
//!
//! Black-box Stata 19.5 contracts, read from the points at which it runs an evaluator:
//! - The evaluator returns a real scalar (type `d`), a column of values that add up (`v`) or a row of
//!   functions (`t`). Parameter `i` moves by `s_i h_i` to both sides, rounded to single precision, with
//!   `h_i = (|p_i| + 1e-3) / 1e3` and a scale `s_i` that is 1 at first and kept from run to run.
//! - For `d` and `v` the search for `s_i` is the one of `ml` and `optimize()`, see
//!   [`crate::opt_numderiv::sides`]. For `t` every function has its own scales, and after 21 steps
//!   that do not fit the first one counts. If steps two to six change nothing, the derivative is zero;
//!   that holds for `d` too, but only until the type is set.
//! - Without a search `h_i = (|p_i| + c) c`, `c` being the cube root of the precision for first
//!   derivatives and its fourth root for second ones, which get values of their own.
//! - The value at the parameters is kept until they are set again, whatever else is set in between.
//! - Steps set after a run are missing in Stata. They move nothing, and so do they here.

use std::sync::Arc;

use super::optimize::{
    field, field_f64, missing_real_matrix, numbers, real_mat_from_slice as mat, set_field,
    string_of,
};
use super::*;
use crate::opt_numderiv::{BOUNDS, MAX_STEP, NO_DERIVATIVES, Sides, Stop, sides, single};
use crate::value::{MataStruct, StructLayout};
use crate::vm::{RC_COLVECTOR_REQUIRED, RC_POINTER_REQUIRED, RC_ROWVECTOR_REQUIRED};

pub(crate) const TYPE_NAME: &str = "deriv__struct";
/// `epsilon(1)^(1/3)` and `epsilon(1)^(1/4)` with Stata's last digits.
const ROOTS: [f64; 2] = [6.055454452393348e-6, 0.00012207031250000008];
const RC_NOT_ALLOWED: i32 = 3498;
const RC_NOT_SUPPORTED: i32 = 3499;
/// Stata returns a pointer to what it keeps if the last argument is left out.
const NO_POINTER: &str = "a pointer to the setting is not supported";

pub(super) fn register(map: &mut HashMap<&'static str, BuiltinEntry>, next_id: &mut u16) {
    use crate::effects::{BuiltinArgMode as B, BuiltinEffects as E, BuiltinMeta as M};
    register_builtins!(map, next_id,
        "deriv_init" [M::PURE_READONLY] => |c| {
            c.arity(0, 0)?;
            Ok(MataValue::structure(new_handle()?))
        },
        "deriv" | "_deriv" [M::mutate_slot(1 << 0, E::ALL)] => |c| {
            c.arity(2, 2)?;
            let mut s = handle(c)?;
            let todo = c.real_scalar(1)?.value().unwrap_or(f64::NAN);
            let strict = c.name == "deriv";
            let code = run(c, &mut s, todo, strict)?;
            keep(c, s.clone())?;
            if !strict {
                return Ok(rs(f64::from(code)));
            }
            if code != 0 {
                return Err(MataError::runtime(return_code(&s), string_of(&field(&s, "r_errortext"))));
            }
            let of_row = string_of(&field(&s, "evaluatortype")) == "t";
            Ok(field(&s, match (todo > 0.0, of_row) {
                (false, true) => "r_values",
                (false, false) => "r_value",
                (true, true) => "r_Jacobian",
                (true, false) if todo > 1.0 => "r_Hessian",
                (true, false) => "r_gradient",
            }))
        },
        "deriv_init_evaluator" | "deriv_init_evaluatortype" | "deriv_init_params" | "deriv_init_narguments"
        | "deriv_init_weights" | "deriv_init_h" | "deriv_init_scale" | "deriv_init_bounds" | "deriv_init_search"
        | "deriv_init_verbose" [M::mutate_from(2, B::MutateSlot(1 << 0), E::PURE)] => |c| setter(c),
        "deriv_init_argument" [M::mutate_from(3, B::MutateSlot(1 << 0), E::PURE)] => |c| {
            c.arity(2, 3)?;
            let mut s = handle(c)?;
            let i = argument_number(c, 1.0)?;
            if !c.has(2) {
                return Err(refused(c, RC_NOT_SUPPORTED, NO_POINTER));
            }
            let v = c.value(2)?.into_owned();
            set_field(&mut s, &format!("arg{i}"), v);
            let n = field_f64(&s, "narguments").unwrap_or(0.0).max(i);
            set_field(&mut s, "narguments", rs(n));
            keep(c, s)?;
            Ok(MataValue::Void)
        },
        "deriv_result_value" | "deriv_result_values" | "deriv_result_gradient" | "deriv_result_scores"
        | "deriv_result_Jacobian" | "deriv_result_Hessian" | "deriv_result_h" | "deriv_result_scale"
        | "deriv_result_errorcode" | "deriv_result_errortext" [M::PURE_READONLY] => |c| {
            c.arity(1, 1)?;
            Ok(field(&handle(c)?, &c.name.replace("deriv_result_", "r_")))
        },
        "deriv_result_delta" [M::PURE_READONLY] => |c| {
            c.arity(1, 1)?;
            let s = handle(c)?;
            let (h, scale) = (numbers(&s, "r_h"), field(&s, "r_scale"));
            let delta: Vec<f64> = cells(&scale).iter().zip(h.iter().cycle()).map(|(x, h)| single(x * h)).collect();
            Ok(mat(scale.shape().0, h.len(), &delta))
        },
        "deriv_result_returncode" [M::PURE_READONLY] => |c| {
            c.arity(1, 1)?;
            Ok(rs(f64::from(return_code(&handle(c)?))))
        },
    );
}

const FIELDS: &str = "evaluator evaluatortype params narguments weights h scale bounds search verbose \
    r_value r_values r_gradient r_scores r_Jacobian r_Hessian r_h r_scale r_errorcode r_errortext \
    arg1 arg2 arg3 arg4 arg5 arg6 arg7 arg8 arg9";

static LAYOUT: OnceLock<Arc<StructLayout>> = OnceLock::new();

/// Refuses the copy of an element that is a handle (`T = D[2]`) or holds one (`b[2]` with a handle
/// in `b[2].S`). Functions get the element by reference, but in Stata `T` shares it too. Here `T`
/// is a copy, and what `deriv_init_params(T, p)` sets would be lost in `D[2]` without an error.
pub(crate) fn refuse_handle_copy(s: &MataStruct) -> MataResult<()> {
    fn holds_handle(s: &MataStruct) -> bool {
        s.type_name() == TYPE_NAME
            || s.field_values().iter().any(|v| match v {
                MataValue::Struct(m) => m.as_slice().iter().any(holds_handle),
                _ => false,
            })
    }
    // Without a layout there is no handle yet
    if LAYOUT.get().is_some() && holds_handle(s) {
        let text = "a copy of a deriv() handle in an element of a matrix is not supported";
        return Err(MataError::runtime(RC_NOT_SUPPORTED, text));
    }
    Ok(())
}

fn new_handle() -> MataResult<MataStruct> {
    let layout = LAYOUT.get_or_init(|| {
        let names = FIELDS.split(' ').map(String::from).collect();
        StructLayout::new(TYPE_NAME, names, false).expect("unique deriv fields")
    });
    let values = FIELDS.split(' ').map(|name| match name {
        "evaluator" => MataValue::null_pointer(),
        "evaluatortype" | "r_errortext" => sv(""), // The type is d as long as it is not set
        "narguments" | "r_errorcode" => rs(0.0),
        "weights" => rs(1.0),
        "bounds" => mat(1, 2, &BOUNDS),
        "search" => sv("interpolate"),
        "verbose" => sv("on"),
        "r_value" => MataValue::missing(MissingTag::Dot),
        "r_values" => missing_real_matrix(0, 1),
        "r_scores" | "r_Hessian" => MataValue::default(),
        name if name.starts_with("arg") => MataValue::Void,
        _ => missing_real_matrix(1, 0),
    });
    MataStruct::from_layout(Arc::clone(layout), values.collect())
}

fn handle(c: &Call<'_>) -> MataResult<MataStruct> {
    match &*c.value(0)? {
        MataValue::Struct(m) if m.is_scalar() && m.as_slice()[0].type_name() == TYPE_NAME => {
            Ok(m.as_slice()[0].clone())
        }
        _ => Err(MataError::TypeMismatch {
            rc: 3261,
            message: format!("{}: deriv_init() handle required", c.what()),
        }),
    }
}

fn refused(c: &Call<'_>, rc: i32, why: &str) -> MataError {
    MataError::runtime(rc, format!("{}: {why}", c.what()))
}

/// Keeps the changed handle, which has to be a variable.
fn keep(c: &mut Call<'_>, s: MataStruct) -> MataResult<()> {
    let Some(loc) = c.vm.arg_loc(c.arg(0)?)? else {
        return Err(refused(c, RC_NOT_SUPPORTED, "handle has to be a variable"));
    };
    *c.vm.loc_instance_mut(&loc)? = s;
    Ok(())
}

/// `deriv_init_X(S, v)` stores `v`; `deriv_init_X(S)` returns the setting.
fn setter(c: &mut Call<'_>) -> MataResult<MataValue> {
    c.arity(1, 2)?;
    let mut s = handle(c)?;
    let key = c.name.trim_start_matches("deriv_init_");
    if !c.has(1) {
        let v = field(&s, key);
        return Ok(match (key, string_of(&v).as_str()) {
            ("weights", _) => return Err(refused(c, RC_NOT_SUPPORTED, NO_POINTER)),
            ("evaluatortype", "") => sv("d"),
            ("evaluatortype", "t") => sv("v"), // Stata says so
            _ => v,
        });
    }
    // What the last run used. A missing setting takes that shape
    let used = match key {
        "h" | "scale" => field(&s, &format!("r_{key}")).shape(),
        _ => (1, 0),
    };
    let v = setting(c, key, used)?;
    let is_set = !cells(&v).is_empty() && !has_missing(&cells(&v));
    match key {
        "params" => {
            set_field(&mut s, "r_value", MataValue::missing(MissingTag::Dot));
            set_field(&mut s, "r_values", missing_real_matrix(0, 1));
        }
        "h" if is_set => set_field(&mut s, "r_h", missing_real_matrix(used.0, used.1)),
        "scale" => set_field(&mut s, "r_scale", missing_real_matrix(used.0, used.1)),
        _ => {}
    }
    set_field(&mut s, key, v);
    keep(c, s)?;
    Ok(MataValue::Void)
}

/// What `deriv_init_X(S, v)` stores for `v`. A missing value takes back the `used` steps or scales.
fn setting(c: &Call<'_>, key: &str, used: (usize, usize)) -> MataResult<MataValue> {
    let v = c.value(1)?.into_owned();
    let ((rows, cols), real) = (v.shape(), matches!(v, MataValue::RealMatrix(_)));
    let (text, x) = (string_of(&v), cells(&v));
    match key {
        "params" | "h" | "bounds" if rows != 1 => {
            return Err(refused(c, RC_ROWVECTOR_REQUIRED, "row vector required"));
        }
        "weights" if cols != 1 => {
            return Err(refused(c, RC_COLVECTOR_REQUIRED, "column vector required"));
        }
        "params" | "h" | "bounds" | "weights" | "scale" if !real => {
            return Err(real_required(&c.what()));
        }
        "evaluator" | "evaluatortype" | "search" | "verbose" if (rows, cols) != (1, 1) => {
            return Err(scalar_required(&c.what()));
        }
        _ => {}
    }
    Ok(match (key, text.as_str(), &x[..]) {
        ("narguments", ..) => rs(argument_number(c, 0.0)?),
        ("h" | "scale", _, x) if has_missing(x) => missing_real_matrix(used.0, used.1),
        ("weights", _, []) => rs(1.0),
        ("bounds", _, &[a, b]) if (a * b).is_nan() && a.min(b).min(0.0) == 0.0 => {
            mat(1, 2, &BOUNDS)
        }
        ("bounds", _, &[a, b]) if a.min(b) >= 0.0 => mat(1, 2, &[a.min(b), a.max(b)]),
        ("verbose", _, [0.0]) => sv("off"),
        ("verbose", _, [1.0]) => sv("on"),
        ("search", "bracket", _) => {
            return Err(refused(c, RC_NOT_SUPPORTED, "\"bracket\" is not supported"));
        }
        ("evaluator" | "params" | "h" | "scale" | "weights", ..)
        | ("evaluatortype", "d" | "v" | "t", _)
        | ("search", "interpolate" | "off", _)
        | ("verbose", "on" | "off", _) => v,
        _ => return Err(refused(c, RC_NOT_ALLOWED, "argument not allowed")),
    })
}

/// The numbers of a real matrix, row by row; missing ones are NaN.
fn cells(v: &MataValue) -> Vec<f64> {
    let number = |x: &MataReal| x.value().unwrap_or(f64::NAN);
    match v {
        MataValue::RealMatrix(m) => m.as_slice().iter().map(number).collect(),
        _ => Vec::new(),
    }
}

fn has_missing(v: &[f64]) -> bool {
    v.iter().any(|x| x.is_nan())
}

/// The number of an argument, from `least` to 9.
fn argument_number(c: &Call<'_>, least: f64) -> MataResult<f64> {
    if c.raw(1)?.shape() != (1, 1) {
        return Err(scalar_required(&c.what()));
    }
    match c.real_scalar(1)?.value() {
        Some(i) if (least..=9.0).contains(&i) && i.fract() == 0.0 => Ok(i),
        _ => Err(refused(c, RC_NOT_ALLOWED, "argument not allowed")),
    }
}

/// Error codes, their return codes and texts.
#[rustfmt::skip]
const ERRORS: [(i32, i32, &str); 7] = [
    (1, 198, "invalid todo argument"),
    (2, 111, "evaluator function required"),
    (3, 459, "parameter values required"),
    (4, 459, "parameter values not feasible"),
    (5, 459, NO_DERIVATIVES),
    (6, 459, "could not calculate numerical derivatives -- flat or discontinuous region encountered"),
    (17, 459, "Hessian calculations not allowed with type t evaluators"),
];

fn return_code(s: &MataStruct) -> i32 {
    let code = field_f64(s, "r_errorcode");
    let found = ERRORS.iter().find(|e| Some(f64::from(e.0)) == code);
    found.map_or(0, |e| e.1)
}

fn fail(s: &mut MataStruct, code: i32) -> i32 {
    let text = ERRORS.iter().find(|e| e.0 == code).map_or("", |e| e.2);
    set_field(s, "r_errorcode", rs(f64::from(code)));
    set_field(s, "r_errortext", sv(text));
    code
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// One value.
    Value,
    /// A column of values that add up.
    Terms,
    /// A row of functions.
    Row,
}

/// The function at hand: the evaluator with its arguments.
struct Function<'a, 'b> {
    c: &'a mut Call<'b>,
    name: String,
    kind: Kind,
    p: Vec<f64>,
    arguments: Vec<MataValue>,
    weights: Vec<f64>,
    /// How many terms it has, once that is known.
    terms: Option<usize>,
}

impl Function<'_, '_> {
    /// The values after steps from the parameters in some directions; missing ones are NaN.
    fn at(&mut self, steps: &[(usize, f64)]) -> MataResult<Vec<f64>> {
        let mut p = self.p.clone();
        for &(i, step) in steps {
            if step.abs() > MAX_STEP {
                p[i] = f64::NAN;
            } else if !step.is_nan() {
                p[i] += single(step);
            }
        }
        let mut args = vec![mat(1, p.len(), &p)];
        args.extend(self.arguments.iter().cloned());
        args.push(match self.kind {
            Kind::Terms => missing_real_matrix(0, 1),
            _ => MataValue::missing(MissingTag::Dot),
        });
        let host = &mut **self.c.host.get_mut();
        let (_, outs) = self.c.vm.call_with_values(host, &self.name, args)?;
        let v = outs.into_iter().last().unwrap_or(MataValue::Void);
        if !matches!(v, MataValue::RealMatrix(_)) {
            return Err(real_required("deriv()"));
        }
        let (rows, cols) = v.shape();
        let fits = match self.kind {
            Kind::Value => (rows, cols) == (1, 1),
            Kind::Terms => cols == 1 && self.terms.is_none_or(|n| n == rows),
            Kind::Row => rows == 1,
        };
        if !fits {
            return Err(self.wrong_shape());
        }
        Ok(cells(&v))
    }

    fn wrong_shape(&self) -> MataError {
        let text = format!("deriv(): shape of the values of {}()", self.name);
        MataError::runtime(3200, text)
    }

    /// The weighted sum of the values or of their slopes, where terms without a value are left out.
    fn sum(&self, v: &[f64]) -> f64 {
        let mut total = QuadSum::default();
        for (x, w) in v.iter().zip(self.weights.iter().cycle()) {
            if !(x * w).is_nan() {
                total.add(x * w);
            }
        }
        total.value()
    }

    /// The value; missing if any of its terms is.
    fn total(&self, v: &[f64]) -> f64 {
        let gap = has_missing(v);
        if gap { f64::NAN } else { self.sum(v) }
    }
}

/// Runs `deriv(S, todo)` and returns the error code. `strict` does not go on without a value.
#[allow(clippy::too_many_lines)]
fn run(c: &mut Call<'_>, s: &mut MataStruct, todo: f64, strict: bool) -> MataResult<i32> {
    if ![0.0, 1.0, 2.0].contains(&todo) {
        return Ok(fail(s, 1));
    }
    let p = numbers(s, "params");
    let k = p.len();
    if k == 0 {
        return Ok(fail(s, 3));
    }
    let evaluator = match field(s, "evaluator") {
        MataValue::Pointer(m) => m.as_slice().first().cloned(),
        _ => None,
    };
    let name = match evaluator {
        Some(MataPointer::Null) => return Ok(fail(s, 2)),
        Some(MataPointer::Function(f)) => f.to_string(),
        _ => return Err(refused(c, RC_POINTER_REQUIRED, "function required")),
    };
    let (kind, weights) = match string_of(&field(s, "evaluatortype")).as_str() {
        "t" => (Kind::Row, vec![1.0]),
        "v" => (Kind::Terms, numbers(s, "weights")),
        _ => (Kind::Value, vec![1.0]),
    };
    if kind == Kind::Row && todo > 1.0 {
        return Ok(fail(s, 17));
    }
    let n = field_f64(s, "narguments").unwrap_or(0.0) as usize;
    let arguments: Vec<MataValue> = (1..=n).map(|i| field(s, &format!("arg{i}"))).collect();
    if arguments.contains(&MataValue::Void) {
        return Err(MataError::runtime(3010, "deriv(): argument not set"));
    }
    let no_type = string_of(&field(s, "evaluatortype")).is_empty();
    let mut f = Function {
        c,
        name,
        kind,
        p,
        arguments,
        weights,
        terms: None,
    };

    // The values at the parameters
    let (value, values) = (field(s, "r_value"), field(s, "r_values"));
    let mut v0 = cells(if kind == Kind::Value { &value } else { &values });
    let known = match kind {
        Kind::Row => values.shape().0 == 1 && !has_missing(&v0),
        _ => !has_missing(&cells(&value)),
    };
    if todo == 0.0 || !known {
        v0 = f.at(&[])?;
    }
    let n = v0.len();
    if (kind == Kind::Terms && f.weights.len() != 1 && f.weights.len() != n) || n == 0 {
        return Err(f.wrong_shape());
    }
    f.terms = Some(n);
    let gap = has_missing(&v0);
    let f0 = match kind {
        Kind::Row => f64::NAN,
        Kind::Terms if known && todo > 0.0 => cells(&value)[0],
        _ => f.total(&v0),
    };
    set_field(s, "r_value", mat(1, 1, &[f0]));
    match kind {
        Kind::Value => {}
        Kind::Terms => set_field(s, "r_values", mat(n, 1, &v0)),
        Kind::Row => set_field(s, "r_values", mat(1, n, &v0)),
    }

    // The steps
    let own = numbers(s, "h");
    let own_h = own.len() == k && !has_missing(&own);
    let mut h = numbers(s, "r_h");
    if h.len() != k {
        h = if own_h { own } else { vec![1.0; k] };
    }
    let functions = if kind == Kind::Row { n } else { 1 };
    let fits = |v: &MataValue| {
        let (rows, cols) = v.shape();
        cols == k && (rows == functions || kind != Kind::Row && rows > 0)
    };
    let (mut kept, mut set) = (field(s, "r_scale"), field(s, "scale"));
    if cells(&set).iter().all(|x| x.is_nan()) {
        set = missing_real_matrix(1, 0);
        if cells(&kept).iter().all(|x| x.is_nan()) {
            kept = set.clone();
        }
    }
    let (rows, mut scale) = match [kept, set].into_iter().find(fits) {
        Some(v) => (v.shape().0, cells(&v)),
        None => (functions, vec![1.0; functions * k]),
    };
    let search = string_of(&field(s, "search")) != "off";
    let bounds = [0, 1].map(|i| numbers(s, "bounds")[i]);
    // How far parameter `i` moves at scale 1, for the derivatives of this order
    let unit = |f: &Function<'_, '_>, h: &[f64], i: usize, order: usize| {
        let (x, root) = (f.p[i].abs(), ROOTS[order - 1]);
        match (own_h, search) {
            (true, _) => h[i],
            (false, true) => (x + 1e-3) * 1e-3,
            (false, false) => (x + root) * root,
        }
    };
    let slope = |a: f64, z: f64, step: f64| match single(step) {
        0.0 if todo < 2.0 => 0.0 * (a - z),
        step => (a - z) / (2.0 * step),
    };

    let mut code = 0;
    let (mut grad, mut jac) = (vec![f64::NAN; k], vec![f64::NAN; n * k]);
    let (mut scores, mut hess) = (vec![f64::NAN; n * k], vec![f64::NAN; k * k]);
    if strict && gap {
        code = fail(s, 4);
    } else if todo > 0.0 && kind == Kind::Row {
        for cell in 0..n * k {
            let (e, i) = (cell / k, cell % k);
            h[i] = unit(&f, &h, i, 1);
            let step = if scale[cell] == 0.0 { 1.0 } else { scale[cell] };
            let mut at = |x: f64| {
                let v = f.at(&[(i, x * h[i])])?;
                v.get(e).copied().ok_or_else(|| f.wrong_shape())
            };
            let found = if search {
                // A missing value stops here with an error
                let mut along = |x| match at(x).map_err(Stop::Eval)? {
                    v if v.is_nan() => Err(Stop::Flat),
                    v => Ok(Some(v)),
                };
                let found = sides(&mut along, v0[e], step, bounds, None, true);
                found.map_err(|stop| match stop {
                    Stop::Eval(e) => e,
                    Stop::Flat => MataError::runtime(3202, NO_DERIVATIVES),
                })?
            } else {
                let (below, above) = (at(-step)?, at(step)?);
                Sides { step, below, above }
            };
            if search {
                scale[cell] = found.step;
            }
            jac[cell] = slope(found.above, found.below, found.step * h[i]);
        }
    } else if todo > 0.0 {
        // The last derivatives by parameter: step, value below, value above
        let mut done: Vec<Sides> = Vec::with_capacity(k);
        for i in 0..k {
            h[i] = unit(&f, &h, i, 1);
            // The terms at the first step and at the last ones, among them the two that count
            let mut seen: Vec<(f64, Vec<f64>)> = Vec::new();
            let mut holes = gap;
            let mut at = |x: f64| -> MataResult<f64> {
                let v = f.at(&[(i, x * h[i])])?;
                let total = f.total(&v);
                holes |= total.is_nan();
                if seen.len() == 4 {
                    seen.remove(1);
                }
                seen.push((x, v));
                Ok(total)
            };
            let step = if scale[i] == 0.0 { 1.0 } else { scale[i] };
            let mut found = if search {
                let mut along = |x| {
                    let v = at(x).map_err(Stop::Eval)?;
                    Ok((!v.is_nan()).then_some(v))
                };
                match sides(&mut along, f0, step, bounds, Some(bounds), no_type) {
                    Ok(found) => found,
                    Err(Stop::Eval(e)) => return Err(e),
                    Err(Stop::Flat) => {
                        code = fail(s, if kind == Kind::Value || holes { 5 } else { 6 });
                        break;
                    }
                }
            } else {
                let (below, above) = (at(-step)?, at(step)?);
                Sides { step, below, above }
            };
            let moved = found.step;
            if search {
                scale[i] = moved;
            }
            found.step *= h[i];
            grad[i] = slope(found.above, found.below, found.step);
            if kind == Kind::Terms {
                let terms = |x: f64| seen.iter().rev().find(|(y, _)| *y == x);
                let mut slopes = vec![f64::NAN; n];
                if let (Some((_, a)), Some((_, z))) = (terms(moved), terms(-moved)) {
                    for o in 0..n {
                        slopes[o] = slope(a[o], z[o], found.step);
                        scores[o * k + i] = slopes[o];
                    }
                }
                grad[i] = f.sum(&slopes);
            }
            if todo < 2.0 {
                continue;
            }
            if !search {
                h[i] = unit(&f, &h, i, 2);
                found.step = moved * h[i];
                let (below, above) = (f.at(&[(i, -found.step)])?, f.at(&[(i, found.step)])?);
                (found.below, found.above) = (f.total(&below), f.total(&above));
            }
            let step = single(found.step);
            hess[i * k + i] = (found.above - 2.0 * f0 + found.below) / (step * step);
            for (j, q) in done.iter().enumerate() {
                let above = f.at(&[(j, q.step), (i, found.step)])?;
                let below = f.at(&[(j, -q.step), (i, -found.step)])?;
                let alone = 2.0 * f0 - found.below - found.above - q.below - q.above;
                let both = f.total(&above) + f.total(&below) + alone;
                hess[i * k + j] = both / (2.0 * (step * single(q.step)));
                hess[j * k + i] = hess[i * k + j];
            }
            done.push(found);
        }
    }

    if gap || code != 0 && (todo > 1.0 || kind == Kind::Terms) {
        grad.fill(f64::NAN);
    }
    if gap {
        jac.fill(f64::NAN);
        hess.fill(f64::NAN);
    }
    let row = kind == Kind::Row;
    set_field(s, "r_h", mat(1, k, &h));
    set_field(s, "r_scale", mat(rows, k, &scale));
    set_field(s, "r_gradient", mat(1, k, &grad));
    if !row {
        set_field(s, "r_Jacobian", missing_real_matrix(1, k));
    } else if gap || todo > 0.0 {
        set_field(s, "r_Jacobian", mat(n, k, &jac));
    }
    if row || gap || code == 0 && todo > 1.0 {
        set_field(s, "r_Hessian", mat(k, k, &hess));
    }
    if kind == Kind::Terms && todo > 0.0 && (code == 0 || todo < 2.0) {
        set_field(s, "r_scores", mat(n, k, &scores));
    }
    Ok(code)
}
