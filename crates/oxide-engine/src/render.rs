//! Turning a loaded page into a layout and a display list.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use oxide_css::{MediaContext, Stylesheet};
use oxide_dom::{
    Document, NodeId,
    forms::{FormState, control_kind, labelled_control},
};
use oxide_layout::{Rect, TextMeasurer};
use oxide_network::Url;
use oxide_paint::{Bitmap, DisplayList, Images, ScrollOffsets};
use oxide_style::{ContainerSizes, StyleTree};

use crate::images;

/// Most `<svg>` elements drawn on one page.
const MAX_DRAWINGS: usize = 1000;
/// Memory the shapes of a page's `<svg>` elements may take.
const MAX_DRAWING_BYTES: usize = 64 * 1024 * 1024;

/// Most times one page is styled and laid out to answer `@container`. Each
/// level of containers inside containers takes one.
const MAX_PASSES: usize = 4;

/// The styles last computed for a page, what they were computed for, and the
/// `<svg>` pictures that look as those styles say.
pub(crate) type StyleCache = Arc<Mutex<Option<(MediaContext, ContainerSizes, Styled)>>>;
pub(crate) type Styled = (Arc<StyleTree>, Arc<Images>);

/// What a page is made of at one moment, ready to be laid out.
pub struct Snapshot {
    pub(crate) document: Arc<Document>,
    pub(crate) sheets: Arc<Vec<Stylesheet>>,
    pub(crate) base: Url,
    pub(crate) images: Images,
    /// The background images that have arrived.
    pub(crate) backgrounds: HashMap<Url, Arc<Bitmap>>,
    pub(crate) forms: FormState,
    pub(crate) styles: StyleCache,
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
    /// The control or label each node in the display list is in or is.
    controls: HashMap<NodeId, NodeId>,
    /// Vertical positions that URL fragments can scroll to.
    pub anchors: HashMap<String, f32>,
    /// Background images the page shows that have not arrived, for
    /// [`Page::request_backgrounds`](crate::Page::request_backgrounds).
    pub backgrounds_wanted: Vec<Url>,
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
        let node = self.node_at(point, scroll, viewport, offsets)?;
        if let Some(url) = self.urls.get(&node) {
            return Some(Target::Link(url));
        }
        self.controls.get(&node).copied().map(Target::Control)
    }

    /// The element a click at `point` lands on, if it is one that something
    /// acts on, for [`Page::click_event`](crate::Page::click_event).
    pub fn node_at(
        &self,
        point: [f32; 2],
        scroll: [f32; 2],
        viewport: [f32; 2],
        offsets: &ScrollOffsets,
    ) -> Option<NodeId> {
        let placements = self.display.placements(scroll, viewport, offsets);
        let at = [point[0] + scroll[0], point[1] + scroll[1]];
        self.display.target_at(at, &placements)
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
        let hits = &self.display.hits;
        hits.iter()
            .find(|hit| hit.target == Some(control))
            .or_else(|| {
                hits.iter()
                    .find(|hit| hit.target.and_then(|n| self.controls.get(&n)) == Some(&control))
            })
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

impl Snapshot {
    /// Styles depend only on the document, its stylesheets, the media and the
    /// sizes of containers, so typing in a form or an image arriving does not
    /// compute them again unless it moves a container's edges.
    fn styles(&self, media: &MediaContext, sizes: &ContainerSizes) -> Styled {
        let mut cache = self.styles.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((computed_for, within, styles)) = cache.as_ref()
            && computed_for == media
            && within == sizes
        {
            return styles.clone();
        }
        let styles = Arc::new(oxide_style::style_contained(
            &self.document,
            &self.sheets,
            media,
            sizes,
        ));
        let styled = (styles.clone(), Arc::new(drawings(&self.document, &styles)));
        *cache = Some((*media, sizes.clone(), styled.clone()));
        styled
    }

    /// The container sizes the last styles for this media were computed with,
    /// which are the best guess at what they are now.
    fn last_sizes(&self, media: &MediaContext) -> ContainerSizes {
        let cache = self.styles.lock().unwrap_or_else(PoisonError::into_inner);
        match cache.as_ref() {
            Some((computed_for, sizes, _)) if computed_for == media => sizes.clone(),
            _ => ContainerSizes::new(),
        }
    }

    fn resolve(&self, node: NodeId) -> Option<Url> {
        let href = self.document.element(node)?.attr("href")?;
        let url = self.base.join(href.trim()).ok()?;
        // Script URLs would need an engine that runs scripts.
        (url.scheme() != "javascript").then_some(url)
    }

    pub fn render(&self, media: &MediaContext, measurer: &mut dyn TextMeasurer) -> Rendered {
        let viewport = (media.width, media.height);
        // Which container queries pass is only known after laying out, and
        // passing them changes the layout, so go round until it settles.
        let mut within = self.last_sizes(media);
        let mut pass = 1;
        let (styles, images, layout) = loop {
            let (styles, drawings) = self.styles(media, &within);
            let mut images = self.images.clone();
            images.extend(drawings.iter().map(|(&node, d)| (node, d.clone())));
            let sizes = images
                .iter()
                .map(|(&node, image)| (node, (image.natural.0 as f32, image.natural.1 as f32)))
                .collect();
            let mut layout = oxide_layout::layout(
                &self.document,
                &styles,
                viewport,
                &sizes,
                &self.forms,
                measurer,
            );
            let found = std::mem::take(&mut layout.containers);
            if pass == MAX_PASSES || !styles.asks_about_containers() || found == within {
                break (styles, images, layout);
            }
            within = found;
            pass += 1;
        };
        // Which background images a page shows is only known once it is
        // styled and laid out, so painting is what asks for them.
        let mut wanted = Vec::new();
        let mut found: HashMap<String, Option<Arc<Bitmap>>> = HashMap::new();
        let mut background = |written: &str| {
            if let Some(known) = found.get(written) {
                return known.clone();
            }
            let url = self.base.join(written).ok();
            let bitmap = url.as_ref().and_then(|u| self.backgrounds.get(u).cloned());
            if let (None, Some(url)) = (&bitmap, url) {
                wanted.push(url);
            }
            found.insert(written.to_owned(), bitmap.clone());
            bitmap
        };
        let display = oxide_paint::paint(
            &self.document,
            &styles,
            &layout,
            viewport,
            &images,
            &mut background,
        );

        let mut urls = HashMap::new();
        let mut controls = HashMap::new();
        // What scripts listen to is a target too, so a hit may be inside the
        // link or control that acts.
        for node in display.hits.iter().filter_map(|hit| hit.target) {
            let document = &self.document;
            let mut around =
                std::iter::successors(Some(node), |&n| document.parent(n)).filter_map(|n| {
                    let element = document.element(n)?;
                    if element.name == "a" {
                        element.attr("href").map(|_| (n, true))
                    } else {
                        let acts = control_kind(document, n).is_some()
                            || element.name == "label" && labelled_control(document, n).is_some();
                        acts.then_some((n, false))
                    }
                });
            match around.next() {
                Some((link, true)) => {
                    if let Some(url) = self.resolve(link) {
                        urls.insert(node, url);
                    }
                }
                Some((control, false)) => {
                    controls.insert(node, control);
                }
                None => {}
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
            backgrounds_wanted: wanted,
        }
    }
}

/// A picture for each `<svg>` element that is shown.
fn drawings(document: &Document, styles: &StyleTree) -> Images {
    let mut drawings = Images::new();
    if document.elements_by_tag("svg").next().is_none() {
        return drawings;
    }
    let ids = oxide_svg::ids(document);
    let mut bytes = 0;
    let outermost = document.elements_by_tag("svg").filter(|&node| {
        let mut above = std::iter::successors(document.parent(node), |&p| document.parent(p));
        !above.any(|p| document.tag(p) == Some("svg"))
    });
    for node in outermost {
        // One that is not styled is not shown.
        if styles.get(node).is_none() {
            continue;
        }
        if drawings.len() == MAX_DRAWINGS || bytes >= MAX_DRAWING_BYTES {
            break;
        }
        let scene = oxide_svg::from_element(document, styles, node, &ids);
        let bitmap = images::vector(scene);
        bytes += bitmap.bytes();
        drawings.insert(node, Arc::new(bitmap));
    }
    drawings
}
