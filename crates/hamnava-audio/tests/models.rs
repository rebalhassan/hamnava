use hamnava_audio::{
    models::{valid_resume, verify_artifact, Artifact},
    AudioError,
};

fn artifact() -> Artifact {
    Artifact {
        filename: "test.bin".into(),
        url: "https://example.invalid/pinned".into(),
        revision: "fixture".into(),
        bytes: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
    }
}

#[test]
fn status_never_claims_corrupt_artifacts_are_installed() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("models");
    let store = hamnava_audio::models::ModelStore::new(
        root.clone(),
        hamnava_net::NetClient::shared().unwrap(),
    )
    .unwrap();
    std::fs::write(root.join("ggml-base.en-q5_1.bin"), b"corrupt").unwrap();
    std::fs::write(root.join("silero_vad.onnx"), b"corrupt").unwrap();
    let status = store.status(hamnava_audio::ModelId::BaseEnQ5);
    assert!(!status.installed);
    assert!(status.error.is_some());
}

#[test]
fn corruption_never_installs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.bin");
    std::fs::write(&path, b"abd").unwrap();
    assert!(matches!(
        verify_artifact(&path, &artifact()),
        Err(AudioError::Integrity)
    ));
    assert!(!path.exists());
}

#[test]
fn verified_complete_artifact_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.bin");
    std::fs::write(&path, b"abc").unwrap();
    verify_artifact(&path, &artifact()).unwrap();
    assert!(path.exists());
}

#[test]
fn resume_validates_range_and_etag() {
    assert!(valid_resume(
        206,
        Some("bytes 1-2/3"),
        Some("\"v1\""),
        Some("\"v1\""),
        1,
        3
    ));
    assert!(!valid_resume(
        206,
        Some("bytes 0-2/3"),
        Some("\"v1\""),
        Some("\"v1\""),
        1,
        3
    ));
    assert!(!valid_resume(
        206,
        Some("bytes 1-2/3"),
        Some("\"v2\""),
        Some("\"v1\""),
        1,
        3
    ));
    assert!(!valid_resume(
        200,
        None,
        Some("\"v1\""),
        Some("\"v1\""),
        1,
        3
    ));
    assert!(!valid_resume(206, Some("bytes 1-2/3"), None, None, 1, 3));
}
