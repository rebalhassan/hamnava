use super::*;
use crate::error::ToolsError;
use proptest::collection::vec;
use proptest::prelude::*;
use std::path::Path;

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).expect("canonicalize")
}

fn guard_for(root: &Path) -> PathGuard {
    PathGuard::new(vec![root.to_path_buf()], vec![])
}

#[test]
fn a_path_inside_a_grant_resolves() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("sub").join("a.txt"), "hi").unwrap();
    let guard = guard_for(dir.path());
    let root = canon(dir.path());

    let relative = guard.existing("sub/a.txt").unwrap();
    assert_eq!(relative, root.join("sub").join("a.txt"));

    let absolute = guard
        .existing(dir.path().join("sub").join("a.txt").to_str().unwrap())
        .unwrap();
    assert_eq!(absolute, root.join("sub").join("a.txt"));
    assert_eq!(guard.roots(), &[root][..]);
}

#[test]
fn a_relative_path_is_relative_to_the_first_root() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    std::fs::write(first.path().join("f.txt"), "1").unwrap();
    std::fs::write(second.path().join("g.txt"), "2").unwrap();
    let guard = PathGuard::new(
        vec![first.path().to_path_buf(), second.path().to_path_buf()],
        vec![],
    );
    assert_eq!(
        guard.existing("f.txt").unwrap(),
        canon(first.path()).join("f.txt")
    );
    assert!(matches!(guard.existing("g.txt"), Err(ToolsError::NotFound)));
    // An absolute path into the second root is allowed.
    let abs = second.path().join("g.txt");
    assert_eq!(
        guard.existing(abs.to_str().unwrap()).unwrap(),
        canon(second.path()).join("g.txt")
    );
}

#[test]
fn a_missing_target_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let guard = guard_for(dir.path());
    assert!(matches!(
        guard.existing("nope.txt"),
        Err(ToolsError::NotFound)
    ));
}

#[test]
fn dotdot_cannot_leave_the_grant() {
    let outer = tempfile::tempdir().unwrap();
    let inner = outer.path().join("inner");
    std::fs::create_dir(&inner).unwrap();
    std::fs::write(outer.path().join("secret.txt"), "s").unwrap();
    let guard = guard_for(&inner);

    assert!(matches!(
        guard.existing("../secret.txt"),
        Err(ToolsError::OutsideGrantedFolders)
    ));
    assert!(matches!(
        guard.creatable("../new.txt"),
        Err(ToolsError::OutsideGrantedFolders)
    ));
    let abs = outer.path().join("secret.txt");
    assert!(matches!(
        guard.existing(abs.to_str().unwrap()),
        Err(ToolsError::OutsideGrantedFolders)
    ));
}

#[test]
fn an_absolute_path_outside_every_root_is_refused() {
    let granted = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("x.txt"), "x").unwrap();
    let guard = guard_for(granted.path());
    assert!(matches!(
        guard.existing(other.path().join("x.txt").to_str().unwrap()),
        Err(ToolsError::OutsideGrantedFolders)
    ));
}

#[cfg(unix)]
#[test]
fn a_symlink_or_junction_pointing_outside_is_refused() {
    let granted = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "s").unwrap();
    let link = granted.path().join("link");
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    let guard = guard_for(granted.path());

    assert!(matches!(
        guard.existing("link/secret.txt"),
        Err(ToolsError::OutsideGrantedFolders)
    ));
    assert!(matches!(
        guard.creatable("link/new.txt"),
        Err(ToolsError::OutsideGrantedFolders)
    ));
}

#[cfg(windows)]
#[test]
fn a_symlink_or_junction_pointing_outside_is_refused() {
    let granted = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "s").unwrap();
    let link = granted.path().join("link");
    let made = std::process::Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            link.to_str().unwrap(),
            outside.path().to_str().unwrap(),
        ])
        .output();
    match made {
        Ok(out) if out.status.success() => {}
        _ => {
            eprintln!("skipping: could not create a directory junction");
            return;
        }
    }
    let guard = guard_for(granted.path());

    assert!(matches!(
        guard.existing("link/secret.txt"),
        Err(ToolsError::OutsideGrantedFolders)
    ));
    assert!(matches!(
        guard.creatable("link/new.txt"),
        Err(ToolsError::OutsideGrantedFolders)
    ));
}

