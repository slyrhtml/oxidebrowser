//! Tree construction: turns tokens into a [`Document`], supplying the elements
//! and end tags that HTML lets authors leave out.

use oxide_dom::{Attribute, Document, NodeData, NodeId};

use crate::tokenizer::{Token, Tokenizer};

/// Deepest element nesting. Further elements become siblings, so that later
/// tree walks cannot exhaust the stack on hostile input.
pub const MAX_DEPTH: usize = 256;

/// Parses a whole document. Never fails: errors are recovered from.
pub fn parse(input: &str) -> Document {
    build(input, false)
}

/// Like [`parse`], for a document whose scripts will run: the content of
/// `<noscript>` is then text, not markup.
pub fn parse_scripting(input: &str) -> Document {
    build(input, true)
}

fn build(input: &str, scripting: bool) -> Document {
    // The standard normalises newlines before tokenizing.
    let normalized;
    let input = if input.contains('\r') {
        normalized = input.replace("\r\n", "\n").replace('\r', "\n");
        &normalized
    } else {
        input
    };

    let mut builder = Builder::default();
    let mut tokenizer = Tokenizer::new(input);
    if scripting {
        tokenizer = tokenizer.with_scripting();
    }
    while let Some(token) = tokenizer.next_token() {
        builder.token(token);
    }
    builder.finish()
}

/// Parses markup as the contents of a `<body>`, which is where they are in
/// the document returned.
pub fn parse_fragment(input: &str) -> Document {
    parse(&format!("<body>{input}"))
}

#[derive(Default)]
struct Builder {
    doc: Document,
    /// Open elements, outermost first.
    open: Vec<NodeId>,
    html: Option<NodeId>,
    head: Option<NodeId>,
    body: Option<NodeId>,
    head_closed: bool,
    /// The next text token may start with a newline that must be dropped.
    skip_newline: bool,
}

pub(crate) fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "keygen"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn belongs_in_head(name: &str) -> bool {
    matches!(
        name,
        "base" | "link" | "meta" | "title" | "style" | "script" | "noscript" | "template"
    )
}

/// Start tags that end an open paragraph.
fn closes_p(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "center"
            | "details"
            | "dialog"
            | "dir"
            | "div"
            | "dl"
            | "dd"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hgroup"
            | "hr"
            | "li"
            | "main"
            | "menu"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "summary"
            | "table"
            | "ul"
    )
}

