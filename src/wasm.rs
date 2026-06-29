#[cfg(feature = "wasm")]
use wasm_bindgen::prelude::*;

// ponytail: parse-only for now; schema-from-JS deferred until needed
#[cfg(feature = "wasm")]
#[wasm_bindgen]
pub fn dslp_parse(src: &str) -> String {
    match crate::reader::read(src) {
        Ok(exprs) => format!("ok:{}", exprs.len()),
        Err(diags) => crate::diagnostic::format_diagnostics(src, &diags),
    }
}
