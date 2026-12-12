# ADR 0004: A blocking HTTP client on a few worker threads

Status: accepted for now.

`ureq` with `rustls` and the operating system's certificate verifier, called
from four loader threads, instead of Tokio with Hyper. It is much smaller, and
page loads do not yet need thousands of concurrent streams.

Revisit for HTTP/2, parallel subresources or a separate network process.
`oxide-network` is the only crate that knows which client is used.
