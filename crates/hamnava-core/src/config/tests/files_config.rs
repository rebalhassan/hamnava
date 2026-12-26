//! The `[files]` section, the guard built from it, and narrowing that guard
//! for a worker. Declared as `mod files_config;` inside `config.rs`'s `tests`
//! module.

use std::path::PathBuf;

use hamnava_tools::{PathGuard, ToolsError};

use crate::agents::worker_guard;
use crate::config::{guard_in, Config, FilesConfig};

fn canonical(path: &std::path::Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap()
}

fn grant_of(dir: &std::path::Path) -> FilesConfig {
    FilesConfig {
        granted: vec![dir.to_path_buf()],
    }
}

/// A base guard over a folder holding `Essays/a.txt` and `Private/secret.txt`.
fn base_with_two_folders() -> (tempfile::TempDir, PathGuard) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("Essays")).unwrap();
    std::fs::create_dir(dir.path().join("Private")).unwrap();
    std::fs::write(dir.path().join("Essays").join("a.txt"), "essay").unwrap();
    std::fs::write(dir.path().join("Private").join("secret.txt"), "secret").unwrap();
    let docs = tempfile::tempdir().unwrap();
    let guard = guard_in(&grant_of(dir.path()), docs.path()).unwrap();
    (dir, guard)
}

#[test]
fn an_empty_config_yields_a_guard_rooted_at_a_created_documents_hamnava() {
    let docs = tempfile::tempdir().unwrap();
    let cfg = FilesConfig::default();
    let guard = guard_in(&cfg, docs.path()).unwrap();

    let hamnava = docs.path().join("Hamnava");
    assert!(hamnava.is_dir(), "the Hamnava folder is created");
    assert_eq!(guard.roots(), [canonical(&hamnava)]);
    assert_eq!(
        cfg.granted,
        Vec::<PathBuf>::new(),
        "the config is untouched"
    );
}

#[test]
fn granted_folders_become_the_roots() {
    let docs = tempfile::tempdir().unwrap();
    let one = tempfile::tempdir().unwrap();
    let two = tempfile::tempdir().unwrap();
    let cfg = FilesConfig {
        granted: vec![one.path().to_path_buf(), two.path().to_path_buf()],
    };
    let guard = guard_in(&cfg, docs.path()).unwrap();

    assert_eq!(
        guard.roots(),
        [canonical(one.path()), canonical(two.path())]
    );
    assert!(
        !docs.path().join("Hamnava").exists(),
        "no default folder is made when something is granted"
    );
}

#[test]
fn a_files_section_round_trips_and_rejects_unknown_keys() {
    let config: Config = toml::from_str("[files]\ngranted = [\"C:/x\"]\n").unwrap();
    assert_eq!(config.files.granted, vec![PathBuf::from("C:/x")]);

    let saved = toml::to_string(&config).unwrap();
    let restored: Config = toml::from_str(&saved).unwrap();
    assert_eq!(restored, config);

    let old: Config = toml::from_str("").unwrap();
    assert_eq!(old.files, FilesConfig::default());

    assert!(toml::from_str::<Config>("[files]\nsurprise = 1\n").is_err());
}

#[test]
fn a_grant_that_is_gone_still_builds_a_guard_but_using_it_reports_unavailable() {
    let docs = tempfile::tempdir().unwrap();
    let gone = tempfile::tempdir().unwrap();
    let path = gone.path().to_path_buf();
    drop(gone);
    assert!(!path.exists());

    let guard = guard_in(&grant_of(&path), docs.path()).unwrap();
    let err = guard.existing("x").unwrap_err();
    assert!(
        matches!(err, ToolsError::GrantUnavailable { .. }),
        "got {err:?}"
    );
}

#[test]
fn worker_guard_with_no_folders_is_the_base_guard() {
    let (_dir, base) = base_with_two_folders();
    let guard = worker_guard(&base, &[]).unwrap();
    assert_eq!(guard.roots(), base.roots());
}

#[test]
fn worker_guard_with_essays_cannot_read_a_sibling_folder() {
    let (dir, base) = base_with_two_folders();
    let guard = worker_guard(&base, &["Essays".to_string()]).unwrap();

    let secret = dir.path().join("Private").join("secret.txt");
    let err = guard.existing(secret.to_str().unwrap()).unwrap_err();
    assert!(
        matches!(err, ToolsError::OutsideGrantedFolders),
        "got {err:?}"
    );

    let essay = guard.existing("a.txt").unwrap();
    assert_eq!(essay, canonical(&dir.path().join("Essays").join("a.txt")));
}

#[test]
fn worker_guard_outside_the_grant_is_refused() {
    let (_dir, base) = base_with_two_folders();
    let elsewhere = tempfile::tempdir().unwrap();
    let err = worker_guard(&base, &[elsewhere.path().to_string_lossy().into_owned()]).unwrap_err();
    assert!(
        matches!(err, ToolsError::OutsideGrantedFolders),
        "got {err:?}"
    );
}
