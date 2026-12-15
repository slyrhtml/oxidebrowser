# Compatibility

Status words: **implemented**, **partial**, **planned**, **unsupported**.

| Area | Status |
|---|---|
| Document tree | partial: nodes, attributes, mutation, selector queries |
| Character encodings | implemented via `encoding_rs`: BOM, HTTP charset, `<meta>` prescan |
| HTML parsing | partial, see below |
| CSS parsing and cascade | partial, see below |
| Layout | partial: block flow, inline text, lists, floats, flexbox, grid, tables, images, SVG, form controls, positioning, overflow; see below |
| Networking | partial: HTTP/1.1, HTTPS, `file:`, `data:`; no cookies or cache |
| Forms | partial, see below |
| JavaScript | partial: a subset, off in pages unless turned on, see below |
| Web APIs | partial: a small DOM, events and timers, see below |
| Media, DRM | unsupported |

## JavaScript

Pages run no scripts unless asked to: start Oxide with `--javascript`, or tick
"Run JavaScript" in the settings and reload. `oxide --script file.js` runs
script files without a window, and a `.mjs` file as a module; they have no
`document`, `window` or timers.

**The language.** The expressions and statements of ES5 with labels, getters and
setters, `let` and `const` (each turn of a loop has its own), arrow functions,
template literals, default and rest parameters, spread, shorthand and computed
keys, methods, `**`, `?.`, `??`, the logical assignments, `"use strict"`,
closures, `this`, prototypes, `new`, `instanceof` and exceptions. Destructuring
of arrays and objects, with defaults and rest. Classes, with `extends`, `super`,
getters, setters, public and private fields and methods, static members and
`#name in`. Tagged templates and `String.raw`. `async` functions, arrows
and methods, and `await` inside them. Modules: every form of `import` and
`export` with live bindings and cycles, `import()` and `import.meta.url`.

**Regular expressions**, matched by Oxide's own backtracking engine: classes,
greedy and lazy repeats, groups (named ones too), back references, lookahead,
lookbehind, `\b`, and the flags `d g i m s u y`. `exec`, `test`, `source`,
`flags`, `lastIndex`, and `match`, `matchAll`, `replace`, `replaceAll`, `split`
and `search` on strings. Not supported, and thrown as a `SyntaxError`: the `v`
flag, `\p{...}` and groups that change flags. Ignoring case uses one-to-one case
mappings, which is close to the standard's folding and not the same. A bad
pattern is reported when the script reaches it, not before it runs, and
`matchAll` finds every match at once, then gives them out one by one.

**Built in.** `Object`, `Function` (`call`, `apply`, `bind`), `Array`, `String`,
`Number`, `Boolean`, `Math`, `Error` and its four usual kinds, `parseInt`,
`parseFloat`, `isNaN`, `isFinite`, `JSON`, `Promise`, `Map`, `Set`, `WeakMap`, `WeakSet`,
`Date`, `queueMicrotask` and `console`. These are not complete.

**Dates.** `new Date()` from nothing, a number, a date, a string or parts, `Date()`,
`Date.now`, `Date.parse`, `Date.UTC`, every getter and setter and `toJSON`,
`toISOString`, `toString` and its kin. There is no time zone data, so
**local time is UTC**: `getHours` and `getUTCHours` agree and
`getTimezoneOffset` is 0. Strings are read as ISO 8601 (`2026-12-15`,
`2026-12-15T12:00:00+05:00`, with `Z` or a zone, `T` or a space), or as
`toString` and `toUTCString` write them, or as `Dec 15, 2026 3:30 PM`,
`15 December 2026` or `12/15/2026` (month first) are written; anything else is
`NaN`. This reading is Oxide's own and is looser in places and stricter in
others than any browser's, and there is no guarantee that odd strings come out
as they do there. `toLocaleString` and its two kin write as US English does
(`12/15/2026, 3:30:00 PM`) and ignore the locale and options they are given.
`Intl` and `getYear` are missing.

