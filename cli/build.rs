use std::fs;
use std::path::{Path, PathBuf};

fn read_version_file(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn read_cmake_version(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    for line in text.lines() {
        let lower = line.to_lowercase();
        if lower.trim_start().starts_with("project(") {
            if let Some(pos) = lower.find("version") {
                let rest = &line[pos + 7..];
                let digits: String = rest
                    .chars()
                    .skip_while(|c| !c.is_ascii_digit())
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                if !digits.is_empty() {
                    return Some(digits);
                }
            }
        }
    }
    None
}

fn main() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let engine_cmake = manifest_dir
        .parent()
        .map(|p| p.join("engine").join("CMakeLists.txt"));
    let product =
        read_version_file(&manifest_dir.join("VERSION")).unwrap_or_else(|| "0.2.38".to_string());
    let build = read_version_file(&manifest_dir.join("BUILD"))
        .or_else(|| engine_cmake.as_deref().and_then(read_cmake_version))
        .unwrap_or_else(|| "0.1.90".to_string());
    println!("cargo:rustc-env=STRATA_PRODUCT_VERSION={product}");
    println!("cargo:rustc-env=STRATA_BUILD_VERSION={build}");
    println!("cargo:rerun-if-changed=VERSION");
    println!("cargo:rerun-if-changed=BUILD");
    if let Some(cmake) = engine_cmake {
        println!("cargo:rerun-if-changed={}", cmake.display());
    }
    println!("cargo:rerun-if-changed=build.rs");
}
