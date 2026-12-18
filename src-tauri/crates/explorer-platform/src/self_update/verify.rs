//! Minisign verification of an update payload, as `tauri-plugin-updater`
//! does it: the manifest's `pubkey` and `signature` are base64 of the
//! minisign public-key / signature *files*, and the signature's trusted
//! comment carries `version:<v>` (written by the Tauri CLI).

use super::UpdateError;
use base64::Engine;
use minisign_verify::{PublicKey, Signature};

fn decode_text(b64: &str, what: &str) -> Result<String, UpdateError> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| UpdateError::Signature(format!("{what} is not base64: {e}")))?;
    String::from_utf8(bytes).map_err(|_| UpdateError::Signature(format!("{what} is not UTF-8")))
}

/// Ok only when `data` carries a valid signature by `pubkey` (and, when the
/// signature names a version, that version is `announced_version`; with
/// `require_signed_version` a signature naming none is rejected too).
pub fn verify(
    data: &[u8],
    signature: &str,
    pubkey: &str,
    announced_version: &str,
    require_signed_version: bool,
) -> Result<(), UpdateError> {
    let public_key = PublicKey::decode(&decode_text(pubkey, "public key")?)
        .map_err(|e| UpdateError::Signature(format!("bad public key: {e}")))?;
    let signature = Signature::decode(&decode_text(signature, "signature")?)
        .map_err(|e| UpdateError::Signature(format!("bad signature: {e}")))?;
    public_key
        .verify(data, &signature, true)
        .map_err(|e| UpdateError::Signature(format!("verification failed: {e}")))?;
    // Only after `verify`: minisign's global signature covers the trusted
    // comment, so it is attacker-controlled until then.
    let signed = signature
        .trusted_comment()
        .split('\t')
        .find_map(|field| field.strip_prefix("version:"));
    match signed {
        Some(signed)
            if signed.trim_start_matches('v') != announced_version.trim_start_matches('v') =>
        {
            Err(UpdateError::SignedVersionMismatch {
                signed: signed.to_string(),
                announced: announced_version.to_string(),
            })
        }
        None if require_signed_version => Err(UpdateError::Signature(
            "the signature names no version".into(),
        )),
        _ => Ok(()),
    }
}
