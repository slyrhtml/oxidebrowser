# Compatibility

Status words: **implemented**, **partial**, **planned**, **unsupported**.

| Area | Status |
|---|---|
| Document tree | partial: nodes, attributes, mutation, simple queries; no events |
| Character encodings | implemented via `encoding_rs`: BOM, HTTP charset, `<meta>` prescan |
| HTML parsing | partial, see below |
| CSS | planned |
| Layout | planned |
| Networking | planned |
| JavaScript | unsupported |
| Web APIs | unsupported |
| Media, DRM | unsupported |

## HTML parser

Implemented: tags, attributes, comments, doctypes, raw text elements, all named
and numeric character references, implied `html`/`head`/`body`/`tbody`, common
implied end tags, recovery from stray end tags, nesting capped at 256 levels and
512 attributes per element.

Not implemented: the adoption agency algorithm (mis-nested formatting elements),
table foster parenting, `<template>` contents, SVG and MathML namespaces, script
escape states, quirks mode.

No web-platform conformance suite has been run.
