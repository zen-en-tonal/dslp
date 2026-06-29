/// Game-rules DSL: rules are defined in S-expr, conditions and actions are
/// real eval expressions executed each tick against live game state.
///
///   cargo run --example game_rules
use dslp::{
    DslCompiler, Expr, FormArgs, FormDef,
    eval::{Env, Value, eval},
    format_diagnostics,
    schema::Kind,
};

// ── Domain ────────────────────────────────────────────────────────────────────

struct Rule {
    name: String,
    priority: i64,
    condition: Option<Expr>, // raw AST — eval'd each tick
    actions: Vec<Expr>,      // raw AST — eval'd when condition is truthy
}

// ── DSL source ─────────────────────────────────────────────────────────────────
//
// Conditions and actions are real S-expressions; the engine evals them.
// `def` mutates game state. `play-sound`, `spawn` call engine functions.

const SRC: &str = r#"
(rule player-hit 10
  :when (enemy-near? player-x player-y)
  (def player-hp (- player-hp 10))
  (play-sound "hit.wav"))

(rule low-health 5
  :when (< player-hp 20)
  (play-sound "heartbeat.wav"))

(rule level-up 1
  :when (>= player-xp 100)
  (def player-level (+ player-level 1))
  (def player-xp    0)
  (play-sound "level-up.wav")
  (spawn "level-up-particles"))
"#;

fn main() {
    // ── 1. Schema ──────────────────────────────────────────────────────────────
    let mut compiler = DslCompiler::new();
    compiler
        .schema
        .form("rule")
        .arg("name", Kind::Symbol)
        .optional("priority", Kind::Int)
        .key("when", Kind::Any) // condition is any expression
        .body(Kind::Any); // actions are any expressions

    // ── 2. Parse + validate ────────────────────────────────────────────────────
    let result = compiler.process(SRC);
    if result.has_errors() {
        eprint!("{}", format_diagnostics(SRC, &result.diagnostics));
        std::process::exit(1);
    }

    // ── 3. Lower: keep raw Expr nodes for runtime eval ─────────────────────────
    let rule_form = compiler.schema.get_form("rule").unwrap();
    let mut rules: Vec<Rule> = result
        .exprs
        .iter()
        .filter_map(|e| lower_rule(rule_form, e))
        .collect();
    rules.sort_by(|a, b| b.priority.cmp(&a.priority));

    // ── 4. Build eval env: game state + engine-provided functions ──────────────
    let mut env = Env::new();

    // Mutable game state — live variables conditions and actions read/write.
    env.define("player-x", Value::from(4.0_f64));
    env.define("player-y", Value::from(2.0_f64));
    env.define("player-hp", Value::from(30.0_f64));
    env.define("player-xp", Value::from(120.0_f64));
    env.define("player-level", Value::from(1.0_f64));

    // Pure query — returns a value, no side effects.
    env.define_fn("enemy-near?", |args| {
        let x = args
            .get(0)
            .and_then(Value::as_num)
            .ok_or("enemy-near?: arg 0 not a number")?;
        let y = args
            .get(1)
            .and_then(Value::as_num)
            .ok_or("enemy-near?: arg 1 not a number")?;
        Ok(Value::from(x < 10.0 && y < 10.0))
    });

    // Effect functions: calls are collected and applied by the engine after the tick.
    env.define_effect_fn("play-sound");
    env.define_effect_fn("spawn");

    // ── 5. Engine tick: eval conditions, fire matching rules ───────────────────
    println!("=== tick ===");
    for rule in &rules {
        let fires = rule
            .condition
            .as_ref()
            .map(|cond| eval(cond, &mut env).map(|v| v.is_truthy()).unwrap_or(false))
            .unwrap_or(true);

        if fires {
            println!("[priority {}] {} fires", rule.priority, rule.name);
            for action in &rule.actions {
                if let Err(e) = eval(action, &mut env) {
                    eprintln!("  ! {}: {e}", rule.name);
                }
            }
        }
    }

    // ── 6. Apply queued effects ────────────────────────────────────────────────
    for (name, args) in env.drain_effects() {
        match name.as_str() {
            "play-sound" => println!("♪  {}", args.first().and_then(Value::as_str).unwrap_or("")),
            "spawn" => println!(
                "✦  spawning {}",
                args.first().and_then(Value::as_str).unwrap_or("")
            ),
            _ => {}
        }
    }

    // ── 7. Show mutated state ──────────────────────────────────────────────────
    println!("\n=== state after tick ===");
    for var in &["player-hp", "player-xp", "player-level"] {
        if let Some(v) = env.get(var) {
            println!("  {var} = {v}");
        }
    }
}

// ── Lowering ───────────────────────────────────────────────────────────────────

fn lower_rule(form: &FormDef, expr: &Expr) -> Option<Rule> {
    let fa = FormArgs::parse(form, expr)?;
    Some(Rule {
        name: fa.sym("name")?.to_owned(),
        priority: fa.int("priority").unwrap_or(0),
        condition: fa.key("when").cloned(),
        actions: fa.body().iter().map(|e| (*e).clone()).collect(),
    })
}