**Maps and sets** keep entries in the order added and treat keys as the standard
does (`NaN` is one key, `-0` is `0`). They can be looped over with `of`, spread,
destructured and given to `Array.from`, `Object.fromEntries` and the
constructors, and a loop sees entries added while it runs. `keys`, `values`
and `entries` give iterators. The newer set methods (`union` and the like) and `Map.groupBy` are
missing. Weak collections hold only objects, and as nothing is garbage
collected, they hold their keys as long as the realm lives. `new Map(entries)`
puts entries in itself, not through a `set` a subclass has replaced.

**Symbols and iterators.** `Symbol()` with its `description`, `Symbol.for` and
`keyFor`, symbols as the names of properties (kept out of `Object.keys`,
`for…in`, `JSON.stringify` and `getOwnPropertyNames`, and found by
`getOwnPropertySymbols`, spread and `Object.assign`), and the well-known
`Symbol.iterator`, `asyncIterator`, `toPrimitive` and `toStringTag`; the
others (`hasInstance`, `species`, `isConcatSpreadable` and so on) are missing,
and so is `Symbol.prototype[Symbol.toPrimitive]`. A script can write its own
iterable: `for…of`, spread, array destructuring, `Array.from`,
`Object.fromEntries`, `Promise.all` and the `Map` and `Set` constructors call
`[Symbol.iterator]`, then `next`, and `return` when a loop is left early or a
pattern takes less than there is. Arrays, strings, `arguments`, maps and sets
and the iterators the engine makes are walked without calling anything, so a
script that replaces `Array.prototype[Symbol.iterator]` does not change how
arrays are looped over. Arrays, maps, sets, strings and `matchAll` give
iterators with `next` and `[Symbol.iterator]`; the helper methods of the newer
standard (`map`, `filter`, `take` and the like on iterators) are missing. A
symbol is held under a made-up name of four code units that begins with two
noncharacters, so a script that writes such a name by hand reaches the symbol's
properties.

**Missing.** `eval` and the `Function` constructor.

**Not read at all**, and reported as such: generators, `for await`, `await`
outside an `async` function (in a module too), import attributes, `with`,
`BigInt`, `static` blocks, `new.target`, escapes in identifiers, `super` in object literals, assigning to `super.name`,
and `await` in a pattern, a class's heading or keys, or what `delete` is
applied to.

**Differs from the standard.** Some errors required before a script runs, such
as a `let` name declared twice in a function, are not reported. `arguments` does
not follow later changes to parameters. Arrays stop at 4,000,000 elements.
Errors have no `stack`. `localeCompare` compares code units. `super()` must be
written in the constructor itself, not in an arrow inside it, and an arrow made
before it does not see `this`. JSON may be nested 500 deep. Queued jobs, such as
what a promise runs, wait for the whole of a script, event or timer, so they do
not run between two listeners of one event. `Promise.prototype.then` always
makes a plain `Promise`.

**Limits.** A `--script` run is stopped after 100 million statements and
expressions, or when about 256 MB is held. Nothing is garbage collected, so every object a
script makes is held until the realm is dropped, and a long loop that makes
objects ends at that limit. Calls nest up to 5,000 deep, fewer through
built-ins that call back and far fewer through `async` functions: about 900 in a
debug build.

On 14 December 2026 the parser read 32 of 36 scripts: all 8 popular libraries
and 24 of 28 scripts from MDN, GitHub, Tailwind, rust-lang.org and Wikipedia,
some of them modules. Of the other four, two stop at generators, one at
`for await` and one at `await` outside a function. Those scripts have only
been read, never run. Test262 has not been run.

### In a page

Inline and external classic scripts run in document order after the whole page
is parsed. Then come those marked `defer` or `async` and the module scripts, in
the order written, then `DOMContentLoaded` and `load`. `nomodule` scripts are
skipped.

**Modules.** `<script type=module>`, inline or with `src`. A module's imports
are all fetched before any of it runs, one after another, and each module runs
once. An address has to be relative (`/`, `./`, `../`) or whole: there are no
import maps, so bare names such as `import "react"` fail. CORS is not checked.
`import()` fetches only while the page loads; in an event handler or timer
afterwards it can give only a module the page already has.

