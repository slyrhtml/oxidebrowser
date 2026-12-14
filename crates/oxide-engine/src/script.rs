//! Running a page's scripts, and passing them what happens to the page.
//!
//! Scripts run in Oxide Script, only when asked for. The DOM they see is
//! written in JavaScript (`script/dom.js`) over a few checked operations on the
//! document (`script/host.rs`). While a script runs, the host holds the page's
//! document and forms; afterwards the page takes them back.

mod host;

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
    time::{Duration, Instant},
};

use oxide_css::{MediaList, Stylesheet, tokenize};
use oxide_dom::{Document, NodeId};
use oxide_network::Url;
use oxide_script::{HostValue, Level, Limits, Realm, ScriptError};

use crate::Page;
use host::{DomHost, MAX_MADE};

const PRELUDE: &str = include_str!("script/dom.js");

/// Most `<script>` elements run on one page.
const MAX_SCRIPTS: usize = 64;
/// Most script text run on one page, in bytes.
const MAX_SOURCE: usize = 4 * 1024 * 1024;
/// Steps each script may take while the page loads.
const LOAD_STEPS: u64 = 20_000_000;
/// Steps each event or round of timers may take. These run while the user
/// waits.
const EVENT_STEPS: u64 = 5_000_000;
/// Once this much time has gone on a page's scripts, no more are started.
const LOAD_TIME: Duration = Duration::from_secs(5);
/// How often a page's scripts may be stopped before they are given up on.
const MAX_STOPS: u32 = 3;

const NOT_RUN: &str = "this page uses JavaScript, which is turned off";
const FAILED: &str = "a script on this page failed";

/// Whether a `type` attribute names a script of the kind that is run.
fn is_classic(kind: Option<&str>) -> bool {
    let kind = kind.unwrap_or("").trim().to_ascii_lowercase();
    matches!(
        kind.as_str(),
        "" | "text/javascript"
            | "application/javascript"
            | "application/x-javascript"
            | "application/ecmascript"
            | "text/ecmascript"
    )
}

/// The note on a page whose scripts were not run.
pub(crate) fn not_run_note(document: &Document) -> Option<String> {
    document
        .elements_by_tag("script")
        .next()
        .is_some()
        .then(|| NOT_RUN.to_owned())
}

pub(crate) struct Scripting {
    realm: Realm,
    /// When the next timer is due, in milliseconds since `started`.
    wake: Option<f64>,
    started: Instant,
    alerts: Vec<String>,
    stops: u32,
    disabled: bool,
    /// Whether scripts have changed the page since this was last asked.
    changed: bool,
    /// What the style sheets were last made from.
    sheets_from: u64,
    /// The field typed into since scripts last heard that it had changed.
    edited: Option<NodeId>,
}

enum Source {
    Inline(String),
    External(String),
}

/// The scripts of a document in the order they run.
fn collect(document: &Document) -> Vec<Source> {
    let mut now = Vec::new();
    let mut later = Vec::new();
    for node in document.descendants(document.root()) {
        let Some(element) = document.element(node) else {
            continue;
        };
        if element.name != "script" || !is_classic(element.attr("type")) {
            continue;
        }
        // What is in these is not part of the page.
        let inert = |n| matches!(document.tag(n), Some("template" | "noscript"));
        if document.ancestors(node).any(inert) {
            continue;
        }
        match element.attr("src") {
            Some(src) if element.attr("defer").is_some() || element.attr("async").is_some() => {
                later.push(Source::External(src.to_owned()));
            }
            Some(src) => now.push(Source::External(src.to_owned())),
            None => now.push(Source::Inline(document.text_content(node))),
        }
    }
    now.append(&mut later);
    now
}

/// Whether any element has a handler written in an attribute.
fn has_handlers(document: &Document) -> bool {
    document.descendants(document.root()).any(|node| {
        document
            .element(node)
            .is_some_and(|e| e.attributes.iter().any(|a| a.name.starts_with("on")))
    })
}

fn is_stylesheet_link(document: &Document, node: NodeId) -> bool {
    document.element(node).is_some_and(|e| {
        e.name == "link"
            && e.attr("rel").is_some_and(|rel| {
                rel.split_ascii_whitespace()
                    .any(|w| w.eq_ignore_ascii_case("stylesheet"))
            })
    })
}

