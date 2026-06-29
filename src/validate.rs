use crate::ast::{Expr, ExprKind, Number};
use crate::diagnostic::{Diagnostic, closest};
use crate::schema::{DslSchema, Kind, ValidatorContext};

pub fn validate(exprs: &[Expr], schema: &DslSchema) -> Vec<Diagnostic> {
    let known: Vec<&str> = schema.known_forms();
    let mut diags = Vec::new();
    for expr in exprs {
        validate_expr(expr, schema, &known, &mut diags);
    }
    diags
}

fn validate_expr(expr: &Expr, schema: &DslSchema, known: &[&str], diags: &mut Vec<Diagnostic>) {
    let ExprKind::List(items) = &expr.node else {
        return;
    };
    let Some(head) = items.first() else { return };
    let ExprKind::Symbol(form_name) = &head.node else {
        return;
    };

    let Some(form) = schema.forms.get(form_name.as_str()) else {
        let mut d = Diagnostic::error(format!("unknown form `{form_name}`"), head.span);
        if let Some(hint) = closest(form_name, known) {
            d = d.with_hint(format!("did you mean `{hint}`?"));
        }
        diags.push(d);
        return;
    };

    let args = &items[1..];
    let mut idx = 0;

    // Required args
    for arg_def in &form.args {
        match args.get(idx) {
            None => diags.push(Diagnostic::error(
                format!(
                    "`{form_name}` missing required argument `{}` ({})",
                    arg_def.name,
                    kind_name(&arg_def.kind)
                ),
                expr.span,
            )),
            Some(arg) if !kind_matches(&arg.node, &arg_def.kind) => diags.push(Diagnostic::error(
                format!(
                    "`{form_name}` argument `{}`: expected {}, got {}",
                    arg_def.name,
                    kind_name(&arg_def.kind),
                    expr_kind_name(&arg.node)
                ),
                arg.span,
            )),
            _ => {}
        }
        idx += 1;
    }

    // Optional args — stop early if we hit a keyword (indicates start of &key section).
    for arg_def in &form.optional_args {
        if let Some(arg) = args.get(idx) {
            if matches!(&arg.node, ExprKind::Keyword(_)) {
                break;
            }
            if !kind_matches(&arg.node, &arg_def.kind) {
                diags.push(Diagnostic::error(
                    format!(
                        "`{form_name}` optional `{}`: expected {}, got {}",
                        arg_def.name,
                        kind_name(&arg_def.kind),
                        expr_kind_name(&arg.node)
                    ),
                    arg.span,
                ));
            }
            idx += 1;
        }
    }

    let remaining = &args[idx..];

    // Key args: scan remaining for :keyword value pairs; everything else is body.
    if !form.key_args.is_empty() {
        let known_keys: Vec<&str> = form.key_args.iter().map(|k| k.name).collect();
        let mut i = 0;
        while i < remaining.len() {
            match &remaining[i].node {
                ExprKind::Keyword(k) => {
                    let k = k.clone();
                    i += 1;
                    if let Some(key_def) = form.key_args.iter().find(|kd| kd.name == k.as_str()) {
                        match remaining.get(i) {
                            None => diags.push(Diagnostic::error(
                                format!("`{form_name}` :{k} missing value"),
                                remaining[i - 1].span,
                            )),
                            Some(val) if !kind_matches(&val.node, &key_def.kind) => {
                                diags.push(Diagnostic::error(
                                    format!(
                                        "`{form_name}` :{k}: expected {}, got {}",
                                        kind_name(&key_def.kind),
                                        expr_kind_name(&val.node)
                                    ),
                                    val.span,
                                ))
                            }
                            _ => {}
                        }
                        i += 1;
                    } else {
                        let mut d = Diagnostic::error(
                            format!("`{form_name}` unknown keyword :{k}"),
                            remaining[i - 1].span,
                        );
                        if let Some(hint) = closest(&k, &known_keys) {
                            d = d.with_hint(format!("did you mean :{hint}?"));
                        }
                        diags.push(d);
                        if remaining
                            .get(i)
                            .map(|e| !matches!(&e.node, ExprKind::Keyword(_)))
                            .unwrap_or(false)
                        {
                            i += 1; // skip value of unknown key
                        }
                    }
                }
                // Non-keyword: treat as body form
                _ => {
                    if let Some(body_kind) = &form.variadic_body {
                        if body_kind != &Kind::Any && !kind_matches(&remaining[i].node, body_kind) {
                            diags.push(Diagnostic::error(
                                format!(
                                    "`{form_name}` body: expected {}, got {}",
                                    kind_name(body_kind),
                                    expr_kind_name(&remaining[i].node)
                                ),
                                remaining[i].span,
                            ));
                        }
                        // Kind::Any means eval code — skip DSL sub-form recursion.
                        if body_kind != &Kind::Any {
                            validate_expr(&remaining[i], schema, known, diags);
                        }
                    }
                    i += 1;
                }
            }
        }
    } else {
        // variadic body / too-many-args (existing behaviour)
        match &form.variadic_body {
            Some(body_kind) => {
                for arg in remaining {
                    if body_kind != &Kind::Any && !kind_matches(&arg.node, body_kind) {
                        diags.push(Diagnostic::error(
                            format!(
                                "`{form_name}` body: expected {}, got {}",
                                kind_name(body_kind),
                                expr_kind_name(&arg.node)
                            ),
                            arg.span,
                        ));
                    }
                    // Kind::Any means eval code — skip DSL sub-form recursion.
                    if body_kind != &Kind::Any {
                        validate_expr(arg, schema, known, diags);
                    }
                }
            }
            None if !form.args.is_empty() && !remaining.is_empty() => {
                diags.push(Diagnostic::error(
                    format!(
                        "`{form_name}` expects {} argument(s), got {}",
                        form.args.len(),
                        args.len()
                    ),
                    expr.span,
                ));
            }
            None => {
                for arg in remaining {
                    validate_expr(arg, schema, known, diags);
                }
            }
        }
    }

    if let Some(validator) = &form.validator {
        if let Err(e) = validator(expr, &ValidatorContext { schema }) {
            diags.push(e);
        }
    }
}

