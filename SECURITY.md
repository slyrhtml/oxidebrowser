# Security

**Oxide is not safe for everyday or sensitive browsing.** It has no sandbox, no
process isolation and no security review.

## Threat model

Treat as hostile: every page, subresource, redirect, downloaded file and, later,
every extension and every instruction produced by an AI model. Web content must
never reach privileged browser capabilities.

## Required before sensitive browsing

- Origin model, same-origin policy, CORS, CSP and mixed-content blocking
- Cookie handling with partitioning
- Process isolation and per-platform sandboxing
- Secure credential storage and signed updates
- Independent security testing and fuzzing of parsers

## In place today

- `unsafe` is forbidden in Oxide's own crates. Dependencies do contain `unsafe`.
- A test blocks known engine and webview crates.

## Reporting a vulnerability

Use GitHub's private vulnerability reporting on this repository. Do not put
exploit details in a public issue.
