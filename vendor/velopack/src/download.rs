use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{misc, Error};

/// A single HTTP header (name and value pair) to be sent with a web request.
#[allow(non_snake_case)]
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct HttpHeader {
    /// The name of the HTTP header (eg. "Authorization").
    pub Name: String,
    /// The value of the HTTP header.
    pub Value: String,
}

/// Options to customize HTTP requests (custom headers, timeout, etc).
#[allow(non_snake_case)]
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct HttpOptions {
    /// Additional headers to send with each request.
    pub Headers: Vec<HttpHeader>,
    /// Timeout applied to the entire request (connection + transfer), in milliseconds.
    /// The default of 0 means requests never time out.
    pub TimeoutMilliseconds: u64,
}

/// Downloads a file from a URL and writes it to a file while reporting progress from 0-100.
pub fn download_url_to_file<A, S: AsRef<Path>>(url: &str, file_path: S, options: Option<&HttpOptions>, mut progress: A) -> Result<(), Error>
where
    A: FnMut(i16),
{
    let file_path = file_path.as_ref();
    let agent = get_download_agent(options)?;
    let mut req = agent.get(url);
    if !has_user_agent(options) {
        req = req.header("User-Agent", "rustyfiles");
    }
    if let Some(options) = options {
        for header in &options.Headers {
            req = req.header(&header.Name, &header.Value);
        }
    }
    let mut response = req.call().map_err(failed)?;
    if !response.status().is_success() {
        return Err(status_error(response.status().as_u16(), &response.body_mut().read_to_string().unwrap_or_default()));
    }
    let (head, body) = response.into_parts();

    let total_size = head
        .headers
        .get("Content-Length")
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    let mut file = misc::retry_io(|| File::create(file_path))?;

    const CHUNK_SIZE: usize = 2 * 1024 * 1024; // 2MB
    let mut downloaded: u64 = 0;
    let mut buffer = vec![0; CHUNK_SIZE];
    let mut reader = body.into_reader();

    let mut last_progress = 0;

    loop {
        let size = reader.read(&mut buffer).inspect_err(|_| forget_shared_agent())?; // Explicitly propagate errors
        if size == 0 {
            break; // End of stream
        }
        file.write_all(&buffer[..size])?;
        downloaded += size as u64;

        if let Some(total) = total_size {
            // floor to nearest 5% to reduce message spam
            let new_progress = (downloaded as f64 / total as f64 * 20.0).floor() as i16 * 5;
            if new_progress > last_progress {
                last_progress = new_progress;
                progress(last_progress);
            }
        }
    }

    Ok(())
}

/// Downloads a file from a URL and returns it as a string.
pub fn download_url_as_string(url: &str, options: Option<&HttpOptions>) -> Result<String, Error> {
    let agent = get_download_agent(options)?;
    let mut req = agent.get(url);
    if !has_user_agent(options) {
        req = req.header("User-Agent", "rustyfiles");
    }
    if let Some(options) = options {
        for header in &options.Headers {
            req = req.header(&header.Name, &header.Value);
        }
    }
    let mut response = req.call().map_err(failed)?;
    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string().map_err(failed)?;
    if status >= 400 {
        return Err(status_error(status, &body));
    }
    Ok(body)
}

fn has_user_agent(options: Option<&HttpOptions>) -> bool {
    options.is_some_and(|o| o.Headers.iter().any(|h| h.Name.eq_ignore_ascii_case("User-Agent")))
}

/// rustyfiles: a refused update check used to show only the bare status code because the answer body was thrown away
/// (issue 2240). GitHub puts the reason in that body. Keep the reason so the card can say why it was refused.
fn status_error(status: u16, body: &str) -> Error {
    match server_message(body) {
        Some(message) => Error::Other(format!("http status: {status}: {message}")),
        None => Error::Other(format!("http status: {status}")),
    }
}

fn server_message(body: &str) -> Option<String> {
    let message = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|value| value.get("message").and_then(|m| m.as_str()).map(str::to_string))
        .or_else(|| body.lines().next().map(str::trim).filter(|line| !line.is_empty()).map(str::to_string))?;
    Some(message.chars().take(200).collect())
}

// rustyfiles (issue 3752): a check downloads the release feed of every release, one after another. Building a new agent for each
// of them paid for a new TLS handshake every time; one agent for the process keeps its connection pool, and clones of an agent
// share that pool.
//
// rustyfiles (2026-12-31): that agent had no timeout at all, and it lived as long as the program. A copy that had run for about 20
// hours could no longer check ("GitHub did not answer within 20 seconds") while GitHub answered the same requests in 3 s, and a
// restart made the check work again: a request of that agent had stopped answering and nothing ever gave up on it. Now the shared
// agent waits at most `CONNECT_TIMEOUT` for a connection and `ANSWER_TIMEOUT` for the answer to begin (a large download's body is
// not limited), and a request that fails on the way lets the agent go with its pool ([`forget_shared_agent`]), so the next request
// starts with new connections: the program puts itself right without a restart.
static SHARED: Mutex<Option<ureq::Agent>> = Mutex::new(None);
/// How many times the shared agent was let go (the tests read it).
static FORGOTTEN: AtomicU64 = AtomicU64::new(0);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

fn get_download_agent(options: Option<&HttpOptions>) -> Result<ureq::Agent, Error> {
    let timeout_ms = options.map(|o| o.TimeoutMilliseconds).unwrap_or(0);
    if timeout_ms == 0 {
        let mut shared = SHARED.lock().unwrap_or_else(|p| p.into_inner());
        return Ok(shared.get_or_insert_with(|| build_download_agent(0)).clone());
    }
    Ok(build_download_agent(timeout_ms))
}

