//! Built-in Mata `class AssociativeArray` (Stata 14–19 OOP associative array).
//!
//! Covers all 19 public methods (`new`, `reinit`, `keytype`, `keydim`, `notfound`, `put`, `get`,
//! `exists`, `remove`, `clear`, `keys`, `N`, `firstloc`, `nextloc`, `key`, `val`, `firstval`,
//! `nextval`, `dump`) pinned to black-box differential probes against live StataNow/SE 19.5:
//! - Persistent built-in class surviving `mata clear` (`mata drop AssociativeArray` is `r(111)`),
//!   subclassable via `class Sub extends AssociativeArray`, usable in scalar/matrix/struct/class
//!   declarations, `AssociativeArray()`, `AssociativeArray(n)`, `AssociativeArray(r, c)`,
//!   `J(r, c, AssociativeArray())`, pass-by-reference, value-copy assignment, pointers, and
//!   `mata set matastrict on`.
//! - Stores its backing [`AssocArray`], active cursor location, and raw `keydim` inside private
//!   class fields whose names cannot collide with Mata identifiers, so copy-on-write cloning,
//!   `eltype()` (`"class"`), `classname()` (`"AssociativeArray"`), `sizeof()`, and `parallel`
//!   byte accounting work automatically without adding any new [`MataValue`] variant.
//! - Known documented differences from Stata's internal hash-table representation: iteration order
//!   (`keys()`, `firstloc`/`nextloc`, `firstval`/`nextval`) uses dense insertion/swap order
//!   (matching `asarray_keys()`, rather than Stata's unspecified internal hash-bucket order),
//!   `-0.0` folds to `0.0` (matching `asarray`), and a failed `reinit()` leaves the object intact.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use crate::ast::{
    Access, Block, ClassDef, ClassMember, ElType, FunctionDef, Ident, MemberDeclarator, OrgType,
    Param, Span, TypeSpec,
};
use crate::error::{MataError, MataResult};
use crate::host::MataHost;
use crate::value::{
    AssocArray, AssocKey, AssocKeyAtom, AssocKeyType, MataComplex, MataPointer, MataReal,
    MataString, MataStruct, MataValue, Matrix, alloc_elements,
};
use crate::vm::{
    Arg, Loc, MataVm, RC_ROWVECTOR_REQUIRED, RC_VECTOR_REQUIRED, UserFunction, real_required,
    scalar_required, string_required,
};

/// Canonical built-in class name.
pub(crate) const CLASS_NAME: &str = "AssociativeArray";

/// Private internal field keys prefixed with `$` (not valid in Mata identifiers, so subclass
/// fields and undeclared locals can never collide with or overwrite them).
const FIELD_MAP: &str = "$aa_map";
const FIELD_LOC: &str = "$aa_loc";
const FIELD_KDIM: &str = "$aa_kdim";

/// Maximum `keydim` accepted by StataNow/SE 19.5 `AssociativeArray::reinit()`.
const MAX_KEYDIM: f64 = 50.0;

