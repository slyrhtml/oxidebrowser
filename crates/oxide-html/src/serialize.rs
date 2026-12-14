//! A tree written back as markup, as `innerHTML` gives it.

use oxide_dom::{Document, NodeData, NodeId};

use crate::tree::is_void;

fn escape(into: &mut String, text: &str, in_attribute: bool) {
    for c in text.chars() {
        match c {
            '&' => into.push_str("&amp;"),
            '\u{a0}' => into.push_str("&nbsp;"),
            '"' if in_attribute => into.push_str("&quot;"),
            '<' if !in_attribute => into.push_str("&lt;"),
            '>' if !in_attribute => into.push_str("&gt;"),
            c => into.push(c),
        }
    }
}

/// The markup of `node` and what is in it, or of its children only.
pub fn serialize(doc: &Document, node: NodeId, with_itself: bool) -> String {
    let mut out = String::new();
    // Nodes still to open, and elements still to close. No recursion, since a
    // tree built by a script may be of any shape.
    enum Step {
        Open(NodeId),
        Close(NodeId),
    }
    let mut steps: Vec<Step> = if with_itself {
        vec![Step::Open(node)]
    } else {
        doc.children(node)
            .iter()
            .rev()
            .copied()
            .map(Step::Open)
            .collect()
    };
    while let Some(step) = steps.pop() {
        match step {
            Step::Close(node) => {
                if let Some(tag) = doc.tag(node) {
                    out.push_str("</");
                    out.push_str(tag);
                    out.push('>');
                }
            }
            Step::Open(node) => match doc.data(node) {
                NodeData::Element(element) => {
                    out.push('<');
                    out.push_str(&element.name);
                    for attribute in &element.attributes {
                        out.push(' ');
                        out.push_str(&attribute.name);
                        out.push_str("=\"");
                        escape(&mut out, &attribute.value, true);
                        out.push('"');
                    }
                    out.push('>');
                    if !is_void(&element.name) {
                        steps.push(Step::Close(node));
                        let children = doc.children(node).iter().rev();
                        steps.extend(children.copied().map(Step::Open));
                    }
                }
                NodeData::Text(text) => {
                    let raw = doc
                        .parent(node)
                        .and_then(|p| doc.tag(p))
                        .is_some_and(|tag| matches!(tag, "script" | "style"));
                    if raw {
                        out.push_str(text);
                    } else {
                        escape(&mut out, text, false);
                    }
                }
                NodeData::Comment(text) => {
                    out.push_str("<!--");
                    out.push_str(text);
                    out.push_str("-->");
                }
                NodeData::Doctype { name } => {
                    out.push_str("<!DOCTYPE ");
                    out.push_str(name);
                    out.push('>');
                }
                NodeData::Document => {
                    let children = doc.children(node).iter().rev();
                    steps.extend(children.copied().map(Step::Open));
                }
            },
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_goes_out_as_it_came_in() {
        let source = "<p class=\"a\" title=\"x &amp; &quot;y&quot;\">1 &lt; 2<br><em>&amp;</em></p>\
                      <script>a < b && c</script><!--note-->";
        let doc = crate::parse_fragment(source);
        let body = doc.elements_by_tag("body").next().unwrap();
        assert_eq!(serialize(&doc, body, false), source);
        let p = doc.elements_by_tag("em").next().unwrap();
        assert_eq!(serialize(&doc, p, true), "<em>&amp;</em>");
    }
}