/// rustyfiles: lets the shared agent go with its pooled connections; the next request builds a new one (see [`SHARED`]).
fn forget_shared_agent() {
    *SHARED.lock().unwrap_or_else(|p| p.into_inner()) = None;
    FORGOTTEN.fetch_add(1, Ordering::Relaxed);
}

/// rustyfiles: a request's error, after letting the shared agent go (see [`SHARED`]).
fn failed(e: ureq::Error) -> Error {
    forget_shared_agent();
    e.into()
}

fn build_download_agent(timeout_ms: u64) -> ureq::Agent {
    // let tls_builder = native_tls::TlsConnector::builder();
    // let tls_connector = tls_builder.build()?;
    // Ok(ureq::AgentBuilder::new().tls_connector(tls_connector.into()).build())
    // rustyfiles: trust what Windows trusts (its certificate store and policy) instead of only the roots built into the program, so
    // updates work behind a proxy, a filter or a company network that adds its own root certificate (rustyfiles issue 121).
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build());
    if timeout_ms > 0 {
        config = config.timeout_global(Some(Duration::from_millis(timeout_ms)));
    } else {
        // (the shared agent: see SHARED)
        config = config.timeout_connect(Some(CONNECT_TIMEOUT)).timeout_recv_response(Some(ANSWER_TIMEOUT));
    }
    config.build().into()
}

#[test]
fn a_request_that_fails_lets_the_shared_agent_go() {
    let _ = get_download_agent(None).unwrap();
    let before = FORGOTTEN.load(Ordering::Relaxed);
    // (nothing listens on the discard port of this machine: the connection is refused at once)
    assert!(download_url_as_string("http://127.0.0.1:9/", None).is_err());
    assert!(FORGOTTEN.load(Ordering::Relaxed) > before, "the next request starts with new connections");
    // and the next request gets an agent again
    assert!(get_download_agent(None).is_ok());
    assert!(SHARED.lock().unwrap().is_some());
}

#[test]
fn test_server_message_reads_the_reason() {
    assert_eq!(server_message("{\"message\":\"API rate limit exceeded\"}").as_deref(), Some("API rate limit exceeded"));
    assert_eq!(server_message("Forbidden\nmore").as_deref(), Some("Forbidden"));
    assert_eq!(server_message(""), None);
}

#[test]
fn test_download_uses_tls_and_encoding_correctly() {
    assert_eq!(
        download_url_as_string("https://dotnetcli.blob.core.windows.net/dotnet/WindowsDesktop/5.0/latest.version", None).unwrap(),
        "5.0.17"
    );
}

#[test]
fn test_download_file_reports_progress() {
    // https://www.ip-toolbox.com/speedtest-files/
    //"https://proof.ovh.net/files/10Mb.dat"
    let test_file = "https://velopacktesting.blob.core.windows.net/ci-test-files/10Mb.dat";
    let mut prog_count = 0;
    let mut last_prog = 0;

    let tmpfile = tempfile::NamedTempFile::new().unwrap();
    let tmppath = tmpfile.path();

    download_url_to_file(test_file, Path::new(tmppath), None, |p| {
        assert!(p >= last_prog);
        prog_count += 1;
        last_prog = p;
    })
    .unwrap();

    assert!(prog_count >= 4);
    assert!(prog_count <= 20);
    assert_eq!(last_prog, 100);

    let meta = tmppath.metadata().unwrap();
    let len = meta.len();

    assert_eq!(len, 10 * 1024 * 1024);
}

#[test]
fn test_interrupted_download() {
    use std::io::Write;
    use std::net::TcpListener;
    use std::thread;

    // Start a simple HTTP server that cuts the connection mid-download
    let listener = TcpListener::bind("127.0.0.1:0").expect("Failed to bind test server");
    let addr = listener.local_addr().unwrap();

    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            // Write a partial HTTP response
            let response = "HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n";
            stream.write_all(response.as_bytes()).expect("Failed to write response");

            // Send part of the data, then close the connection early
            let partial_data = vec![0u8; 1024]; // 1 KB
            stream.write_all(&partial_data).expect("Failed to write partial data");

            // Connection closes here, simulating an interrupted download
            thread::sleep(std::time::Duration::from_millis(100));
        }
    });

    let tmpfile = tempfile::NamedTempFile::new().unwrap();
    let result = download_url_to_file(&format!("http://{}", addr), tmpfile.path(), None, |_| {});

    assert!(result.is_err(), "Download should fail due to connection interruption");
}

#[test]
fn test_successful_download() {
    use std::io::Write;
    use std::net::TcpListener;
    use std::thread;

    // Start a simple HTTP server
    let listener = TcpListener::bind("127.0.0.1:0").expect("Failed to bind test server");
    let addr = listener.local_addr().unwrap();

    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            // Write a full HTTP response with full content
            let response = "HTTP/1.1 200 OK\r\nContent-Length: 10240\r\n\r\n";
            stream.write_all(response.as_bytes()).expect("Failed to write response");

            // Send full 10KB of data
            let full_data = vec![0u8; 10240];
            stream.write_all(&full_data).expect("Failed to write full data");

            // give client time to receive and disconnect
            thread::sleep(std::time::Duration::from_millis(100));
        }
    });

    let tmpfile = tempfile::NamedTempFile::new().unwrap();
    let _ = download_url_to_file(&format!("http://{}", addr), tmpfile.path(), None, |_| {}).unwrap();

    // Verify that the downloaded file has the expected size
    let metadata = tmpfile.path().metadata().unwrap();
    assert_eq!(metadata.len(), 10240, "Downloaded file size should match the expected content size");
}
