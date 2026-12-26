use std::{env, path::PathBuf};

use anyhow::Context;

#[path = "build_support/ort_dylibs.rs"]
mod ort_dylibs;

fn main() -> anyhow::Result<()> {
    println!("cargo:rerun-if-env-changed=ORT_LIB_LOCATION");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        if let Some(selected) = env::var_os("ORT_LIB_LOCATION") {
            let selected = PathBuf::from(selected);
            let output =
                PathBuf::from(env::var_os("OUT_DIR").context("Cargo must supply OUT_DIR")?);
            let profile = ort_dylibs::profile_dir(&output)
                .context("Cargo OUT_DIR has no profile directory")?;
            // ort-sys rc.4 may skip copying when pointed directly at an import .lib,
            // and skips existing DLLs. Windows then loads an older application/system DLL.
            ort_dylibs::synchronize(&selected, profile).context(
                "Couldn't refresh ONNX Runtime DLLs. Close Hamnava and check ORT_LIB_LOCATION",
            )?;
            println!("cargo:rerun-if-changed={}", selected.display());
        }
    }
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // tauri-build links its manifest into `bins` only, so the lib's unit-test
        // harness loads Common Controls v5 and dies with STATUS_ENTRYPOINT_NOT_FOUND
        // (no TaskDialogIndirect). Embed the same manifest into every target instead.
        let manifest = PathBuf::from(
            env::var_os("CARGO_MANIFEST_DIR").context("Cargo must supply CARGO_MANIFEST_DIR")?,
        )
        .join("windows-app-manifest.xml");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
        tauri_build::try_build(
            tauri_build::Attributes::new()
                .windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest()),
        )?;
    } else {
        tauri_build::build();
    }
    Ok(())
}
