//! Narrow Windows identity/security boundary. No identity values are logged.
// Windows identity and ACL APIs require raw pointers; all FFI stays in this module.
#![allow(unsafe_code)]
use std::{io, mem, os::windows::io::AsRawHandle, ptr};

use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree, HANDLE},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        GetTokenInformation, TokenSessionId, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY,
        TOKEN_USER,
    },
    System::{
        Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId},
        Threading::{
            GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: owned successful OpenProcess/OpenProcessToken handle; closed once.
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct LocalAllocation(*mut std::ffi::c_void);
impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // SAFETY: pointer returned by a Windows local-allocation API, owned exactly once.
        unsafe {
            LocalFree(self.0);
        }
    }
}

#[derive(PartialEq, Eq)]
pub struct Identity {
    sid: String,
    session: u32,
}

fn process_identity(process: HANDLE) -> io::Result<Identity> {
    let mut token = ptr::null_mut();
    // SAFETY: process is live for this call; token points to a writable HANDLE.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, ptr::from_mut(&mut token)) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = Handle(token);
    let mut needed = 0;
    // SAFETY: null buffer/zero size is the documented size query, needed is writable.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            ptr::null_mut(),
            0,
            ptr::from_mut(&mut needed),
        );
    }
    if needed < u32::try_from(mem::size_of::<TOKEN_USER>()).unwrap_or(u32::MAX) || needed > 65536 {
        return Err(io::Error::other("invalid token metadata size"));
    }
    // usize storage gives TOKEN_USER its required pointer alignment.
    let words = usize::try_from(needed)
        .map_err(|_| io::Error::other("invalid token size"))?
        .div_ceil(mem::size_of::<usize>());
    let mut buffer = vec![0usize; words];
    // SAFETY: aligned storage has at least needed bytes and stays live until the SID is copied.
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            ptr::from_mut(&mut needed),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful TokenUser query populated an aligned TOKEN_USER in buffer.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut text = ptr::null_mut();
    // SAFETY: User.Sid points into the live token buffer; text is a writable output pointer.
    if unsafe { ConvertSidToStringSidW(user.User.Sid, ptr::from_mut(&mut text)) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let allocation = LocalAllocation(text.cast());
    let mut length = 0usize;
    // SAFETY: successful API returned a NUL-terminated SID string; SID strings are bounded.
    while length < 256 && unsafe { *text.add(length) } != 0 {
        length += 1;
    }
    if length == 256 {
        return Err(io::Error::other("invalid SID encoding"));
    }
    // SAFETY: the preceding scan established length readable UTF-16 units in this allocation.
    let sid = String::from_utf16(unsafe { std::slice::from_raw_parts(text, length) })
        .map_err(|_| io::Error::other("invalid SID encoding"))?;
    drop(allocation);
    let mut session = 0u32;
    // SAFETY: session is aligned writable u32 storage of the required TokenSessionId size.
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenSessionId,
            ptr::from_mut(&mut session).cast(),
            4,
            ptr::from_mut(&mut needed),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(Identity { sid, session })
}

pub fn current() -> io::Result<Identity> {
    // SAFETY: GetCurrentProcess returns a borrowed pseudo-handle, never closed by this code.
    process_identity(unsafe { GetCurrentProcess() })
}

impl Identity {
    pub(crate) fn endpoint(&self) -> String {
        format!(r"\\.\pipe\hamnava-{}-{}", self.sid, self.session)
    }
}

/// Creates a pipe instance. `first` claims ownership and fails when any instance exists;
/// otherwise the owner adds the one its next client will use.
pub fn create(
    path: &std::path::Path,
    identity: &Identity,
    first: bool,
) -> io::Result<NamedPipeServer> {
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;SY)(A;;GA;;;{})", identity.sid)
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut descriptor = ptr::null_mut();
    // SAFETY: sddl is NUL-terminated; descriptor is a writable output pointer.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            ptr::from_mut(&mut descriptor),
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let allocation = LocalAllocation(descriptor);
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: u32::try_from(mem::size_of::<SECURITY_ATTRIBUTES>())
            .map_err(|_| io::Error::other("invalid security attributes size"))?,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    // SAFETY: attributes and its valid descriptor remain live throughout CreateNamedPipe;
    // Windows copies the descriptor and the returned server owns the resulting handle.
    let result = unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .max_instances(2)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(path, ptr::from_mut(&mut attributes).cast())
    };
    drop(allocation);
    result
}

pub fn verify_peer(pipe: &impl AsRawHandle, server: bool, expected: &Identity) -> io::Result<()> {
    let mut pid = 0;
    // SAFETY: pipe owns a connected live handle; pid is writable output storage.
    let found = unsafe {
        if server {
            GetNamedPipeClientProcessId(pipe.as_raw_handle(), ptr::from_mut(&mut pid))
        } else {
            GetNamedPipeServerProcessId(pipe.as_raw_handle(), ptr::from_mut(&mut pid))
        }
    };
    if found == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: OpenProcess validates pid; only metadata-query rights are requested.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    let process = Handle(process);
    if process_identity(process.0)? != *expected {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "IPC peer identity mismatch",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn mismatched_session_is_rejected_on_both_ends() {
        let owner = current().unwrap();
        let path = std::path::PathBuf::from(format!(
            "{}-auth-test-{}",
            owner.endpoint(),
            std::process::id()
        ));
        let server = create(&path, &owner, true).unwrap();
        let client = tokio::net::windows::named_pipe::ClientOptions::new()
            .open(&path)
            .unwrap();
        server.connect().await.unwrap();
        assert!(verify_peer(&server, true, &owner).is_ok());
        assert!(verify_peer(&client, false, &owner).is_ok());
        let wrong = Identity {
            sid: owner.sid.clone(),
            session: owner.session.saturating_add(1),
        };
        assert_eq!(
            verify_peer(&server, true, &wrong).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            verify_peer(&client, false, &wrong).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