**What scripts have.** `document` with `getElementById`, `querySelector(All)`,
`getElementsByTagName` and `ClassName`, `createElement`, `createTextNode`,
`title`, `body`, `head` and `documentElement`. Nodes can be walked, added, moved,
removed and cloned. Elements have `textContent`, `innerHTML`, `outerHTML`,
attributes, `classList`, `style`, `matches`, `closest`, `click()`, `value`,
`checked` and the common reflected properties. There are `setTimeout`,
`setInterval`, `requestAnimationFrame`, `innerWidth`, `innerHeight`, `location`,
`navigator`, `alert`, and a `localStorage` that lasts as long as the page.

**Events.** `click`, `input`, `change`, `submit`, `keydown`,
`DOMContentLoaded`, `load` and events a script makes itself, with capture,
bubbling, `preventDefault` and `stopPropagation`, through `addEventListener` or
`on...` properties and attributes. `keydown` is sent only to a focused form
control, and only for keys that act on it (Enter, Backspace, the arrows and the
like), not for typed characters. There are no mouse movement, focus, scroll,
resize, `keyup` or `keypress` events.

**Missing or different.**

- Scripts cannot load anything (no `fetch` or `XMLHttpRequest`), go to another
  address, submit a form themselves, or keep cookies. `confirm` answers no and
  `prompt` nothing.
- No `document.write`.
- Lists of nodes are arrays of what was there when asked, not live collections.
- Scripts, images and linked stylesheets that a script adds are not loaded.
  `<style>` elements it adds or changes do apply.

**Limits.** At most 64 scripts and 4 MB of script a page, external ones up to
2 MB each. Modules come on top of that: up to 512 and 8 MB of them, and none
fetched after 20 seconds. A script is stopped after 20 million
statements and expressions while loading, and a handler or round of timers
after 5 million; a page stopped three times gets no more. A page may hold 128 MB and add 100,000 nodes. With nothing collected, a
page left open with busy timers will in time reach the memory limit. Timers of
tabs that are not shown wait until they are. Handlers run on the window's own
thread, so a slow one freezes it until it ends or is stopped.

This has been tried on Oxide's own test pages, not on real sites.

## HTML parser

Implemented: tags, attributes, comments, doctypes, raw text elements, all named
and numeric character references, implied `html`/`head`/`body`/`tbody`, common
implied end tags, recovery from stray end tags, nesting capped at 256 levels and
512 attributes per element.

Not implemented: the adoption agency algorithm (mis-nested formatting elements),
table foster parenting, `<template>` contents, SVG and MathML namespaces, script
escape states, quirks mode. Inside `<svg>`, a tag ending in `/>` closes its
element.

No web-platform conformance suite has been run.

## CSS

Computing a property does not mean it is drawn yet; that depends on layout.

- **Selectors:** type, universal, id, class, attribute (all operators), the four
  combinators, `:root`, `:link`, `:empty`, `:first/last/only-child`,
  `:nth-*`, and `:not`, `:is`, `:where` and `:has` with whole selectors inside,
  nested up to three deep. `:has` may not be put inside another. Interaction
  states, `:visited`, `:host` and pseudo-elements other than `::before` and
  `::after` parse but never match.
- **Nesting:** style rules, `@media`, `@supports` and `@layer` nested in a style
  rule, with `&` or a leading combinator. Under a list of parents, `&` counts
  towards the three-deep limit above. A nested rule whose selector comes to more
  than 256 parts with its parents written out is skipped.
- **Generated content:** `::before` and `::after` with `content` made of
  strings, `attr()` and quote marks, and the quotes around `<q>`. Counters and
  pictures in `content` are not supported, and such a rule adds nothing. Glyphs
  from icon fonts are left out, since web fonts are not loaded. Images, form
  controls other than `<button>` and `<br>` get no generated boxes. A generated
  box is never laid out as a table or a flex container.
- **Cascade:** origin, importance, specificity, order, `style` attribute,
  cascade layers (`@layer`), `inherit`, `initial`, `unset`, custom properties and
  `var()`. `revert` acts like `unset`, and `revert-layer` is ignored.
