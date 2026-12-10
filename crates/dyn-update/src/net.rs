//! The network side (`ureq`, already in the workspace for lyrics / weather /
//! quota): the release check and the streaming download.
//!
//! - Check: `GET` [`crate::API_URL`], no auth, `User-Agent:
//!   22nd-Dynamic/<version>`, `If-None-Match` with the last `ETag` (a 304
//!   costs no rate limit), timeouts, at most [`release::MAX_JSON`] read, no
//!   redirects.
//! - Download: redirects followed by hand, each hop checked against the
//!   allow-list ([`hosts::allowed`]); at most a cap of bytes; the size must
//!   match what the API said.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use crate::hosts;
use crate::release::{self, Release};
use crate::Endpoint;

/// Redirect hops followed for a download (GitHub uses one).
pub const MAX_REDIRECTS: usize = 4;

/// Why a network step failed (each maps to an i18n key: [`NetError::key`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    /// No connection, DNS, TLS or timeout.
    Offline,
    /// The API said no (rate limit, 404, …).
    Status(u16),
    /// The response was not a release.
    BadResponse,
    /// A redirect left the allowed hosts, or too many hops.
    Redirect,
    /// Larger than allowed, or not the size the API announced.
    Size,
    Io,
}

impl NetError {
    pub fn key(&self) -> &'static str {
        match self {
            NetError::Offline => "update.error.network",
            NetError::Status(403 | 429) => "update.error.rate_limited",
            NetError::Status(_) | NetError::BadResponse => "update.error.server",
            NetError::Redirect | NetError::Size => "update.error.download",
            NetError::Io => "update.error.disk",
        }
    }
}

/// The answer to a check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    /// 304: same as last time (the caller keeps its last answer).
    NotModified,
    /// The latest release (`None`: a draft / pre-release) and its `ETag`.
    Latest { release: Option<Release>, etag: Option<String> },
}

/// One HTTP client for the updater.
pub struct Client {
    agent: ureq::Agent,
    endpoint: Endpoint,
}

impl Client {
    pub fn new(endpoint: Endpoint) -> Client {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(30))
            .redirects(0)
            .user_agent(&crate::user_agent())
            .build();
        Client { agent, endpoint }
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Ask for the latest release.
    pub fn check(&self, etag: Option<&str>) -> Result<Checked, NetError> {
        let mut req = self
            .agent
            .get(&self.endpoint.api)
            .timeout(Duration::from_secs(20))
            .set("Accept", "application/vnd.github+json")
            .set("X-GitHub-Api-Version", "2022-11-28");
        if let Some(tag) = etag.filter(|t| t.len() < 200 && t.is_ascii()) {
            req = req.set("If-None-Match", tag);
        }
        let resp = match req.call() {
            Ok(r) => r,
            Err(ureq::Error::Status(code, _)) => return Err(NetError::Status(code)),
            Err(ureq::Error::Transport(_)) => return Err(NetError::Offline),
        };
        match resp.status() {
            304 => return Ok(Checked::NotModified),
            200 => {}
            code => return Err(NetError::Status(code)),
        }
        let etag = resp.header("etag").filter(|t| t.len() < 200).map(str::to_string);
        let mut body = String::new();
        resp.into_reader().take(release::MAX_JSON + 1).read_to_string(&mut body).map_err(|_| NetError::Offline)?;
        if body.len() as u64 > release::MAX_JSON {
            return Err(NetError::Size);
        }
        let release = release::parse(&body).map_err(|_| NetError::BadResponse)?;
        Ok(Checked::Latest { release, etag })
    }

    /// `GET url`, following allowed redirects only.
    fn get(&self, url: &str) -> Result<ureq::Response, NetError> {
        let mut url = url.to_string();
        for _ in 0..=MAX_REDIRECTS {
            if !hosts::allowed(&url, self.endpoint.allow) {
                return Err(NetError::Redirect);
            }
            let resp = match self.agent.get(&url).call() {
                Ok(r) => r,
                Err(ureq::Error::Status(code, _)) => return Err(NetError::Status(code)),
                Err(ureq::Error::Transport(_)) => return Err(NetError::Offline),
            };
            match resp.status() {
                200 => return Ok(resp),
                301 | 302 | 303 | 307 | 308 => {
                    // Absolute locations only; checked at the top of the loop.
                    url = resp.header("location").ok_or(NetError::Redirect)?.to_string();
                }
                code => return Err(NetError::Status(code)),
            }
        }
        Err(NetError::Redirect)
    }

