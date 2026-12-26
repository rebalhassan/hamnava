//! Regression coverage for Windows ORT DLL deployment using disposable files.
#[path = "../build_support/ort_dylibs.rs"]
mod ort_dylibs;

#[test]
fn profile_directory_is_found_in_old_and_new_cargo_build_layouts() {
    let profile = std::path::Path::new("C:/repo/target/debug");
    // Cargo before 1.9x: build/<crate>-<hash>/out
    let old = profile.join("build/hamnava-0123abcd/out");
    // Cargo 1.100: build/<crate>/<hash>/out
    let new = profile.join("build/hamnava/0123abcd/out");
    assert_eq!(ort_dylibs::profile_dir(&old), Some(profile));
    assert_eq!(ort_dylibs::profile_dir(&new), Some(profile));
    assert_eq!(
        ort_dylibs::profile_dir(std::path::Path::new("C:/no/out")),
        None
    );
}

#[test]
fn selected_runtime_replaces_stale_dlls_in_each_executable_directory() {
    for source_is_lib_directory in [false, true] {
        let temporary = tempfile::tempdir().unwrap();
        let sdk = temporary.path().join("sdk");
        let source = sdk.join("lib");
        let profile = temporary.path().join("target/debug");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("onnxruntime.dll"), b"selected-runtime-api18").unwrap();
        std::fs::write(
            source.join("onnxruntime_providers_shared.dll"),
            b"selected-provider",
        )
        .unwrap();
        std::fs::write(source.join("unrelated.dll"), b"not-ORT").unwrap();
        for destination in [&profile, &profile.join("deps"), &profile.join("examples")] {
            std::fs::create_dir_all(destination).unwrap();
            std::fs::write(destination.join("onnxruntime.dll"), b"stale-runtime-api17").unwrap();
        }
        let selected = if source_is_lib_directory { source } else { sdk };
        ort_dylibs::synchronize(&selected, &profile).unwrap();
        for destination in [&profile, &profile.join("deps"), &profile.join("examples")] {
            assert_eq!(
                std::fs::read(destination.join("onnxruntime.dll")).unwrap(),
                b"selected-runtime-api18"
            );
            assert_eq!(
                std::fs::read(destination.join("onnxruntime_providers_shared.dll")).unwrap(),
                b"selected-provider"
            );
            assert!(!destination.join("unrelated.dll").exists());
        }
    }
}

#[test]
fn static_runtime_without_dlls_is_not_forced_to_ship_a_dynamic_library() {
    let temporary = tempfile::tempdir().unwrap();
    let sdk = temporary.path().join("static");
    std::fs::create_dir_all(&sdk).unwrap();
    std::fs::write(sdk.join("onnxruntime.lib"), b"static-library").unwrap();
    assert_eq!(
        ort_dylibs::synchronize(&sdk, &temporary.path().join("target/debug")).unwrap(),
        0
    );
}

#[test]
fn copy_failure_does_not_silently_keep_the_wrong_runtime() {
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("lib");
    let profile = temporary.path().join("target/debug");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("onnxruntime.dll"), b"selected-runtime").unwrap();
    // A directory at the file destination forces an error on all platforms.
    std::fs::create_dir_all(profile.join("onnxruntime.dll")).unwrap();
    assert!(ort_dylibs::synchronize(&source, &profile).is_err());
}