/// A hash of everything in a document that says what its style sheets are.
fn sheet_sources(document: &Document) -> u64 {
    let mut hasher = DefaultHasher::new();
    for node in document.descendants(document.root()) {
        let style = document.tag(node) == Some("style");
        if !style && !is_stylesheet_link(document, node) {
            continue;
        }
        node.index().hash(&mut hasher);
        document
            .element(node)
            .and_then(|e| e.attr("media"))
            .hash(&mut hasher);
        if style {
            document.text_content(node).hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// Puts the sheet's rules under the condition of a `media` attribute.
pub(crate) fn under_media(sheet: &mut Stylesheet, media: &str) {
    if !media.trim().is_empty() {
        let condition = Arc::new(MediaList::parse(&tokenize(media)));
        for rule in &mut sheet.rules {
            rule.media.push(condition.clone());
        }
    }
}

impl Page {
    /// Runs the page's scripts, and from then on passes them events. `fetch`
    /// gets the text of an external script.
    pub fn run_scripts(&mut self, fetch: &mut dyn FnMut(&Url) -> Result<String, String>) {
        if self.scripting.is_some() {
            return;
        }
        self.notes.retain(|note| note != NOT_RUN);
        let scripts = collect(&self.document);
        if scripts.is_empty() && !has_handlers(&self.document) {
            return;
        }
        let Some(scripting) = self.start_scripting() else {
            return;
        };
        self.scripting = Some(Box::new(scripting));

        let began = Instant::now();
        let mut bytes = 0;
        for (at, script) in scripts.into_iter().enumerate() {
            if at >= MAX_SCRIPTS || bytes >= MAX_SOURCE || began.elapsed() >= LOAD_TIME {
                self.notes
                    .push("this page has more script than Oxide will run".to_owned());
                break;
            }
            let source = match script {
                Source::Inline(source) => source,
                Source::External(src) => {
                    let fetched = self
                        .base
                        .join(src.trim())
                        .map_err(|_| "not a valid address".to_owned())
                        .and_then(|url| fetch(&url));
                    match fetched {
                        Ok(source) => source,
                        Err(error) => {
                            self.notes.push(format!("script {src}: {error}"));
                            continue;
                        }
                    }
                }
            };
            bytes += source.len();
            if bytes > MAX_SOURCE {
                continue;
            }
            self.enter(LOAD_STEPS, |realm| realm.run(&source).map(drop));
        }
        self.enter(LOAD_STEPS, |realm| realm.invoke("loaded", &[]).map(drop));
    }

    fn start_scripting(&mut self) -> Option<Scripting> {
        let mut realm = Realm::with_limits(Limits {
            steps: LOAD_STEPS,
            memory: 128 * 1024 * 1024,
            calls: 2_000,
        });
        realm.on_console(|level, line| match level {
            Level::Error => tracing::error!(target: "oxide::console", "{line}"),
            Level::Warn => tracing::warn!(target: "oxide::console", "{line}"),
            _ => tracing::info!(target: "oxide::console", "{line}"),
        });
        let host = DomHost::new(self.url.clone());
        let started = host.started;
        let mut scripting = Scripting {
            realm,
            wake: None,
            started,
            alerts: Vec::new(),
            stops: 0,
            disabled: false,
            changed: false,
            sheets_from: sheet_sources(&self.document),
            edited: None,
        };

        // The prelude asks for the document's root as it starts.
        let document = Arc::make_mut(&mut self.document);
        let mut host = Box::new(host);
        host.node_limit = document.len().saturating_add(MAX_MADE);
        host.document = std::mem::take(document);
        host.listen_in(host.document.root());
        let attached = scripting.realm.attach(PRELUDE, host);
        if let Some(host) = scripting.realm.host_mut::<DomHost>() {
            *document = std::mem::take(&mut host.document);
        }
        match attached {
            Ok(()) => Some(scripting),
            Err(error) => {
                // A fault in Oxide, not in the page.
                tracing::error!("the DOM could not be set up: {error}");
                None
            }
        }
    }

    /// Lends the page to the scripts for as long as `work` takes.
    fn enter<T>(
        &mut self,
        steps: u64,
        work: impl FnOnce(&mut Realm) -> Result<T, ScriptError>,
    ) -> Option<T> {
        let scripting = self.scripting.as_deref_mut()?;
        if scripting.disabled {
            return None;
        }
        let document = Arc::make_mut(&mut self.document);
        let before = document.revision();
        let host = scripting.realm.host_mut::<DomHost>()?;
        host.document = std::mem::take(document);
        host.forms = std::mem::take(&mut self.forms);
        host.forms_changed = false;
        scripting.realm.set_step_limit(steps);

        // A fault in the interpreter must not take the browser with it.
        let result = catch_unwind(AssertUnwindSafe(|| work(&mut scripting.realm)));

        let mut forms_changed = false;
        if let Some(host) = scripting.realm.host_mut::<DomHost>() {
            *document = std::mem::take(&mut host.document);
            self.forms = std::mem::take(&mut host.forms);
            forms_changed = host.forms_changed;
            scripting.wake = host.wake;
            scripting.alerts.append(&mut host.alerts);
            scripting.alerts.truncate(3);
        }
        let changed = document.revision() != before;
        scripting.changed |= changed || forms_changed;

        let (value, failure) = match result {
            Ok(Ok(value)) => (Some(value), None),
            Ok(Err(error)) => {
                if matches!(error, ScriptError::Stopped { .. }) {
                    scripting.stops += 1;
                    scripting.disabled = scripting.stops >= MAX_STOPS;
                }
                (None, Some(error.to_string()))
            }
            Err(_) => {
                scripting.disabled = true;
                (None, Some("Oxide Script broke down".to_owned()))
            }
        };
        if scripting.disabled {
            scripting.wake = None;
        }
        if let Some(failure) = failure {
            tracing::warn!(target: "oxide::console", "{failure}");
            // One note is enough; the rest are in the log.
            if !self.notes.iter().any(|n| n.starts_with(FAILED)) {
                let short: String = failure.chars().take(200).collect();
                self.notes.push(format!("{FAILED}: {short}"));
            }
        }
        if changed {
            self.after_change();
        }
        value
    }

    /// Brings what was worked out from the document up to date with it.
    fn after_change(&mut self) {
        self.styles = Default::default();
        let sources = sheet_sources(&self.document);
        if let Some(scripting) = self.scripting.as_deref_mut()
            && scripting.sheets_from != sources
        {
            scripting.sheets_from = sources;
            self.sheets = Arc::new(sheets(&self.document, &self.linked));
        }
        self.title = crate::title_of(&self.document);
        if let Some(focus) = self.forms.focus()
            && !self
                .document
                .ancestors(focus)
                .any(|n| n == self.document.root())
        {
            self.forms.set_focus(&self.document, None);
        }
    }

    /// Whether the page's scripts are being run.
    pub fn is_scripted(&self) -> bool {
        self.scripting.as_ref().is_some_and(|s| !s.disabled)
    }

    /// Tells the scripts of an event at a node, or at the window. Returns false
    /// if one of them asked for what would normally follow not to happen.
    pub fn dispatch(&mut self, node: Option<NodeId>, event: &str, key: Option<&str>) -> bool {
        if !self.is_scripted() {
            return true;
        }
        let arguments = [
            node.map_or(HostValue::Null, |n| HostValue::Number(n.index() as f64)),
            HostValue::String(event.to_owned()),
            key.map_or(HostValue::Undefined, |k| HostValue::String(k.to_owned())),
        ];
        let allowed = self.enter(EVENT_STEPS, |realm| realm.invoke("event", &arguments));
        allowed != Some(HostValue::Boolean(false))
    }

    /// A click at `node`, or at no element in particular. Returns false if a
    /// script asked for what would normally follow not to happen.
    pub fn click_event(&mut self, node: Option<NodeId>) -> bool {
        let html = || {
            let document = &self.document;
            document
                .children(document.root())
                .iter()
                .copied()
                .find(|&n| document.tag(n) == Some("html"))
        };
        match node.or_else(html) {
            Some(node) if self.document.hears_clicks(node) => {
                self.dispatch(Some(node), "click", None)
            }
            _ => true,
        }
    }

    /// Tells scripts that the user has typed in a field.
    pub(crate) fn typed(&mut self, field: NodeId) {
        if self.is_scripted() {
            self.dispatch(Some(field), "input", None);
            if let Some(scripting) = self.scripting.as_deref_mut() {
                scripting.edited = Some(field);
            }
        }
    }

    /// Tells scripts that the user is done with a field they typed in.
    pub(crate) fn commit(&mut self) {
        let edited = self.scripting.as_deref_mut().and_then(|s| s.edited.take());
        if let Some(field) = edited {
            self.dispatch(Some(field), "change", None);
        }
    }

    /// How long until [`run_timers`](Self::run_timers) has something to do.
    pub fn next_timer(&self) -> Option<Duration> {
        let scripting = self.scripting.as_ref()?;
        let due = scripting.wake?;
        let now = scripting.started.elapsed().as_secs_f64() * 1000.0;
        Some(Duration::from_secs_f64(
            (due - now).clamp(0.0, 1e9) / 1000.0,
        ))
    }

    /// Runs the timers that are due.
    pub fn run_timers(&mut self) {
        if self.next_timer() == Some(Duration::ZERO) {
            self.enter(EVENT_STEPS, |realm| realm.invoke("timers", &[]).map(drop));
        }
    }

    /// The size scripts are told the window has.
    pub fn set_viewport(&mut self, viewport: [f32; 2]) {
        if let Some(scripting) = self.scripting.as_deref_mut()
            && let Some(host) = scripting.realm.host_mut::<DomHost>()
        {
            host.viewport = viewport;
        }
    }

    /// The messages scripts have asked to show since the last call.
    pub fn take_alerts(&mut self) -> Vec<String> {
        self.scripting
            .as_deref_mut()
            .map_or_else(Vec::new, |s| std::mem::take(&mut s.alerts))
    }

    /// Whether scripts have changed the page since the last call, so that it
    /// has to be laid out again.
    pub fn take_changes(&mut self) -> bool {
        self.scripting
            .as_deref_mut()
            .is_some_and(|s| std::mem::take(&mut s.changed))
    }
}

/// The style sheets of a document as it now is. A linked sheet that was not
/// there when the page loaded is not fetched.
fn sheets(document: &Document, linked: &HashMap<NodeId, Stylesheet>) -> Vec<Stylesheet> {
    let mut sheets = Vec::new();
    for node in document.descendants(document.root()) {
        if document.tag(node) == Some("style") {
            let mut sheet = Stylesheet::parse(&document.text_content(node));
            let media = document.element(node).and_then(|e| e.attr("media"));
            under_media(&mut sheet, media.unwrap_or(""));
            sheets.push(sheet);
        } else if is_stylesheet_link(document, node)
            && let Some(sheet) = linked.get(&node)
        {
            sheets.push(sheet.clone());
        }
    }
    sheets
}
