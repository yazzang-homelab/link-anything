//! OpenH264 leaves out its assembly without a word when NASM is missing.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let has_nasm = || {
        Command::new("nasm")
            .arg("-v")
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if matches!(arch.as_str(), "x86" | "x86_64") && !has_nasm() {
        println!(
            "cargo:warning=NASM was not found, so the software video encoder will be about three \
             times slower. Install it, run `cargo clean -p openh264-sys2 -p link-capture`, and \
             build again."
        );
    }
}
