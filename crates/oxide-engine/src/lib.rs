//! Oxide Engine: loads a page and turns it into a display list.
//!
//! [`Engine::load`] and [`Engine::load_images`] block on the network and belong
//! on a worker thread.
//! [`Page::render`] is CPU work that depends on the viewport and fonts, and is
//! run again when either changes. Nothing here depends on a window or GPU.

mod forms;
mod images;

use std::collections::{HashMap, HashSet};

use oxide_css::{MediaList, Stylesheet, tokenize};
use oxide_dom::{Document, forms::FormState};
use oxide_network::{Client, FetchError, Purpose, Response};

pub use forms::{Effect, Key, Submission};
pub use images::ImageRequest;
pub use oxide_css::MediaContext;
pub use oxide_dom::NodeId;
pub use oxide_dom::forms::ControlKind;
pub use oxide_layout::{Font, Rect, TextMeasurer};
pub use oxide_network::Url;
pub use oxide_paint::{Bitmap, DisplayItem, DisplayList, Images, ScrollOffsets};
pub use oxide_style::{Color, FontFamily};

/// Most external stylesheets loaded for one page.
const MAX_STYLESHEETS: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("that is not a valid address")]
    BadUrl,
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error("Oxide cannot display {0} yet")]
    Unsupported(String),
}

/// A request to show a page.
#[derive(Debug, Clone)]
pub struct Request {
    pub url: String,
    /// The page whose link was followed, or `None` if the user asked directly.
    pub from: Option<Url>,
    /// Set if the request is a form being sent; the bytes are a POST body.
    pub form: Option<Option<Vec<u8>>>,
}

#[derive(Default)]
pub struct Engine {
    client: Client,
}

/// A loaded document, ready to be laid out.
pub struct Page {
    pub url: Url,
    pub title: Option<String>,
    pub status: u16,
    pub encoding: &'static str,
    /// Things on this page that could not be honored.
    pub notes: Vec<String>,
    document: Document,
    sheets: Vec<Stylesheet>,
    base: Url,
    images: Images,
    /// What the user has typed and ticked.
    forms: FormState,
}

/// Something on a page that a click acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target<'a> {
    Link(&'a Url),
    /// A form control or its label, for [`Page::click`].
    Control(NodeId),
}

/// A page laid out for one viewport.
pub struct Rendered {
    pub display: DisplayList,
    /// Where each `<a>` element in the display list leads.
    urls: HashMap<NodeId, Url>,
    /// The controls and labels in the display list.
    controls: HashSet<NodeId>,
    /// Vertical positions that URL fragments can scroll to.
    pub anchors: HashMap<String, f32>,
}

impl Rendered {
    /// Each link's area, before any scrolling or clipping, and where it leads.
    pub fn links(&self) -> impl Iterator<Item = (Rect, &Url)> {
        self.display
            .hits
            .iter()
            .filter_map(|hit| Some((hit.rect, self.urls.get(&hit.target?)?)))
    }

