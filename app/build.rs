fn main() {
    // The interface is embedded in the program, so a new one needs a new build.
    println!("cargo:rerun-if-changed=../ui/dist");
    tauri_build::build()
}
