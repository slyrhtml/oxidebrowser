//! Resource loading over `http`, `https`, `file` and `data`, and the policy for
//! which document may load what.
//!
//! Not implemented: cookies, caching, HTTP/2 and HTTP/3, CORS, CSP. TLS
//! certificates are checked by the operating system's verifier.

use std::{io::Read, time::Duration};

use ureq::{
    ResponseExt,
    tls::{RootCerts, TlsConfig},
};
pub use url::Url;

/// Largest resource that is accepted.
pub const MAX_BYTES: u64 = 10 * 1024 * 1024;

const USER_AGENT: &str = concat!("Oxide/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("{0} addresses are not supported")]
    Scheme(String),
    #[error("blocked: {0}")]
    Blocked(&'static str),
    #[error("the resource is larger than {} MiB", MAX_BYTES / (1024 * 1024))]
    TooLarge,
    #[error("invalid data URL")]
    DataUrl,
    #[error("could not read the file: {0}")]
    File(#[from] std::io::Error),
    #[error("network error: {0}")]
    Network(String),
}

#[derive(Debug)]
pub struct Response {
    /// After redirects.
    pub url: Url,
    pub status: u16,
    /// Lower-case media type without parameters.
    pub content_type: Option<String>,
    pub charset: Option<String>,
    pub body: Vec<u8>,
}

/// Why a resource is being requested.
#[derive(Debug, Clone, Copy)]
pub enum Purpose<'a> {
    /// The user typed it or used the browser's own controls.
    UserNavigation,
    /// A link in a document was followed.
    LinkNavigation { from: &'a Url },
    /// A form in a document was sent.
    FormSubmission { from: &'a Url },
    /// A document asked for a stylesheet or other part of itself.
    Subresource { from: &'a Url },
}

/// The access policy, checked before loading and again after redirects.
pub fn check(target: &Url, purpose: Purpose<'_>) -> Result<(), FetchError> {
    let from = match purpose {
        Purpose::UserNavigation => return Ok(()),
        Purpose::LinkNavigation { from }
        | Purpose::FormSubmission { from }
        | Purpose::Subresource { from } => from,
    };
    if target.scheme() == "file" && from.scheme() != "file" {
        return Err(FetchError::Blocked(
            "web pages may not open or read local files",
        ));
    }
    if from.scheme() == "https" && target.scheme() == "http" {
        match purpose {
            Purpose::Subresource { .. } => {
                return Err(FetchError::Blocked("insecure content on a secure page"));
            }
            Purpose::FormSubmission { .. } => {
                return Err(FetchError::Blocked("insecure form on a secure page"));
            }
            _ => {}
        }
    }
    Ok(())
}

/// A blocking client. Call it from a worker thread.
#[derive(Debug, Clone)]
pub struct Client {
    agent: ureq::Agent,
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .max_redirects(10)
            // Error pages are pages too.
            .http_status_as_error(false)
            .user_agent(USER_AGENT)
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .build();
        Self {
            agent: config.into(),
        }
    }

    pub fn fetch(&self, url: &Url, purpose: Purpose<'_>) -> Result<Response, FetchError> {
        check(url, purpose)?;
        let response = match url.scheme() {
            "http" | "https" => self.http(url, None)?,
            "file" => file(url)?,
            "data" => data(url)?,
            other => return Err(FetchError::Scheme(other.to_owned())),
        };
        check(&response.url, purpose)?;
        Ok(response)
    }

    /// Sends an `application/x-www-form-urlencoded` body. A redirect that
    /// would send it again is not followed.
    pub fn post_form(
        &self,
        url: &Url,
        purpose: Purpose<'_>,
        body: &[u8],
    ) -> Result<Response, FetchError> {
        check(url, purpose)?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(FetchError::Blocked(
                "forms can only be posted to web servers",
            ));
        }
        let response = self.http(url, Some(body))?;
        check(&response.url, purpose)?;
        Ok(response)
    }

    fn http(&self, url: &Url, form: Option<&[u8]>) -> Result<Response, FetchError> {
        let network = |e: ureq::Error| match e {
            ureq::Error::BodyExceedsLimit(_) => FetchError::TooLarge,
            e => FetchError::Network(e.to_string()),
        };
        let sent = match form {
            Some(body) => self
                .agent
                .post(url.as_str())
                .header("content-type", "application/x-www-form-urlencoded")
                .send(body),
            None => self.agent.get(url.as_str()).call(),
        };
        let mut response = sent.map_err(network)?;
        let final_url = Url::parse(&response.get_uri().to_string())
            .map_err(|e| FetchError::Network(format!("bad redirect target: {e}")))?;
        let header = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let (content_type, charset) = header.as_deref().map_or((None, None), content_type);
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_BYTES)
            .read_to_vec()
            .map_err(network)?;
        // A fragment is never sent to the server, so carry it over.
        let mut final_url = final_url;
        if final_url.fragment().is_none() {
            final_url.set_fragment(url.fragment());
        }
        Ok(Response {
            url: final_url,
            status,
            content_type,
            charset,
            body,
        })
    }
}

/// Splits a `Content-Type` value into media type and charset.
fn content_type(value: &str) -> (Option<String>, Option<String>) {
    let mut parts = value.split(';');
    let mime = parts
        .next()
        .map(|m| m.trim().to_ascii_lowercase())
        .filter(|m| !m.is_empty());
    let charset = parts.find_map(|p| {
        let (name, value) = p.split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| value.trim().trim_matches(['"', '\'']).to_owned())
    });
    (mime, charset)
}

