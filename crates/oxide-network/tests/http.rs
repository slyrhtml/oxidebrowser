//! The HTTP path against a local server, so no network is needed.

use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

use oxide_network::{Client, FetchError, MAX_BYTES, Purpose, Url};

/// Answers each connection with the response chosen for its request path.
fn serve() -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = [0; 2048];
            let n = stream.read(&mut request).unwrap_or(0);
            let request = String::from_utf8_lossy(&request[..n]).into_owned();
            let path = request.split_whitespace().nth(1).unwrap_or("/");
            let response = |status: &str, headers: &str, body: &str| {
                format!(
                    "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\n\
                     Connection: close\r\n\r\n{body}",
                    body.len()
                )
            };
            let reply = match path {
                "/page" => response(
                    "200 OK",
                    "Content-Type: text/html; charset=utf-8\r\n",
                    "<p>hi",
                ),
                "/moved" => response("302 Found", "Location: /page\r\n", ""),
                "/to-file" => response("302 Found", "Location: file:///etc/passwd\r\n", ""),
                "/huge" => format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    MAX_BYTES + 1,
                    "x".repeat(MAX_BYTES as usize + 1)
                ),
                _ => response("404 Not Found", "Content-Type: text/plain\r\n", "missing"),
            };
            // The client may hang up early, for example on an oversized body.
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    Url::parse(&format!("http://{address}/")).unwrap()
}

#[test]
fn responses_redirects_and_limits() {
    let base = serve();
    let client = Client::new();
    let get = |path: &str| client.fetch(&base.join(path).unwrap(), Purpose::UserNavigation);

    let moved = get("moved#part").unwrap();
    assert_eq!(moved.url.path(), "/page");
    assert_eq!(moved.url.fragment(), Some("part"));
    assert_eq!(moved.content_type.as_deref(), Some("text/html"));
    assert_eq!(moved.charset.as_deref(), Some("utf-8"));
    assert_eq!(moved.body, b"<p>hi");

    let missing = get("nope").unwrap();
    assert_eq!(
        (missing.status, missing.body.as_slice()),
        (404, &b"missing"[..])
    );

    // A server must not be able to redirect into local files.
    if let Ok(response) = get("to-file") {
        assert_ne!(response.url.scheme(), "file");
        assert!(!response.body.starts_with(b"root:"));
    }

    assert!(matches!(get("huge"), Err(FetchError::TooLarge)));
}
