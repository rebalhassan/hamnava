//! Private Node.js distribution used only by curated MCP installs.
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

const VERSION: &str = "22.23.4";
const MAX_DOWNLOAD: usize = 100 * 1024 * 1024;

pub(super) struct Runtime {
    pub node: PathBuf,
    pub npm: PathBuf,
}

impl Runtime {
    fn at(root: &Path) -> Self {
        if cfg!(windows) {
            Self {
                node: root.join("node.exe"),
                npm: root.join("node_modules/npm/bin/npm-cli.js"),
            }
        } else {
            Self {
                node: root.join("bin/node"),
                npm: root.join("lib/node_modules/npm/bin/npm-cli.js"),
            }
        }
    }

    fn ready(&self) -> bool {
        self.node.is_file() && self.npm.is_file()
    }
}

fn distribution(os: &str, arch: &str) -> anyhow::Result<(&'static str, &'static str)> {
    match (os, arch) {
        ("linux", "x86_64") => Ok((
            "linux-x64.tar.gz",
            "b8492284c76a54baf58d61668dd0e41ee0fc98adabf9503d30f05d08f55b4406",
        )),
        ("linux", "aarch64") => Ok((
            "linux-arm64.tar.gz",
            "f7a1e486dbc8b286847815b477d4fb5e9fb963ed4489c3e1588853d685f589f9",
        )),
        ("macos", "x86_64") => Ok((
            "darwin-x64.tar.gz",
            "efcc2b0db6f94bf53eddb038fe2b370277a042bd29e4f19b8f8e23598795b819",
        )),
        ("macos", "aarch64") => Ok((
            "darwin-arm64.tar.gz",
            "c9e1dbc748b33ed2d14f42445191ecaf14c56259c7a9a26d0042c49ec2b66428",
        )),
        ("windows", "x86_64") => Ok((
            "win-x64.zip",
            "cbc74b5e0982c9dbb41525fd8fb5dcd32fbee237863f7829072f4639a1ce5f20",
        )),
        ("windows", "aarch64") => Ok((
            "win-arm64.zip",
            "a8b8cd79cbbb3062435f449591d98dd63730bbbf30ce2d7cc3a6376c236cb111",
        )),
        _ => anyhow::bail!("unsupported Node.js platform"),
    }
}

fn verify(bytes: &[u8], checksum: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(bytes)) == checksum,
        "Node.js checksum mismatch"
    );
    Ok(())
}

fn unpack(bytes: &[u8], zip: bool, destination: &Path) -> anyhow::Result<()> {
    use anyhow::Context;
    if zip {
        zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .context("read Node.js zip")?
            .extract(destination)
            .context("extract Node.js zip")?;
    } else {
        tar::Archive::new(flate2::read::GzDecoder::new(bytes))
            .unpack(destination)
            .context("extract Node.js tarball")?;
    }
    Ok(())
}

/// Ensures the pinned runtime exists; callers serialize installation with the preset lock.
pub(super) async fn ensure(parent: PathBuf) -> anyhow::Result<Runtime> {
    use anyhow::Context;
    let (suffix, checksum) = distribution(std::env::consts::OS, std::env::consts::ARCH)?;
    let root = parent.join(format!("node-v{VERSION}"));
    let runtime = Runtime::at(&root);
    if runtime.ready() {
        return Ok(runtime);
    }
    let filename = format!("node-v{VERSION}-{suffix}");
    let mut response = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .context("build Node.js download client")?
        .get(format!("https://nodejs.org/dist/v{VERSION}/{filename}"))
        .send()
        .await
        .context("download Node.js")?
        .error_for_status()
        .context("Node.js download status")?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.context("read Node.js download")? {
        anyhow::ensure!(
            bytes.len().saturating_add(chunk.len()) <= MAX_DOWNLOAD,
            "Node.js archive too large"
        );
        bytes.extend_from_slice(&chunk);
    }
    verify(&bytes, checksum)?;
    tokio::task::spawn_blocking(move || -> anyhow::Result<Runtime> {
        std::fs::create_dir_all(&parent).context("create Node.js cache")?;
        let staging = tempfile::tempdir_in(&parent).context("stage Node.js")?;
        unpack(&bytes, cfg!(windows), staging.path())?;
        let extracted = staging.path().join(
            filename
                .trim_end_matches(".tar.gz")
                .trim_end_matches(".zip"),
        );
        anyhow::ensure!(
            Runtime::at(&extracted).ready(),
            "incomplete Node.js archive"
        );
        if root.exists() {
            std::fs::remove_dir_all(&root).context("remove incomplete Node.js cache")?;
        }
        std::fs::rename(extracted, &root).context("publish Node.js cache")?;
        Ok(Runtime::at(&root))
    })
    .await
    .context("Node.js extraction task")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_modified_downloads() {
        assert!(verify(
            b"abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        )
        .is_ok());
        assert!(verify(
            b"abd",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        )
        .is_err());
    }

    #[test]
    fn rejects_unsupported_platforms() {
        assert!(distribution("linux", "riscv64").is_err());
        for os in ["linux", "macos", "windows"] {
            for arch in ["x86_64", "aarch64"] {
                assert!(distribution(os, arch).is_ok());
            }
        }
    }

    #[tokio::test]
    async fn reuses_complete_cache_without_network() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join(format!("node-v{VERSION}"));
        let runtime = Runtime::at(&root);
        assert!(!runtime.ready());
        std::fs::create_dir_all(runtime.node.parent().unwrap()).unwrap();
        std::fs::write(&runtime.node, b"node").unwrap();
        assert!(!runtime.ready());
        std::fs::create_dir_all(runtime.npm.parent().unwrap()).unwrap();
        std::fs::write(&runtime.npm, b"npm").unwrap();
        let cached = ensure(parent.path().to_owned()).await.unwrap();
        assert_eq!(cached.node, runtime.node);
        assert_eq!(cached.npm, runtime.npm);
    }

    #[tokio::test]
    #[ignore = "downloads the real pinned Node.js distribution"]
    async fn downloads_and_runs_without_system_node() {
        let parent = tempfile::tempdir().unwrap();
        let runtime = ensure(parent.path().to_owned()).await.unwrap();
        let output = tokio::process::Command::new(&runtime.node)
            .arg(&runtime.npm)
            .arg("--version")
            .env("PATH", "")
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_ne!(output.stdout.len(), 0);
    }

    #[test]
    fn extracts_windows_zip() {
        let destination = tempfile::tempdir().unwrap();
        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        archive
            .start_file("node/node.exe", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut archive, b"node").unwrap();
        let bytes = archive.finish().unwrap().into_inner();
        unpack(&bytes, true, destination.path()).unwrap();
        assert_eq!(
            std::fs::read(destination.path().join("node/node.exe")).unwrap(),
            b"node"
        );
    }

    #[test]
    fn extracts_runtime_with_executable_permissions() {
        let destination = tempfile::tempdir().unwrap();
        let mut archive = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(4);
        header.set_mode(0o755);
        header.set_cksum();
        archive
            .append_data(&mut header, "node/bin/node", &b"node"[..])
            .unwrap();
        let tar = archive.into_inner().unwrap();
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut gzip, &tar).unwrap();
        unpack(&gzip.finish().unwrap(), false, destination.path()).unwrap();
        let node = destination.path().join("node/bin/node");
        assert_eq!(std::fs::read(&node).unwrap(), b"node");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_ne!(
                std::fs::metadata(node).unwrap().permissions().mode() & 0o111,
                0
            );
        }
    }
}
