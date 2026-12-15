//! Host semantic intent excludes transport tokens/handles but covers all paid
//! request choices; a forged recipe digest cannot change a repeated operation.
use super::{model::ArtifactDescriptor, receipt::Options};
use crate::error::AppError;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Start {
    operation_id: String,
    connection_id: String,
    expected_connection_revision: String,
    model: Option<String>,
    prompt: String,
    inputs: Vec<ArtifactDescriptor>,
    options: Options,
    preparation_token: String,
    effective_recipe_digest: String,
}
fn bounded(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}
pub fn semantic(value: &Value) -> Result<String, AppError> {
    let reject = || AppError::Other("Invalid image start request".into());
    let request: Start = serde_json::from_value(value.clone()).map_err(|_| reject())?;
    let valid_id = !request.operation_id.is_empty()
        && request.operation_id.len() <= 128
        && request
            .operation_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    if !valid_id
        || !super::receipt::identity(&request.connection_id)
        || !super::receipt::identity(&request.expected_connection_revision)
        || request
            .model
            .as_ref()
            .is_some_and(|v| !super::receipt::model(v))
        || request.prompt.trim().is_empty()
        || request.prompt.len() > 16000
        || request.prompt.contains('\0')
        || request.inputs.len() > 8
        || !request.options.valid()
        || !bounded(&request.preparation_token, 128)
        || request.effective_recipe_digest.len() != 64
        || !request
            .effective_recipe_digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err(reject());
    }
    let mut total = 0u64;
    for input in &request.inputs {
        total = total.checked_add(input.byte_length).ok_or_else(reject)?;
        if input.sha256.len() != 64
            || input.handle.is_empty()
            || input.handle.len() > 128
            || !input.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || input.byte_length == 0
            || input.byte_length > 20 * 1024 * 1024
            || !matches!(
                input.media_type.as_str(),
                "image/png" | "image/jpeg" | "image/webp"
            )
        {
            return Err(reject());
        }
    }
    if total > 64 * 1024 * 1024 {
        return Err(reject());
    }
    let inputs=request.inputs.iter().map(|input|json!({"sha256":input.sha256,"byteLength":input.byte_length,"mediaType":input.media_type})).collect::<Vec<_>>();
    let semantic = json!({"schemaVersion":1,"connectionId":request.connection_id,"expectedConnectionRevision":request.expected_connection_revision,"model":request.model,"prompt":request.prompt,"inputs":inputs,"options":request.options});
    let bytes = serde_json::to_vec(&semantic).map_err(|_| reject())?;
    Ok(hex::encode(Sha256::digest(bytes)))
}
#[cfg(test)]
mod option_passthrough_tests {
    use serde_json::json;
    fn start(options: serde_json::Value) -> serde_json::Value {
        json!({"operationId":"op-1","connectionId":"conn-1","expectedConnectionRevision":"rev-1","model":"gemini-nano-banana-3","prompt":"A lighthouse","inputs":[{"handle":"h1","sha256":"a".repeat(64),"byteLength":10,"mediaType":"image/png"}],"options":options,"preparationToken":"tok","effectiveRecipeDigest":"b".repeat(64)})
    }
    const V1: fn() -> serde_json::Value = || json!({"size":"auto","resolution":"2k","aspectRatio":"16:9","quality":"auto","background":"opaque"});

    #[test]
    fn a_v1_request_keeps_its_exact_semantic_digest() {
        // Recorded from the host before provider options were passed through:
        // operations admitted by an older host stay recognisable after upgrade.
        assert_eq!(
            super::semantic(&start(V1())).unwrap(),
            "4b04bfe10cef7cce705a584cb11071a8d21865f699ad42299dceab120df5f698"
        );
    }

    #[test]
    fn a_provider_option_the_host_does_not_know_is_accepted_and_fingerprinted() {
        let mut options = V1();
        options["durationSeconds"] = json!(8);
        let eight = super::semantic(&start(options.clone())).unwrap();
        options["durationSeconds"] = json!(15);
        let fifteen = super::semantic(&start(options)).unwrap();
        assert_ne!(
            eight, fifteen,
            "a different paid choice is a different request"
        );
        assert_ne!(eight, super::semantic(&start(V1())).unwrap());
    }

    #[test]
    fn unknown_options_stay_bounded_and_v1_fields_are_still_checked() {
        let with = |key: &str, value: serde_json::Value| {
            let mut o = V1();
            o[key] = value;
            super::semantic(&start(o))
        };
        assert!(
            with("durationSeconds", json!({"nested": 1})).is_err(),
            "only scalar values"
        );
        assert!(with("durationSeconds", json!([1])).is_err());
        assert!(
            with("note", json!("x".repeat(65))).is_err(),
            "bounded strings"
        );
        assert!(
            with("note", json!("a\u{0}b")).is_err(),
            "no control characters"
        );
        assert!(
            with("Bad-Key", json!(1)).is_err(),
            "camelCase identifiers only"
        );
        let mut many = V1();
        for i in 0..9 {
            many[format!("extra{i}")] = json!(i);
        }
        assert!(
            super::semantic(&start(many)).is_err(),
            "at most 8 extra options"
        );
        assert!(
            with("quality", json!("ultra")).is_err(),
            "v1 values are validated as before"
        );
        assert!(with("aspectRatio", json!("7:5")).is_err());
    }
}