#[test]
fn a_denied_folder_inside_a_grant_stays_denied() {
    let dir = tempfile::tempdir().unwrap();
    let secret = dir.path().join("secret");
    std::fs::create_dir(&secret).unwrap();
    std::fs::write(secret.join("key.txt"), "k").unwrap();
    std::fs::write(dir.path().join("ok.txt"), "o").unwrap();
    let guard = PathGuard::new(vec![dir.path().to_path_buf()], vec![secret]);

    assert!(guard.existing("ok.txt").is_ok());
    assert!(matches!(
        guard.existing("secret/key.txt"),
        Err(ToolsError::Denied)
    ));
    assert!(matches!(guard.existing("secret"), Err(ToolsError::Denied)));
    assert!(matches!(
        guard.creatable("secret/new.txt"),
        Err(ToolsError::Denied)
    ));
}

#[test]
fn a_denied_folder_that_is_also_a_grant_is_still_denied() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "a").unwrap();
    let guard = PathGuard::new(
        vec![dir.path().to_path_buf()],
        vec![dir.path().to_path_buf()],
    );
    assert!(matches!(guard.existing("a.txt"), Err(ToolsError::Denied)));
}

#[test]
fn creatable_refuses_an_existing_file_and_a_missing_parent() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("here.txt"), "x").unwrap();
    let guard = guard_for(dir.path());

    assert!(matches!(
        guard.creatable("here.txt"),
        Err(ToolsError::AlreadyExists)
    ));
    assert!(matches!(
        guard.creatable("missing_dir/new.txt"),
        Err(ToolsError::NotFound)
    ));
}

#[test]
fn creatable_returns_the_canonical_parent_joined_with_the_file_name() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let guard = guard_for(dir.path());
    let got = guard.creatable("sub/new.txt").unwrap();
    assert_eq!(got, canon(dir.path()).join("sub").join("new.txt"));
    assert!(!got.exists());
}

#[test]
fn narrowing_to_a_folder_outside_the_grant_is_refused() {
    let granted = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let guard = guard_for(granted.path());
    let err = guard.narrowed(&[other.path().to_path_buf()]).unwrap_err();
    assert!(matches!(err, ToolsError::OutsideGrantedFolders));
}

#[test]
fn narrowing_to_a_subfolder_restricts_the_guard_and_keeps_the_deny_list() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let secret = work.join("secret");
    std::fs::create_dir_all(&secret).unwrap();
    std::fs::write(work.join("in.txt"), "i").unwrap();
    std::fs::write(dir.path().join("out.txt"), "o").unwrap();
    std::fs::write(secret.join("k.txt"), "k").unwrap();
    let guard = PathGuard::new(vec![dir.path().to_path_buf()], vec![secret]);

    // Relative narrowing, then absolute narrowing.
    let narrow = guard.narrowed(&[PathBuf::from("work")]).unwrap();
    assert_eq!(narrow.roots(), &[canon(&work)][..]);
    let narrow_abs = guard.narrowed(std::slice::from_ref(&work)).unwrap();
    assert_eq!(narrow_abs.roots(), &[canon(&work)][..]);

    assert!(narrow.existing("in.txt").is_ok());
    assert!(matches!(
        narrow.existing("../out.txt"),
        Err(ToolsError::OutsideGrantedFolders)
    ));
    assert!(matches!(
        narrow.existing("secret/k.txt"),
        Err(ToolsError::Denied)
    ));
}

#[test]
fn a_grant_that_no_longer_exists_reports_grant_unavailable() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("granted");
    std::fs::create_dir(&root).unwrap();
    let guard = PathGuard::new(vec![root.clone()], vec![]);
    std::fs::remove_dir_all(&root).unwrap();

    assert!(matches!(
        guard.existing("a.txt"),
        Err(ToolsError::GrantUnavailable { .. })
    ));
    assert!(matches!(
        guard.creatable("a.txt"),
        Err(ToolsError::GrantUnavailable { .. })
    ));
    // Nothing was created in its place.
    assert!(!root.exists());
}

