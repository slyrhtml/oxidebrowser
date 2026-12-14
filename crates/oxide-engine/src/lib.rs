//! Oxide Engine: loads a page and turns it into a display list.
//!
//! [`Engine::load`] and [`Engine::load_images`] block on the network and belong
//! on a worker thread.
//! [`Page::render`] is CPU work that depends on the viewport and fonts, and is
//! run again when either changes. Nothing here depends on a window or GPU.

mod forms;
mod images;
mod refresh;
mod render;
mod script;

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use oxide_css::Stylesheet;
use oxide_dom::{Document, forms::FormState};
use oxide_network::{Client, FetchError, Purpose, Response};

pub use forms::{Effect, Key, Submission};
pub use images::ImageRequest;
pub use oxide_css::MediaContext;
pub use oxide_dom::NodeId;
pub use oxide_dom::forms::ControlKind;
pub use oxide_layout::{Font, Rect, TextMeasurer};
pub use oxide_network::Url;
pub use oxide_paint::{Bitmap, DisplayItem, DisplayList, Images, Ramp, ScrollOffsets};
pub use oxide_style::{Color, FontFamily};
pub use render::{Rendered, Snapshot, Target};
pub use script::{Fetch, resolve_module};

/// Most external stylesheets loaded for one page. Sites built from components
/// commonly link several dozen.
const MAX_STYLESHEETS: usize = 256;
/// No more stylesheets are fetched once a page has this much CSS.
const MAX_STYLESHEET_BYTES: usize = 24 * 1024 * 1024;
/// Stylesheets fetched at the same time.
const SHEETS_AT_ONCE: usize = 6;
/// The largest external script that is run, in bytes.
const MAX_SCRIPT: usize = 2 * 1024 * 1024;
/// Most `<meta http-equiv=refresh>` redirects followed for one load.
const MAX_REFRESHES: usize = 5;

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("that is not a valid address")]
    BadUrl,
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error("Oxide cannot display {0} yet")]
    Unsupported(String),
}

/// Where a stylesheet of the page is to come from.
enum Sheet {
    /// Written in a `<style>` element.
    Written(String),
    /// The link at this place in the list of those to fetch.
    Linked(usize),
}

/// A request to show a page.
#[derive(Debug, Clone)]
pub struct Request {
    pub url: String,
    /// The page whose link was followed, or `None` if the user asked directly.
    pub from: Option<Url>,
    /// Set if the request is a form being sent; the bytes are a POST body.
    pub form: Option<Option<Vec<u8>>>,
    /// Whether to run the page's scripts.
    pub scripts: bool,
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
    document: Arc<Document>,
    sheets: Arc<Vec<Stylesheet>>,
    base: Url,
    images: Images,
    /// Background images by address. `None` for one asked for that has not
    /// arrived, or never will.
    backgrounds: HashMap<Url, Option<Arc<Bitmap>>>,
    /// What the user has typed and ticked.
    forms: FormState,
    styles: render::StyleCache,
    /// The sheets that `<link>` elements brought, to put the list together
    /// again when a script changes the page.
    linked: HashMap<NodeId, Stylesheet>,
    scripting: Option<Box<script::Scripting>>,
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
        let mut page = parse_response(&response, request.scripts)?;
        self.follow_refreshes(&mut page, request.scripts);
        self.load_stylesheets(&mut page);
        if request.scripts {
            let from = page.url.clone();
            page.run_scripts(&mut |url| self.script(&from, url).map_err(|e| e.to_string()));
        }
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

