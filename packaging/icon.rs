//! Shared by the wallet and the Windows node build scripts.

use std::{env, path::Path, process::Command};

pub fn generate(root: &Path) {
    let script = root.join("packaging/make_icons.py");
    let source = root.join("crosslink-wallet/assets/favicon.png");
    println!("cargo:rerun-if-changed={}", source.display());
    println!("cargo:rerun-if-changed={}", script.display());
    println!("cargo:rerun-if-env-changed=PYTHON");

    let default = if cfg!(windows) { "python" } else { "python3" };
    let python = env::var_os("PYTHON").unwrap_or_else(|| default.into());
    let status = Command::new(python)
        .arg(script)
        .status()
        .expect("install Python 3 or set PYTHON to the interpreter path to generate the icon");
    assert!(status.success(), "icon generation failed with {status}");

    #[cfg(windows)]
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_icon_resource();
    }
}

// Explorer and the taskbar read the resource from the executable.
#[cfg(windows)]
fn embed_icon_resource() {
    let out = std::path::PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rc = out.join("app_icon.rc");
    let ico = out.join("zebra-crosslink.ico");
    let ico = ico.display().to_string().replace('\\', "/");
    std::fs::write(&rc, format!("1 ICON \"{}\"\n", ico)).unwrap();

    if let Err(err) = embed_resource::compile(&rc, embed_resource::NONE).manifest_optional() {
        println!("cargo:warning=application icon not embedded: {err}");
    }
}
