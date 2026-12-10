//! The app's listener: accepts local clients, reads one [`Hello`] each,
//! hands the message to the app (with a [`Responder`] when the client waits)
//! and writes the answer back.
//!
//! Limits: [`MAX_CLIENTS`] connections at once, [`MAX_PER_SEC`] messages a
//! second (the rest are dropped), [`crate::MAX_LINE`] bytes a line, the first
//! line within [`HELLO_TIMEOUT`] (Unix).

use std::io::{self, BufReader, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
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

/// What a client delivered.
#[derive(Debug)]
pub enum Incoming {
    /// An agent hook or a script's message.
    Agent(AgentEvent),
    /// A shell command finished (the Developer snippets).
    Command(dyn_core::dev::CommandEvent),
    /// Add or cancel a scheduled card (`22nd-notify schedule`).
    Schedule(dyn_core::schedule::ScheduleOp),
}

/// Receives every accepted message (on a listener thread: hop to the main thread).
pub type Handler = Arc<dyn Fn(Incoming) + Send + Sync + 'static>;

/// A handler for agent messages only (command reports are dropped).
pub fn agents_only(f: impl Fn(AgentEvent) + Send + Sync + 'static) -> Handler {
    Arc::new(move |i| {
        if let Incoming::Agent(e) = i {
            f(e)
        }
    })
}

/// Seconds the app waits for an answer (`agents.timeout_s`), told to each
/// asking client first ([`crate::Ack`]) so the bridge waits exactly as long.
/// The app updates it when the setting changes.
pub type WaitSecs = Arc<AtomicU64>;

/// Shared per-listener state.
struct Shared {
    handler: Handler,
    wait: WaitSecs,
    clients: AtomicUsize,
    asks: AtomicU64,
    rate: Mutex<(Instant, u32)>,
}

impl Shared {
    fn new(handler: Handler, wait: WaitSecs) -> Arc<Shared> {
        Arc::new(Shared { handler, wait, clients: AtomicUsize::new(0), asks: AtomicU64::new(0), rate: Mutex::new((Instant::now(), 0)) })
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
    if let Some(cmd) = hello.command {
        (shared.handler)(Incoming::Command(cmd));
        return;
    }
    if let Some(op) = hello.schedule {
        (shared.handler)(Incoming::Schedule(op));
        return;
    }
    let mut msg = hello.msg;
    if msg.phase == Phase::Withdrawn {
        return; // only the listener says that
    }
    if !(hello.wait && msg.phase == Phase::Ask) {
        (shared.handler)(Incoming::Agent(AgentEvent { msg, reply: None }));
        return;
    }
    msg.ask_id = shared.asks.fetch_add(1, Ordering::SeqCst) + 1;
    // Tell the client how long the island waits (it waits as long, plus a margin).
    let mut writer = writer;
    if writer.write_all(to_line(&crate::Ack { wait: shared.wait.load(Ordering::SeqCst) }).as_bytes()).and_then(|_| writer.flush()).is_err() {
        return;
    }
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
    (shared.handler)(Incoming::Agent(AgentEvent { msg, reply: Some(reply.clone()) }));
    if let Some(watch) = watch {
        watch();
        // Hung up before an answer: the request is gone.
        if reply.respond(Decision::Pass) {
            (shared.handler)(Incoming::Agent(AgentEvent { msg: withdrawn, reply: None }));
        }
    }
}

/// A running listener. Dropping it stops accepting (the accept thread is
/// woken and ends; clients already connected finish) and, on Unix, removes
/// the socket file.
pub struct Listener {
    pub endpoint: Endpoint,
    stop: Arc<AtomicBool>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the blocked accept so the thread sees the flag.
        #[cfg(unix)]
        {
            let _ = std::os::unix::net::UnixStream::connect(&self.endpoint.0);
            let _ = std::fs::remove_file(&self.endpoint.0);
        }
        #[cfg(windows)]
        {
            let _ = std::fs::OpenOptions::new().read(true).write(true).open(&self.endpoint.0);
        }
    }
}

// ---------------------------------------------------------------- unix

#[cfg(unix)]
pub fn listen(endpoint: Endpoint, handler: Handler, wait: WaitSecs) -> io::Result<Listener> {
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
    let shared = Shared::new(handler, wait);
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::Builder::new().name("dyn-ipc-accept".into()).spawn(move || {
        for stream in listener.incoming() {
            if stopped.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = stream else {
                // EMFILE and friends: back off instead of spinning.
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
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
    Ok(Listener { endpoint, stop })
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
pub fn listen(endpoint: Endpoint, handler: Handler, wait: WaitSecs) -> io::Result<Listener> {
    use std::os::windows::io::FromRawHandle;

    let name = endpoint.0.clone();
    // The first instance must be ours (FILE_FLAG_FIRST_PIPE_INSTANCE): fails if the name is taken.
    let first = pipe::create(&name, true)?;
    let shared = Shared::new(handler, wait);
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::Builder::new().name("dyn-ipc-accept".into()).spawn(move || {
        let mut next = Some(first);
        loop {
            if stopped.load(Ordering::SeqCst) {
                break;
            }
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
            if !pipe::accept(h) || stopped.load(Ordering::SeqCst) {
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
    Ok(Listener { endpoint, stop })
}

#[cfg(windows)]
mod pipe {
    use std::io;
    use std::path::Path;

    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };

    const BUF: u32 = crate::MAX_LINE as u32;

    pub use crate::winsec::current_user_sid as user_sid;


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

    fn w(secs: u64) -> WaitSecs {
        Arc::new(AtomicU64::new(secs))
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("dyn-ipc-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("ipc").join("s.sock")
    }

    fn hello(phase: Phase, wait: bool) -> Hello {
        Hello { v: crate::VERSION, wait, command: None, schedule: None, msg: AgentMsg { session: "s".into(), phase, tool: "Bash".into(), ..Default::default() } }
    }

    #[test]
    fn a_status_message_arrives_and_the_socket_is_private() {
        let path = scratch("status");
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let l = listen(Endpoint(path.clone()), agents_only(move |e| tx.lock().unwrap().send(e).unwrap()), w(60)).unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        let got = client::post(&l.endpoint, &hello(Phase::Working, false), Duration::from_secs(2)).unwrap();
        assert_eq!(got, None);
        let ev = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(ev.msg.phase, Phase::Working);
        assert!(ev.reply.is_none());
        // A second listener on the same path refuses.
        assert_eq!(listen(Endpoint(path.clone()), agents_only(|_| {}), w(60)).err().map(|e| e.kind()), Some(io::ErrorKind::AddrInUse));
        drop(l);
        assert!(!path.exists(), "socket removed");
        // Listening again after a stop works (the old thread ended).
        let again = listen(Endpoint(path.clone()), agents_only(|_| {}), w(60)).unwrap();
        drop(again);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_request_gets_its_decision() {
        let path = scratch("ask");
        let l = listen(
            Endpoint(path.clone()),
            agents_only(move |e: AgentEvent| {
                if let Some(r) = e.reply {
                    assert!(e.msg.ask_id > 0);
                    std::thread::spawn(move || r.respond(Decision::Allow));
                }
            }),
            w(60),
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
        let l = listen(Endpoint(path.clone()), agents_only(move |e| tx.lock().unwrap().send(e).unwrap()), w(60)).unwrap();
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
    fn the_client_waits_as_long_as_the_island_says() {
        let path = scratch("ack");
        // The island waits 1 s; the client's own cap is a minute: it gives up
        // after the island's wait plus the margin, not the cap.
        let l = listen(Endpoint(path.clone()), agents_only(|_| {}), w(1)).unwrap();
        let t = std::time::Instant::now();
        let got = client::post(&l.endpoint, &hello(Phase::Ask, true), Duration::from_secs(60)).unwrap();
        assert_eq!(got, None);
        let took = t.elapsed();
        assert!(took >= Duration::from_secs(1 + client::WAIT_MARGIN - 1) && took < Duration::from_secs(20), "{took:?}");
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_command_report_arrives_as_one() {
        let path = scratch("cmd");
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let l = listen(
            Endpoint(path.clone()),
            Arc::new(move |i| {
                if let Incoming::Command(c) = i {
                    tx.lock().unwrap().send(c).unwrap();
                }
            }),
            w(60),
        )
        .unwrap();
        let cmd = dyn_core::dev::CommandEvent {
            name: "cargo\u{202E} test".into(),
            exit: Some(1),
            duration_ms: Some(4200),
            source: dyn_core::dev::CommandSource::Shell { term: "rex".into(), bundle: String::new(), rex_block: String::new() },
        };
        let h = Hello { v: crate::VERSION, wait: false, command: Some(cmd), schedule: None, msg: AgentMsg::default() };
        client::post(&l.endpoint, &h, Duration::from_secs(1)).unwrap();
        let got = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!((got.name.as_str(), got.exit, got.duration_ms), ("cargo test", Some(1), Some(4200)));
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn junk_and_client_withdrawals_are_ignored() {
        let path = scratch("junk");
        let (tx, rx) = mpsc::channel::<AgentEvent>();
        let tx = Mutex::new(tx);
        let l = listen(Endpoint(path.clone()), agents_only(move |e| tx.lock().unwrap().send(e).unwrap()), w(60)).unwrap();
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