    /// Fetches and decodes the background images that
    /// [`Page::request_backgrounds`] listed, for [`Page::add_backgrounds`].
    pub fn load_backgrounds(
        &self,
        page: &Url,
        urls: &[Url],
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Vec<(Url, Arc<Bitmap>)> {
        let asked: Vec<&Url> = urls.iter().collect();
        images::fetch_all(&self.client, page, &asked, cancelled)
            .into_iter()
            .map(|(index, bitmap)| (urls[index].clone(), bitmap))
            .collect()
    }

    /// Goes where a page asks to be taken at once.
    fn follow_refreshes(&self, page: &mut Page, scripts: bool) {
        for _ in 0..MAX_REFRESHES {
            let Some(next) = refresh::target(&page.document, &page.base) else {
                break;
            };
            if next == page.url {
                break;
            }
            let purpose = Purpose::LinkNavigation { from: &page.url };
            let followed = self
                .client
                .fetch(&next, purpose)
                .map_err(LoadError::from)
                .and_then(|response| parse_response(&response, scripts));
            match followed {
                Ok(followed) => *page = followed,
                Err(error) => {
                    page.notes.push(format!("redirect to {next}: {error}"));
                    break;
                }
            }
        }
    }

    /// Collects `<style>` and `<link rel=stylesheet>` in document order.
    fn load_stylesheets(&self, page: &mut Page) {
        let mut wanted = Vec::new();
        let mut links = Vec::new();
        let mut skipped = false;
        let doc = &page.document;
        for node in doc.descendants(doc.root()) {
            let Some(element) = doc.element(node) else {
                continue;
            };
            let media = element.attr("media").unwrap_or("").to_owned();
            let source = match element.name.as_str() {
                "style" => Sheet::Written(doc.text_content(node)),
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
                    if links.len() >= MAX_STYLESHEETS {
                        skipped = true;
                        continue;
                    }
                    links.push(href.to_owned());
                    Sheet::Linked(links.len() - 1)
                }
                _ => continue,
            };
            wanted.push((node, media, source));
        }
        let mut fetched = self.fetch_stylesheets(&page.base, &page.url, &links);
        if skipped {
            page.notes
                .push("too many stylesheets; some were skipped".to_owned());
        }

        let mut sheets = Vec::new();
        let mut linked = HashMap::new();
        for (node, media, source) in wanted {
            // Where an external sheet came from.
            let mut from = None::<Url>;
            let source = match source {
                Sheet::Written(source) => source,
                Sheet::Linked(index) => match fetched[index].take() {
                    Some(Ok((address, source))) => {
                        from = Some(address);
                        source
                    }
                    Some(Err(error)) => {
                        let href = &links[index];
                        page.notes.push(format!("stylesheet {href}: {error}"));
                        continue;
                    }
                    None => continue,
                },
            };
            let mut sheet = Stylesheet::parse(&source);
            if let Some(from) = &from {
                // Its relative addresses are relative to the sheet itself.
                sheet.resolve_urls(|url| from.join(url).ok().map(String::from));
            }
            script::under_media(&mut sheet, &media);
            if from.is_some() {
                linked.insert(node, sheet.clone());
            }
            sheets.push(sheet);
        }
        page.sheets = Arc::new(sheets);
        page.linked = linked;
    }

    /// Fetches linked stylesheets, several at a time, and gives them in the
    /// order asked. `None` for any left once the page had enough CSS.
    fn fetch_stylesheets(
        &self,
        base: &Url,
        page: &Url,
        links: &[String],
    ) -> Vec<Option<Result<(Url, String), LoadError>>> {
        let next = AtomicUsize::new(0);
        let kept = AtomicUsize::new(0);
        let results: Vec<_> = links.iter().map(|_| Mutex::new(None)).collect();
        std::thread::scope(|scope| {
            for _ in 0..SHEETS_AT_ONCE.min(links.len()) {
                scope.spawn(|| {
                    while kept.load(Ordering::Relaxed) < MAX_STYLESHEET_BYTES {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(href) = links.get(index) else {
                            break;
                        };
                        let fetched = self.stylesheet(base, page, href);
                        if let Ok((_, source)) = &fetched {
                            kept.fetch_add(source.len(), Ordering::Relaxed);
                        }
                        if let Ok(mut result) = results[index].lock() {
                            *result = Some(fetched);
                        }
                    }
                });
            }
        });
        results
            .into_iter()
            .map(|result| result.into_inner().ok().flatten())
            .collect()
    }

    /// The text of an external script or module of the page at `page`, and the
    /// address it turned out to have.
    fn script(&self, page: &Url, url: &Url) -> Result<(Url, String), LoadError> {
        let response = self
            .client
            .fetch(url, Purpose::Subresource { from: page })?;
        if response.status >= 400 {
            return Err(LoadError::Fetch(FetchError::Network(format!(
                "status {}",
                response.status
            ))));
        }
        // A server that labels something else must not have it run.
        if let Some(kind) = response.content_type.as_deref()
            && !kind.ends_with("javascript")
            && !kind.ends_with("ecmascript")
        {
            return Err(LoadError::Unsupported(format!("{kind} as a script")));
        }
        if response.body.len() > MAX_SCRIPT {
            return Err(LoadError::Unsupported("a script this large".to_owned()));
        }
        let source = oxide_html::decode(&response.body, response.charset.as_deref()).0;
        Ok((response.url, source))
    }

