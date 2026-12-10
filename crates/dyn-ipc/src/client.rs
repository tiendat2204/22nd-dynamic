//! The client side (the `22nd-notify` bridge): send one [`Hello`], and when
//! it waits, read one [`Reply`] within a time limit.

use std::io::{self, BufReader, Write};
use std::sync::mpsc;
use std::time::Duration;

use dyn_core::agent::Decision;

use crate::{read_line, to_line, Endpoint, Hello, Reply};

/// Send `hello`. When it waits, return the app's decision, or `None` when the
/// app closed without one or `wait` ran out. An error means the app is not
/// listening (not running, or the feature is off).
pub fn post(endpoint: &Endpoint, hello: &Hello, wait: Duration) -> io::Result<Option<Decision>> {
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
        let _ = tx.send(read_line(&mut r));
    });
    match rx.recv_timeout(wait) {
        Ok(Ok(Some(line))) => Ok(serde_json::from_str::<Reply>(&line).ok().map(|r| r.decision)),
        Ok(_) => Ok(None),
        Err(_) => {
            // Hang up so the app sees the request withdrawn.
            closer();
            Ok(None)
        }
    }
}

type Conn = (Box<dyn Write + Send>, Box<dyn io::Read + Send>, Box<dyn FnOnce() + Send>);

#[cfg(unix)]
fn connect(endpoint: &Endpoint) -> io::Result<Conn> {
    use std::os::unix::net::UnixStream;
    let s = UnixStream::connect(&endpoint.0)?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    let (r, c) = (s.try_clone()?, s.try_clone()?);
    Ok((Box::new(s), Box::new(r), Box::new(move || {
        let _ = c.shutdown(std::net::Shutdown::Both);
    })))
}

#[cfg(windows)]
fn connect(endpoint: &Endpoint) -> io::Result<Conn> {
    // ERROR_PIPE_BUSY (231): every instance is taken for a moment; retry briefly.
    let mut tries = 0;
    let f = loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(&endpoint.0) {
            Ok(f) => break f,
            Err(e) if e.raw_os_error() == Some(231) && tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(e),
        }
    };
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

    #[test]
    fn no_listener_is_an_error() {
        let ep = Endpoint(std::env::temp_dir().join(format!("dyn-ipc-none-{}.sock", std::process::id())));
        let h = Hello { v: crate::VERSION, wait: true, msg: AgentMsg::default() };
        assert!(post(&ep, &h, Duration::from_millis(100)).is_err());
    }
}
