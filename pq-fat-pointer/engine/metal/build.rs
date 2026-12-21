//! Compile the Metal sources into a library at build time where the Metal
//! toolchain exists, so a fresh process does not compile shaders at runtime.
//! Without the toolchain the crate compiles the sources when first used.
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=src/blake3.metal");
    println!("cargo:rerun-if-changed=src/sumcheck.metal");
    println!("cargo:rerun-if-changed=src/ntt.metal");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let metallib = out.join("crosslink.metallib");
    let _ = fs::remove_file(&metallib);
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let source = out.join("combined.metal");
    let text = [
        fs::read_to_string("src/blake3.metal").unwrap(),
        fs::read_to_string("src/sumcheck.metal").unwrap(),
        fs::read_to_string("src/ntt.metal").unwrap(),
    ]
    .concat();
    fs::write(&source, text).unwrap();
    let air = out.join("combined.air");
    let compiled = Command::new("xcrun")
        .args(["-sdk", "macosx", "metal", "-O2", "-c"])
        .arg(&source)
        .arg("-o")
        .arg(&air)
        .status()
        .is_ok_and(|s| s.success())
        && Command::new("xcrun")
            .args(["-sdk", "macosx", "metallib"])
            .arg(&air)
            .arg("-o")
            .arg(&metallib)
            .status()
            .is_ok_and(|s| s.success());
    if !compiled {
        println!("cargo:warning=no Metal compiler: shaders compile at first use");
        let _ = fs::remove_file(&metallib);
    }
    // An empty file marks a missing library for include_bytes!.
    if !metallib.exists() {
        fs::write(&metallib, []).unwrap();
    }
}