    /// A small file (the `.minisig`) as text, at most `cap` bytes.
    pub fn fetch_text(&self, url: &str, cap: u64) -> Result<String, NetError> {
        let resp = self.get(url)?;
        let mut s = String::new();
        resp.into_reader().take(cap + 1).read_to_string(&mut s).map_err(|_| NetError::BadResponse)?;
        if s.len() as u64 > cap {
            return Err(NetError::Size);
        }
        Ok(s)
    }

    /// Stream `url` into `dest` (created / truncated): at most `cap` bytes,
    /// exactly `expected` when non-zero. `progress(got, total)` after each
    /// chunk. Returns the size. A partial file is removed on error.
    pub fn download(&self, url: &str, dest: &Path, expected: u64, cap: u64, progress: &mut dyn FnMut(u64, u64)) -> Result<u64, NetError> {
        if expected > cap {
            return Err(NetError::Size);
        }
        let result = self.download_inner(url, dest, expected, cap, progress);
        if result.is_err() {
            let _ = std::fs::remove_file(dest);
        }
        result
    }

    fn download_inner(&self, url: &str, dest: &Path, expected: u64, cap: u64, progress: &mut dyn FnMut(u64, u64)) -> Result<u64, NetError> {
        let resp = self.get(url)?;
        let announced = resp.header("content-length").and_then(|v| v.parse::<u64>().ok());
        if announced.is_some_and(|n| n > cap || (expected > 0 && n != expected)) {
            return Err(NetError::Size);
        }
        let total = if expected > 0 { expected } else { announced.unwrap_or(0) };
        let mut reader = resp.into_reader().take(cap + 1);
        let mut out = std::fs::File::create(dest).map_err(|_| NetError::Io)?;
        let mut buf = vec![0u8; 128 * 1024];
        let mut got = 0u64;
        loop {
            let n = reader.read(&mut buf).map_err(|_| NetError::Offline)?;
            if n == 0 {
                break;
            }
            got += n as u64;
            if got > cap {
                return Err(NetError::Size);
            }
            out.write_all(&buf[..n]).map_err(|_| NetError::Io)?;
            progress(got, total);
        }
        out.sync_all().map_err(|_| NetError::Io)?;
        if expected > 0 && got != expected {
            return Err(NetError::Size);
        }
        Ok(got)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::Allow;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    /// A one-shot-per-connection HTTP server on 127.0.0.1 answering each
    /// request path from `routes` (status, headers, body).
    type Route = (&'static str, u16, Vec<(&'static str, String)>, Vec<u8>);