#[test]
fn the_unavailable_message_is_a_full_sentence_naming_the_folder() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("gone_folder");
    std::fs::create_dir(&root).unwrap();
    let guard = PathGuard::new(vec![root.clone()], vec![]);
    std::fs::remove_dir_all(&root).unwrap();
    let err = guard.existing("a.txt").unwrap_err();
    let text = err.to_string();
    assert!(text.contains("gone_folder"), "{text}");
    assert!(text.ends_with('.'), "{text}");
}

#[test]
fn reserved_names_and_odd_suffixes_are_denied_on_every_os() {
    let dir = tempfile::tempdir().unwrap();
    let guard = guard_for(dir.path());
    for p in [
        "CON",
        "nul.txt",
        "COM1",
        "sub/PRN",
        "trailing. ",
        "TRAILING ",
        "dots..",
    ] {
        assert!(
            matches!(guard.existing(p), Err(ToolsError::Denied)),
            "existing {p}"
        );
        assert!(
            matches!(guard.creatable(p), Err(ToolsError::Denied)),
            "creatable {p}"
        );
    }
}

#[test]
fn an_alternate_data_stream_is_denied_on_every_os() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("notes.txt"), "n").unwrap();
    let guard = guard_for(dir.path());
    assert!(matches!(
        guard.existing("notes.txt:secret"),
        Err(ToolsError::Denied)
    ));
    assert!(matches!(
        guard.creatable("notes.txt:secret"),
        Err(ToolsError::Denied)
    ));
}

#[test]
fn the_default_deny_list_covers_credential_folders() {
    let denied = default_denied();
    assert!(denied.len() > 1);
    let joined: Vec<String> = denied
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/").to_lowercase())
        .collect();
    for needle in [".ssh", ".aws", ".gnupg", ".kube"] {
        assert!(
            joined.iter().any(|p| p.ends_with(needle)),
            "default_denied is missing {needle}: {joined:?}"
        );
    }
}

#[cfg(windows)]
#[test]
fn windows_path_tricks_never_escape() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let guard = guard_for(dir.path());
    for p in [
        r"..\..\Windows\win.ini",
        r"sub/..\..\x",
        r"\\?\C:\Windows\win.ini",
        "notes.txt:secret",
        "CON",
        "nul.txt",
        "trailing. ",
        "TRAILING ",
    ] {
        assert!(
            guard.existing(p).or_else(|_| guard.creatable(p)).is_err(),
            "{p}"
        );
    }
}

#[cfg(windows)]
#[test]
fn a_grant_in_a_different_letter_case_resolves_inside_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "a").unwrap();
    let guard = guard_for(dir.path());
    let root = canon(dir.path());
    let swapped: String = dir
        .path()
        .to_string_lossy()
        .chars()
        .map(|c| {
            if c.is_lowercase() {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    let got = guard.existing(&format!(r"{swapped}\a.txt")).unwrap();
    assert!(got.starts_with(&root), "{got:?} not under {root:?}");
}

#[cfg(windows)]
#[test]
fn a_verbatim_prefix_pointing_inside_the_grant_resolves_inside() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "a").unwrap();
    let guard = guard_for(dir.path());
    let root = canon(dir.path());
    let verbatim = root.join("a.txt");
    let got = guard.existing(verbatim.to_str().unwrap()).unwrap();
    assert!(got.starts_with(&root));
}

proptest! {
    #[test]
    fn any_resolved_path_starts_with_a_root(
        segments in vec(
            prop_oneof![
                "[a-zA-Z0-9. _-]{0,12}",
                Just("..".to_string()),
            ],
            0..8,
        )
    ) {
        let dir = tempfile::tempdir().unwrap();
        let guard = guard_for(dir.path());
        let root = canon(dir.path());
        let path = segments.join("/");
        if let Ok(resolved) = guard.existing(&path) {
            prop_assert!(resolved.starts_with(&root), "{resolved:?}");
        }
        if let Ok(resolved) = guard.creatable(&path) {
            prop_assert!(resolved.starts_with(&root), "{resolved:?}");
        }
    }
}