    /// The text of a stylesheet and the address it turned out to have.
    fn stylesheet(&self, base: &Url, page: &Url, href: &str) -> Result<(Url, String), LoadError> {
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
        let source = oxide_html::decode(&response.body, response.charset.as_deref()).0;
        Ok((response.url, source))
    }
}

fn parse_response(response: &Response, scripts: bool) -> Result<Page, LoadError> {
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
        Page::from_parsed(response.url.clone(), parse_html(&source, scripts))
    } else {
        // Plain text is shown as written.
        let escaped = source.replace('&', "&amp;").replace('<', "&lt;");
        Page::from_html(response.url.clone(), &format!("<pre>\n{escaped}</pre>"))
    };
    page.status = response.status;
    page.encoding = encoding;
    Ok(page)
}

fn parse_html(source: &str, scripts: bool) -> Document {
    if !scripts {
        return oxide_html::parse(source);
    }
    let mut document = oxide_html::parse_scripting(source);
    // What is left in `<noscript>` is markup as text, which is never shown.
    let unused: Vec<_> = document.elements_by_tag("noscript").collect();
    for node in unused {
        document.clear(node);
    }
    document
}

fn title_of(document: &Document) -> Option<String> {
    let title = document.elements_by_tag("title").next()?;
    let text = document.text_content(title);
    let text = text.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

impl Page {
    /// Builds a page from markup, with no external resources.
    pub fn from_html(url: Url, source: &str) -> Self {
        Self::from_parsed(url, oxide_html::parse(source))
    }

    fn from_parsed(url: Url, document: Document) -> Self {
        let title = title_of(&document);
        let base = document
            .elements_by_tag("base")
            .find_map(|b| url.join(document.element(b)?.attr("href")?).ok())
            .unwrap_or_else(|| url.clone());
        let notes = script::not_run_note(&document).into_iter().collect();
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
            document: Arc::new(document),
            sheets: Arc::new(sheets),
            base,
            images: Images::new(),
            backgrounds: HashMap::new(),
            forms: FormState::default(),
            styles: Default::default(),
            linked: HashMap::new(),
            scripting: None,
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

    /// Takes the background images a layout turned out to want and gives back
    /// those not asked for before, which are now the caller's to load.
    pub fn request_backgrounds(&mut self, wanted: &[Url]) -> Vec<Url> {
        let mut new = Vec::new();
        for url in wanted {
            if self.backgrounds.len() >= images::MAX_IMAGES {
                break;
            }
            if !self.backgrounds.contains_key(url) {
                self.backgrounds.insert(url.clone(), None);
                new.push(url.clone());
            }
        }
        new
    }

    /// Shows loaded background images from the next [`render`](Self::render) on.
    pub fn add_backgrounds(&mut self, loaded: Vec<(Url, Arc<Bitmap>)>) {
        let mut kept: usize = self
            .backgrounds
            .values()
            .flatten()
            .map(|b| b.rgba.len())
            .sum();
        for (url, bitmap) in loaded {
            kept += bitmap.rgba.len();
            if kept > images::MAX_PAGE_BYTES {
                break;
            }
            self.backgrounds.insert(url, Some(bitmap));
        }
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Everything layout needs, to be used on another thread. Later changes to
    /// the page do not reach it.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            document: self.document.clone(),
            sheets: self.sheets.clone(),
            base: self.base.clone(),
            images: self.images.clone(),
            backgrounds: self
                .backgrounds
                .iter()
                .filter_map(|(url, bitmap)| Some((url.clone(), bitmap.clone()?)))
                .collect(),
            forms: self.forms.clone(),
            styles: self.styles.clone(),
        }
    }

    /// Lays the page out here and now.
    pub fn render(&self, media: &MediaContext, measurer: &mut dyn TextMeasurer) -> Rendered {
        self.snapshot().render(media, measurer)
    }
}
