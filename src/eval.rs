use crate::ast::{Expr, ExprKind, Number};
use crate::reader::read;
use crate::span::{Span, Spanned};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

// ── Lambda list types ──────────────────────────────────────────────────────────

/// Parsed parameter list for a `defun` or `fn` form.
///
/// Supports CL-style sections: `&whole`, required, `&optional`, `&rest`/`&body`, `&key`.
#[derive(Clone, Debug, Default)]
pub struct LambdaList {
    /// `&whole` binding — receives the entire unevaluated argument list.
    pub whole: Option<String>,
    pub required: Vec<String>,
    pub optional: Vec<OptParam>,
    /// `&rest` / `&body` binding — receives remaining args as a list.
    pub rest: Option<String>,
    pub keys: Vec<KeyParam>,
}

/// An `&optional` parameter with an optional default expression.
#[derive(Clone, Debug)]
pub struct OptParam {
    pub name: String,
    /// Evaluated if the caller omits this argument. `None` means the default is `nil`.
    pub default: Option<Expr>,
}

/// A `&key` parameter.
#[derive(Clone, Debug)]
pub struct KeyParam {
    pub name: String,
    /// Keyword name as it appears in the call (without colon); defaults to `name`.
    pub keyword: String,
    /// Evaluated if the keyword is absent from the call. `None` means the default is `nil`.
    pub default: Option<Expr>,
}

// ── Value ──────────────────────────────────────────────────────────────────────

/// A host-registered Rust function callable from the eval engine.
///
/// Use [`Env::define_fn`] rather than constructing this directly.
pub type NativeFn = Arc<dyn Fn(Vec<Value>) -> Result<Value, String> + Send + Sync>;

/// A runtime value produced or consumed by the eval engine.
#[derive(Clone)]
pub enum Value {
    /// The false/empty/absent sentinel (also the default return value).
    Nil,
    /// All numeric values are stored as `f64` internally.
    Num(f64),
    /// A string value, e.g. from `"hello"` or `Value::from("hello")`.
    Str(String),
    /// A quoted symbol datum, e.g. `(quote foo)` → `Symbol("foo")`.
    /// Distinct from `Str` so round-trips through `quote` are accurate.
    Symbol(String),
    /// A keyword value, e.g. `:color`.
    Keyword(String),
    /// A list value.
    List(Vec<Value>),
    /// A first-class function created by `fn` / `defun` with a lexical closure.
    Lambda {
        params: LambdaList,
        body: Box<Expr>,
        env: Box<Env>,
    },
    /// A host-provided native function registered with [`Env::define_fn`].
    NativeFn(NativeFn),
}

impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::NativeFn(_) => write!(f, "NativeFn(..)"),
            other => write!(f, "{}", other.repr()),
        }
    }
}

impl Value {
    /// Returns `false` only for [`Value::Nil`]; everything else is truthy.
    pub fn is_truthy(&self) -> bool {
        !matches!(self, Value::Nil)
    }

    /// Extract the inner `f64` if this is a [`Value::Num`].
    pub fn as_num(&self) -> Option<f64> {
        if let Value::Num(n) = self {
            Some(*n)
        } else {
            None
        }
    }
    /// Extract the inner `&str` if this is a [`Value::Str`].
    pub fn as_str(&self) -> Option<&str> {
        if let Value::Str(s) = self {
            Some(s)
        } else {
            None
        }
    }
    /// Extract the inner `&str` if this is a [`Value::Symbol`].
    pub fn as_sym(&self) -> Option<&str> {
        if let Value::Symbol(s) = self {
            Some(s)
        } else {
            None
        }
    }
    /// Extract the inner slice if this is a [`Value::List`].
    pub fn as_list(&self) -> Option<&[Self]> {
        if let Value::List(v) = self {
            Some(v)
        } else {
            None
        }
    }

    /// Return a human-readable representation (used in error messages and `print`).
    pub fn repr(&self) -> String {
        match self {
            Value::Nil => "nil".into(),
            Value::Num(n) => {
                if n.fract() == 0.0 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n}")
                }
            }
            Value::Str(s) => format!("{s:?}"),
            Value::Symbol(s) => s.clone(),
            Value::Keyword(k) => format!(":{k}"),
            Value::List(items) => format!(
                "({})",
                items.iter().map(Value::repr).collect::<Vec<_>>().join(" ")
            ),
            Value::Lambda { .. } => "#<lambda>".into(),
            Value::NativeFn(_) => "#<native>".into(),
        }
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Nil => write!(f, "nil"),
            Value::Num(n) => {
                if n.fract() == 0.0 {
                    write!(f, "{}", *n as i64)
                } else {
                    write!(f, "{n}")
                }
            }
            Value::Str(s) => write!(f, "{s}"),
            Value::Symbol(s) => write!(f, "{s}"),
            Value::Keyword(k) => write!(f, ":{k}"),
            Value::List(items) => {
                write!(f, "(")?;
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{}", v.repr())?;
                }
                write!(f, ")")
            }
            Value::Lambda { .. } => write!(f, "#<lambda>"),
            Value::NativeFn(_) => write!(f, "#<native>"),
        }
    }
}

// ── Env ────────────────────────────────────────────────────────────────────────