    /// What would be clicked at `point`, which is relative to the top left of
    /// a viewport of size `viewport` scrolled to `scroll`.
    pub fn target_at(
        &self,
        point: [f32; 2],
        scroll: [f32; 2],
        viewport: [f32; 2],
        offsets: &ScrollOffsets,
    ) -> Option<Target<'_>> {
        let placements = self.display.placements(scroll, viewport, offsets);
        let at = [point[0] + scroll[0], point[1] + scroll[1]];
        let node = self.display.target_at(at, &placements)?;
        if let Some(url) = self.urls.get(&node) {
            return Some(Target::Link(url));
        }
        self.controls
            .contains(&node)
            .then_some(Target::Control(node))
    }

    /// The link under `point`, as [`target_at`](Self::target_at) finds it.
    pub fn link_at(
        &self,
        point: [f32; 2],
        scroll: [f32; 2],
        viewport: [f32; 2],
        offsets: &ScrollOffsets,
    ) -> Option<&Url> {
        match self.target_at(point, scroll, viewport, offsets)? {
            Target::Link(url) => Some(url),
            Target::Control(_) => None,
        }
    }

    /// A control's area, before any scrolling or clipping.
    pub fn control_rect(&self, control: NodeId) -> Option<Rect> {
        self.display
            .hits
            .iter()
            .find(|hit| hit.target == Some(control))
            .map(|hit| hit.rect)
    }

    /// Where a URL fragment points, if anywhere.
    pub fn anchor(&self, fragment: &str) -> Option<f32> {
        self.anchors
            .get(fragment)
            .or_else(|| {
                let decoded = oxide_network::percent_decode(fragment);
                self.anchors.get(String::from_utf8_lossy(&decoded).as_ref())
            })
            .copied()
            .or_else(|| fragment.eq_ignore_ascii_case("top").then_some(0.0))
    }
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn load(&self, request: &Request) -> Result<Page, LoadError> {
        let url = Url::parse(&request.url).map_err(|_| LoadError::BadUrl)?;
        if url.as_str() == "about:blank" {
            return Ok(Page::from_html(url, ""));
        }
        let purpose = match &request.from {
            Some(from) if request.form.is_some() => Purpose::FormSubmission { from },
            Some(from) => Purpose::LinkNavigation { from },
            None => Purpose::UserNavigation,
        };
        let response = match &request.form {
            Some(Some(body)) => self.client.post_form(&url, purpose, body)?,
            _ => self.client.fetch(&url, purpose)?,
        };
        let mut page = parse_response(&response)?;
        self.load_stylesheets(&mut page);
        Ok(page)
    }

    /// Fetches and decodes a page's images, which [`Page::add_images`] then
    /// takes. Stops early if `cancelled` returns true.
    pub fn load_images(
        &self,
        page: &Url,
        requests: &[ImageRequest],
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Images {
        images::load(&self.client, page, requests, cancelled)
    }

    /// Collects `<style>` and `<link rel=stylesheet>` in document order.
    fn load_stylesheets(&self, page: &mut Page) {
        let mut sheets = Vec::new();
        let mut external = 0;
        let doc = &page.document;
        for node in doc.descendants(doc.root()) {
            let Some(element) = doc.element(node) else {
                continue;
            };
            let media = element.attr("media").unwrap_or("").to_owned();
            let source = match element.name.as_str() {
                "style" => doc.text_content(node),
                "link" => {
                    let is_sheet = element.attr("rel").is_some_and(|rel| {
                        let has = |wanted: &str| {
                            rel.split_ascii_whitespace()
                                .any(|w| w.eq_ignore_ascii_case(wanted))
                        };
                        has("stylesheet") && !has("alternate")
                    });
                    let Some(href) = element.attr("href").filter(|_| is_sheet) else {
                        continue;
                    };
                    if external >= MAX_STYLESHEETS {
                        page.notes
                            .push("too many stylesheets; some were skipped".to_owned());
                        break;
                    }
                    external += 1;
                    match self.stylesheet(&page.base, &page.url, href) {
                        Ok(source) => source,
                        Err(error) => {
                            page.notes.push(format!("stylesheet {href}: {error}"));
                            continue;
                        }
                    }
                }
                _ => continue,
            };
            let mut sheet = Stylesheet::parse(&source);
            if !media.trim().is_empty() {
                let condition = std::sync::Arc::new(MediaList::parse(&tokenize(&media)));
                for rule in &mut sheet.rules {
                    rule.media.push(condition.clone());
                }
            }
            sheets.push(sheet);
        }
        page.sheets = sheets;
    }

    fn stylesheet(&self, base: &Url, page: &Url, href: &str) -> Result<String, LoadError> {
        let url = base.join(href).map_err(|_| LoadError::BadUrl)?;
        let response = self
            .client
            .fetch(&url, Purpose::Subresource { from: page })?;
        if response.status >= 400 {
            return Err(LoadError::Fetch(FetchError::Network(format!(
                "status {}",
                response.status
            ))));
        }
        // A server that labels something else must not have it read as CSS.
        if let Some(kind) = response.content_type.as_deref()
            && kind != "text/css"
        {
            return Err(LoadError::Unsupported(format!("{kind} as a stylesheet")));
        }
        Ok(oxide_html::decode(&response.body, response.charset.as_deref()).0)
    }
}

