//! The app's listener: accepts local clients, reads one [`Hello`] each,
//! hands the message to the app (with a [`Responder`] when the client waits)
//! and writes the answer back.
//!
//! Limits: [`MAX_CLIENTS`] connections at once, [`MAX_PER_SEC`] messages a
//! second (the rest are dropped), [`crate::MAX_LINE`] bytes a line, the first
//! line within [`HELLO_TIMEOUT`] (Unix).

use std::io::{self, BufReader, Write};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dyn_core::agent::{AgentEvent, AgentMsg, Decision, Phase, Responder};

use crate::{parse_hello, read_line, to_line, Endpoint, Reply};

/// Connections handled at once; more are closed at once.
pub const MAX_CLIENTS: usize = 32;
/// Messages accepted per second; more are dropped.
pub const MAX_PER_SEC: u32 = 60;
/// A client must send its line within this time.
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(5);

/// Receives every accepted message (on a listener thread: hop to the main thread).
pub type Handler = Arc<dyn Fn(AgentEvent) + Send + Sync + 'static>;

/// Shared per-listener state.
struct Shared {
    handler: Handler,
    clients: AtomicUsize,
    asks: AtomicU64,
    rate: Mutex<(Instant, u32)>,
}

impl Shared {
    fn new(handler: Handler) -> Arc<Shared> {
        Arc::new(Shared { handler, clients: AtomicUsize::new(0), asks: AtomicU64::new(0), rate: Mutex::new((Instant::now(), 0)) })
    }

    /// Count a message against the per-second budget.
    fn admit(&self) -> bool {
        let Ok(mut r) = self.rate.lock() else { return false };
        let now = Instant::now();
        if now.duration_since(r.0) >= Duration::from_secs(1) {
            *r = (now, 0);
        }
        r.1 += 1;
        r.1 <= MAX_PER_SEC
    }

    /// Take a client slot (released by the guard).
    fn enter(self: &Arc<Self>) -> Option<ClientGuard> {
        let n = self.clients.fetch_add(1, Ordering::SeqCst);
        if n >= MAX_CLIENTS {
            self.clients.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(ClientGuard(self.clone()))
    }
}

struct ClientGuard(Arc<Shared>);

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.0.clients.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Serve one client: read its line, deliver it, answer when asked.
/// `writer` answers; `watch`, when given, blocks until the client hangs up
/// (Unix only: a request withdrawn before an answer).
fn serve<R: io::Read, W: Write + Send + 'static>(shared: &Shared, reader: R, writer: W, watch: Option<Box<dyn FnOnce() + Send>>) {
    let mut reader = BufReader::new(reader);
    let Ok(Some(line)) = read_line(&mut reader) else { return };
    let Some(hello) = parse_hello(&line) else { return };
    if !shared.admit() {
        return;
    }
    let mut msg = hello.msg;
    if msg.phase == Phase::Withdrawn {
        return; // only the listener says that
    }
    if !(hello.wait && msg.phase == Phase::Ask) {
        (shared.handler)(AgentEvent { msg, reply: None });
        return;
    }
    msg.ask_id = shared.asks.fetch_add(1, Ordering::SeqCst) + 1;
    let writer = Mutex::new(Some(writer));
    let reply = Responder::new(move |d: Decision| {
        if let Some(mut w) = writer.lock().ok().and_then(|mut g| g.take()) {
            if d != Decision::Pass {
                let _ = w.write_all(to_line(&Reply { decision: d }).as_bytes());
            }
            let _ = w.flush();
        }
    });
    let withdrawn = AgentMsg { phase: Phase::Withdrawn, ..msg.clone() };
    (shared.handler)(AgentEvent { msg, reply: Some(reply.clone()) });
    if let Some(watch) = watch {
        watch();
        // Hung up before an answer: the request is gone.
        if reply.respond(Decision::Pass) {
            (shared.handler)(AgentEvent { msg: withdrawn, reply: None });
        }
    }
}

/// A running listener. Dropping it does not stop the accept thread (the app
/// keeps one for its lifetime); on Unix it removes the socket file.
pub struct Listener {
    pub endpoint: Endpoint,
}

#[cfg(unix)]
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.endpoint.0);
    }
}

// ---------------------------------------------------------------- unix

