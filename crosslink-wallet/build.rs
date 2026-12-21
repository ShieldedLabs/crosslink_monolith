//! Generate the window icon and Windows executable resource from the wallet PNG.

#[path = "../packaging/icon.rs"]
mod icon;

fn main() {
    #[cfg(feature = "ape")]
    cosmo_build::apeify();

    icon::generate(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap(),
    );
}
