//! The client side (the `22nd-notify` bridge): send one [`Hello`], and when
//! it waits, read the island's [`Ack`] (how long it waits) and then one
//! [`Reply`].
//!
//! It trusts only a listener run by the same user: on Unix the socket and
//! its folder must be ours (owner uid, folder not reachable by others); on
//! Windows the pipe's server process must run as our SID, opened at
//! identification level only. Anything else counts as "no island".

use std::io::{self, BufReader, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use dyn_core::agent::Decision;

use crate::{read_line, to_line, Ack, Endpoint, Hello, Reply};

/// Extra seconds the client waits past the island's own wait (the island
/// sends "no decision" at its deadline; this covers the hop).
pub const WAIT_MARGIN: u64 = 5;

/// Send `hello`. When it waits, return the app's decision, or `None` when the
/// app closed without one or the wait ran out. The wait is the island's
/// ([`Ack`]) plus [`WAIT_MARGIN`], never more than `cap`. An error means no
/// trusted listener (not running, turned off, or not ours).
pub fn post(endpoint: &Endpoint, hello: &Hello, cap: Duration) -> io::Result<Option<Decision>> {
    let (mut writer, reader, closer) = connect(endpoint)?;
    writer.write_all(to_line(hello).as_bytes())?;
    writer.flush()?;
    if !hello.wait {
        return Ok(None);
    }
    // Read on a thread so the wait has a hard limit on every platform.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut r = BufReader::new(reader);
        loop {
            let line = read_line(&mut r);
            let end = !matches!(line, Ok(Some(_)));
            if tx.send(line).is_err() || end {
                break;
            }
        }
    });
    let start = Instant::now();
    let mut deadline = start + cap;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(Ok(Some(line))) => {
                if let Ok(ack) = serde_json::from_str::<Ack>(&line) {
                    deadline = (Instant::now() + Duration::from_secs(ack.wait.saturating_add(WAIT_MARGIN))).min(start + cap);
                    continue;
                }
                return Ok(serde_json::from_str::<Reply>(&line).ok().map(|r| r.decision));
            }
            Ok(_) => return Ok(None),
            Err(_) => {
                // Hang up so the app sees the request withdrawn.
                closer();
                return Ok(None);
            }
        }
    }
}

type Conn = (Box<dyn Write + Send>, Box<dyn io::Read + Send>, Box<dyn FnOnce() + Send>);

/// The socket and its folder belong to this user and nobody else can reach
/// them (Unix): a socket planted by someone else is not the island.
#[cfg(unix)]
pub fn trusted_socket(path: &std::path::Path) -> io::Result<()> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    // SAFETY: no arguments, cannot fail.
    let me = unsafe { libc::geteuid() };
    let refuse = |why: &str| Err(io::Error::new(io::ErrorKind::PermissionDenied, why.to_string()));
    let sock = std::fs::symlink_metadata(path)?;
    if !sock.file_type().is_socket() || sock.uid() != me {
        return refuse("the endpoint is not our socket");
    }
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    let d = std::fs::symlink_metadata(dir)?;
    if !d.is_dir() || d.uid() != me || d.mode() & 0o077 != 0 {
        return refuse("the endpoint's folder is not private to us");
    }
    Ok(())
}

#[cfg(unix)]
fn connect(endpoint: &Endpoint) -> io::Result<Conn> {
    use std::os::unix::net::UnixStream;
    trusted_socket(&endpoint.0)?;
    let s = UnixStream::connect(&endpoint.0)?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    let (r, c) = (s.try_clone()?, s.try_clone()?);
    Ok((Box::new(s), Box::new(r), Box::new(move || {
        let _ = c.shutdown(std::net::Shutdown::Both);
    })))
}

#[cfg(windows)]
fn connect(endpoint: &Endpoint) -> io::Result<Conn> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    // SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION: the server may learn who
    // we are but can never act as us.
    const SECURITY_IDENTIFICATION: u32 = 1 << 16;
    // ERROR_PIPE_BUSY (231): every instance is taken for a moment; retry briefly.
    let mut tries = 0;
    let f = loop {
        match std::fs::OpenOptions::new().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(&endpoint.0) {
            Ok(f) => break f,
            Err(e) if e.raw_os_error() == Some(231) && tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(e),
        }
    };
    // Only a server running as this user is the island (no squatted pipe).
    let handle = windows::Win32::Foundation::HANDLE(f.as_raw_handle() as _);
    if !crate::winsec::pipe_server_is_current_user(handle) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the pipe's server is not this user"));
    }
    let r = f.try_clone()?;
    // A blocked read cannot be cut short here; the bridge exits after the wait anyway.
    Ok((Box::new(f), Box::new(r), Box::new(|| {})))
}

#[cfg(not(any(unix, windows)))]
fn connect(_: &Endpoint) -> io::Result<Conn> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "no local IPC on this platform"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use dyn_core::agent::AgentMsg;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn no_listener_is_an_error() {
        let ep = Endpoint(std::env::temp_dir().join(format!("dyn-ipc-none-{}.sock", std::process::id())));
        let h = Hello { v: crate::VERSION, wait: true, command: None, schedule: None, msg: AgentMsg::default() };
        assert!(post(&ep, &h, Duration::from_millis(100)).is_err());
    }

    #[test]
    fn a_socket_in_a_shared_folder_or_not_a_socket_is_not_trusted() {
        let dir = std::env::temp_dir().join(format!("dyn-ipc-trust-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.sock");
        let _l = std::os::unix::net::UnixListener::bind(&path).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(trusted_socket(&path).unwrap_err().kind(), io::ErrorKind::PermissionDenied, "folder others can reach");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(trusted_socket(&path).is_ok());
        let file = dir.join("plain");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(trusted_socket(&file).unwrap_err().kind(), io::ErrorKind::PermissionDenied, "not a socket");
        // A symlink to our socket is not the socket.
        let link = dir.join("link.sock");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(trusted_socket(&link).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