#[cfg(unix)]
pub fn listen(endpoint: Endpoint, handler: Handler) -> io::Result<Listener> {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};

    let path = endpoint.0.clone();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        // Only the user may reach the socket at all (no window between bind and chmod).
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if !meta.file_type().is_socket() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "endpoint exists and is not a socket"));
        }
        if UnixStream::connect(&path).is_ok() {
            return Err(io::Error::new(io::ErrorKind::AddrInUse, "another listener is running"));
        }
        std::fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let shared = Shared::new(handler);
    std::thread::Builder::new().name("dyn-ipc-accept".into()).spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            if !same_user(&stream) {
                continue;
            }
            let Some(guard) = shared.enter() else { continue };
            let shared = shared.clone();
            let _ = std::thread::Builder::new().name("dyn-ipc-client".into()).spawn(move || {
                let _guard = guard;
                let _ = stream.set_read_timeout(Some(HELLO_TIMEOUT));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let (Ok(reader), Ok(writer), Ok(watch)) = (stream.try_clone(), stream.try_clone(), stream.try_clone()) else { return };
                let watch: Box<dyn FnOnce() + Send> = Box::new(move || {
                    // Block until the client hangs up (it never sends more).
                    let _ = watch.set_read_timeout(None);
                    let mut buf = [0u8; 256];
                    loop {
                        match io::Read::read(&mut &watch, &mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {}
                        }
                    }
                });
                serve(&shared, reader, ShutdownOnDrop(writer), Some(watch));
            });
        }
    })?;
    Ok(Listener { endpoint })
}

/// Closes the write half once the answer is written, so the client sees the end.
#[cfg(unix)]
struct ShutdownOnDrop(std::os::unix::net::UnixStream);

#[cfg(unix)]
impl Write for ShutdownOnDrop {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(unix)]
impl Drop for ShutdownOnDrop {
    fn drop(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Write);
    }
}

/// The peer runs as this process's user.
#[cfg(unix)]
fn same_user(s: &std::os::unix::net::UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: a valid connected socket fd and two out-params.
    let ok = unsafe { libc::getpeereid(s.as_raw_fd(), &mut uid, &mut gid) } == 0;
    // SAFETY: no arguments, cannot fail.
    ok && uid == unsafe { libc::geteuid() }
}

// ---------------------------------------------------------------- windows

#[cfg(windows)]
pub fn listen(endpoint: Endpoint, handler: Handler) -> io::Result<Listener> {
    use std::os::windows::io::FromRawHandle;

    let name = endpoint.0.clone();
    // The first instance must be ours (FILE_FLAG_FIRST_PIPE_INSTANCE): fails if the name is taken.
    let first = pipe::create(&name, true)?;
    let shared = Shared::new(handler);
    std::thread::Builder::new().name("dyn-ipc-accept".into()).spawn(move || {
        let mut next = Some(first);
        loop {
            let h = match next.take() {
                Some(h) => h,
                None => match pipe::create(&name, false) {
                    Ok(h) => h,
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(500));
                        continue;
                    }
                },
            };
            if !pipe::accept(h) {
                pipe::close(h);
                continue;
            }
            let Some(guard) = shared.enter() else {
                pipe::close(h);
                continue;
            };
            // SAFETY: `h` is a connected pipe handle we own; the File closes it.
            let file = unsafe { std::fs::File::from_raw_handle(h as _) };
            let shared = shared.clone();
            let _ = std::thread::Builder::new().name("dyn-ipc-client".into()).spawn(move || {
                let _guard = guard;
                let Ok(writer) = file.try_clone() else { return };
                // No hang-up watch: a blocking read on a synchronous pipe would
                // hold back the answer's write on the same file object.
                serve(&shared, file, writer, None);
            });
        }
    })?;
    Ok(Listener { endpoint })
}

#[cfg(windows)]
mod pipe {
    use std::io;
    use std::path::Path;

    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    const BUF: u32 = crate::MAX_LINE as u32;

