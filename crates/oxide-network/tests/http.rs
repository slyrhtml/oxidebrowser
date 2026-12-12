//! The HTTP path against a local server, so no network is needed.

use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

use oxide_network::{Client, FetchError, MAX_BYTES, Purpose, Url};

/// The headers of a request and as much body as they promise.
fn read_request(stream: &mut impl Read) -> String {
    let mut received = Vec::new();
    let mut buffer = [0; 2048];
    loop {
        let n = stream.read(&mut buffer).unwrap_or(0);
        received.extend_from_slice(&buffer[..n]);
        let text = String::from_utf8_lossy(&received).into_owned();
        let complete = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
            let length = head.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            });
            body.len() >= length.unwrap_or(0)
        });
        if complete || n == 0 {
            return text;
        }
    }
}

/// Answers each connection with the response chosen for its request path.
fn serve() -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let request = read_request(&mut stream);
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
                // Says what was received.
                "/echo" => response("200 OK", "Content-Type: text/plain\r\n", &request),
                "/post-moved" => response("303 See Other", "Location: /echo\r\n", ""),
                "/post-again" => response("307 Temporary Redirect", "Location: /echo\r\n", ""),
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

#[test]
fn forms_are_posted_once() {
    let base = serve();
    let client = Client::new();
    let from = base.clone();
    let post = |path: &str| {
        client.post_form(
            &base.join(path).unwrap(),
            Purpose::FormSubmission { from: &from },
            b"a=1&b=two+words",
        )
    };
    let text = |body: Vec<u8>| String::from_utf8(body).unwrap().to_ascii_lowercase();

    let echoed = text(post("echo").unwrap().body);
    assert!(echoed.starts_with("post /echo "), "{echoed}");
    assert!(echoed.contains("content-type: application/x-www-form-urlencoded"));
    assert!(echoed.ends_with("a=1&b=two+words"), "{echoed}");

    // After "see other" the next page is asked for without the values.
    let followed = text(post("post-moved").unwrap().body);
    assert!(followed.starts_with("get /echo "), "{followed}");
    assert!(!followed.contains("two+words"));

    // A redirect that would send them again is not followed.
    if let Ok(response) = post("post-again") {
        assert_eq!(response.url.path(), "/post-again");
    }
}

#[test]
fn a_secure_page_cannot_post_to_an_insecure_one() {
    let from = Url::parse("https://example.com/").unwrap();
    let to = Url::parse("http://example.com/login").unwrap();
    let sent = Client::new().post_form(&to, Purpose::FormSubmission { from: &from }, b"p=1");
    assert!(matches!(sent, Err(FetchError::Blocked(_))));
}