fn kind_matches(node: &ExprKind, kind: &Kind) -> bool {
    match kind {
        Kind::Any => true,
        Kind::Symbol => matches!(node, ExprKind::Symbol(_)),
        Kind::Keyword => matches!(node, ExprKind::Keyword(_)),
        Kind::Str => matches!(node, ExprKind::Str(_)),
        Kind::Int => matches!(node, ExprKind::Num(Number::Int(_))),
        Kind::Float => matches!(node, ExprKind::Num(Number::Float(_))),
        Kind::Num => matches!(node, ExprKind::Num(_)),
        Kind::List => matches!(node, ExprKind::List(_)),
    }
}

fn expr_kind_name(node: &ExprKind) -> &'static str {
    match node {
        ExprKind::Symbol(_) => "symbol",
        ExprKind::Keyword(_) => "keyword",
        ExprKind::Str(_) => "string",
        ExprKind::Num(Number::Int(_)) => "int",
        ExprKind::Num(Number::Float(_)) => "float",
        ExprKind::List(_) => "list",
    }
}

fn kind_name(kind: &Kind) -> &'static str {
    match kind {
        Kind::Any => "any",
        Kind::Symbol => "symbol",
        Kind::Keyword => "keyword",
        Kind::Str => "string",
        Kind::Int => "int",
        Kind::Float => "float",
        Kind::Num => "number",
        Kind::List => "list",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        reader,
        schema::{DslSchema, Kind},
    };

    #[test]
    fn test_unknown_form_with_hint() {
        let exprs = reader::read("(damge 10)").unwrap();
        let mut schema = DslSchema::new();
        schema.form("damage").arg("amount", Kind::Int);
        let diags = validate(&exprs, &schema);
        assert_eq!(diags.len(), 1);
        assert!(diags[0].message.contains("damge"));
        assert!(diags[0].hint.as_deref().unwrap_or("").contains("damage"));
    }

    #[test]
    fn test_valid_form_no_errors() {
        let exprs = reader::read(r#"(event player-hit (damage 10) (play-sound "hit"))"#).unwrap();
        let mut schema = DslSchema::new();
        schema
            .form("event")
            .arg("name", Kind::Symbol)
            .body(Kind::Any);
        schema.form("damage").arg("amount", Kind::Int);
        schema.form("play-sound").arg("name", Kind::Str);
        let diags = validate(&exprs, &schema);
        assert!(diags.is_empty(), "unexpected errors: {diags:?}");
    }
}