    /// The current user's SID as text (`S-1-5-21-…`).
    fn user_sid() -> io::Result<String> {
        // SAFETY: plain Win32 calls with owned out-buffers; handles closed below.
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(io::Error::other)?;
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

    /// A new pipe instance: full access for the current user only (protected
    /// DACL), local clients only.
    /// Handles cross threads as plain integers (`HANDLE` is not `Send`).
    pub type Raw = isize;

    pub fn create(name: &Path, first: bool) -> io::Result<Raw> {
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{})", user_sid()?));
        // SAFETY: the descriptor is freed after the pipe is created; the name outlives the call.
        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut sd, None)
                .map_err(io::Error::other)?;
            let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
            let wide = HSTRING::from(name.as_os_str());
            let mut open = PIPE_ACCESS_DUPLEX;
            if first {
                open |= FILE_FLAG_FIRST_PIPE_INSTANCE;
            }
            let h = CreateNamedPipeW(
                PCWSTR(wide.as_ptr()),
                open,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                BUF,
                BUF,
                0,
                Some(&sa),
            );
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            if h.is_invalid() {
                return Err(io::Error::last_os_error());
            }
            Ok(h.0 as Raw)
        }
    }

    /// Wait for a client on `h` (true when one connected).
    pub fn accept(h: Raw) -> bool {
        // SAFETY: a pipe handle we own, synchronous (no OVERLAPPED).
        match unsafe { ConnectNamedPipe(HANDLE(h as _), None) } {
            Ok(()) => true,
            Err(e) => e.code() == ERROR_PIPE_CONNECTED.to_hresult(),
        }
    }

    pub fn close(h: Raw) {
        // SAFETY: a handle we own and no longer use.
        let _ = unsafe { CloseHandle(HANDLE(h as _)) };
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::client;
    use crate::Hello;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc;

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("dyn-ipc-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("ipc").join("s.sock")
    }

    fn hello(phase: Phase, wait: bool) -> Hello {
        Hello { v: crate::VERSION, wait, msg: AgentMsg { session: "s".into(), phase, tool: "Bash".into(), ..Default::default() } }
    }

    #[test]
    fn a_status_message_arrives_and_the_socket_is_private() {
        let path = scratch("status");
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let l = listen(Endpoint(path.clone()), Arc::new(move |e| tx.lock().unwrap().send(e).unwrap())).unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        let got = client::post(&l.endpoint, &hello(Phase::Working, false), Duration::from_secs(2)).unwrap();
        assert_eq!(got, None);
        let ev = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(ev.msg.phase, Phase::Working);
        assert!(ev.reply.is_none());
        // A second listener on the same path refuses.
        assert_eq!(listen(Endpoint(path.clone()), Arc::new(|_| {})).err().map(|e| e.kind()), Some(io::ErrorKind::AddrInUse));
        drop(l);
        assert!(!path.exists(), "socket removed");
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_request_gets_its_decision() {
        let path = scratch("ask");
        let l = listen(
            Endpoint(path.clone()),
            Arc::new(move |e: AgentEvent| {
                if let Some(r) = e.reply {
                    assert!(e.msg.ask_id > 0);
                    std::thread::spawn(move || r.respond(Decision::Allow));
                }
            }),
        )
        .unwrap();
        let got = client::post(&l.endpoint, &hello(Phase::Ask, true), Duration::from_secs(3)).unwrap();
        assert_eq!(got, Some(Decision::Allow));
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn pass_and_timeout_give_no_decision_and_a_hang_up_withdraws() {
        let path = scratch("pass");
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let l = listen(Endpoint(path.clone()), Arc::new(move |e| tx.lock().unwrap().send(e).unwrap())).unwrap();
        // The app passes: the client sees the end without a decision.
        let ep = l.endpoint.clone();
        let t = std::thread::spawn(move || client::post(&ep, &hello(Phase::Ask, true), Duration::from_secs(3)).unwrap());
        let ev = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        ev.reply.unwrap().respond(Decision::Pass);
        assert_eq!(t.join().unwrap(), None);
        // The client gives up first: the app hears the request withdrawn.
        let got = client::post(&l.endpoint, &hello(Phase::Ask, true), Duration::from_millis(200)).unwrap();
        assert_eq!(got, None);
        let ev = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let id = ev.msg.ask_id;
        let w = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!((w.msg.phase, w.msg.ask_id), (Phase::Withdrawn, id));
        assert!(!ev.reply.unwrap().respond(Decision::Allow), "already passed");
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn junk_and_client_withdrawals_are_ignored() {
        let path = scratch("junk");
        let (tx, rx) = mpsc::channel::<AgentEvent>();
        let tx = Mutex::new(tx);
        let l = listen(Endpoint(path.clone()), Arc::new(move |e| tx.lock().unwrap().send(e).unwrap())).unwrap();
        {
            use std::io::Write;
            let mut s = std::os::unix::net::UnixStream::connect(&l.endpoint.0).unwrap();
            s.write_all(b"{nonsense}\n").unwrap();
        }
        let _ = client::post(&l.endpoint, &hello(Phase::Withdrawn, false), Duration::from_secs(1));
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }
}