- **Media queries:** types, width and height (also in the `width >= 600px`
  form), orientation, color scheme, reduced motion, and `and`, `or` and `not`.
  `hover`, `pointer`, `forced-colors`, contrast and transparency preferences
  answer as for a desktop screen with a mouse. Other features never match.
- **`@supports`:** declarations and `selector()`, with `and`, `or` and `not`. A
  declaration counts as supported if Oxide reads its value, which does not mean
  that it draws it. Custom properties and values using `var()` always count.
- **Container queries:** `@container` with a name, width and height conditions
  and `orientation`, and `container`, `container-type` and `container-name`.
  The page is laid out up to four times, so containers nested more than three
  deep may be answered from an earlier layout. `style()` queries and the `cq*`
  units are not supported.
- **Logical properties:** sizes, margins, padding, borders and insets named
  `inline` and `block`, always for left-to-right, top-to-bottom text. Logical
  corner radii are not read.
- **Properties:** display, visibility, color, background color, font (size,
  weight, style, generic family), line-height, text alignment, decoration and
  transform and indent, `appearance: none`, white-space, list style, margin, padding, border, border-radius,
  width, height, min/max width and height, box-sizing, `opacity: 0`, position,
  offsets and `inset`, `z-index`, overflow, float, clear and
  `display: inline-block`, and the flexbox properties including `gap` and
  `order`, `border-collapse`, `border-spacing` and, on cells, `vertical-align`,
  and in SVG `fill`, `stroke` and the properties that go with them.
- **`display: contents`:** the element gets no box and its children take its
  place. Images and form controls given it are hidden. A fragment link to such
  an element may not scroll to it when it sits in a flex or grid container.
- **Transforms:** movement only: `translate()` and `matrix()` in `transform`,
  and the `translate` property, with percentages of the box. A box scaled to
  nothing is hidden. Turning, skewing and resizing are not drawn, and
  `transform-origin` is ignored. A transformed box holds its absolutely
  positioned descendants and stacks them with itself, but fixed descendants are
  still placed against the window. Transforms on inline text do nothing.
- **Units:** px, em, rem, ex, ch, %, viewport units, absolute units, and
  `calc()`, `min()`, `max()` and `clamp()` on lengths. A mix of percentages and
  pixels is kept for layout; combinations that do not reduce to one value with a
  floor and a ceiling are ignored, and table columns ignore mixed widths.
- **Unsupported:** `vertical-align` outside table
  cells, transitions, animations, `@import`, `@font-face`, `@keyframes`.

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

Grid: templates with lengths, percentages, `fr`, `auto`, `min-content`,
`max-content`, `minmax()`, `fit-content()` and `repeat()`, including
`auto-fill` and `auto-fit`; named areas; placement by line number, span or area
name; automatic placement by row or column, with `dense`; implicit tracks; gaps
and alignment. Lines can be named, except inside an automatic `repeat()`; subgrid is
unsupported. Sizing is
simplified: an item spanning tracks shares what it needs equally between them.
A column does not grow past the room it has for content that can scroll or be
cut off.
`dense` is ignored past 2000 items.

Tables: automatic column widths, `colspan`, `rowspan`, captions, header and
footer groups, and the old presentational attributes. A table grows to satisfy
percentage columns. `<center>` and `align` place narrower child boxes as well as
lines of text. Border collapsing is
approximated by dropping doubled edges. Column elements and fixed table layout
are ignored. Pages without a doctype get one quirk, that tables reset inherited
text styles; other quirks mode behavior is not implemented.

Positioning: relative, absolute and fixed boxes, painted in stacking order. A
sticky box is treated as static. Offsets on inline elements are ignored.

Overflow: `hidden` and `clip` cut content off. `auto` and `scroll` boxes scroll
with the wheel, but not with the keyboard, and fragment links do not scroll
them. Clipping ignores rounded corners. Overflow on `html` and `body` is ignored.