/// Variable binding environment for the eval engine.
///
/// `Env` is a flat `name → Value` map.  Lambda closures capture a cloned `Env`
/// at definition time; inner `def` / `defvar` forms write to the *top-level* env
/// passed to [`eval`], not to the closure's snapshot.
///
/// Cloned `Env`s share the same effect queue (via `Arc`), so effects produced
/// inside lambdas are visible to [`drain_effects`](Env::drain_effects).
#[derive(Clone, Debug)]
pub struct Env {
    vars: HashMap<String, Value>,
    effects: Arc<Mutex<Vec<(String, Vec<Value>)>>>,
}

impl Default for Env {
    fn default() -> Self {
        Self {
            vars: HashMap::new(),
            effects: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl Env {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bind `name` to `val`, overwriting any previous binding.
    pub fn define(&mut self, name: impl Into<String>, val: Value) {
        self.vars.insert(name.into(), val);
    }

    /// Look up a binding. Returns `None` if the name is unbound.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.vars.get(name)
    }

    fn remove(&mut self, name: &str) {
        self.vars.remove(name);
    }

    /// Bind `name` to a native Rust closure callable from the eval engine.
    ///
    /// The closure receives evaluated argument values and must return a `Value`
    /// or an error string.  It must be `Send + Sync + 'static` because it may
    /// be captured inside a `Lambda` closure.
    pub fn define_fn(
        &mut self,
        name: impl Into<String>,
        f: impl Fn(Vec<Value>) -> Result<Value, String> + Send + Sync + 'static,
    ) {
        self.define(name, Value::NativeFn(Arc::new(f)));
    }

    /// Register a side-effecting function whose calls are collected rather than
    /// applied immediately.
    ///
    /// Every call to `name` from DSL code pushes a `(name, args)` pair onto an
    /// internal queue and returns `nil`.  Call [`drain_effects`](Self::drain_effects)
    /// after each evaluation batch to retrieve and apply them.
    ///
    /// This keeps I/O out of native function closures and makes the execution
    /// model easier to reason about and test.
    pub fn define_effect_fn(&mut self, name: impl Into<String>) {
        let queue = Arc::clone(&self.effects);
        let tag = name.into();
        self.define_fn(tag.clone(), move |args| {
            queue.lock().unwrap().push((tag.clone(), args));
            Ok(Value::Nil)
        });
    }

    /// Drain and return all effects collected since the last call, in order.
    ///
    /// Each item is `(function_name, evaluated_args)`.  The queue is cleared.
    pub fn drain_effects(&self) -> Vec<(String, Vec<Value>)> {
        self.effects.lock().unwrap().drain(..).collect()
    }
}

// ── From impls ─────────────────────────────────────────────────────────────────

impl From<f64> for Value {
    fn from(n: f64) -> Self {
        Value::Num(n)
    }
}
impl From<i64> for Value {
    fn from(n: i64) -> Self {
        Value::Num(n as f64)
    }
}
impl From<i32> for Value {
    fn from(n: i32) -> Self {
        Value::Num(n as f64)
    }
}
impl From<bool> for Value {
    fn from(b: bool) -> Self {
        if b { Value::Num(1.0) } else { Value::Nil }
    }
}
impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_owned())
    }
}
impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Str(s)
    }
}

// ── Public API ─────────────────────────────────────────────────────────────────

/// Evaluate a single expression against `env` and return the resulting [`Value`].
///
/// Symbols are looked up in `env`; lists are dispatched as function calls or
/// special forms.  `def` / `defvar` forms mutate `env` directly.
pub fn eval(expr: &Expr, env: &mut Env) -> Result<Value, String> {
    match &expr.node {
        ExprKind::Symbol(name) => match name.as_str() {
            "nil" => Ok(Value::Nil),
            "t" => Ok(Value::Num(1.0)),
            _ => env
                .get(name)
                .cloned()
                .ok_or_else(|| format!("unbound: {name}")),
        },
        ExprKind::Keyword(k) => Ok(Value::Keyword(k.clone())),
        ExprKind::Str(s) => Ok(Value::Str(s.clone())),
        ExprKind::Num(Number::Int(n)) => Ok(Value::Num(*n as f64)),
        ExprKind::Num(Number::Float(f)) => Ok(Value::Num(*f)),
        ExprKind::List(items) => eval_list(items, env),
    }
}

/// Evaluate a sequence of expressions and return the value of the last one.
/// Returns [`Value::Nil`] for an empty slice.
pub fn eval_all(exprs: &[Expr], env: &mut Env) -> Result<Value, String> {
    let mut last = Value::Nil;
    for e in exprs {
        last = eval(e, env)?;
    }
    Ok(last)
}