/// Native implementation signature for built-in class methods dispatched via [`MataVm::call_user`].
pub(crate) type NativeMethodFn =
    fn(&mut MataVm, &mut dyn MataHost, &Loc, &[Arg<'static>]) -> MataResult<MataValue>;

/// Fast check (no locking or allocation) for whether `name` is a built-in Mata class.
#[inline]
#[must_use]
pub(crate) fn is_builtin_class(name: &str) -> bool {
    name == CLASS_NAME
}

/// Return the synthetic AST [`ClassDef`] for a built-in class, if `name` matches.
pub(crate) fn lookup_builtin_class(name: &str) -> Option<Arc<ClassDef>> {
    if !is_builtin_class(name) {
        return None;
    }
    static DEF: OnceLock<Arc<ClassDef>> = OnceLock::new();
    Some(Arc::clone(DEF.get_or_init(build_class_def)))
}

/// Return the native [`UserFunction`] for `(class, method)` when `class` is a built-in class.
pub(crate) fn lookup_builtin_method(class: &str, method: &str) -> Option<Arc<UserFunction>> {
    if !is_builtin_class(class) {
        return None;
    }
    static METHODS: OnceLock<HashMap<&'static str, Arc<UserFunction>>> = OnceLock::new();
    METHODS
        .get_or_init(build_methods)
        .get(method)
        .map(Arc::clone)
}

// ---------------------------------------------------------------------------------------------
// Class & method descriptors
// ---------------------------------------------------------------------------------------------

fn id(name: &str) -> Ident {
    Ident::new(name, Span::default())
}

fn transmorphic_type() -> TypeSpec {
    TypeSpec {
        eltype: Some(ElType::Transmorphic),
        orgtype: Some(OrgType::Matrix),
        span: Span::default(),
    }
}

fn param(name: &str, optional: bool) -> Param {
    Param {
        ty: None,
        name: id(name),
        optional,
        span: Span::default(),
    }
}

fn field_member(name: &str) -> ClassMember {
    ClassMember {
        access: Some(Access::Private),
        modifiers: Vec::new(),
        ty: transmorphic_type(),
        declarators: vec![MemberDeclarator {
            name: id(name),
            params: None,
            span: Span::default(),
        }],
        span: Span::default(),
    }
}

fn method_member(name: &str, params: Vec<Param>) -> ClassMember {
    ClassMember {
        access: Some(Access::Public),
        modifiers: Vec::new(),
        ty: transmorphic_type(),
        declarators: vec![MemberDeclarator {
            name: id(name),
            params: Some(params),
            span: Span::default(),
        }],
        span: Span::default(),
    }
}

fn method_specs() -> [(&'static str, Vec<Param>, NativeMethodFn); 19] {
    [
        ("new", vec![], aa_new),
        (
            "reinit",
            vec![
                param("keytype", true),
                param("keydim", true),
                param("init_size", true),
                param("min_load", true),
                param("max_load", true),
            ],
            aa_reinit,
        ),
        ("keytype", vec![], aa_keytype),
        ("keydim", vec![], aa_keydim),
        ("notfound", vec![param("val", true)], aa_notfound),
        (
            "put",
            vec![param("key", false), param("val", false)],
            aa_put,
        ),
        ("get", vec![param("key", false)], aa_get),
        ("exists", vec![param("key", false)], aa_exists),
        ("remove", vec![param("key", false)], aa_remove),
        ("clear", vec![], aa_clear),
        ("keys", vec![], aa_keys),
        ("N", vec![], aa_n),
        ("firstloc", vec![], aa_firstloc),
        ("nextloc", vec![param("loc", false)], aa_nextloc),
        ("key", vec![param("loc", true)], aa_key),
        ("val", vec![param("loc", true)], aa_val),
        ("firstval", vec![], aa_firstval),
        ("nextval", vec![], aa_nextval),
        ("dump", vec![], aa_dump),
    ]
}

fn build_class_def() -> Arc<ClassDef> {
    let mut members = vec![
        field_member(FIELD_MAP),
        field_member(FIELD_LOC),
        field_member(FIELD_KDIM),
    ];
    for (name, params, _) in method_specs() {
        members.push(method_member(name, params));
    }
    Arc::new(ClassDef {
        name: id(CLASS_NAME),
        extends: None,
        members,
        span: Span::default(),
    })
}

fn build_methods() -> HashMap<&'static str, Arc<UserFunction>> {
    let mut map = HashMap::new();
    for (name, params, func) in method_specs() {
        let def = FunctionDef {
            return_type: None,
            function_keyword: false,
            class: Some(id(CLASS_NAME)),
            name: id(name),
            params,
            body: Block {
                stmts: Vec::new(),
                span: Span::default(),
            },
            span: Span::default(),
        };
        map.insert(
            name,
            Arc::new(UserFunction {
                def,
                scope: None,
                scope_arc: None,
                source_sha256: None,
                id: u32::MAX,
                source_sha_id: None,
                has_static_type_err: false,
                has_param_type_checks: false,
                hoisted_decls: Vec::new(),
                bytecode: None,
                native_method: Some(func),
            }),
        );
    }
    map
}

// ---------------------------------------------------------------------------------------------
// Internal field accessors (shadowing-safe under subclassing)
// ---------------------------------------------------------------------------------------------

fn resolve_field_key(inst: &MataStruct, base: &'static str) -> Cow<'static, str> {
    let qualified = format!("{CLASS_NAME}::{base}");
    if inst.field(&qualified).is_some() {
        Cow::Owned(qualified)
    } else {
        Cow::Borrowed(base)
    }
}

fn read_aa(inst: &MataStruct) -> Option<&AssocArray> {
    let key = resolve_field_key(inst, FIELD_MAP);
    inst.field(&key).and_then(MataValue::as_assoc_array)
}

fn read_loc(inst: &MataStruct) -> &MataValue {
    static EMPTY: OnceLock<MataValue> = OnceLock::new();
    let key = resolve_field_key(inst, FIELD_LOC);
    inst.field(&key)
        .unwrap_or_else(|| EMPTY.get_or_init(MataValue::default))
}

fn read_kdim_raw(inst: &MataStruct) -> f64 {
    let key = resolve_field_key(inst, FIELD_KDIM);
    match inst.field(&key) {
        Some(MataValue::RealMatrix(m)) if m.is_scalar() => m.as_slice()[0].value().unwrap_or(1.0),
        _ => 1.0,
    }
}

fn effective_meta(inst: &MataStruct) -> (AssocKeyType, usize, Option<&AssocArray>) {
    match read_aa(inst) {
        Some(aa) => (aa.key_type(), aa.key_dim(), Some(aa)),
        None => (AssocKeyType::String, 1, None),
    }
}

fn ensure_aa_mut(inst: &mut MataStruct) -> MataResult<&mut AssocArray> {
    let map_key = resolve_field_key(inst, FIELD_MAP);
    let needs_init = !matches!(inst.field(&map_key), Some(MataValue::AssocArray(_)));
    if needs_init {
        let kdim_key = resolve_field_key(inst, FIELD_KDIM);
        if let Some(slot) = inst.try_field_mut(&kdim_key)? {
            *slot = MataValue::real(1.0);
        }
        let aa = AssocArray::new(AssocKeyType::String, 1)?;
        let slot = inst
            .try_field_mut(&map_key)?
            .ok_or_else(|| MataError::Internal("AssociativeArray missing internal map".into()))?;
        *slot = MataValue::AssocArray(Box::new(aa));
    }
    let slot = inst
        .try_field_mut(&map_key)?
        .ok_or_else(|| MataError::Internal("AssociativeArray missing internal map".into()))?;
    match slot {
        MataValue::AssocArray(aa) => Ok(aa),
        _ => Err(MataError::Internal(
            "AssociativeArray internal map has invalid type".into(),
        )),
    }
}

fn set_loc_field(inst: &mut MataStruct, value: MataValue) -> MataResult<()> {
    let loc_key = resolve_field_key(inst, FIELD_LOC);
    let slot = inst
        .try_field_mut(&loc_key)?
        .ok_or_else(|| MataError::Internal("AssociativeArray missing cursor field".into()))?;
    *slot = value;
    Ok(())
}

/// Reset `_loc` to `NULL` if it was previously initialized (`firstval` ran), or keep it as
/// uninitialized `0x0` if it was never initialized (matches Stata 19.5 `clear()` / `reinit()`).
fn reset_initialized_loc(inst: &mut MataStruct) -> MataResult<()> {
    let loc_key = resolve_field_key(inst, FIELD_LOC);
    let initialized = inst.field(&loc_key).is_some_and(|v| !v.is_empty());
    if initialized {
        set_loc_field(inst, MataValue::null_pointer())?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Key and cursor conversion helpers
// ---------------------------------------------------------------------------------------------

fn extract_key(
    v: &MataValue,
    key_type: AssocKeyType,
    key_dim: usize,
    strict: bool,
    op: &str,
) -> MataResult<Option<AssocKey>> {
    let (r, c) = v.shape();
    if r != 1 {
        return Err(MataError::runtime(
            RC_ROWVECTOR_REQUIRED,
            format!("{CLASS_NAME}::{op}(): rowvector required"),
        ));
    }
    if matches!(
        v,
        MataValue::Struct(_) | MataValue::AssocArray(_) | MataValue::Void
    ) {
        return Err(MataError::type_mismatch(format!(
            "{CLASS_NAME}::{op}(): {} cannot be used as a key",
            v.type_name()
        )));
    }
    if c != key_dim {
        if strict {
            return Err(MataError::Conformability(format!(
                "{CLASS_NAME}::{op}(): key has {c} columns, expected {key_dim}"
            )));
        }
        return Ok(None);
    }
    let mut atoms = alloc_elements(1, c)?;
    match (v, key_type) {
        (MataValue::StringMatrix(m), AssocKeyType::String) => {
            atoms.extend(m.as_slice().iter().map(|s| AssocKeyAtom::String(s.clone())));
        }
        (MataValue::RealMatrix(m), AssocKeyType::Real) => {
            atoms.extend(m.as_slice().iter().map(|x| AssocKeyAtom::Real(*x)));
        }
        (MataValue::ComplexMatrix(m), AssocKeyType::Complex) => {
            atoms.extend(m.as_slice().iter().map(|x| AssocKeyAtom::Complex(*x)));
        }
        (MataValue::RealMatrix(m), AssocKeyType::Complex) => {
            atoms.extend(
                m.as_slice()
                    .iter()
                    .map(|x| AssocKeyAtom::Complex(MataComplex::from_real(*x))),
            );
        }
        (MataValue::Pointer(m), AssocKeyType::Pointer) => {
            atoms.extend(
                m.as_slice()
                    .iter()
                    .map(|p| AssocKeyAtom::Pointer(p.clone())),
            );
        }
        _ => {
            if strict {
                return Err(MataError::type_mismatch(format!(
                    "{CLASS_NAME}::{op}(): {} found where {} key required",
                    v.type_name(),
                    key_type.as_str()
                )));
            }
            return Ok(None);
        }
    }
    Ok(Some(AssocKey::new(atoms)))
}

fn key_to_rowvector(key_type: AssocKeyType, key: &AssocKey) -> MataResult<MataValue> {
    let dim = key.len();
    match key_type {
        AssocKeyType::String => {
            let mut data = alloc_elements(1, dim)?;
            for atom in key.atoms() {
                data.push(match atom {
                    AssocKeyAtom::String(s) => s.clone(),
                    _ => MataString::new(),
                });
            }
            Ok(MataValue::StringMatrix(Matrix::from_vec(1, dim, data)?))
        }
        AssocKeyType::Real => {
            let mut data = alloc_elements(1, dim)?;
            for atom in key.atoms() {
                data.push(match atom {
                    AssocKeyAtom::Real(x) => *x,
                    _ => MataReal::MISSING,
                });
            }
            Ok(MataValue::RealMatrix(Matrix::from_vec(1, dim, data)?))
        }
        AssocKeyType::Complex => {
            let mut data = alloc_elements(1, dim)?;
            for atom in key.atoms() {
                data.push(match atom {
                    AssocKeyAtom::Complex(x) => *x,
                    _ => MataComplex::MISSING,
                });
            }
            Ok(MataValue::ComplexMatrix(Matrix::from_vec(1, dim, data)?))
        }
        AssocKeyType::Pointer => {
            let mut data = alloc_elements(1, dim)?;
            for atom in key.atoms() {
                data.push(match atom {
                    AssocKeyAtom::Pointer(p) => p.clone(),
                    _ => MataPointer::Null,
                });
            }
            Ok(MataValue::Pointer(Matrix::from_vec(1, dim, data)?))
        }
    }
}

fn missing_key_rowvector(key_type: AssocKeyType, dim: usize) -> MataResult<MataValue> {
    Ok(match key_type {
        AssocKeyType::String => MataValue::StringMatrix(Matrix::filled(1, dim, MataString::new())?),
        AssocKeyType::Real => MataValue::RealMatrix(Matrix::filled(1, dim, MataReal::MISSING)?),
        AssocKeyType::Complex => {
            MataValue::ComplexMatrix(Matrix::filled(1, dim, MataComplex::MISSING)?)
        }
        AssocKeyType::Pointer => MataValue::Pointer(Matrix::filled(1, dim, MataPointer::Null)?),
    })
}

fn is_null_ptr(v: &MataValue) -> bool {
    matches!(v, MataValue::Pointer(m) if m.is_scalar() && m.as_slice()[0].is_null())
}

fn make_loc(pos_1based: usize) -> MataResult<MataValue> {
    let mut data = alloc_elements(1, 2)?;
    data.push(MataReal::ONE);
    data.push(MataReal::new(pos_1based as f64));
    Ok(MataValue::RealMatrix(Matrix::from_vec(1, 2, data)?))
}

/// Parse an opaque cursor location (`NULL` -> `Ok(None)`, valid `(1, pos)` -> `Ok(Some(pos))`).
///
/// Empty/non-vector values (including uninitialized `0x0` `_loc`) return `r(3201)`; invalid or
/// out-of-range vector locations return `r(3301)`.
fn parse_loc(loc: &MataValue, len: usize, op: &str) -> MataResult<Option<usize>> {
    if is_null_ptr(loc) {
        return Ok(None);
    }
    let (r, c) = loc.shape();
    if r == 0 || c == 0 || (r > 1 && c > 1) {
        return Err(MataError::runtime(
            RC_VECTOR_REQUIRED,
            format!("{CLASS_NAME}::{op}(): vector required"),
        ));
    }
    let invalid = || MataError::IndexOutOfBounds(format!("{CLASS_NAME}::{op}(): invalid location"));
    let MataValue::RealMatrix(m) = loc else {
        return Err(invalid());
    };
    let slice = m.as_slice();
    if slice.len() != 2 {
        return Err(invalid());
    }
    let (Some(b), Some(idx)) = (slice[0].value(), slice[1].value()) else {
        return Err(invalid());
    };
    if b != 1.0 || idx < 1.0 || idx.fract() != 0.0 || idx > (len as f64) {
        return Err(invalid());
    }
    let pos = idx as usize;
    if pos == 0 || pos > len {
        return Err(invalid());
    }
    Ok(Some(pos))
}

fn check_real_scalar(v: &MataValue, op: &str) -> MataResult<MataReal> {
    if v.shape() != (1, 1) {
        return Err(scalar_required(&format!("{CLASS_NAME}::{op}()")));
    }
    match v {
        MataValue::RealMatrix(m) => Ok(m.as_slice()[0]),
        _ => Err(real_required(&format!("{CLASS_NAME}::{op}()"))),
    }
}

// ---------------------------------------------------------------------------------------------
// Native method implementations
// ---------------------------------------------------------------------------------------------

fn aa_new(
    vm: &mut MataVm,
    _host: &mut dyn MataHost,
    this_loc: &Loc,
    _args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let aa = AssocArray::new(AssocKeyType::String, 1)?;
    let inst = vm.loc_instance_mut(this_loc)?;
    let map_key = resolve_field_key(inst, FIELD_MAP);
    let loc_key = resolve_field_key(inst, FIELD_LOC);
    let kdim_key = resolve_field_key(inst, FIELD_KDIM);
    if let Some(slot) = inst.try_field_mut(&map_key)? {
        *slot = MataValue::AssocArray(Box::new(aa));
    }
    if let Some(slot) = inst.try_field_mut(&loc_key)? {
        *slot = MataValue::default();
    }
    if let Some(slot) = inst.try_field_mut(&kdim_key)? {
        *slot = MataValue::real(1.0);
    }
    Ok(MataValue::Void)
}

fn aa_reinit(
    vm: &mut MataVm,
    host: &mut dyn MataHost,
    this_loc: &Loc,
    args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let mut vals = Vec::with_capacity(args.len());
    for a in args {
        vals.push(vm.arg_val(host, a)?.into_owned());
    }
    let key_type = if let Some(v) = vals.first() {
        if v.shape() != (1, 1) {
            return Err(scalar_required("AssociativeArray::reinit()"));
        }
        let MataValue::StringMatrix(m) = v else {
            return Err(string_required("AssociativeArray::reinit()"));
        };
        let Some(raw) = m.as_slice()[0].as_str() else {
            return Err(MataError::type_mismatch(
                "AssociativeArray::reinit(): invalid keytype",
            ));
        };
        if raw.is_empty() {
            AssocKeyType::String
        } else {
            AssocKeyType::parse(raw).ok_or_else(|| {
                MataError::type_mismatch(format!(
                    "AssociativeArray::reinit(): invalid keytype `{raw}`"
                ))
            })?
        }
    } else {
        AssocKeyType::String
    };

    let (kdim_raw, key_dim) = if let Some(v) = vals.get(1) {
        let r = check_real_scalar(v, "reinit")?;
        match r.value() {
            None => (1.0, 1usize),
            Some(x) => {
                if !(1.0..=MAX_KEYDIM).contains(&x) {
                    return Err(MataError::type_mismatch(
                        "AssociativeArray::reinit(): keydim must be between 1 and 50",
                    ));
                }
                (x, x.trunc() as usize)
            }
        }
    } else {
        (1.0, 1usize)
    };

    // Optional tuning parameters (`init_size`, `min_load`, `max_load`): validate as real scalars.
    for v in vals.iter().skip(2) {
        let _ = check_real_scalar(v, "reinit")?;
    }

    let inst = vm.loc_instance_mut(this_loc)?;
    let saved_nf = read_aa(inst)
        .map(|aa| aa.not_found().clone())
        .unwrap_or_default();
    let mut new_aa = AssocArray::new(key_type, key_dim)?;
    new_aa.set_not_found(saved_nf);

    let map_key = resolve_field_key(inst, FIELD_MAP);
    let kdim_key = resolve_field_key(inst, FIELD_KDIM);
    if let Some(slot) = inst.try_field_mut(&map_key)? {
        *slot = MataValue::AssocArray(Box::new(new_aa));
    }
    if let Some(slot) = inst.try_field_mut(&kdim_key)? {
        *slot = MataValue::real(kdim_raw);
    }
    reset_initialized_loc(inst)?;
    Ok(MataValue::Void)
}

fn aa_keytype(
    vm: &mut MataVm,
    _host: &mut dyn MataHost,
    this_loc: &Loc,
    _args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let inst = vm.loc_instance(this_loc)?;
    let (kt, _, _) = effective_meta(inst);
    Ok(MataValue::string(kt.as_str()))
}

fn aa_keydim(
    vm: &mut MataVm,
    _host: &mut dyn MataHost,
    this_loc: &Loc,
    _args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let inst = vm.loc_instance(this_loc)?;
    Ok(MataValue::real(read_kdim_raw(inst)))
}

fn aa_notfound(
    vm: &mut MataVm,
    host: &mut dyn MataHost,
    this_loc: &Loc,
    args: &[Arg<'static>],
) -> MataResult<MataValue> {
    if args.is_empty() {
        let inst = vm.loc_instance(this_loc)?;
        return Ok(read_aa(inst)
            .map(|aa| aa.not_found().clone())
            .unwrap_or_default());
    }
    let mut val = vm.arg_val(host, &args[0])?.into_owned();
    vm.prepare_struct_copy(&mut val)?;
    let inst = vm.loc_instance_mut(this_loc)?;
    ensure_aa_mut(inst)?.set_not_found(val);
    Ok(MataValue::Void)
}

fn aa_put(
    vm: &mut MataVm,
    host: &mut dyn MataHost,
    this_loc: &Loc,
    args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let key_v = vm.arg_val(host, &args[0])?.into_owned();
    let mut val_v = vm.arg_val(host, &args[1])?.into_owned();
    vm.prepare_struct_copy(&mut val_v)?;

    let (kt, kdim, _) = effective_meta(vm.loc_instance(this_loc)?);
    let key = extract_key(&key_v, kt, kdim, true, "put")?.expect("strict extract returns Some");

    let inst = vm.loc_instance_mut(this_loc)?;
    ensure_aa_mut(inst)?.insert(key, val_v)?;
    Ok(MataValue::Void)
}

fn aa_get(
    vm: &mut MataVm,
    host: &mut dyn MataHost,
    this_loc: &Loc,
    args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let key_v = vm.arg_val(host, &args[0])?.into_owned();
    let inst = vm.loc_instance(this_loc)?;
    let (kt, kdim, aa_opt) = effective_meta(inst);
    let Some(key) = extract_key(&key_v, kt, kdim, false, "get")? else {
        return Ok(aa_opt.map(|aa| aa.not_found().clone()).unwrap_or_default());
    };
    Ok(match aa_opt {
        Some(aa) => aa.get_or_not_found(&key)?.clone(),
        None => MataValue::default(),
    })
}

fn aa_exists(
    vm: &mut MataVm,
    host: &mut dyn MataHost,
    this_loc: &Loc,
    args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let key_v = vm.arg_val(host, &args[0])?.into_owned();
    let inst = vm.loc_instance(this_loc)?;
    let (kt, kdim, aa_opt) = effective_meta(inst);
    let Some(key) = extract_key(&key_v, kt, kdim, false, "exists")? else {
        return Ok(MataValue::real(0.0));
    };
    let present = match aa_opt {
        Some(aa) => aa.contains(&key)?,
        None => false,
    };
    Ok(MataValue::real(if present { 1.0 } else { 0.0 }))
}

fn aa_remove(
    vm: &mut MataVm,
    host: &mut dyn MataHost,
    this_loc: &Loc,
    args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let key_v = vm.arg_val(host, &args[0])?.into_owned();
    let (kt, kdim, has_entries) = {
        let inst = vm.loc_instance(this_loc)?;
        let (kt, kdim, aa_opt) = effective_meta(inst);
        (kt, kdim, aa_opt.is_some_and(|aa| !aa.is_empty()))
    };
    let Some(key) = extract_key(&key_v, kt, kdim, false, "remove")? else {
        return Ok(MataValue::Void);
    };
    if has_entries {
        let inst = vm.loc_instance_mut(this_loc)?;
        let _ = ensure_aa_mut(inst)?.remove(&key)?;
    }
    Ok(MataValue::Void)
}

fn aa_clear(
    vm: &mut MataVm,
    _host: &mut dyn MataHost,
    this_loc: &Loc,
    _args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let inst = vm.loc_instance_mut(this_loc)?;
    if read_aa(inst).is_some() {
        ensure_aa_mut(inst)?.clear();
    }
    reset_initialized_loc(inst)?;
    Ok(MataValue::Void)
}

fn aa_keys(
    vm: &mut MataVm,
    _host: &mut dyn MataHost,
    this_loc: &Loc,
    _args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let inst = vm.loc_instance(this_loc)?;
    let (kt, dim, aa_opt) = effective_meta(inst);
    let keys = aa_opt.map_or(&[][..], AssocArray::keys);
    let n = keys.len();
    Ok(match kt {
        AssocKeyType::String => {
            let mut data = alloc_elements(n, dim)?;
            for k in keys {
                for atom in k.atoms() {
                    data.push(match atom {
                        AssocKeyAtom::String(s) => s.clone(),
                        _ => MataString::new(),
                    });
                }
            }
            MataValue::StringMatrix(Matrix::from_vec(n, dim, data)?)
        }
        AssocKeyType::Real => {
            let mut data = alloc_elements(n, dim)?;
            for k in keys {
                for atom in k.atoms() {
                    data.push(match atom {
                        AssocKeyAtom::Real(x) => *x,
                        _ => MataReal::MISSING,
                    });
                }
            }
            MataValue::RealMatrix(Matrix::from_vec(n, dim, data)?)
        }
        AssocKeyType::Complex => {
            let mut data = alloc_elements(n, dim)?;
            for k in keys {
                for atom in k.atoms() {
                    data.push(match atom {
                        AssocKeyAtom::Complex(x) => *x,
                        _ => MataComplex::MISSING,
                    });
                }
            }
            MataValue::ComplexMatrix(Matrix::from_vec(n, dim, data)?)
        }
        AssocKeyType::Pointer => {
            let mut data = alloc_elements(n, dim)?;
            for k in keys {
                for atom in k.atoms() {
                    data.push(match atom {
                        AssocKeyAtom::Pointer(p) => p.clone(),
                        _ => MataPointer::Null,
                    });
                }
            }
            MataValue::Pointer(Matrix::from_vec(n, dim, data)?)
        }
    })
}

fn aa_n(
    vm: &mut MataVm,
    _host: &mut dyn MataHost,
    this_loc: &Loc,
    _args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let inst = vm.loc_instance(this_loc)?;
    let n = read_aa(inst).map_or(0, AssocArray::len);
    Ok(MataValue::real(n as f64))
}

fn aa_firstloc(
    vm: &mut MataVm,
    _host: &mut dyn MataHost,
    this_loc: &Loc,
    _args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let inst = vm.loc_instance(this_loc)?;
    if read_aa(inst).is_none_or(AssocArray::is_empty) {
        return Ok(MataValue::null_pointer());
    }
    make_loc(1)
}

fn aa_nextloc(
    vm: &mut MataVm,
    host: &mut dyn MataHost,
    this_loc: &Loc,
    args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let loc_v = vm.arg_val(host, &args[0])?.into_owned();
    let inst = vm.loc_instance(this_loc)?;
    let len = read_aa(inst).map_or(0, AssocArray::len);
    let Some(pos) = parse_loc(&loc_v, len, "nextloc")? else {
        return Ok(MataValue::null_pointer());
    };
    if pos < len {
        make_loc(pos + 1)
    } else {
        Ok(MataValue::null_pointer())
    }
}

fn aa_key(
    vm: &mut MataVm,
    host: &mut dyn MataHost,
    this_loc: &Loc,
    args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let arg_loc = if let Some(a) = args.first() {
        Some(vm.arg_val(host, a)?.into_owned())
    } else {
        None
    };
    let inst = vm.loc_instance(this_loc)?;
    let (kt, dim, aa_opt) = effective_meta(inst);
    let eff_loc = arg_loc.as_ref().unwrap_or_else(|| read_loc(inst));
    let len = aa_opt.map_or(0, AssocArray::len);
    let Some(pos) = parse_loc(eff_loc, len, "key")? else {
        return missing_key_rowvector(kt, dim);
    };
    let key = aa_opt.and_then(|aa| aa.key_at(pos - 1)).ok_or_else(|| {
        MataError::IndexOutOfBounds("AssociativeArray::key(): invalid location".into())
    })?;
    key_to_rowvector(kt, key)
}

fn aa_val(
    vm: &mut MataVm,
    host: &mut dyn MataHost,
    this_loc: &Loc,
    args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let arg_loc = if let Some(a) = args.first() {
        Some(vm.arg_val(host, a)?.into_owned())
    } else {
        None
    };
    let inst = vm.loc_instance(this_loc)?;
    let aa_opt = read_aa(inst);
    let eff_loc = arg_loc.as_ref().unwrap_or_else(|| read_loc(inst));
    if is_null_ptr(eff_loc) {
        return Err(MataError::NullPointer(
            "AssociativeArray::val(): NULL location".into(),
        ));
    }
    let len = aa_opt.map_or(0, AssocArray::len);
    let pos = parse_loc(eff_loc, len, "val")?
        .ok_or_else(|| MataError::NullPointer("AssociativeArray::val(): NULL location".into()))?;
    aa_opt
        .and_then(|aa| aa.value_at(pos - 1))
        .cloned()
        .ok_or_else(|| {
            MataError::IndexOutOfBounds("AssociativeArray::val(): invalid location".into())
        })
}

fn aa_firstval(
    vm: &mut MataVm,
    _host: &mut dyn MataHost,
    this_loc: &Loc,
    _args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let inst = vm.loc_instance_mut(this_loc)?;
    let aa = ensure_aa_mut(inst)?;
    if aa.is_empty() {
        let nf = aa.not_found().clone();
        set_loc_field(inst, MataValue::null_pointer())?;
        return Ok(nf);
    }
    let val = aa.value_at(0).cloned().unwrap_or_default();
    set_loc_field(inst, make_loc(1)?)?;
    Ok(val)
}

fn aa_nextval(
    vm: &mut MataVm,
    _host: &mut dyn MataHost,
    this_loc: &Loc,
    _args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let (next_loc, out_val) = {
        let inst = vm.loc_instance(this_loc)?;
        let loc_v = read_loc(inst);
        let aa_opt = read_aa(inst);
        let nf = || aa_opt.map(|aa| aa.not_found().clone()).unwrap_or_default();
        if is_null_ptr(loc_v) {
            return Ok(nf());
        }
        let len = aa_opt.map_or(0, AssocArray::len);
        let Some(pos) = parse_loc(loc_v, len, "nextval")? else {
            return Ok(nf());
        };
        if pos < len {
            let val = aa_opt
                .and_then(|aa| aa.value_at(pos))
                .cloned()
                .unwrap_or_else(nf);
            (make_loc(pos + 1)?, val)
        } else {
            (MataValue::null_pointer(), nf())
        }
    };
    let inst = vm.loc_instance_mut(this_loc)?;
    set_loc_field(inst, next_loc)?;
    Ok(out_val)
}

fn aa_dump(
    vm: &mut MataVm,
    host: &mut dyn MataHost,
    this_loc: &Loc,
    _args: &[Arg<'static>],
) -> MataResult<MataValue> {
    let inst = vm.loc_instance(this_loc)?;
    let (kt, _, aa_opt) = effective_meta(inst);
    let n = aa_opt.map_or(0, AssocArray::len);
    let kdim = read_kdim_raw(inst);
    host.write_output(&format!(
        "AssociativeArray: keytype={}, keydim={}, N={}\n",
        kt.as_str(),
        kdim,
        n
    ));
    Ok(MataValue::Void)
}

#[cfg(test)]
mod tests {
    use crate::vm::tests::{TestHost, scalar};
    use crate::vm::{MataEngineMode, MataVm, RunOptions};

    const ENGINES: [MataEngineMode; 2] = [MataEngineMode::Ast, MataEngineMode::Bytecode];

    #[test]
    fn associative_array_core_methods_and_oop_parity_across_engines() {
        let src = r#"
mata set matastrict on

struct WrapAA {
    class AssociativeArray scalar a
}

class SubAA extends AssociativeArray {
    private:
        real scalar __aa_map
        real scalar tag
    public:
        void new()
        real scalar get_tag()
        real scalar get_shadow()
        void put_doubled(string scalar k, real scalar v)
}
void SubAA::new() {
    __aa_map = 777
    tag = 55
}
real scalar SubAA::get_tag() {
    return(tag)
}
real scalar SubAA::get_shadow() {
    return(__aa_map)
}
void SubAA::put_doubled(string scalar k, real scalar v) {
    super.put(k, v * 2)
}

void fill_by_ref(class AssociativeArray scalar A) {
    A.put("from_fn", 99)
}

void run_all() {
    class AssociativeArray scalar A, B, R, Z, P, SelfA, Inner
    class AssociativeArray matrix M
    struct WrapAA scalar w
    class SubAA scalar sub
    pointer scalar ptr, loc
    real scalar x1, x2, sumv, cnt, v

    // Basic string map, copy-independence, pass-by-ref, pointer receiver
    st_strscalar("el", eltype(A))
    st_strscalar("org", orgtype(A))
    st_strscalar("cn", classname(A))
    st_strscalar("kt0", A.keytype())
    st_numscalar("kd0", A.keydim())
    A.put("a", 10)
    A.put("b", 20)
    A.put("a", 15)
    B = A
    B.put("c", 30)
    st_numscalar("a_n", A.N())
    st_numscalar("b_n", B.N())
    st_numscalar("a_get_a", A.get("a"))
    st_numscalar("a_ex_c", A.exists("c"))

    fill_by_ref(A)
    st_numscalar("a_ref_v", A.get("from_fn"))
    ptr = &A
    ptr->put("via_ptr", 42)
    st_numscalar("a_ptr_v", A.get("via_ptr"))

    // notfound survives clear & reinit; wrong key type/dim returns notfound / 0 / no-op
    A.notfound(-7)
    st_numscalar("nf_miss", A.get("missing"))
    st_numscalar("nf_badtype", A.get(123))
    st_numscalar("nf_baddim", A.get(("x", "y")))
    st_numscalar("ex_badtype", A.exists(123))
    A.remove(123)
    st_numscalar("n_after_badrm", A.N())
    A.clear()
    st_numscalar("n_after_clear", A.N())
    st_numscalar("nf_after_clear", A.notfound())

    // Fractional keydim 2.9: keydim() reports 2.9 while keys use 2 columns
    R.reinit("real", 2.9, 16, 0.25, 0.75)
    R.notfound(-99)
    st_strscalar("r_kt", R.keytype())
    st_numscalar("r_kd", R.keydim())
    R.put((1, 2), 12)
    R.put((3, .a), 30)
    st_numscalar("r_n", R.N())
    st_numscalar("r_12", R.get((1, 2)))
    st_numscalar("r_3a", R.get((3, .a)))
    st_numscalar("r_kcols", cols(R.keys()))

    // Complex & pointer keys
    Z.reinit("complex", 1)
    Z.put(1+2i, 5)
    Z.put(3, 6)
    st_numscalar("z_n", Z.N())
    st_numscalar("z_c", Z.get(1+2i))
    st_numscalar("z_r", Z.get(3))

    x1 = 1
    x2 = 2
    P.reinit("pointer", 1)
    P.put(NULL, 100)
    P.put(&x1, 101)
    P.put(&x2, 102)
    st_numscalar("p_n", P.N())
    st_numscalar("p_null", P.get(NULL))
    st_numscalar("p_x1", P.get(&x1))

    // Iteration via firstloc/nextloc/key(loc) and firstval/nextval/key()
    sumv = 0
    cnt = 0
    for (loc = R.firstloc(); loc != NULL; loc = R.nextloc(loc)) {
        sumv = sumv + R.get(R.key(loc))
        cnt = cnt + 1
    }
    st_numscalar("iter_loc_sum", sumv)
    st_numscalar("iter_loc_cnt", cnt)

    sumv = 0
    cnt = 0
    for (v = R.firstval(); v != R.notfound(); v = R.nextval()) {
        sumv = sumv + v
        cnt = cnt + 1
    }
    st_numscalar("iter_val_sum", sumv)
    st_numscalar("iter_val_cnt", cnt)

    // Matrix of AssociativeArray & J() independent instances
    M = AssociativeArray(2, 2)
    M[1, 2].put("m", 88)
    st_numscalar("m_12", M[1, 2].get("m"))
    st_numscalar("m_11_n", M[1, 1].N())

    // Struct-embedded AssociativeArray (constructed via build_default_instance)
    w = WrapAA()
    st_strscalar("w_kt", w.a.keytype())
    w.a.put("hi", 7)
    st_numscalar("w_v", w.a.get("hi"))

    // Self-put snapshots before mutation
    SelfA.put("x", 1)
    SelfA.put("self", SelfA)
    Inner = SelfA.get("self")
    st_numscalar("self_n", SelfA.N())
    st_numscalar("inner_n", Inner.N())

    // Subclass with shadowed private field name + super.put
    sub.put_doubled("k", 21)
    st_numscalar("sub_tag", sub.get_tag())
    st_numscalar("sub_shadow", sub.get_shadow())
    st_numscalar("sub_v", sub.get("k"))
}
"#;
        for engine in ENGINES {
            let mut vm = MataVm::new();
            vm.set_engine_mode(engine);
            let mut host = TestHost::default();
            vm.run(&mut host, src.as_bytes(), &RunOptions::abort())
                .unwrap();
            vm.run(&mut host, b"run_all()", &RunOptions::abort())
                .unwrap();
            assert_eq!(host.strscalars.get("el").map(String::as_str), Some("class"));
            assert_eq!(
                host.strscalars.get("org").map(String::as_str),
                Some("scalar")
            );
            assert_eq!(
                host.strscalars.get("cn").map(String::as_str),
                Some("AssociativeArray")
            );
            assert_eq!(
                host.strscalars.get("kt0").map(String::as_str),
                Some("string")
            );
            assert_eq!(scalar(&host, "kd0"), 1.0, "{engine:?}");
            assert_eq!(scalar(&host, "a_n"), 2.0, "{engine:?}");
            assert_eq!(scalar(&host, "b_n"), 3.0, "{engine:?}");
            assert_eq!(scalar(&host, "a_get_a"), 15.0, "{engine:?}");
            assert_eq!(scalar(&host, "a_ex_c"), 0.0, "{engine:?}");
            assert_eq!(scalar(&host, "a_ref_v"), 99.0, "{engine:?}");
            assert_eq!(scalar(&host, "a_ptr_v"), 42.0, "{engine:?}");
            assert_eq!(scalar(&host, "nf_miss"), -7.0, "{engine:?}");
            assert_eq!(scalar(&host, "nf_badtype"), -7.0, "{engine:?}");
            assert_eq!(scalar(&host, "nf_baddim"), -7.0, "{engine:?}");
            assert_eq!(scalar(&host, "ex_badtype"), 0.0, "{engine:?}");
            assert_eq!(scalar(&host, "n_after_badrm"), 4.0, "{engine:?}");
            assert_eq!(scalar(&host, "n_after_clear"), 0.0, "{engine:?}");
            assert_eq!(scalar(&host, "nf_after_clear"), -7.0, "{engine:?}");
            assert_eq!(scalar(&host, "r_kd"), 2.9, "{engine:?}");
            assert_eq!(scalar(&host, "r_n"), 2.0, "{engine:?}");
            assert_eq!(scalar(&host, "r_12"), 12.0, "{engine:?}");
            assert_eq!(scalar(&host, "r_3a"), 30.0, "{engine:?}");
            assert_eq!(scalar(&host, "r_kcols"), 2.0, "{engine:?}");
            assert_eq!(scalar(&host, "z_n"), 2.0, "{engine:?}");
            assert_eq!(scalar(&host, "z_c"), 5.0, "{engine:?}");
            assert_eq!(scalar(&host, "z_r"), 6.0, "{engine:?}");
            assert_eq!(scalar(&host, "p_n"), 3.0, "{engine:?}");
            assert_eq!(scalar(&host, "p_null"), 100.0, "{engine:?}");
            assert_eq!(scalar(&host, "p_x1"), 101.0, "{engine:?}");
            assert_eq!(scalar(&host, "iter_loc_sum"), 42.0, "{engine:?}");
            assert_eq!(scalar(&host, "iter_loc_cnt"), 2.0, "{engine:?}");
            assert_eq!(scalar(&host, "iter_val_sum"), 42.0, "{engine:?}");
            assert_eq!(scalar(&host, "iter_val_cnt"), 2.0, "{engine:?}");
            assert_eq!(scalar(&host, "m_12"), 88.0, "{engine:?}");
            assert_eq!(scalar(&host, "m_11_n"), 0.0, "{engine:?}");
            assert_eq!(
                host.strscalars.get("w_kt").map(String::as_str),
                Some("string")
            );
            assert_eq!(scalar(&host, "w_v"), 7.0, "{engine:?}");
            assert_eq!(scalar(&host, "self_n"), 2.0, "{engine:?}");
            assert_eq!(scalar(&host, "inner_n"), 1.0, "{engine:?}");
            assert_eq!(scalar(&host, "sub_tag"), 55.0, "{engine:?}");
            assert_eq!(scalar(&host, "sub_shadow"), 777.0, "{engine:?}");
            assert_eq!(scalar(&host, "sub_v"), 42.0, "{engine:?}");
        }
    }

    #[test]
    fn associative_array_runs_in_bytecode_compiled_free_function() {
        let src = r#"
real scalar bc_aa_sum() {
    transmorphic A, M, loc
    real scalar s
    A = AssociativeArray()
    A.reinit("real", 2)
    A.put((1, 10), 100)
    A.put((2, 20), 200)
    A.put((1, 10), 150)
    M = AssociativeArray(1, 2)
    M[2].put("k", 50)
    s = M[2].get("k")
    for (loc = A.firstloc(); loc != NULL; loc = A.nextloc(loc)) {
        s = s + A.get(A.key(loc))
    }
    return(s)
}
"#;
        for engine in ENGINES {
            let mut vm = MataVm::new();
            vm.set_engine_mode(engine);
            vm.set_collect_counters(true);
            let mut host = TestHost::default();
            vm.run(&mut host, src.as_bytes(), &RunOptions::abort())
                .unwrap();
            vm.run(
                &mut host,
                b"st_numscalar(\"bc_s\", bc_aa_sum())",
                &RunOptions::abort(),
            )
            .unwrap();
            assert_eq!(scalar(&host, "bc_s"), 400.0, "{engine:?}");
            if engine == MataEngineMode::Bytecode {
                assert!(
                    vm.exec_counters().bytecode_calls >= 1,
                    "expected bytecode execution of transmorphic AssociativeArray function"
                );
            }
        }
    }

    #[test]
    fn associative_array_survives_mata_clear_and_enforces_error_codes() {
        for engine in ENGINES {
            let mut vm = MataVm::new();
            vm.set_engine_mode(engine);
            let mut host = TestHost::default();
            vm.run(&mut host, b"mata clear", &RunOptions::abort())
                .unwrap();
            let err = vm
                .run(
                    &mut host,
                    b"mata drop AssociativeArray",
                    &RunOptions::abort(),
                )
                .unwrap_err();
            assert_eq!(err.stata_rc(), 111, "{engine:?}");

            vm.run(
                &mut host,
                b"A = AssociativeArray(); A.reinit(\"real\", 2); A.put((1, 2), 10)",
                &RunOptions::abort(),
            )
            .unwrap();
            let cases: &[(&[u8], i32)] = &[
                (b"A.reinit(\"bad\")", 3250),
                (b"A.reinit(\"real\", 0)", 3250),
                (b"A.reinit(123)", 3254),
                (b"A.reinit((\"real\", \"real\"))", 3204),
                (b"A.reinit(\"real\", (1, 2))", 3204),
                (b"A.reinit(\"real\", \"x\")", 3253),
                (b"A.reinit(\"real\", 1, 1, 1, 1, 1)", 3001),
                (b"A.put(J(0, 0, .), 1)", 3202),
                (b"A.put((1 \\ 2), 1)", 3202),
                (b"A.put(J(1, 0, .), 1)", 3200),
                (b"A.put(\"a\", 1)", 3200),
                (b"A.put((\"a\", \"b\"), 1)", 3250),
                (b"(void) A.get(J(0, 0, .))", 3202),
                (b"(void) A.exists((1 \\ 2))", 3202),
                (b"A.remove(J(2, 2, 1))", 3202),
                (b"(void) A.key()", 3201),
                (b"(void) A.nextval()", 3201),
                (b"(void) A.key(\"bad\")", 3301),
                (b"(void) A.nextloc(J(2, 2, 1))", 3201),
                (b"(void) A.nextloc((99, 99))", 3301),
                (b"M = AssociativeArray(2, 2); M.put(\"a\", 1)", 3204),
                (b"M0 = AssociativeArray(0, 0); M0.put(\"a\", 1)", 3000),
            ];
            for &(code, expected_rc) in cases {
                let err = vm
                    .run(&mut host, code, &RunOptions::abort())
                    .expect_err(&format!(
                        "expected r({expected_rc}) for `{}` ({engine:?})",
                        String::from_utf8_lossy(code)
                    ));
                assert_eq!(
                    err.stata_rc(),
                    expected_rc,
                    "wrong rc for `{}` ({engine:?}): {err}",
                    String::from_utf8_lossy(code)
                );
            }
            // Failed reinit must leave A intact.
            vm.run(
                &mut host,
                b"st_numscalar(\"still_there\", A.get((1, 2)))",
                &RunOptions::abort(),
            )
            .unwrap();
            assert_eq!(scalar(&host, "still_there"), 10.0, "{engine:?}");
        }
    }

    #[test]
    fn associative_array_val_dump_o1_remove_user_override_and_subclass_isolation() {
        let src = r#"
class SubIsol extends AssociativeArray {
    public:
        void touch_local()
}
void SubIsol::touch_local() {
    __aa_kdim = 7
}

void run_r2_checks() {
    class AssociativeArray scalar A, W
    class SubIsol scalar sub
    transmorphic loc, v1
    real scalar sum_val, i

    A.reinit("real", 1)
    A.put(5, 50)
    A.put(6, 60)
    sum_val = 0
    for (loc = A.firstloc(); loc != NULL; loc = A.nextloc(loc)) {
        sum_val = sum_val + A.val(loc)
    }
    st_numscalar("val_loc_sum", sum_val)
    v1 = A.firstval()
    st_numscalar("val_cur_eq", v1 == A.val())
    A.dump()

    // Bulk fill + O(1) swap-remove drain (2,000 items runs in a few ms)
    W.reinit("real", 1)
    for (i = 1; i <= 2000; i++) {
        W.put(i, i * 3)
    }
    st_numscalar("bulk_n_before", W.N())
    for (i = 1; i <= 2000; i++) {
        W.remove(i)
    }
    st_numscalar("bulk_n_after", W.N())

    // Subclass undeclared local cannot corrupt internal $aa_kdim
    sub.touch_local()
    st_numscalar("sub_kdim_ok", sub.keydim())
}
"#;
        for engine in ENGINES {
            let mut vm = MataVm::new();
            vm.set_engine_mode(engine);
            let mut host = TestHost::default();
            vm.run(&mut host, src.as_bytes(), &RunOptions::abort())
                .unwrap();
            vm.run(&mut host, b"run_r2_checks()", &RunOptions::abort())
                .unwrap();
            assert_eq!(scalar(&host, "val_loc_sum"), 110.0, "{engine:?}");
            assert_eq!(scalar(&host, "val_cur_eq"), 1.0, "{engine:?}");
            assert_eq!(scalar(&host, "bulk_n_before"), 2000.0, "{engine:?}");
            assert_eq!(scalar(&host, "bulk_n_after"), 0.0, "{engine:?}");
            assert_eq!(scalar(&host, "sub_kdim_ok"), 1.0, "{engine:?}");

            // User-defined class named AssociativeArray must not leak built-in methods.
            let mut vm2 = MataVm::new();
            vm2.set_engine_mode(engine);
            let mut host2 = TestHost::default();
            vm2.run(
                &mut host2,
                b"class AssociativeArray {\n    public:\n    real scalar x\n}\nU = AssociativeArray()\n",
                &RunOptions::abort(),
            )
            .unwrap();
            let err = vm2
                .run(&mut host2, b"(void) U.exists(\"a\")", &RunOptions::abort())
                .unwrap_err();
            assert_eq!(err.stata_rc(), 3000, "{engine:?}");
        }
    }
}
