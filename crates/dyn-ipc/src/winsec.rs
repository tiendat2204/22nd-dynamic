//! Windows identity checks: the current user's SID (the pipe's name and
//! DACL) and whether a pipe's server runs as that user (the bridge trusts
//! nothing else: a pipe squatted by another account is "no island").

use std::io;

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};

/// The user SID of a process token, as text (`S-1-5-21-…`).
fn token_sid(process: HANDLE) -> io::Result<String> {
    // SAFETY: plain Win32 calls with owned out-buffers; the token is closed below.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).map_err(io::Error::other)?;
        let mut len = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
        let mut buf = vec![0u8; len as usize];
        let r = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), len, &mut len);
        let _ = CloseHandle(token);
        r.map_err(io::Error::other)?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut s).map_err(io::Error::other)?;
        let out = s.to_string().map_err(io::Error::other);
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        out
    }
}

/// The current user's SID as text.
pub fn current_user_sid() -> io::Result<String> {
    // SAFETY: the pseudo-handle needs no closing.
    token_sid(unsafe { GetCurrentProcess() })
}

/// The process serving the pipe `pipe` (a client handle) runs as the current user.
pub fn pipe_server_is_current_user(pipe: HANDLE) -> bool {
    let Ok(me) = current_user_sid() else { return false };
    // SAFETY: a valid pipe handle; the process handle is closed below.
    unsafe {
        let mut pid = 0u32;
        if GetNamedPipeServerProcessId(pipe, &mut pid).is_err() || pid == 0 {
            return false;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let sid = token_sid(process);
        let _ = CloseHandle(process);
        sid.is_ok_and(|s| s == me)
    }
}
