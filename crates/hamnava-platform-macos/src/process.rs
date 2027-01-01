//! What macOS tells about any process, whether it is an app or not.
use std::ffi::{c_int, c_void, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// `PROC_PIDTBSDINFO` of `sys/proc_info.h`.
const BSD_INFO: c_int = 3;
/// `PROC_PIDPATHINFO_MAXSIZE`, the largest that `proc_pidpath` accepts.
const MOST_PATH: usize = 4096;

/// `struct proc_bsdinfo` of `sys/proc_info.h`. Only the start time is used.
#[repr(C)]
#[derive(Default)]
struct BsdInfo {
    flags_to_svgid: [u32; 11],
    reserved: u32,
    names: [[u8; 16]; 3],
    files_to_foreground: [u32; 5],
    nice: i32,
    start_seconds: u64,
    start_microseconds: u64,
}

const _: () = assert!(size_of::<BsdInfo>() == 136);

// Both are public functions of `libproc.h`, in the library that every program
// on macOS is linked to.
extern "C" {
    fn proc_pidpath(pid: c_int, buffer: *mut c_void, size: u32) -> c_int;
    fn proc_pidinfo(pid: c_int, flavor: c_int, arg: u64, buffer: *mut c_void, size: c_int)
        -> c_int;
}

/// The file name of the process's program.
pub fn program(pid: i32) -> Option<String> {
    let mut path = vec![0_u8; MOST_PATH];
    let size = u32::try_from(path.len()).ok()?;
    // SAFETY: the buffer lives for the whole call and has `size` bytes, and macOS
    // writes at most that many.
    let length = unsafe { proc_pidpath(pid, path.as_mut_ptr().cast(), size) };
    let length = usize::try_from(length).ok().filter(|length| *length > 0)?;
    let name = Path::new(OsStr::from_bytes(path.get(..length)?)).file_name()?;
    Some(name.to_string_lossy().into_owned())
}

/// When the process started, in microseconds, because process ids are used again.
/// `None` when it has ended, and for processes of another user.
pub fn started(pid: i32) -> Option<u64> {
    let mut info = BsdInfo::default();
    let size = c_int::try_from(size_of::<BsdInfo>()).ok()?;
    // SAFETY: `info` lives for the whole call, has the layout of this flavor and
    // `size` bytes, and any bits are valid in it.
    let written = unsafe { proc_pidinfo(pid, BSD_INFO, 0, (&raw mut info).cast(), size) };
    (written == size).then(|| {
        info.start_seconds
            .saturating_mul(1_000_000)
            .saturating_add(info.start_microseconds)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_has_a_name_and_a_start() {
        let own = i32::try_from(std::process::id()).unwrap();
        let file = std::env::current_exe().unwrap();
        let name = file.file_name().unwrap().to_string_lossy();
        assert_eq!(program(own).as_deref(), Some(&*name));
        let now = std::time::SystemTime::now();
        let now = now.duration_since(std::time::UNIX_EPOCH).unwrap();
        let age = now.as_secs().abs_diff(started(own).unwrap() / 1_000_000);
        assert!(age < 24 * 3600, "{age} s");
        // Of another user, as the programs of the password prompts are.
        assert_eq!(program(1).as_deref(), Some("launchd"));
        assert!(program(i32::MAX).is_none() && started(i32::MAX).is_none());
    }
}