fn file(url: &Url) -> Result<Response, FetchError> {
    let path = url
        .to_file_path()
        .map_err(|()| FetchError::Blocked("only local file paths can be opened"))?;
    let file = std::fs::File::open(&path)?;
    // Devices and pipes could block forever or never end.
    if !file.metadata()?.is_file() {
        return Err(FetchError::Blocked("not a regular file"));
    }
    let mut body = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut body)?;
    if body.len() as u64 > MAX_BYTES {
        return Err(FetchError::TooLarge);
    }
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let mime = match extension.as_deref() {
        Some("html" | "htm" | "xhtml") => Some("text/html"),
        Some("css") => Some("text/css"),
        Some("js" | "mjs") => Some("text/javascript"),
        Some("txt" | "md" | "rs" | "toml" | "json") => Some("text/plain"),
        _ => None,
    };
    Ok(Response {
        url: url.clone(),
        status: 200,
        content_type: mime.map(str::to_owned),
        charset: None,
        body,
    })
}

fn data(url: &Url) -> Result<Response, FetchError> {
    let (header, payload) = url.path().split_once(',').ok_or(FetchError::DataUrl)?;
    // The URL parser treats `?` as a query, but here it is part of the data.
    let mut payload = payload.to_owned();
    if let Some(query) = url.query() {
        payload.push('?');
        payload.push_str(query);
    }
    let bytes = percent_decode(&payload);
    let (header, base64) = match header.trim_end().strip_suffix(";base64") {
        Some(rest) => (rest, true),
        None => (header, false),
    };
    let body = if base64 {
        decode_base64(&bytes).ok_or(FetchError::DataUrl)?
    } else {
        bytes
    };
    let (mime, charset) = content_type(header);
    Ok(Response {
        url: url.clone(),
        status: 200,
        content_type: mime.or_else(|| Some("text/plain".to_owned())),
        charset,
        body,
    })
}

/// Decodes `%XX` escapes, leaving malformed ones as written.
pub fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = bytes
            .get(i + 1..i + 3)
            .filter(|_| bytes[i] == b'%')
            .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match escaped {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    out
}

fn decode_base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut buffer = 0u32;
    let mut bits = 0;
    for &byte in text {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b if b.is_ascii_whitespace() => continue,
            _ => return None,
        };
        buffer = buffer << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn web_pages_cannot_reach_local_files_or_downgrade() {
        let web = url("https://example.com/");
        let local = url("file:///tmp/a.html");
        let secret = url("file:///etc/passwd");
        let from = &web;
        assert!(check(&secret, Purpose::LinkNavigation { from }).is_err());
        assert!(check(&secret, Purpose::Subresource { from }).is_err());
        assert!(check(&url("http://x.test/a.css"), Purpose::Subresource { from }).is_err());
        assert!(check(&url("http://x.test/"), Purpose::LinkNavigation { from }).is_ok());
        assert!(check(&secret, Purpose::UserNavigation).is_ok());
        assert!(check(&secret, Purpose::LinkNavigation { from: &local }).is_ok());
    }

    #[test]
    fn data_urls() {
        let get = |s| {
            let r = Client::new()
                .fetch(&url(s), Purpose::UserNavigation)
                .unwrap();
            (r.content_type.unwrap(), String::from_utf8(r.body).unwrap())
        };
        assert_eq!(
            get("data:,a%20b%zz?c"),
            ("text/plain".into(), "a b%zz?c".into())
        );
        assert_eq!(
            get("data:text/html;base64,PHA+aGk8L3A+"),
            ("text/html".into(), "<p>hi</p>".into())
        );
    }

    #[test]
    fn content_type_parameters() {
        assert_eq!(
            content_type("Text/HTML; Charset=\"UTF-8\""),
            (Some("text/html".into()), Some("UTF-8".into()))
        );
    }

    #[test]
    fn directories_and_unknown_schemes_are_refused() {
        let client = Client::new();
        let dir = Url::from_file_path(std::env::temp_dir()).unwrap();
        assert!(client.fetch(&dir, Purpose::UserNavigation).is_err());
        assert!(matches!(
            client.fetch(&url("ftp://x/"), Purpose::UserNavigation),
            Err(FetchError::Scheme(_))
        ));
    }
}
