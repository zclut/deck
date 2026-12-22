fn main() {
    // The app bundles the `deck` binary as a sidecar (tauri.conf.json,
    // bundle.externalBin). Say how to make it before tauri-build fails on it.
    let target = std::env::var("TARGET").unwrap_or_default();
    let sidecar = format!("binaries/deck-cli-{target}");
    println!("cargo:rerun-if-changed={sidecar}");
    if !std::path::Path::new(&sidecar).is_file() {
        panic!("missing src-tauri/{sidecar}: run `sh scripts/sidecar.sh` in desktop/ (`tauri dev` and `tauri build` run it themselves)");
    }
    tauri_build::build()
}