/// Parse `src` and evaluate the resulting expressions. Convenience wrapper for
/// tests and REPLs; production code should go through [`DslCompiler::process`].
pub fn eval_source(src: &str, env: &mut Env) -> Result<Value, String> {
    let exprs = read(src).map_err(|diags| {
        diags
            .into_iter()
            .map(|d| d.message)
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    eval_all(&exprs, env)
}

// ── Core dispatcher ────────────────────────────────────────────────────────────

fn eval_list(items: &[Expr], env: &mut Env) -> Result<Value, String> {
    let Some(head) = items.first() else {
        return Ok(Value::Nil);
    };
    let args = &items[1..];
    match &head.node {
        ExprKind::Symbol(op) => dispatch(op, args, env),
        ExprKind::List(_) => {
            let func = eval(head, env)?;
            let vals: Vec<Value> = args
                .iter()
                .map(|e| eval(e, env))
                .collect::<Result<_, _>>()?;
            apply(&func, vals)
        }
        _ => Err("list head must be a symbol or callable list".into()),
    }
}

fn dispatch(op: &str, args: &[Expr], env: &mut Env) -> Result<Value, String> {
    match op {
        // ── Special forms ─────────────────────────────────────────────────────
        "quote" => {
            arity(op, 1, args.len())?;
            quote(&args[0])
        }
        "def" | "defvar" => eval_def(op, args, env),
        "let" | "let*" => eval_let(args, env),
        "defun" => eval_defun(args, env),
        "fn" | "lambda" => eval_lambda_form(args, env),
        "if" => eval_if(args, env),
        "cond" => eval_cond(args, env),
        "and" => eval_and(args, env),
        "or" => eval_or(args, env),
        "progn" | "begin" => eval_all(args, env),
        "->" => eval_thread(args, env),

        // ── Eager builtins ────────────────────────────────────────────────────
        "not" => {
            arity("not", 1, args.len())?;
            Ok(bool_val(!eval(&args[0], env)?.is_truthy()))
        }
        "+" | "-" | "*" | "/" => eval_arith(op, args, env),
        "=" | "<" | ">" | "<=" | ">=" => eval_cmp(op, args, env),

        // ── List construction ─────────────────────────────────────────────────
        "list" => args
            .iter()
            .map(|e| eval(e, env))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::List),
        "cons" => {
            arity("cons", 2, args.len())?;
            let h = eval(&args[0], env)?;
            let mut v = as_list("cons", eval(&args[1], env)?)?;
            v.insert(0, h);
            Ok(Value::List(v))
        }
        "append" | "concat" => eval_append(args, env),

        // ── List access ───────────────────────────────────────────────────────
        "car" | "first" => {
            arity(op, 1, args.len())?;
            Ok(as_list(op, eval(&args[0], env)?)?
                .into_iter()
                .next()
                .unwrap_or(Value::Nil))
        }
        "cdr" | "rest" => {
            arity(op, 1, args.len())?;
            let mut v = as_list(op, eval(&args[0], env)?)?;
            if !v.is_empty() {
                v.remove(0);
            }
            Ok(Value::List(v))
        }
        "nth" => {
            arity("nth", 2, args.len())?;
            let i = as_usize("nth", eval(&args[0], env)?)?;
            Ok(as_list("nth", eval(&args[1], env)?)?
                .into_iter()
                .nth(i)
                .unwrap_or(Value::Nil))
        }
        "length" => {
            arity("length", 1, args.len())?;
            match eval(&args[0], env)? {
                Value::List(v) => Ok(Value::Num(v.len() as f64)),
                Value::Str(s) => Ok(Value::Num(s.chars().count() as f64)),
                other => Err(format!(
                    "length: expected list or string, got {}",
                    other.repr()
                )),
            }
        }
        "reverse" => {
            arity("reverse", 1, args.len())?;
            let mut v = as_list("reverse", eval(&args[0], env)?)?;
            v.reverse();
            Ok(Value::List(v))
        }
        "push" => {
            if args.len() < 2 {
                return Err("push: needs list + items".into());
            }
            let mut v = as_list("push", eval(&args[0], env)?)?;
            for a in &args[1..] {
                v.push(eval(a, env)?);
            }
            Ok(Value::List(v))
        }
        "member" => {
            arity("member", 2, args.len())?;
            let target = eval(&args[0], env)?;
            let list = as_list("member", eval(&args[1], env)?)?;
            Ok(list
                .into_iter()
                .find(|v| val_eq(v, &target))
                .unwrap_or(Value::Nil))
        }

        // ── Higher-order ──────────────────────────────────────────────────────
        "map" => eval_map(args, env),
        "filter" => eval_filter(args, env),
        "reduce" => eval_reduce(args, env),

        // ── I/O ───────────────────────────────────────────────────────────────
        "print" => {
            arity("print", 1, args.len())?;
            let v = eval(&args[0], env)?;
            println!("{}", v.repr());
            Ok(v)
        }

        // ── User-defined ──────────────────────────────────────────────────────
        name => {
            let func = env
                .get(name)
                .cloned()
                .ok_or_else(|| format!("unknown: {name}"))?;
            let vals: Vec<Value> = args
                .iter()
                .map(|e| eval(e, env))
                .collect::<Result<_, _>>()?;
            apply_named(name, &func, vals)
        }
    }
}

fn apply(func: &Value, args: Vec<Value>) -> Result<Value, String> {
    apply_inner(func, args, None)
}

fn apply_named(name: &str, func: &Value, args: Vec<Value>) -> Result<Value, String> {
    apply_inner(func, args, Some(name))
}

fn apply_inner(func: &Value, args: Vec<Value>, self_name: Option<&str>) -> Result<Value, String> {
    match func {
        Value::NativeFn(f) => f(args),
        Value::Lambda {
            params,
            body,
            env: closure,
        } => {
            let mut call_env = *closure.clone();
            if let Some(name) = self_name {
                call_env.define(name, func.clone());
            }
            bind_lambda_list(params, args, None, &mut call_env)?;
            eval(body, &mut call_env)
        }
        other => Err(format!("not callable: {}", other.repr())),
    }
}

// ── Special forms ──────────────────────────────────────────────────────────────

fn eval_def(op: &str, args: &[Expr], env: &mut Env) -> Result<Value, String> {
    arity(op, 2, args.len())?;
    let name = sym_arg(op, &args[0])?;
    let val = eval(&args[1], env)?;
    env.define(name, val.clone());
    Ok(val)
}

fn eval_let(args: &[Expr], env: &mut Env) -> Result<Value, String> {
    if args.len() < 2 {
        return Err("let: needs bindings and body".into());
    }
    let ExprKind::List(bindings) = &args[0].node else {
        return Err("let: bindings must be a list".into());
    };
    if bindings.len() % 2 != 0 {
        return Err("let: bindings must be name-value pairs".into());
    }
    let mut env2 = env.clone();
    for pair in bindings.chunks(2) {
        let name = sym_arg("let", &pair[0])?;
        let val = eval(&pair[1], &mut env2)?;
        env2.define(name, val);
    }
    eval_all(&args[1..], &mut env2)
}

fn eval_defun(args: &[Expr], env: &mut Env) -> Result<Value, String> {
    if args.len() < 3 {
        return Err("defun: needs name, params, body".into());
    }
    let name = sym_arg("defun", &args[0])?;
    let params = parse_lambda_list("defun", &args[1])?;
    let lambda = Value::Lambda {
        params,
        body: Box::new(args[2].clone()),
        env: Box::new(env.clone()),
    };
    env.define(name, lambda.clone());
    Ok(lambda)
}

fn eval_lambda_form(args: &[Expr], env: &mut Env) -> Result<Value, String> {
    if args.len() < 2 {
        return Err("lambda: needs params and body".into());
    }
    let params = parse_lambda_list("lambda", &args[0])?;
    Ok(Value::Lambda {
        params,
        body: Box::new(args[1].clone()),
        env: Box::new(env.clone()),
    })
}

fn eval_if(args: &[Expr], env: &mut Env) -> Result<Value, String> {
    if args.len() < 2 || args.len() > 3 {
        return Err("if: expected 2–3 args".into());
    }
    if eval(&args[0], env)?.is_truthy() {
        eval(&args[1], env)
    } else if args.len() == 3 {
        eval(&args[2], env)
    } else {
        Ok(Value::Nil)
    }
}

fn eval_cond(args: &[Expr], env: &mut Env) -> Result<Value, String> {
    for clause in args {
        let ExprKind::List(items) = &clause.node else {
            return Err("cond: each clause must be a list".into());
        };
        if items.len() < 2 {
            return Err("cond: clause needs test and result".into());
        }
        if eval(&items[0], env)?.is_truthy() {
            return eval_all(&items[1..], env);
        }
    }
    Ok(Value::Nil)
}

fn eval_and(args: &[Expr], env: &mut Env) -> Result<Value, String> {
    let mut last = Value::Num(1.0);
    for a in args {
        last = eval(a, env)?;
        if !last.is_truthy() {
            return Ok(Value::Nil);
        }
    }
    Ok(last)
}

fn eval_or(args: &[Expr], env: &mut Env) -> Result<Value, String> {
    for a in args {
        let v = eval(a, env)?;
        if v.is_truthy() {
            return Ok(v);
        }
    }
    Ok(Value::Nil)
}

/// Thread-first macro (`->`). Inserts accumulated value as first arg of each step.
fn eval_thread(args: &[Expr], env: &mut Env) -> Result<Value, String> {
    if args.is_empty() {
        return Err("->: needs at least 1 arg".into());
    }
    let mut val = eval(&args[0], env)?;
    for form in &args[1..] {
        let ExprKind::List(items) = &form.node else {
            return Err("->: each step must be a list".into());
        };
        if items.is_empty() {
            return Err("->: empty step".into());
        }
        const TMP: &str = "__thread__";
        env.define(TMP, val);
        let mut call = vec![
            items[0].clone(),
            Spanned::new(ExprKind::Symbol(TMP.into()), Span::new(0, 0)),
        ];
        call.extend(items[1..].iter().cloned());
        val = eval_list(&call, env)?;
        env.remove(TMP);
    }
    Ok(val)
}

// ── Arithmetic / comparison ────────────────────────────────────────────────────

fn eval_arith(op: &str, args: &[Expr], env: &mut Env) -> Result<Value, String> {
    let ns: Vec<f64> = args
        .iter()
        .map(|a| as_num(op, eval(a, env)?))
        .collect::<Result<_, _>>()?;
    match op {
        "+" => Ok(Value::Num(ns.iter().sum())),
        "*" => Ok(Value::Num(ns.iter().product())),
        "-" => {
            if ns.is_empty() {
                return Err("-: needs at least 1 arg".into());
            }
            Ok(Value::Num(if ns.len() == 1 {
                -ns[0]
            } else {
                ns[1..].iter().fold(ns[0], |a, b| a - b)
            }))
        }
        "/" => {
            if ns.is_empty() {
                return Err("/: needs at least 1 arg".into());
            }
            if ns.len() == 1 {
                if ns[0] == 0.0 {
                    return Err("division by zero".into());
                }
                return Ok(Value::Num(1.0 / ns[0]));
            }
            ns[1..]
                .iter()
                .try_fold(ns[0], |a, b| {
                    if *b == 0.0 {
                        Err("division by zero".to_string())
                    } else {
                        Ok(a / b)
                    }
                })
                .map(Value::Num)
        }
        _ => unreachable!(),
    }
}

fn eval_cmp(op: &str, args: &[Expr], env: &mut Env) -> Result<Value, String> {
    arity(op, 2, args.len())?;
    let a = eval(&args[0], env)?;
    let b = eval(&args[1], env)?;
    let ok = match op {
        "=" => val_eq(&a, &b),
        "<" => num_pair(op, &a, &b, |x, y| x < y)?,
        ">" => num_pair(op, &a, &b, |x, y| x > y)?,
        "<=" => num_pair(op, &a, &b, |x, y| x <= y)?,
        ">=" => num_pair(op, &a, &b, |x, y| x >= y)?,
        _ => unreachable!(),
    };
    Ok(bool_val(ok))
}

// ── Higher-order ───────────────────────────────────────────────────────────────

fn eval_append(args: &[Expr], env: &mut Env) -> Result<Value, String> {
    let mut out = Vec::new();
    for a in args {
        match eval(a, env)? {
            Value::List(v) => out.extend(v),
            Value::Nil => {}
            other => out.push(other),
        }
    }
    Ok(Value::List(out))
}

fn eval_map(args: &[Expr], env: &mut Env) -> Result<Value, String> {
    arity("map", 2, args.len())?;
    let list = as_list("map", eval(&args[0], env)?)?;
    let func = eval(&args[1], env)?;
    list.into_iter()
        .map(|v| apply(&func, vec![v]))
        .collect::<Result<Vec<_>, _>>()
        .map(Value::List)
}

fn eval_filter(args: &[Expr], env: &mut Env) -> Result<Value, String> {
    arity("filter", 2, args.len())?;
    let list = as_list("filter", eval(&args[0], env)?)?;
    let func = eval(&args[1], env)?;
    let mut out = Vec::new();
    for v in list {
        if apply(&func, vec![v.clone()])?.is_truthy() {
            out.push(v);
        }
    }
    Ok(Value::List(out))
}

fn eval_reduce(args: &[Expr], env: &mut Env) -> Result<Value, String> {
    arity("reduce", 3, args.len())?;
    let list = as_list("reduce", eval(&args[0], env)?)?;
    let func = eval(&args[1], env)?;
    let mut acc = eval(&args[2], env)?;
    for v in list {
        acc = apply(&func, vec![acc, v])?;
    }
    Ok(acc)
}

// ── Lambda list parsing ────────────────────────────────────────────────────────

fn parse_lambda_list(ctx: &str, expr: &Expr) -> Result<LambdaList, String> {
    let ExprKind::List(items) = &expr.node else {
        return Err(format!("{ctx}: params must be a list"));
    };
    let mut ll = LambdaList::default();

    #[derive(PartialEq)]
    enum S {
        Required,
        Optional,
        Rest,
        Key,
    }
    let mut section = S::Required;
    let mut iter = items.iter().peekable();

    // &whole must be the first token
    if iter
        .peek()
        .map(|e| matches!(&e.node, ExprKind::Symbol(s) if s == "&whole"))
        .unwrap_or(false)
    {
        iter.next();
        let name_expr = iter
            .next()
            .ok_or_else(|| format!("{ctx}: &whole needs a name"))?;
        ll.whole = Some(sym_arg(ctx, name_expr)?);
    }

    for item in iter {
        match &item.node {
            ExprKind::Symbol(s) if s == "&optional" => {
                section = S::Optional;
                continue;
            }
            ExprKind::Symbol(s) if s == "&rest" || s == "&body" => {
                section = S::Rest;
                continue;
            }
            ExprKind::Symbol(s) if s == "&key" => {
                section = S::Key;
                continue;
            }
            _ => {}
        }
        match section {
            S::Required => ll.required.push(sym_arg(ctx, item)?),
            S::Optional => ll.optional.push(parse_opt_param(ctx, item)?),
            S::Rest => {
                if ll.rest.is_some() {
                    return Err(format!("{ctx}: only one &rest allowed"));
                }
                ll.rest = Some(sym_arg(ctx, item)?);
            }
            S::Key => ll.keys.push(parse_key_param(ctx, item)?),
        }
    }
    Ok(ll)
}

fn parse_opt_param(ctx: &str, expr: &Expr) -> Result<OptParam, String> {
    match &expr.node {
        ExprKind::Symbol(name) => Ok(OptParam {
            name: name.clone(),
            default: None,
        }),
        ExprKind::List(pair) => {
            if pair.is_empty() {
                return Err(format!("{ctx}: &optional param needs a name"));
            }
            Ok(OptParam {
                name: sym_arg(ctx, &pair[0])?,
                default: pair.get(1).cloned(),
            })
        }
        _ => Err(format!("{ctx}: invalid &optional param")),
    }
}

fn parse_key_param(ctx: &str, expr: &Expr) -> Result<KeyParam, String> {
    match &expr.node {
        ExprKind::Symbol(name) => Ok(KeyParam {
            name: name.clone(),
            keyword: name.clone(),
            default: None,
        }),
        ExprKind::List(pair) => {
            if pair.is_empty() {
                return Err(format!("{ctx}: &key param needs a name"));
            }
            let (name, keyword) = match &pair[0].node {
                ExprKind::Symbol(s) => (s.clone(), s.clone()),
                // ((:actual-key var) default) form
                ExprKind::List(kw_pair) if kw_pair.len() == 2 => {
                    let kw = match &kw_pair[0].node {
                        ExprKind::Keyword(k) => k.clone(),
                        ExprKind::Symbol(s) => s.clone(),
                        _ => return Err(format!("{ctx}: invalid keyword spec in &key param")),
                    };
                    (sym_arg(ctx, &kw_pair[1])?, kw)
                }
                _ => return Err(format!("{ctx}: invalid &key param")),
            };
            Ok(KeyParam {
                name,
                keyword,
                default: pair.get(1).cloned(),
            })
        }
        _ => Err(format!("{ctx}: invalid &key param")),
    }
}

fn bind_lambda_list(
    ll: &LambdaList,
    args: Vec<Value>,
    whole_val: Option<Value>,
    env: &mut Env,
) -> Result<(), String> {
    if let Some(ref name) = ll.whole {
        env.define(name.clone(), whole_val.unwrap_or(Value::Nil));
    }

    let mut idx = 0;

    for req in &ll.required {
        if idx >= args.len() {
            return Err(format!("missing required argument `{req}`"));
        }
        env.define(req.clone(), args[idx].clone());
        idx += 1;
    }

    for opt in &ll.optional {
        let val = if idx < args.len() {
            let v = args[idx].clone();
            idx += 1;
            v
        } else {
            match &opt.default {
                Some(expr) => eval(expr, env)?,
                None => Value::Nil,
            }
        };
        env.define(opt.name.clone(), val);
    }

    let remaining: Vec<Value> = args[idx..].to_vec();

    // &rest / &body captures everything remaining (including any :key val pairs)
    if let Some(ref name) = ll.rest {
        env.define(name.clone(), Value::List(remaining.clone()));
    }

    if !ll.keys.is_empty() {
        let mut kv: HashMap<String, Value> = HashMap::new();
        let mut it = remaining.into_iter();
        while let Some(v) = it.next() {
            let Value::Keyword(k) = v else {
                return Err(format!(
                    "&key args must be :keyword value pairs, got {}",
                    v.repr()
                ));
            };
            let val = it.next().ok_or_else(|| format!("missing value for :{k}"))?;
            kv.insert(k, val);
        }
        for kp in &ll.keys {
            let val = match kv.remove(&kp.keyword) {
                Some(v) => v,
                None => match &kp.default {
                    Some(expr) => eval(expr, env)?,
                    None => Value::Nil,
                },
            };
            env.define(kp.name.clone(), val);
        }
    } else if ll.rest.is_none() && !remaining.is_empty() {
        return Err(format!("too many arguments: {} extra", remaining.len()));
    }

    Ok(())
}

// ── Value ↔ Expr conversion ────────────────────────────────────────────────────

/// Quote an `Expr` to a `Value` without evaluating. Symbols become `Value::Symbol`.
fn quote(expr: &Expr) -> Result<Value, String> {
    match &expr.node {
        ExprKind::Symbol(s) => Ok(Value::Symbol(s.clone())),
        ExprKind::Keyword(k) => Ok(Value::Keyword(k.clone())),
        ExprKind::Str(s) => Ok(Value::Str(s.clone())),
        ExprKind::Num(Number::Int(n)) => Ok(Value::Num(*n as f64)),
        ExprKind::Num(Number::Float(f)) => Ok(Value::Num(*f)),
        ExprKind::List(items) => items
            .iter()
            .map(quote)
            .collect::<Result<Vec<_>, _>>()
            .map(Value::List),
    }
}

// ── Helpers ────────────────────────────────────────────────────────────────────

fn arity(name: &str, expected: usize, got: usize) -> Result<(), String> {
    if got == expected {
        Ok(())
    } else {
        Err(format!("{name}: expected {expected} args, got {got}"))
    }
}

fn sym_arg(ctx: &str, expr: &Expr) -> Result<String, String> {
    match &expr.node {
        ExprKind::Symbol(s) => Ok(s.clone()),
        _ => Err(format!("{ctx}: expected symbol")),
    }
}

fn as_num(ctx: &str, val: Value) -> Result<f64, String> {
    match val {
        Value::Num(n) => Ok(n),
        other => Err(format!("{ctx}: expected number, got {}", other.repr())),
    }
}

fn as_usize(ctx: &str, val: Value) -> Result<usize, String> {
    let n = as_num(ctx, val)?;
    if n < 0.0 || n.fract() != 0.0 {
        return Err(format!("{ctx}: expected non-negative integer"));
    }
    Ok(n as usize)
}

fn as_list(ctx: &str, val: Value) -> Result<Vec<Value>, String> {
    match val {
        Value::List(v) => Ok(v),
        Value::Nil => Ok(Vec::new()),
        other => Err(format!("{ctx}: expected list, got {}", other.repr())),
    }
}

fn bool_val(b: bool) -> Value {
    if b { Value::Num(1.0) } else { Value::Nil }
}

fn val_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Nil, Value::Nil) => true,
        (Value::Num(x), Value::Num(y)) => {
            (x - y).abs() <= f64::EPSILON * x.abs().max(y.abs()).max(1.0)
        }
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Symbol(x), Value::Symbol(y)) => x == y,
        (Value::Keyword(x), Value::Keyword(y)) => x == y,
        _ => false,
    }
}

