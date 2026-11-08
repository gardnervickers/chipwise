//! Thin browser boundary over the same experimental wgpu executor as the native probe.
//! Returned sampled-ray geometry is not a whole-cell or machining verification result.
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub async fn execute_json(input: String) -> Result<String, JsValue> {
    let request: chipwise_gpu_dexel::Request = serde_json::from_str(&input)
        .map_err(|error| JsValue::from_str(&format!("Invalid GPU dexel request: {error}")))?;
    let report = chipwise_gpu_dexel::execute(request).await
        .map_err(|error| JsValue::from_str(&error))?;
    serde_json::to_string(&report).map_err(|error| JsValue::from_str(&error.to_string()))
}

#[wasm_bindgen]
pub fn shader_source() -> String {
    chipwise_gpu_dexel::WGSL.to_owned()
}

#[wasm_bindgen]
pub fn shader_sha256() -> String {
    chipwise_gpu_dexel::shader_sha256()
}
