fn main() {
    println!("cargo:rerun-if-changed=icons");
    println!("cargo:rerun-if-changed=../../../CHANGELOG.md");
    println!("cargo:rerun-if-env-changed=PIVOR_UPDATE_PUBKEY");
    println!("cargo:rerun-if-env-changed=PIVOR_UPDATE_MANIFEST_URL");
    tauri_build::build()
}