    fn serve(routes: Vec<Route>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let n = routes.len();
        let h = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..n {
                let (mut s, _) = l.accept().unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                r.read_line(&mut first).unwrap();
                let mut headers = String::new();
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    headers.push_str(&line);
                }
                let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
                seen.push(format!("{path}\n{headers}"));
                let (_, status, hdrs, body) = routes.iter().find(|r| r.0 == path).cloned().unwrap_or(("", 404, vec![], vec![]));
                let mut resp = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
                for (k, v) in hdrs {
                    resp.push_str(&format!("{k}: {v}\r\n"));
                }
                resp.push_str("\r\n");
                s.write_all(resp.as_bytes()).unwrap();
                s.write_all(&body).unwrap();
            }
            seen
        });
        (base, h)
    }

    fn client(api: String) -> Client {
        Client::new(Endpoint { api, allow: Allow::LocalTest })
    }

    #[test]
    fn check_parses_sends_user_agent_and_honours_etag() {
        let json = include_str!("../testdata/release-v0.2.0.json").as_bytes().to_vec();
        let (base, h) = serve(vec![
            ("/latest", 200, vec![("ETag", "W/\"abc\"".into())], json),
        ]);
        let c = client(format!("{base}/latest"));
        let got = c.check(None).unwrap();
        let Checked::Latest { release, etag } = got else { panic!("{got:?}") };
        assert_eq!(release.unwrap().version.to_string(), "0.2.0");
        assert_eq!(etag.as_deref(), Some("W/\"abc\""));
        let seen = h.join().unwrap();
        assert!(seen[0].to_ascii_lowercase().contains(&format!("user-agent: 22nd-dynamic/{}", env!("CARGO_PKG_VERSION"))), "{}", seen[0]);

        let (base, h) = serve(vec![("/latest", 304, vec![], vec![])]);
        let c = client(format!("{base}/latest"));
        assert_eq!(c.check(Some("W/\"abc\"")).unwrap(), Checked::NotModified);
        let seen = h.join().unwrap();
        assert!(seen[0].to_ascii_lowercase().contains("if-none-match: w/\"abc\""));
    }

    #[test]
    fn check_errors() {
        let (base, h) = serve(vec![("/latest", 403, vec![], b"{}".to_vec())]);
        assert_eq!(client(format!("{base}/latest")).check(None), Err(NetError::Status(403)));
        h.join().unwrap();
        let (base, h) = serve(vec![("/latest", 200, vec![], b"<html>".to_vec())]);
        assert_eq!(client(format!("{base}/latest")).check(None), Err(NetError::BadResponse));
        h.join().unwrap();
        let big = vec![b' '; (release::MAX_JSON + 10) as usize];
        let (base, h) = serve(vec![("/latest", 200, vec![], big)]);
        assert_eq!(client(format!("{base}/latest")).check(None), Err(NetError::Size));
        h.join().unwrap();
        assert_eq!(NetError::Status(403).key(), "update.error.rate_limited");
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("dyn-update-net-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    #[test]
    fn download_streams_with_progress_and_follows_allowed_redirects() {
        let data = vec![42u8; 300_000];
        let (b2, h2) = serve(vec![("/real/a.dmg", 200, vec![], data.clone())]);
        let target = format!("{b2}/real/a.dmg");
        let (b1, h1) = serve(vec![("/a.dmg", 302, vec![("Location", target.clone())], vec![])]);
        let c = client(format!("{b1}/latest"));
        let dest = temp("ok.dmg");
        let mut ticks = Vec::new();
        let n = c.download(&format!("{b1}/a.dmg"), &dest, data.len() as u64, 1 << 20, &mut |g, t| ticks.push((g, t))).unwrap();
        assert_eq!(n, data.len() as u64);
        assert_eq!(std::fs::read(&dest).unwrap(), data);
        assert_eq!(ticks.last(), Some(&(data.len() as u64, data.len() as u64)));
        h1.join().unwrap();
        h2.join().unwrap();
    }

    #[test]
    fn download_refuses_bad_redirects_and_sizes() {
        // Redirect to a host outside the list.
        let (b1, h1) = serve(vec![("/a.dmg", 302, vec![("Location", "http://10.1.2.3:9/a.dmg".into())], vec![])]);
        let c = client(format!("{b1}/latest"));
        let dest = temp("redirect.dmg");
        assert_eq!(c.download(&format!("{b1}/a.dmg"), &dest, 0, 1 << 20, &mut |_, _| {}), Err(NetError::Redirect));
        assert!(!dest.exists());
        h1.join().unwrap();
        // Release mode refuses the local server outright.
        let rel = Client::new(Endpoint { api: "https://api.github.com/x".into(), allow: Allow::Release });
        assert_eq!(rel.download("http://127.0.0.1:9/a.dmg", &dest, 0, 10, &mut |_, _| {}), Err(NetError::Redirect));
        // Over the cap.
        let (b, h) = serve(vec![("/big.dmg", 200, vec![], vec![0u8; 5000])]);
        let c = client(format!("{b}/latest"));
        assert_eq!(c.download(&format!("{b}/big.dmg"), &dest, 0, 1000, &mut |_, _| {}), Err(NetError::Size));
        assert!(!dest.exists(), "partial file removed");
        h.join().unwrap();
        // Not the announced size.
        let (b, h) = serve(vec![("/short.dmg", 200, vec![], vec![0u8; 100])]);
        let c = client(format!("{b}/latest"));
        assert_eq!(c.download(&format!("{b}/short.dmg"), &dest, 200, 1000, &mut |_, _| {}), Err(NetError::Size));
        h.join().unwrap();
        // The signature fetch is capped too.
        let (b, h) = serve(vec![("/a.minisig", 200, vec![], vec![b'x'; 5000])]);
        let c = client(format!("{b}/latest"));
        assert_eq!(c.fetch_text(&format!("{b}/a.minisig"), 4096), Err(NetError::Size));
        h.join().unwrap();
    }
}
