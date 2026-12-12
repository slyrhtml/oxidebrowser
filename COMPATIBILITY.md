# Compatibility

Status words: **implemented**, **partial**, **planned**, **unsupported**.

| Area | Status |
|---|---|
| Document tree | partial: nodes, attributes, mutation, simple queries; no events |
| Character encodings | implemented via `encoding_rs`: BOM, HTTP charset, `<meta>` prescan |
| HTML parsing | partial, see below |
| CSS parsing and cascade | partial, see below |
| Layout | partial: block flow, inline text, lists, floats, flexbox, tables, images, positioning, overflow; see below |
| Networking | partial: HTTP/1.1, HTTPS, `file:`, `data:`; no cookies or cache |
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

## CSS

Computing a property does not mean it is drawn yet; that depends on layout.

- **Selectors:** type, universal, id, class, attribute (all operators), the four
  combinators, `:root`, `:link`, `:empty`, `:first/last/only-child`,
  `:nth-*`, `:not`, `:is`, `:where` (simple arguments only). Interaction states,
  `:visited` and pseudo-elements parse but never match.
- **Cascade:** origin, importance, specificity, order, `style` attribute,
  `inherit`, `initial`, `unset`, custom properties and `var()`. `revert` acts
  like `unset`.
- **Media queries:** types, width, height, orientation, color scheme, reduced
  motion. Other features and range syntax never match.
- **Properties:** display, visibility, color, background color, font (size,
  weight, style, generic family), line-height, text alignment, decoration and
  transform, white-space, list style, margin, padding, border, border-radius,
  width, height, min/max width and height, box-sizing, `opacity: 0`, position,
  offsets and `inset`, `z-index`, overflow, float, clear and
  `display: inline-block`, and the flexbox properties including `gap` and
  `order`, `border-collapse`, `border-spacing` and, on cells, `vertical-align`.
- **Units:** px, em, rem, ex, ch, %, viewport units, absolute units.
- **Unsupported:** grid (laid out as blocks), `vertical-align` outside table
  cells, transforms, transitions, animations, `calc()`, background
  images, `@import`, `@supports`, `@font-face`, `@keyframes`, CSS nesting.

## Layout and painting

Implemented: block flow with margin collapsing, the box model, auto margins,
width limits, line breaking (spaces, hyphens, CJK), text alignment, preserved
white space, list markers, backgrounds, borders, rounded corners, underline and
line-through.

Floats: text wraps around them, `clear` moves past them, and boxes such as
`overflow: hidden` ones contain and avoid them. `inline-block` boxes shrink to
fit and sit on the text baseline.

Flexbox: rows and columns, reversing and wrapping, growing and shrinking,
justification, alignment, auto margins and gaps. Baseline alignment behaves as
`start`, and the automatic minimum height of an item in a column is approximate.

Tables: automatic column widths, `colspan`, `rowspan`, captions, header and
footer groups, and the old presentational attributes. Border collapsing is
approximated by dropping doubled edges. Column elements and fixed table layout
are ignored. Pages without a doctype get one quirk, that tables reset inherited
text styles; other quirks mode behavior is not implemented.

Positioning: relative, absolute and fixed boxes, painted in stacking order. A
sticky box is treated as static. Offsets on inline elements are ignored.

Overflow: `hidden` and `clip` cut content off. `auto` and `scroll` boxes scroll
with the wheel, but not with the keyboard, and fragment links do not scroll
them. Clipping ignores rounded corners. Overflow on `html` and `body` is ignored.

Images: PNG, JPEG, the first frame of GIF, and WebP, with intrinsic sizing,
aspect ratio and size limits. They load after the page is shown, at most 200 per
page and 256 MiB of pixels, and are scaled down past 4096 pixels. SVG, AVIF,
background images, `object-fit`, masks and `<picture>` sources are not
supported; an image that cannot be shown shows its `alt` text. Inputs show
their value in brackets. Rounded
borders use one width and color. Dashed and dotted borders draw solid. There is
no justification, bidirectional paragraph layout, or selection and copy.

## Networking

GET only. Redirects, gzip, 30 second timeout, 10 MiB per resource, 32
stylesheets per page. Web pages cannot link to or load `file:` URLs, and HTTPS
pages cannot load HTTP stylesheets. No cookies, caching, HTTP/2, HTTP/3, CORS
or CSP.
