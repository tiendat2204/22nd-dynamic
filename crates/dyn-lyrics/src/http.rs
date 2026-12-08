//! Minimal HTTP abstraction so providers can be tested without the network.

use std::time::Duration;

pub const USER_AGENT: &str = "22nd-Dynamic/0.1 (+https://github.com/tiendat2204/22nd-dynamic)";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(12);
/// Upper bound for honoring `Retry-After`.
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(8);
const DEFAULT_429_WAIT: Duration = Duration::from_secs(2);
const GATEWAY_WAIT: Duration = Duration::from_millis(800);

#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub status: u16,
    pub body: String,
    pub retry_after: Option<Duration>,
}

/// Transport-level failure (DNS, TLS, timeout, ...).
#[derive(Debug, Clone, PartialEq)]
pub struct TransportError(pub String);

pub trait Http: Send + Sync {
    /// GET `url` with URL-encoded `query` pairs and extra `headers`.
    /// Non-2xx statuses are returned as `Ok`, not errors.
    fn get(
        &self,
        url: &str,
        query: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> Result<Response, TransportError>;
}

/// GET with one retry on 429 (honoring `Retry-After`, capped) and on 502–504.
pub fn get_with_retry(
    http: &dyn Http,
    sleep: &dyn Fn(Duration),
    url: &str,
    query: &[(&str, &str)],
    headers: &[(&str, &str)],
) -> Result<Response, TransportError> {
    let first = http.get(url, query, headers)?;
    let wait = match first.status {
        429 => first.retry_after.unwrap_or(DEFAULT_429_WAIT).min(MAX_RETRY_AFTER),
        502..=504 => GATEWAY_WAIT,
        _ => return Ok(first),
    };
    sleep(wait);
    http.get(url, query, headers)
}

/// Real client backed by `ureq` (rustls).
pub struct UreqHttp {
    agent: ureq::Agent,
}

impl UreqHttp {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(CONNECT_TIMEOUT)
            .timeout(TOTAL_TIMEOUT)
            .user_agent(USER_AGENT)
            .build();
        UreqHttp { agent }
    }
}

impl Http for UreqHttp {
    fn get(
        &self,
        url: &str,
        query: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> Result<Response, TransportError> {
        let mut req = self.agent.get(url).query_pairs(query.iter().copied());
        for (k, v) in headers {
            req = req.set(k, v);
        }
        let resp = match req.call() {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => return Err(TransportError(t.to_string())),
        };
        let status = resp.status();
        let retry_after = resp
            .header("Retry-After")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        let body = resp.into_string().map_err(|e| TransportError(e.to_string()))?;
        Ok(Response { status, body, retry_after })
    }
}

#[cfg(test)]
pub mod fake {
    //! Scripted HTTP client for tests.
    use super::*;
    use std::sync::Mutex;

    type Handler = dyn Fn(&str, &[(&str, &str)]) -> Result<Response, TransportError> + Send + Sync;

    pub struct FakeHttp {
        handler: Box<Handler>,
        pub calls: Mutex<Vec<String>>,
    }

    impl FakeHttp {
        pub fn new(
            f: impl Fn(&str, &[(&str, &str)]) -> Result<Response, TransportError> + Send + Sync + 'static,
        ) -> Self {
            FakeHttp { handler: Box::new(f), calls: Mutex::new(Vec::new()) }
        }
    }

    pub fn ok(body: &str) -> Result<Response, TransportError> {
        Ok(Response { status: 200, body: body.to_string(), retry_after: None })
    }

    pub fn status(code: u16) -> Result<Response, TransportError> {
        Ok(Response { status: code, body: String::new(), retry_after: None })
    }

    impl Http for FakeHttp {
        fn get(
            &self,
            url: &str,
            query: &[(&str, &str)],
            _headers: &[(&str, &str)],
        ) -> Result<Response, TransportError> {
            self.calls.lock().unwrap().push(url.to_string());
            (self.handler)(url, query)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    fn run(responses: Vec<Result<Response, TransportError>>) -> (Result<Response, TransportError>, usize, Vec<Duration>) {
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        let responses = Mutex::new(responses.into_iter());
        let http = FakeHttp::new(move |_, _| {
            n2.fetch_add(1, Ordering::SeqCst);
            responses.lock().unwrap().next().expect("unexpected extra call")
        });
        let slept = Mutex::new(Vec::new());
        let r = get_with_retry(&http, &|d| slept.lock().unwrap().push(d), "u", &[], &[]);
        (r, n.load(Ordering::SeqCst), slept.into_inner().unwrap())
    }

    #[test]
    fn no_retry_on_success_or_404() {
        let (r, n, _) = run(vec![ok("x")]);
        assert_eq!(r.unwrap().status, 200);
        assert_eq!(n, 1);
        let (r, n, _) = run(vec![status(404)]);
        assert_eq!(r.unwrap().status, 404);
        assert_eq!(n, 1);
    }

    #[test]
    fn retries_429_honoring_capped_retry_after() {
        let resp = Response { status: 429, body: String::new(), retry_after: Some(Duration::from_secs(3)) };
        let (r, n, slept) = run(vec![Ok(resp), ok("x")]);
        assert_eq!(r.unwrap().status, 200);
        assert_eq!(n, 2);
        assert_eq!(slept, [Duration::from_secs(3)]);

        let resp = Response { status: 429, body: String::new(), retry_after: Some(Duration::from_secs(600)) };
        let (_, _, slept) = run(vec![Ok(resp), ok("x")]);
        assert_eq!(slept, [MAX_RETRY_AFTER]);
    }

    #[test]
    fn retries_gateway_errors_once() {
        for code in [502, 503, 504] {
            let (r, n, _) = run(vec![status(code), status(code)]);
            assert_eq!(r.unwrap().status, code);
            assert_eq!(n, 2);
        }
        let (_, n, _) = run(vec![status(500)]);
        assert_eq!(n, 1);
    }

    #[test]
    fn transport_error_propagates() {
        let (r, n, _) = run(vec![Err(TransportError("dns".into()))]);
        assert!(r.is_err());
        assert_eq!(n, 1);
    }
}