fn parse_response(response: &Response) -> Result<Page, LoadError> {
    let kind = response.content_type.as_deref().unwrap_or_else(|| {
        let start = response.body.trim_ascii_start();
        if start.starts_with(b"<") {
            "text/html"
        } else {
            "text/plain"
        }
    });
    let html = matches!(kind, "text/html" | "application/xhtml+xml");
    let text = kind.starts_with("text/") || matches!(kind, "application/json");
    if !html && !text {
        return Err(LoadError::Unsupported(kind.to_owned()));
    }
    let (source, encoding) = oxide_html::decode(&response.body, response.charset.as_deref());
    let mut page = if html {
        Page::from_html(response.url.clone(), &source)
    } else {
        // Plain text is shown as written.
        let escaped = source.replace('&', "&amp;").replace('<', "&lt;");
        Page::from_html(response.url.clone(), &format!("<pre>\n{escaped}</pre>"))
    };
    page.status = response.status;
    page.encoding = encoding;
    Ok(page)
}

impl Page {
    /// Builds a page from markup, with no external resources.
    pub fn from_html(url: Url, source: &str) -> Self {
        let document = oxide_html::parse(source);
        let title = document
            .elements_by_tag("title")
            .next()
            .map(|t| {
                let text = document.text_content(t);
                text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
            })
            .filter(|t| !t.is_empty());
        let base = document
            .elements_by_tag("base")
            .find_map(|b| url.join(document.element(b)?.attr("href")?).ok())
            .unwrap_or_else(|| url.clone());
        let mut notes = Vec::new();
        if document.elements_by_tag("script").next().is_some() {
            notes.push("this page uses JavaScript, which Oxide does not run yet".to_owned());
        }
        let sheets = document
            .elements_by_tag("style")
            .map(|s| Stylesheet::parse(&document.text_content(s)))
            .collect();
        Self {
            url,
            title,
            status: 200,
            encoding: "UTF-8",
            notes,
            document,
            sheets,
            base,
            images: Images::new(),
            forms: FormState::default(),
        }
    }

    /// The images to load for this page.
    pub fn image_requests(&self) -> Vec<ImageRequest> {
        images::requests(&self.document, &self.base)
    }

    /// Shows loaded images from the next [`render`](Self::render) on.
    pub fn add_images(&mut self, images: Images) {
        self.images.extend(images);
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    fn resolve(&self, node: NodeId) -> Option<Url> {
        let href = self.document.element(node)?.attr("href")?;
        let url = self.base.join(href.trim()).ok()?;
        // Script URLs would need an engine that runs scripts.
        (url.scheme() != "javascript").then_some(url)
    }

    pub fn render(&self, media: &MediaContext, measurer: &mut dyn TextMeasurer) -> Rendered {
        let styles = oxide_style::style_document(&self.document, &self.sheets, media);
        let viewport = (media.width, media.height);
        let sizes = self
            .images
            .iter()
            .map(|(&node, image)| (node, (image.natural.0 as f32, image.natural.1 as f32)))
            .collect();
        let layout = oxide_layout::layout(
            &self.document,
            &styles,
            viewport,
            &sizes,
            &self.forms,
            measurer,
        );
        let display = oxide_paint::paint(&self.document, &styles, &layout, &self.images);

        let mut urls = HashMap::new();
        let mut controls = HashSet::new();
        for node in display.hits.iter().filter_map(|hit| hit.target) {
            if self.document.tag(node) != Some("a") {
                controls.insert(node);
            } else if let Some(url) = self.resolve(node) {
                urls.insert(node, url);
            }
        }
        let mut anchors = HashMap::new();
        for &(node, y) in &layout.anchors {
            let Some(element) = self.document.element(node) else {
                continue;
            };
            let name = element.attr("name").filter(|_| element.name == "a");
            for key in element.id().into_iter().chain(name) {
                anchors.entry(key.to_owned()).or_insert(y);
            }
        }
        Rendered {
            display,
            urls,
            controls,
            anchors,
        }
    }
}