fn num_pair(op: &str, a: &Value, b: &Value, f: impl Fn(f64, f64) -> bool) -> Result<bool, String> {
    match (a, b) {
        (Value::Num(x), Value::Num(y)) => Ok(f(*x, *y)),
        _ => Err(format!("{op}: expected numbers")),
    }
}

// ── Tests ──────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(src: &str) -> Value {
        eval_source(src, &mut Env::new()).unwrap_or_else(|e| panic!("eval error: {e}"))
    }

    fn num(v: Value) -> f64 {
        match v {
            Value::Num(n) => n,
            other => panic!("expected Num, got {}", other.repr()),
        }
    }

    #[test]
    fn test_arithmetic() {
        assert_eq!(num(ev("(+ 1 2)")), 3.0);
        assert_eq!(num(ev("(* 3 4)")), 12.0);
        assert_eq!(num(ev("(- 10 3)")), 7.0);
        assert_eq!(num(ev("(/ 10 2)")), 5.0);
        assert_eq!(num(ev("(-  5)")), -5.0);
        assert_eq!(num(ev("(+)")), 0.0);
        assert_eq!(num(ev("(*)")), 1.0);
    }

    #[test]
    fn test_def_and_use() {
        let mut env = Env::new();
        eval_source("(def x 42)", &mut env).unwrap();
        assert_eq!(num(eval_source("x", &mut env).unwrap()), 42.0);
    }

    #[test]
    fn test_let() {
        assert_eq!(num(ev("(let (x 3 y 4) (+ x y))")), 7.0);
        assert_eq!(num(ev("(let (x 2 y (* x 3)) y)")), 6.0);
    }

    #[test]
    fn test_lambda_and_immediate_call() {
        assert_eq!(num(ev("((fn (x) (* x x)) 5)")), 25.0);
    }

    #[test]
    fn test_defun() {
        let mut env = Env::new();
        eval_source("(defun square (x) (* x x))", &mut env).unwrap();
        assert_eq!(num(eval_source("(square 6)", &mut env).unwrap()), 36.0);
    }

    #[test]
    fn test_closure() {
        let mut env = Env::new();
        eval_source("(defun make-adder (n) (fn (x) (+ x n)))", &mut env).unwrap();
        eval_source("(def add5 (make-adder 5))", &mut env).unwrap();
        assert_eq!(num(eval_source("(add5 10)", &mut env).unwrap()), 15.0);
    }

    #[test]
    fn test_if_cond() {
        assert_eq!(num(ev("(if t 1 2)")), 1.0);
        assert_eq!(num(ev("(if nil 1 2)")), 2.0);
        assert!(matches!(ev("(if nil 1)"), Value::Nil));
        assert_eq!(num(ev("(cond (nil 0) (t 99))")), 99.0);
    }

    #[test]
    fn test_and_or_not() {
        assert_eq!(num(ev("(and 1 2 3)")), 3.0);
        assert!(matches!(ev("(and 1 nil 3)"), Value::Nil));
        assert_eq!(num(ev("(or nil nil 7)")), 7.0);
        assert!(matches!(ev("(or nil nil)"), Value::Nil));
        assert!(matches!(ev("(not t)"), Value::Nil));
        assert_eq!(num(ev("(not nil)")), 1.0);
    }

    #[test]
    fn test_comparison() {
        assert_eq!(num(ev("(= 3 3)")), 1.0);
        assert!(matches!(ev("(= 3 4)"), Value::Nil));
        assert_eq!(num(ev("(< 1 2)")), 1.0);
        assert_eq!(num(ev("(> 5 3)")), 1.0);
    }

    #[test]
    fn test_list_ops() {
        assert_eq!(num(ev("(length (list 1 2 3))")), 3.0);
        assert_eq!(num(ev("(first (list 10 20))")), 10.0);
        assert_eq!(num(ev("(nth 1 (list 10 20 30))")), 20.0);
        assert_eq!(num(ev("(length (rest (list 1 2 3)))")), 2.0);
        assert_eq!(num(ev("(first (cons 0 (list 1 2)))")), 0.0);
    }

    #[test]
    fn test_append_reverse() {
        assert_eq!(num(ev("(length (append (list 1 2) (list 3 4)))")), 4.0);
        assert_eq!(num(ev("(first (reverse (list 1 2 3)))")), 3.0);
    }

    #[test]
    fn test_map_filter_reduce() {
        assert_eq!(num(ev("(length (map (list 1 2 3) (fn (x) (* x 2))))")), 3.0);
        assert_eq!(num(ev("(first (map (list 3) (fn (x) (* x x))))")), 9.0);
        assert_eq!(
            num(ev("(length (filter (list 1 2 3 4) (fn (x) (> x 2))))")),
            2.0
        );
        assert_eq!(
            num(ev("(reduce (list 1 2 3 4) (fn (a b) (+ a b)) 0)")),
            10.0
        );
    }

    #[test]
    fn test_thread_macro() {
        assert_eq!(num(ev("(-> 5 (* 2) (+ 1))")), 11.0);
        assert_eq!(
            num(ev(
                "(-> (list 1 2 3) (map (fn (x) (* x x))) (reduce (fn (a b) (+ a b)) 0))"
            )),
            14.0
        );
    }

    #[test]
    fn test_quote() {
        // symbols quote to Value::Symbol, not Str
        assert!(matches!(ev("(quote hello)"), Value::Symbol(s) if s == "hello"));
        assert!(matches!(ev("(quote :kw)"),   Value::Keyword(k) if k == "kw"));
        assert!(matches!(ev("(quote (1 2))"), Value::List(v) if v.len() == 2));
    }

    #[test]
    fn test_keyword_roundtrip() {
        assert!(matches!(ev(":hello"), Value::Keyword(k) if k == "hello"));
        assert_eq!(num(ev("(= :a :a)")), 1.0);
        assert!(matches!(ev("(= :a :b)"), Value::Nil));
    }

    #[test]
    fn test_progn() {
        let mut env = Env::new();
        eval_source("(progn (def a 1) (def b 2))", &mut env).unwrap();
        assert_eq!(num(eval_source("(+ a b)", &mut env).unwrap()), 3.0);
    }

    #[test]
    fn test_member() {
        assert!(matches!(ev("(member 2 (list 1 2 3))"), Value::Num(n) if n == 2.0));
        assert!(matches!(ev("(member 9 (list 1 2 3))"), Value::Nil));
    }

    #[test]
    fn test_recursion() {
        let mut env = Env::new();
        eval_source(
            "(defun fact (n) (if (<= n 1) 1 (* n (fact (- n 1)))))",
            &mut env,
        )
        .unwrap();
        assert_eq!(num(eval_source("(fact 6)", &mut env).unwrap()), 720.0);
    }

    // ── Lambda list tests ──────────────────────────────────────────────────────

    #[test]
    fn test_optional_no_default() {
        let mut env = Env::new();
        eval_source("(defun f (a &optional b) (list a b))", &mut env).unwrap();
        // both provided
        let v = eval_source("(f 1 2)", &mut env).unwrap();
        assert!(matches!(v, Value::List(ref items) if items.len() == 2));
        // b omitted → nil
        let v2 = eval_source("(f 1)", &mut env).unwrap();
        let Value::List(items) = v2 else {
            panic!("expected list")
        };
        assert!(matches!(items[1], Value::Nil));
    }

    #[test]
    fn test_optional_with_default() {
        let mut env = Env::new();
        eval_source(
            r#"(defun greet (name &optional (greeting "Hello")) (list greeting name))"#,
            &mut env,
        )
        .unwrap();
        let v = eval_source(r#"(greet "Alice")"#, &mut env).unwrap();
        let Value::List(items) = v else { panic!() };
        assert!(matches!(&items[0], Value::Str(s) if s == "Hello"));
        let v2 = eval_source(r#"(greet "Bob" "Hi")"#, &mut env).unwrap();
        let Value::List(items2) = v2 else { panic!() };
        assert!(matches!(&items2[0], Value::Str(s) if s == "Hi"));
    }

    #[test]
    fn test_rest() {
        let mut env = Env::new();
        eval_source(
            "(defun sum-all (&rest nums) (reduce nums (fn (a b) (+ a b)) 0))",
            &mut env,
        )
        .unwrap();
        assert_eq!(
            num(eval_source("(sum-all 1 2 3 4 5)", &mut env).unwrap()),
            15.0
        );
        assert_eq!(num(eval_source("(sum-all)", &mut env).unwrap()), 0.0);
    }

    #[test]
    fn test_body_alias() {
        // &body is identical to &rest
        let mut env = Env::new();
        eval_source("(defun collect (&body items) items)", &mut env).unwrap();
        let v = eval_source("(collect 1 2 3)", &mut env).unwrap();
        assert!(matches!(v, Value::List(ref l) if l.len() == 3));
    }

    #[test]
    fn test_key_args() {
        let mut env = Env::new();
        eval_source(
            "(defun config (&key host (port 8080)) (list host port))",
            &mut env,
        )
        .unwrap();
        let v = eval_source(r#"(config :host "localhost" :port 3000)"#, &mut env).unwrap();
        let Value::List(items) = v else { panic!() };
        assert!(matches!(&items[0], Value::Str(s) if s == "localhost"));
        assert_eq!(num(items[1].clone()), 3000.0);
        // default port
        let v2 = eval_source(r#"(config :host "example.com")"#, &mut env).unwrap();
        let Value::List(items2) = v2 else { panic!() };
        assert_eq!(num(items2[1].clone()), 8080.0);
        // order-independent
        let v3 = eval_source(r#"(config :port 443 :host "secure.com")"#, &mut env).unwrap();
        let Value::List(items3) = v3 else { panic!() };
        assert!(matches!(&items3[0], Value::Str(s) if s == "secure.com"));
        assert_eq!(num(items3[1].clone()), 443.0);
    }
}
