//! This node's local evidence of equivocation (pq-plan, "Optimistic refusal with co-signing").
//! D28 records a bundle when one identity signs two different votes at one height, round and step,
//! at most one per identity and height, and appends each, as it records it, to the evidence log
//! ([`detected_log`]), which a restart keeps. It keeps the recent ones in memory (each identity's
//! newest few), which the `export_bft_evidence` RPC writes, with the hot-key certificates of the
//! keys that signed them, to a JSON file beside the node's state. Evidence never goes on chain or
//! to peers.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};
use tenderlink::d28::evidence::Bundle;
use zcash_primitives::bft::PubKeyID;

use super::NodeHandle;

/// Where a running node writes the files the `export_bft_evidence` RPC asks for. Set by zebrad at
/// startup; the RPC refuses while it is unset. Callers name no path, so the RPC cannot be used to
/// write anywhere else.
pub static EVIDENCE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The evidence directory of a node whose state cache directory is `cache_dir`.
pub fn evidence_dir(cache_dir: &Path) -> PathBuf {
    cache_dir.join("bft_evidence")
}

/// The evidence log's name in the evidence directory.
pub const DETECTED_LOG: &str = "detected.jsonl";

/// The evidence log of a node whose state cache directory is `cache_dir`: each bundle D28
/// records, appended as one line of JSON (`Bundle::to_json`) when it is recorded, and never
/// truncated.
pub fn detected_log(cache_dir: &Path) -> PathBuf {
    evidence_dir(cache_dir).join(DETECTED_LOG)
}

/// Writes every bundle the node's D28 engine has kept to a new file in [`EVIDENCE_DIR`], and
/// returns where it is and how many bundles it holds.
pub(crate) async fn export_from_node(handle: &NodeHandle) -> Result<Value, String> {
    let dir = EVIDENCE_DIR.lock().unwrap().clone().ok_or_else(|| "this node has no evidence directory".to_string())?;
    let (bundles, not_kept) = zebra_state::new_network::bft::bft_evidence()
        .ok_or_else(|| "this node runs no BFT engine, so it has seen no votes".to_string())?;
    let read_state = handle.call.read_state_service.clone();
    // Certificates are looked up in the state, and the file written, off the async workers.
    tokio::task::spawn_blocking(move || {
        let certificate = |identity: [u8; 32], key_version: u64| {
            read_state.hot_key_certificate(PubKeyID(identity), key_version).map(|certificate| hex::encode(certificate.to_bytes()))
        };
        let file = json!({
            "bundles": bundles.iter().map(|bundle| bundle_json(bundle, &certificate)).collect::<Vec<_>>(),
            "not_kept": not_kept,
        });
        std::fs::create_dir_all(&dir).map_err(|err| format!("could not create {}: {err}", dir.display()))?;
        let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs());
        let text = serde_json::to_string_pretty(&file).map_err(|err| err.to_string())?;
        // A new file each time, never one an earlier export in the same second wrote.
        let mut attempt = 0u32;
        let path = loop {
            let name = if attempt == 0 { format!("bft-evidence-{seconds}.json") } else { format!("bft-evidence-{seconds}-{attempt}.json") };
            let path = dir.join(name);
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut out) => {
                    use std::io::Write as _;
                    out.write_all(text.as_bytes()).map_err(|err| format!("could not write {}: {err}", path.display()))?;
                    break path;
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists && attempt < 1000 => attempt += 1,
                Err(err) => return Err(format!("could not create {}: {err}", path.display())),
            }
        };
        Ok(json!({ "path": path.display().to_string(), "bundles": bundles.len(), "not_kept": not_kept }))
    })
    .await
    .map_err(|err| format!("export task failed: {err}"))?
}

/// A bundle as the export file holds it: [`Bundle::to_json`], the form the evidence log holds,
/// with the certificate of each key that signed beside it: hex of its bytes, or null when this
/// node holds none for that version (a version-0 key a bootstrap named, or one whose block this
/// node no longer has).
fn bundle_json(bundle: &Bundle, certificate: &dyn Fn([u8; 32], u64) -> Option<String>) -> Value {
    let mut json: Value = serde_json::from_str(&bundle.to_json()).expect("Bundle::to_json writes JSON");
    json["hot_key"]["certificate"] = json!(certificate(bundle.identity, bundle.key_version));
    for (i, signed) in bundle.votes.iter().enumerate() {
        if let Some(cosig) = &signed.vote.cosig {
            json["votes"][i]["cosignature"]["certificate"] = json!(certificate(bundle.identity, cosig.key_version));
        }
    }
    json
}