fn is_heading(name: &str) -> bool {
    matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

/// Elements that stop the search for something to close implicitly.
fn is_scope_boundary(name: &str) -> bool {
    matches!(
        name,
        "html" | "table" | "td" | "th" | "caption" | "button" | "object" | "marquee" | "template"
    )
}

impl Builder {
    fn finish(mut self) -> Document {
        self.ensure_body();
        self.doc
    }

    fn current(&self) -> NodeId {
        self.open.last().copied().unwrap_or(self.doc.root())
    }

    fn append(&mut self, child: NodeId) {
        let parent = self.current();
        // The parent is the document or an open element, and the child is new.
        let _ = self.doc.append_child(parent, child);
    }

    fn insert_element(&mut self, name: String, attributes: Vec<Attribute>) -> NodeId {
        while self.open.len() >= MAX_DEPTH {
            self.open.pop();
        }
        let void = is_void(&name);
        let id = self.doc.create_element(name, attributes);
        self.append(id);
        if !void {
            self.open.push(id);
        }
        id
    }

    /// Inside `<svg>`, `<path/>` is a whole element. Closes the one just made,
    /// which is any with an index of `before` or more.
    fn close_shape(&mut self, before: usize) {
        let made = self.open.last().is_some_and(|id| id.index() >= before);
        let drawing = self.open.iter().any(|&id| self.doc.tag(id) == Some("svg"));
        if made && drawing {
            self.open.pop();
        }
    }

    fn merge_attributes(&mut self, id: NodeId, attributes: Vec<Attribute>) {
        for a in attributes {
            if self
                .doc
                .element(id)
                .is_some_and(|e| e.attr(&a.name).is_none())
            {
                self.doc.set_attribute(id, &a.name, &a.value);
            }
        }
    }

    fn ensure_html(&mut self) -> NodeId {
        if let Some(html) = self.html {
            return html;
        }
        let html = self.insert_element("html".into(), Vec::new());
        self.html = Some(html);
        html
    }

    fn ensure_head(&mut self) {
        self.ensure_html();
        if self.head.is_none() {
            self.head = Some(self.insert_element("head".into(), Vec::new()));
        }
    }

    fn ensure_body(&mut self) {
        if self.body.is_some() {
            return;
        }
        self.ensure_head();
        self.close_head();
        self.body = Some(self.insert_element("body".into(), Vec::new()));
    }

    fn close_head(&mut self) {
        if !self.head_closed {
            self.head_closed = true;
            self.open.truncate(usize::from(self.html.is_some()));
        }
    }

    /// Index in `open` of the nearest element matching `wanted`, not looking
    /// past a boundary.
    fn find_open(
        &self,
        wanted: impl Fn(&str) -> bool,
        boundary: impl Fn(&str) -> bool,
    ) -> Option<usize> {
        for (index, &id) in self.open.iter().enumerate().rev() {
            let name = self.doc.tag(id).unwrap_or_default();
            if wanted(name) {
                return Some(index);
            }
            if boundary(name) {
                return None;
            }
        }
        None
    }

    fn close_if_open(&mut self, wanted: impl Fn(&str) -> bool, boundary: impl Fn(&str) -> bool) {
        if let Some(index) = self.find_open(wanted, boundary) {
            self.open.truncate(index);
        }
    }

    fn close_implied(&mut self, name: &str) {
        match name {
            "li" => self.close_if_open(
                |n| n == "li",
                |n| matches!(n, "ul" | "ol" | "menu") || is_scope_boundary(n),
            ),
            "dt" | "dd" => self.close_if_open(
                |n| matches!(n, "dt" | "dd"),
                |n| n == "dl" || is_scope_boundary(n),
            ),
            "option" => {
                self.close_if_open(|n| n == "option", |n| matches!(n, "select" | "optgroup"))
            }
            "optgroup" => self.close_if_open(|n| n == "optgroup", |n| n == "select"),
            "tr" => self.close_if_open(
                |n| n == "tr",
                |n| matches!(n, "table" | "tbody" | "thead" | "tfoot" | "html"),
            ),
            "td" | "th" => self.close_if_open(
                |n| matches!(n, "td" | "th"),
                |n| matches!(n, "tr" | "table" | "html"),
            ),
            "tbody" | "thead" | "tfoot" => self.close_if_open(
                |n| matches!(n, "tbody" | "thead" | "tfoot"),
                |n| matches!(n, "table" | "html"),
            ),
            "a" => self.close_if_open(|n| n == "a", is_scope_boundary),
            _ => {}
        }
        if closes_p(name) {
            self.close_if_open(|n| n == "p", is_scope_boundary);
        }
        if is_heading(name) && self.doc.tag(self.current()).is_some_and(is_heading) {
            self.open.pop();
        }
    }

    fn token(&mut self, token: Token) {
        let skip_newline = std::mem::take(&mut self.skip_newline);
        match token {
            Token::Doctype(name) => {
                if self.html.is_none() {
                    let id = self.doc.create_doctype(name);
                    self.append(id);
                }
            }
            Token::Comment(text) => {
                let id = self.doc.create_comment(text);
                self.append(id);
            }
            Token::Text(mut text) => {
                if skip_newline && text.starts_with('\n') {
                    text.remove(0);
                }
                self.text(&text);
            }
            Token::Start {
                name,
                attributes,
                self_closing,
            } => {
                let before = self.doc.len();
                self.start(name, attributes);
                if self_closing {
                    self.close_shape(before);
                }
            }
            Token::End(name) => self.end(&name),
        }
    }

    fn text(&mut self, text: &str) {
        let is_space = |c: char| c.is_ascii_whitespace();
        let in_body = self.body.is_some();
        // Text inside a head element such as <title> stays there.
        let in_head_element = !in_body
            && self.open.len() > usize::from(self.html.is_some()) + usize::from(!self.head_closed);
        let text = if in_body || in_head_element {
            text
        } else {
            let rest = text.trim_start_matches(is_space);
            // Whitespace between head elements is part of the tree.
            if self.head.is_some() {
                self.add_text(&text[..text.len() - rest.len()]);
            }
            if rest.is_empty() {
                return;
            }
            self.ensure_body();
            rest
        };
        self.add_text(text);
    }

    /// Appends to the current element, joining adjacent text.
    fn add_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let parent = self.current();
        if let Some(&last) = self.doc.children(parent).last()
            && self.doc.append_text(last, text)
        {
            return;
        }
        let id = self.doc.create_text(text);
        self.append(id);
    }

    fn start(&mut self, name: String, attributes: Vec<Attribute>) {
        match name.as_str() {
            "html" => {
                let html = self.ensure_html();
                self.merge_attributes(html, attributes);
                return;
            }
            "head" => {
                if self.head.is_none() {
                    self.ensure_html();
                    self.head = Some(self.insert_element(name, attributes));
                }
                return;
            }
            "body" => {
                if let Some(body) = self.body {
                    self.merge_attributes(body, attributes);
                } else {
                    self.ensure_head();
                    self.close_head();
                    self.body = Some(self.insert_element(name, attributes));
                }
                return;
            }
            _ => {}
        }
        if self.body.is_none() && belongs_in_head(&name) {
            if !self.head_closed {
                self.ensure_head();
            }
        } else {
            self.ensure_body();
        }
        self.close_implied(&name);
        // Table rows outside a row group get the implied <tbody>.
        if name == "tr" && self.doc.tag(self.current()) == Some("table") {
            self.insert_element("tbody".into(), Vec::new());
        }
        self.skip_newline = matches!(name.as_str(), "pre" | "textarea" | "listing");
        self.insert_element(name, attributes);
    }

    fn end(&mut self, name: &str) {
        match name {
            // Closing these early would only misplace trailing content.
            "html" | "body" => {}
            "head" => self.close_head(),
            "br" => self.start("br".into(), Vec::new()),
            "p" => {
                if self.find_open(|n| n == "p", is_scope_boundary).is_none() {
                    self.start("p".into(), Vec::new());
                }
                self.close_if_open(|n| n == "p", is_scope_boundary);
            }
            _ if is_heading(name) => self.close_if_open(is_heading, is_scope_boundary),
            _ => {
                let table_part = matches!(
                    name,
                    "table" | "tbody" | "thead" | "tfoot" | "tr" | "td" | "th" | "caption"
                );
                self.close_if_open(
                    |n| n == name,
                    |n| n == "html" || n == "body" || (!table_part && is_scope_boundary(n)),
                );
            }
        }
        debug_assert!(matches!(self.doc.data(self.doc.root()), NodeData::Document));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compact form of the tree: `tag(child child)`, text in quotes.
    fn dump(doc: &Document, id: NodeId) -> String {
        let children = || {
            doc.children(id)
                .iter()
                .map(|&c| dump(doc, c))
                .collect::<Vec<_>>()
                .join(" ")
        };
        match doc.data(id) {
            NodeData::Document => children(),
            NodeData::Doctype { name } => format!("!{name}"),
            NodeData::Comment(text) => format!("<!{text}>"),
            NodeData::Text(text) => format!("{text:?}"),
            NodeData::Element(e) if doc.children(id).is_empty() => e.name.clone(),
            NodeData::Element(e) => format!("{}({})", e.name, children()),
        }
    }

    /// The contents of <body>.
    fn body(input: &str) -> String {
        let doc = parse(input);
        let body = doc.elements_by_tag("body").next().unwrap();
        doc.children(body)
            .iter()
            .map(|&c| dump(&doc, c))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn supplies_the_document_skeleton() {
        let doc = parse("");
        assert_eq!(dump(&doc, doc.root()), "html(head body)");
        let doc = parse("<!doctype html>\n<title>T</title>\n<p>x");
        assert_eq!(
            dump(&doc, doc.root()),
            r#"!html html(head(title("T") "\n") body(p("x")))"#
        );
    }

    #[test]
    fn head_elements_stay_in_the_head() {
        let doc = parse("<head><meta charset=utf-8><style>a{}</style></head><body>x</body></html>");
        assert_eq!(
            dump(&doc, doc.root()),
            r#"html(head(meta style("a{}")) body("x"))"#
        );
    }

    #[test]
    fn implied_end_tags() {
        assert_eq!(body("<p>a<p>b<div>c</div>"), r#"p("a") p("b") div("c")"#);
        assert_eq!(
            body("<ul><li>a<li>b<ul><li>c</ul></ul>"),
            r#"ul(li("a") li("b" ul(li("c"))))"#
        );
        assert_eq!(body("<h1>a<h2>b</h1>c"), r#"h1("a") h2("b") "c""#);
        assert_eq!(
            body("<dl><dt>a<dd>b<dt>c</dl>"),
            r#"dl(dt("a") dd("b") dt("c"))"#
        );
        assert_eq!(
            body("<table><tr><td>a<td>b<tr><td>c</table>d"),
            r#"table(tbody(tr(td("a") td("b")) tr(td("c")))) "d""#
        );
    }

    #[test]
    fn recovers_from_bad_nesting() {
        assert_eq!(body("a</div></b>b"), r#""ab""#);
        assert_eq!(body("<div><span>a</div>b"), r#"div(span("a")) "b""#);
        assert_eq!(body("a</p>b</br>"), r#""a" p "b" br"#);
        assert_eq!(body("<a>x<a>y"), r#"a("x") a("y")"#);
    }

    #[test]
    fn void_elements_and_pre() {
        assert_eq!(body("<br/><img src=a>x<hr>"), r#"br img "x" hr"#);
        assert_eq!(
            body("<pre>\r\nline1\r\nline2</pre>"),
            r#"pre("line1\nline2")"#
        );
    }

    #[test]
    fn nesting_depth_is_bounded() {
        let doc = parse(&"<div>".repeat(100_000));
        let deepest = doc
            .elements_by_tag("div")
            .map(|d| doc.ancestors(d).count())
            .max()
            .unwrap();
        assert!(deepest <= MAX_DEPTH + 1, "{deepest}");
    }

    #[test]
    fn self_closing_tags_count_only_inside_svg() {
        let doc = parse("<div/><svg><path/><g><circle /></g></svg><p>x</p>");
        let parent = |tag: &str| {
            let node = doc.elements_by_tag(tag).next().unwrap();
            doc.tag(doc.parent(node).unwrap()).unwrap().to_owned()
        };
        // The `div` stays open, as HTML says.
        assert_eq!(parent("svg"), "div");
        assert_eq!(parent("path"), "svg");
        assert_eq!(parent("g"), "svg");
        assert_eq!(parent("circle"), "g");
    }
}
