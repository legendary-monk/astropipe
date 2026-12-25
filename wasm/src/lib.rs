//! Browser bindings.

use wasm_bindgen::prelude::*;

/// Decodes one RAW file and returns a JSON report for the feasibility page.
#[wasm_bindgen]
pub fn probe(bytes: Vec<u8>) -> Result<String, JsError> {
    let f = astro_core::decode::decode(bytes).map_err(|e| JsError::new(&e))?;
    let n = f.data.len() as f64;
    let mean = f.data.iter().map(|v| *v as f64).sum::<f64>() / n;
    Ok(serde_json::json!({
        "width": f.width, "height": f.height, "pattern": f.pattern, "wb": f.wb, "mean": mean, "meta": f.meta,
    })
    .to_string())
}

/// Size of this worker's WebAssembly memory in bytes. It never shrinks, so it is also the peak.
#[wasm_bindgen]
pub fn memory_bytes() -> f64 {
    #[cfg(target_arch = "wasm32")]
    return core::arch::wasm32::memory_size::<0>() as f64 * 65536.0;
    #[cfg(not(target_arch = "wasm32"))]
    0.0
}
