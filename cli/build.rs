use std::fs;
use std::path::PathBuf;

fn read_version_file(path: &PathBuf) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn main() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let product = read_version_file(&manifest_dir.join("VERSION"))
        .unwrap_or_else(|| "0.2.35".to_string());
    let build = read_version_file(&manifest_dir.join("BUILD"))
        .unwrap_or_else(|| "0.1.85".to_string());
    println!("cargo:rustc-env=STRATA_PRODUCT_VERSION={product}");
    println!("cargo:rustc-env=STRATA_BUILD_VERSION={build}");
    println!("cargo:rerun-if-changed=VERSION");
    println!("cargo:rerun-if-changed=BUILD");
    println!("cargo:rerun-if-changed=build.rs");
}
