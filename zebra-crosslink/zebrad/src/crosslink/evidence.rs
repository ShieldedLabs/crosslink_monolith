//! Exporting this node's local evidence of equivocation (pq-plan, "Optimistic refusal with
//! co-signing"). D28 keeps a bundle in memory for each pair of conflicting votes one identity
//! signed at one height, round and step; the `export_bft_evidence` RPC writes them, with the
//! hot-key certificates of the keys that signed them, to a JSON file beside the node's state.
//! Evidence never goes on chain or to peers.

use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Value};
use tenderlink::d28::evidence::{Bundle, SignedVote};
use tenderlink::d28::VoteKind;
use zcash_primitives::bft::PubKeyID;

use super::NodeHandle;

/// Where a running node writes the files the `export_bft_evidence` RPC asks for. Set by zebrad at
/// startup; the RPC refuses while it is unset. Callers name no path, so the RPC cannot be used to
/// write anywhere else.
pub static EVIDENCE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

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

/// A bundle as the file holds it: the identity, where it equivocated, the roster's key that
/// signed both votes, and each vote with the exact bytes and contexts its signatures cover. A
/// certificate is hex of its bytes, or null when this node holds none for that version (a
/// version-0 key a bootstrap named, or one whose block this node no longer has).
fn bundle_json(bundle: &Bundle, certificate: &dyn Fn([u8; 32], u64) -> Option<String>) -> Value {
    json!({
        "identity": hex::encode(bundle.identity),
        "height": bundle.height,
        "round": bundle.round,
        "step": match bundle.kind {
            VoteKind::Prevote => "prevote",
            VoteKind::Precommit => "precommit",
            VoteKind::Enter => "enter",
        },
        "hot_key": {
            "version": bundle.key_version,
            "key": hex::encode(bundle.hot_key.to_bytes()),
            "certificate": certificate(bundle.identity, bundle.key_version),
        },
        "votes": bundle.votes.iter().map(|vote| vote_json(bundle.identity, vote, certificate)).collect::<Vec<_>>(),
    })
}

fn vote_json(identity: [u8; 32], signed: &SignedVote, certificate: &dyn Fn([u8; 32], u64) -> Option<String>) -> Value {
    json!({
        "value": signed.vote.content.id.map(hex::encode),
        "message": hex::encode(&signed.message),
        "context": String::from_utf8_lossy(signed.context),
        "signature": hex::encode(signed.vote.signature.as_bytes()),
        "cosignature": signed.vote.cosig.as_ref().map(|cosig| json!({
            "version": cosig.key_version,
            "context": String::from_utf8_lossy(signed.cosign_context),
            "signature": hex::encode(cosig.signature.as_bytes()),
            "certificate": certificate(identity, cosig.key_version),
        })),
    })
}