Background images: `url()` images on boxes and on the page, in several layers,
with `background-image`, `-position`, `-size`, `-repeat` and the `background`
shorthand. They load once a layout shows a box that uses them, at most 200 per
page. Not supported: images behind inline elements (such as icons after a
link), `background-attachment`, `-origin`, `-clip`, `-position-x` and
`-position-y`; `space` and `round` tile like `repeat`.

Gradients: `linear-gradient()`, `radial-gradient()` and their repeating forms,
with angles, sides and corners, shapes and sizes, color stops and hints. Conic
gradients are not supported. A hard edge between colors is softened by up to
1/1024 of the gradient's length, a color hint is approximated by two straight
blends, and at most 2000 differently shaped gradients are drawn on one page.

`border-radius` clips background images, gradients and `<img>`, though not the
contents of an `overflow: hidden` box.

Images: PNG, JPEG, the first frame of GIF, WebP and SVG, with intrinsic sizing,
aspect ratio and size limits. They load after the page is shown, at most 200 per
page and 256 MiB of pixels, and are scaled down past 4096 pixels. AVIF,
`object-fit`, masks and `<picture>` sources are not
supported; an image that cannot be shown shows its `alt` text. Rounded
borders use one width and color; square ones whose edges differ in color meet
on a diagonal, so triangles made of borders draw. Dashed and dotted borders draw
solid. There is
no justification, bidirectional paragraph layout, or selection and copy.

## SVG

In image files, backgrounds and `<svg>` elements. Drawn: paths, rectangles,
circles, ellipses, lines, polylines and polygons; groups, nested `<svg>`,
`<use>`, `<symbol>` and `<switch>` (its first child); fills and strokes with
both fill rules, opacity, dashes, caps and joins; linear and radial gradients;
the `transform` attribute, `viewBox` and `preserveAspectRatio`. Styles come from
attributes, `style`, `<style>` and, for elements in a page, the page's
stylesheets.

Not drawn: text, pictures inside pictures, clipping, masks, patterns, markers,
filters, animation, the CSS `transform` property on shapes, the focal point of a
radial gradient, and anything in another file that `<use>` points to. Compressed
`.svgz` files are not unpacked. Links inside a picture cannot be clicked. A
group's opacity is applied to each of its shapes, so overlaps show through.

Sizing differs from other browsers in two places. An `<svg>` element with a
`viewBox` but no width or height takes the size of the `viewBox` instead of
filling its container. A picture without a `viewBox` is stretched with its size
in image files and backgrounds, and when only percentages size it.

A picture is drawn at twice its size on the page, at most 2048 pixels on a side,
so it softens if zoomed far beyond that. One page gets at most 1000 `<svg>`
elements and 192 MiB of drawn pixels.

## Forms

Controls: text-like inputs (including password), `textarea`, checkbox, radio,
`select`, and submit, reset and plain buttons. Labels, `disabled`, `readonly`,
`maxlength`, `placeholder` and the `form` attribute work. A closed `<details>`
shows only its `<summary>`, which opens and closes it by mouse or keyboard; one
with no `<summary>` gets no default one. Forms are sent
URL-encoded by GET or POST, by a button or by Enter.

Missing:

- Validation (`required`, `pattern` and the rest is not checked).
- Selection, copying out of a field, undo, and placing the caret with the mouse:
  a click puts it at the end, and the arrow keys move it.
- Input methods for composing text, such as for Chinese or Japanese.
- File, color and range inputs, multipart uploads, `select multiple` and
  `autofocus`.
- Keeping what was typed when going back or reloading. A posted form is not sent
  again; going back or reloading fetches its address with GET.
- With JavaScript off, buttons that only a script would act on say so.

## Networking

GET, and POST for forms. Redirects (including `<meta http-equiv=refresh>` with
no delay; a delayed one is ignored), gzip, 30 second timeout, 10 MiB per resource, 256
linked stylesheets or 24 MiB of CSS per page (`@import` is not followed). Web pages cannot link to or load `file:` URLs, and HTTPS
pages cannot load HTTP stylesheets, scripts or images, or send forms to HTTP. No cookies, caching, HTTP/2, HTTP/3, CORS
or CSP.
