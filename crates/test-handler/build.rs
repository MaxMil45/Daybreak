//! Puts the registration-free COM manifest next to the DLL, so the worker can activate it with no registry entry.
use std::{env, fs, path::PathBuf};
fn main() {
    println!("cargo:rerun-if-changed=daybreak_test_handler.manifest");
    println!("cargo:rustc-link-arg=/IGNORE:4104"); // COM entry points need no import library
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    // OUT_DIR is <profile dir>/build/<crate>/out
    let profile = out.ancestors().nth(3).expect("cargo profile directory");
    fs::copy("daybreak_test_handler.manifest", profile.join("daybreak_test_handler.manifest")).expect("copy manifest");
}
