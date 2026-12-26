use std::{fs, io, path::Path};

/// The profile directory (`target/debug`) for a build script's `OUT_DIR`:
/// the parent of its `build` directory. Older Cargo nests `OUT_DIR` as
/// `build/<crate>-<hash>/out`, Cargo 1.100 as `build/<crate>/<hash>/out`,
/// so a fixed number of levels up lands in the wrong place.
pub(crate) fn profile_dir(out_dir: &Path) -> Option<&Path> {
    out_dir
        .ancestors()
        .skip(1)
        .find(|dir| dir.file_name().is_some_and(|name| name == "build"))
        .and_then(Path::parent)
}

/// Synchronizes selected ORT DLLs, watches destinations, and returns their count.
///
/// # Errors
/// Returns filesystem errors rather than silently retaining a stale runtime.
pub(crate) fn synchronize(library_root: &Path, profile: &Path) -> io::Result<usize> {
    if !library_root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "ORT_LIB_LOCATION is not a directory",
        ));
    }
    let mut libraries = Vec::new();
    for source in [
        library_root.to_path_buf(),
        library_root.join("lib"),
        library_root.join("Release"),
        library_root.join("Debug"),
    ] {
        if !source.is_dir() {
            continue;
        }
        for entry in fs::read_dir(source)? {
            let path = entry?.path();
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_ascii_lowercase());
            if path.is_file()
                && name
                    .is_some_and(|name| name.starts_with("onnxruntime") && name.ends_with(".dll"))
            {
                libraries.push(path);
            }
        }
        if !libraries.is_empty() {
            break;
        }
    }
    let mut destinations = 0;
    for library in libraries {
        let name = library.file_name().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "ORT DLL has no filename")
        })?;
        let selected = fs::read(&library)?;
        for directory in [
            profile.to_path_buf(),
            profile.join("deps"),
            profile.join("examples"),
        ] {
            fs::create_dir_all(&directory)?;
            let destination = directory.join(name);
            let differs = match fs::read(&destination) {
                Ok(existing) => existing != selected,
                Err(error) if error.kind() == io::ErrorKind::NotFound => true,
                Err(error) => return Err(error),
            };
            if differs {
                fs::copy(&library, &destination)?;
            }
            // Cargo protocol output belongs to this build helper, not application logging.
            println!("cargo:rerun-if-changed={}", destination.display());
            destinations += 1;
        }
    }
    Ok(destinations)
}
