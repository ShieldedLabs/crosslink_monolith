//! The offline signer on files, as an operator runs it: a request a node prepared goes in, a
//! response the node completes comes out.

use std::path::Path;
use std::process::{Command, Output};

use zcash_primitives::bft::cold_sign::{ColdSignRequest, ColdSignResponse, ColdSigned, ColdSigner, SeedColdSigner};
use zcash_primitives::bft::hot_key::{node_cold_seed, node_hot_key_seed, UnsignedHotKeyCertificate, NODE_HOT_KEY_SCHEME};
use zcash_primitives::bft::scheme::{SecretKey, TaggedSignature};
use zcash_primitives::bft::{verify_finalizer_reward_conversion, BondKey, FinalizerAddress};
use zcash_primitives::transaction::TxId;
use zcash_protocol::consensus::NetworkType;

const CHAIN: [u8; 32] = [0x21; 32];
const NODE_SECRET: [u8; 32] = [0x22; 32];
const OTHER_NODE_SECRET: [u8; 32] = [0x23; 32];

fn tool(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_crosslink-cold-signer")).args(args).output().expect("the tool runs")
}

/// The request a node with `NODE_SECRET` prepares for its hot key of `version`, made here as the
/// node makes it, with the signer only for the public key and identity.
fn request(node_secret: &[u8; 32], version: u32, salt: &Path) -> ColdSignRequest {
    let signer = SeedColdSigner::new(node_cold_seed(node_secret), salt.to_path_buf());
    ColdSignRequest::hot_key_certificate(UnsignedHotKeyCertificate {
        chain_id: CHAIN,
        key_version: u64::from(version),
        hot_key: SecretKey::derive(NODE_HOT_KEY_SCHEME,&[0x24; 32], version).unwrap().public_key(),
        cold_key: signer.cold_key(),
        intent_commitment: signer.identity_on(&CHAIN).intent_commitment,
    })
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn a_request_file_signed_offline_completes_to_a_certificate_the_chain_accepts() {
    let dir = tempfile::tempdir().unwrap();
    let (secret, salt, request_path, response_path) =
        (dir.path().join("node.secret"), dir.path().join("blincs.salt"), dir.path().join("request"), dir.path().join("response"));
    std::fs::write(&secret, format!("{}\n", hex::encode(NODE_SECRET))).unwrap();
    let request = request(&NODE_SECRET, 2, &salt);
    std::fs::write(&request_path, request.to_bytes()).unwrap();

    let shown = tool(&["show", request_path.to_str().unwrap()]);
    assert!(shown.status.success(), "{}", text(&shown.stderr));
    assert_eq!(text(&shown.stdout).trim_end(), request.summary());

    let signed = tool(&[
        "sign", "--node-secret", secret.to_str().unwrap(), "--salt", salt.to_str().unwrap(),
        "--request", request_path.to_str().unwrap(), "--response", response_path.to_str().unwrap(), "--yes",
    ]);
    assert!(signed.status.success(), "{}", text(&signed.stderr));
    assert!(text(&signed.stdout).contains(&request.summary()), "the person is shown the summary: {}", text(&signed.stdout));

    let response = ColdSignResponse::from_bytes(&std::fs::read(&response_path).unwrap()).expect("a response");
    let ColdSigned::HotKeyCertificate(certificate) = request.complete(&response).expect("the response answers the request");
    assert_eq!(certificate.check(&CHAIN), Ok(()));
    assert_eq!(certificate.identity(), request.identity);
}

#[test]
fn the_tool_refuses_a_tampered_request_or_one_for_another_key() {
    let dir = tempfile::tempdir().unwrap();
    let (secret, salt, response_path) = (dir.path().join("node.secret"), dir.path().join("blincs.salt"), dir.path().join("response"));
    std::fs::write(&secret, NODE_SECRET).unwrap();
    let sign = |request_path: &Path| {
        tool(&[
            "sign", "--node-secret", secret.to_str().unwrap(), "--salt", salt.to_str().unwrap(),
            "--request", request_path.to_str().unwrap(), "--response", response_path.to_str().unwrap(), "--yes",
        ])
    };

    // The bytes to sign are another version's, while the parts the person is shown say version 2.
    let mut tampered = request(&NODE_SECRET, 2, &salt);
    tampered.to_sign = request(&NODE_SECRET, 3, &salt).to_sign;
    let tampered_path = dir.path().join("tampered");
    std::fs::write(&tampered_path, tampered.to_bytes()).unwrap();
    let refused = sign(&tampered_path);
    assert!(!refused.status.success());
    assert!(text(&refused.stderr).contains("not the ones its parts give"), "{}", text(&refused.stderr));
    assert!(!response_path.exists(), "nothing is written for a refused request");
    // Refused before the person is asked: without --yes it neither shows the request nor prompts.
    let unasked = tool(&[
        "sign", "--node-secret", secret.to_str().unwrap(), "--salt", salt.to_str().unwrap(),
        "--request", tampered_path.to_str().unwrap(), "--response", response_path.to_str().unwrap(),
    ]);
    assert!(!unasked.status.success());
    assert!(!text(&unasked.stdout).contains("Type yes"), "{}", text(&unasked.stdout));
    assert!(text(&unasked.stderr).contains("not the ones its parts give"), "{}", text(&unasked.stderr));

    let other = dir.path().join("other");
    std::fs::write(&other, request(&OTHER_NODE_SECRET, 2, &salt).to_bytes()).unwrap();
    let refused = sign(&other);
    assert!(!refused.status.success());
    assert!(text(&refused.stderr).contains("another cold key"), "{}", text(&refused.stderr));
    assert!(!response_path.exists());
}

/// Without `--yes`, it signs only when the person types `yes`.
#[test]
fn the_tool_signs_only_once_the_person_agrees() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let (secret, salt, request_path, response_path) =
        (dir.path().join("node.secret"), dir.path().join("blincs.salt"), dir.path().join("request"), dir.path().join("response"));
    std::fs::write(&secret, NODE_SECRET).unwrap();
    std::fs::write(&request_path, request(&NODE_SECRET, 2, &salt).to_bytes()).unwrap();
    for (answer, signs) in [("no\n", false), ("yes\n", true)] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_crosslink-cold-signer"))
            .args([
                "sign", "--node-secret", secret.to_str().unwrap(), "--salt", salt.to_str().unwrap(),
                "--request", request_path.to_str().unwrap(), "--response", response_path.to_str().unwrap(),
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(answer.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.success(), signs, "{answer:?}: {}", text(&output.stderr));
        assert_eq!(response_path.exists(), signs, "{answer:?}");
    }
}

/// Its signature is the one consensus checks, with the bond key and last conversion given as the
/// RPCs print them, and it covers each of them and the amount.
#[test]
fn a_conversion_signed_offline_verifies_under_the_published_hot_key() {
    let dir = tempfile::tempdir().unwrap();
    let (secret, signature_path) = (dir.path().join("node.secret"), dir.path().join("signature"));
    std::fs::write(&secret, hex::encode(NODE_SECRET)).unwrap();
    // Ascending bytes, so a reversal anywhere shows.
    let bond_key = BondKey(std::array::from_fn(|i| i as u8));
    let last_conversion = TxId::from_bytes(std::array::from_fn(|i| 0x40 + i as u8));
    let signed = tool(&[
        "convert", "--node-secret", secret.to_str().unwrap(), "--key-version", "3", "--chain", &hex::encode(CHAIN),
        "--bond-key", &bond_key.to_string(), "--amount-zats", "1000", "--last-conversion", &last_conversion.to_string(),
        "--signature", signature_path.to_str().unwrap(), "--yes",
    ]);
    assert!(signed.status.success(), "{}", text(&signed.stderr));

    let bytes = hex::decode(std::fs::read(&signature_path).unwrap()).unwrap();
    let signature = TaggedSignature::from_bytes(&bytes).expect("a tagged signature");
    let hot_key = SecretKey::derive(NODE_HOT_KEY_SCHEME, &node_hot_key_seed(&NODE_SECRET), 3).unwrap().public_key();
    let signer = SeedColdSigner::new(node_cold_seed(&NODE_SECRET), dir.path().join("unused.salt"));
    let finalizer = FinalizerAddress::of(&signer.identity_on(&CHAIN)).identity(&CHAIN);
    let verifies = |bond_key: &BondKey, amount, last| verify_finalizer_reward_conversion(&hot_key, &CHAIN, finalizer, bond_key, amount, last, &signature);
    assert!(verifies(&bond_key, 1000, last_conversion));
    assert!(!verifies(&BondKey([0; 32]), 1000, last_conversion));
    assert!(!verifies(&bond_key, 1001, last_conversion));
    assert!(!verifies(&bond_key, 1000, TxId::NULL));
}

#[test]
fn the_tool_prints_the_address_the_library_derives() {
    let dir = tempfile::tempdir().unwrap();
    let secret = dir.path().join("node.secret");
    std::fs::write(&secret, hex::encode(NODE_SECRET)).unwrap();
    let printed = tool(&["address", "--node-secret", secret.to_str().unwrap(), "--chain", &hex::encode(CHAIN), "--network", "regtest"]);
    assert!(printed.status.success(), "{}", text(&printed.stderr));
    let signer = SeedColdSigner::new(node_cold_seed(&NODE_SECRET), dir.path().join("unused.salt"));
    assert_eq!(text(&printed.stdout).trim(), FinalizerAddress::of(&signer.identity_on(&CHAIN)).encode(NetworkType::Regtest));
}
