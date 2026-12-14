//! What each tab is showing: the loaded page, its layout and scroll position.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use oxide_engine::{Effect, MediaContext, Page, Rendered, Request, ScrollOffsets, Url};
use oxide_gpu::TextEngine;

use crate::{
    browser::Browser,
    layouter::{Job, Layouter},
    loader::{Loader, Outcome, Waker},
    tabs::{NEW_TAB_URL, TabId},
};

#[derive(Default)]
pub struct PageState {
    /// The address this state is for.
    url: String,
    generation: u64,
    pub loading: bool,
    /// The page is shown but its images are still on the way.
    awaiting_images: bool,
    /// Batches of background images still on the way.
    awaiting_backgrounds: usize,
    /// Kept on screen while its replacement loads.
    pub page: Option<Box<Page>>,
    pub error: Option<String>,
    /// The newest layout that has arrived. It may be a step behind the page.
    rendered: Option<Rendered>,
    /// Counts changes to the page that need a new layout.
    revision: u64,
    /// The viewport and revision last sent to be laid out.
    requested: Option<(MediaContext, u64)>,
    /// The viewport and revision of `rendered`.
    arrived: Option<(MediaContext, u64)>,
    /// Top left of the visible part, in CSS pixels.
    pub scroll: [f32; 2],
    /// Scroll positions of boxes inside the page.
    pub offsets: ScrollOffsets,
    /// A fragment to scroll to once there is a layout.
    fragment: Option<String>,
}

impl PageState {
    pub fn rendered(&self) -> Option<&Rendered> {
        self.rendered.as_ref()
    }

    /// Whether a layout is on its way.
    pub fn laying_out(&self) -> bool {
        self.page.is_some() && self.requested != self.arrived
    }

    /// Drops the layout of a page that is going away.
    fn forget_layout(&mut self) {
        self.rendered = None;
        self.requested = None;
        self.arrived = None;
    }

    /// Which load this is.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Moves form focus to the next control on screen.
    pub fn focus_next(&mut self, backwards: bool) -> Effect {
        match (&mut self.page, &self.rendered) {
            (Some(page), Some(rendered)) => page.focus_next(rendered, backwards),
            _ => Effect::None,
        }
    }
}

pub struct Pages {
    loader: Loader,
    states: HashMap<TabId, PageState>,
    layouter: Layouter,
    /// For drawing. Created when the first page needs it, since scanning fonts
    /// takes a while.
    fonts: Option<TextEngine>,
    generation: u64,
    /// Whether pages loaded from now on run their scripts.
    pub scripts: bool,
}

fn without_fragment(url: &str) -> &str {
    url.split_once('#').map_or(url, |(base, _)| base)
}

fn fragment(url: &str) -> Option<&str> {
    url.split_once('#').map(|(_, fragment)| fragment)
}

impl Pages {
    pub fn new(wake: Waker) -> Self {
        Self {
            layouter: Layouter::new(wake.clone()),
            loader: Loader::new(wake),
            states: HashMap::new(),
            fonts: None,
            generation: 0,
            scripts: false,
        }
    }

    pub fn state(&self, tab: TabId) -> Option<&PageState> {
        self.states.get(&tab)
    }

    pub fn state_mut(&mut self, tab: TabId) -> Option<&mut PageState> {
        self.states.get_mut(&tab)
    }

    pub fn loading(&self) -> bool {
        self.states
            .values()
            .any(|s| s.loading || s.awaiting_images || s.awaiting_backgrounds > 0 || s.laying_out())
    }

    /// Brings page states in line with the tabs, starting loads as needed.
    pub fn sync(&mut self, browser: &mut Browser) {
        let open: HashSet<TabId> = browser.tabs.iter().map(|t| t.id).collect();
        self.states.retain(|id, _| {
            let keep = open.contains(id);
            if !keep {
                self.loader.cancel(*id);
                browser.titles.remove(id);
            }
            keep
        });

        let wanted: Vec<(TabId, String, Option<String>)> = browser
            .tabs
            .iter()
            .map(|t| (t.id, t.url().to_owned(), t.source().map(str::to_owned)))
            .collect();
        for (id, url, source) in wanted {
            if url == NEW_TAB_URL {
                if self.states.remove(&id).is_some() {
                    self.loader.cancel(id);
                    browser.titles.remove(&id);
                }
                continue;
            }
            let state = self.states.entry(id).or_default();
            if state.url == url {
                continue;
            }
            // Moving within a document only scrolls.
            let same_document = state.page.is_some()
                && !state.loading
                && without_fragment(&state.url) == without_fragment(&url)
                && (fragment(&url).is_some() || fragment(&state.url).is_some());
            state.url.clone_from(&url);
            state.fragment = fragment(&url).map(str::to_owned);
            if same_document {
                if state.fragment.is_none() {
                    state.scroll = [0.0, 0.0];
                }
                continue;
            }
            let from = source.and_then(|s| Url::parse(&s).ok());
            let form = None;
            let request = Request {
                url,
                from,
                form,
                scripts: self.scripts,
            };
            self.start(id, request);
        }
    }

    pub fn reload(&mut self, tab: TabId, source: Option<&str>) {
        let Some(state) = self.states.get(&tab) else {
            return;
        };
        let url = state.url.clone();
        let from = source.and_then(|s| Url::parse(s).ok());
        // A form is never posted a second time without being asked.
        let form = None;
        let request = Request {
            url,
            from,
            form,
            scripts: self.scripts,
        };
        self.start(tab, request);
    }

    /// Sends a form. This loads even if the address is the one shown.
    pub fn submit(&mut self, tab: TabId, mut request: Request) {
        request.scripts = self.scripts;
        let state = self.states.entry(tab).or_default();
        state.url.clone_from(&request.url);
        state.fragment = fragment(&request.url).map(str::to_owned);
        self.start(tab, request);
    }

    /// Marks a page to be laid out again, keeping what is on screen until then.
    pub fn invalidate(&mut self, tab: TabId) {
        if let Some(state) = self.states.get_mut(&tab) {
            state.revision += 1;
        }
    }

    /// Runs the timers that are due on the tab being shown, and takes what its
    /// scripts have done. Returns how long until there is more to run. Timers
    /// of tabs that are not shown wait until they are.
    pub fn run_scripts(&mut self, tab: TabId, browser: &mut Browser) -> Option<Duration> {
        let state = self.states.get_mut(&tab)?;
        // A page being replaced has stopped.
        if state.loading {
            return None;
        }
        let page = state.page.as_mut()?;
        page.run_timers();
        if page.take_changes() {
            state.revision += 1;
            match &page.title {
                Some(title) => browser.titles.insert(tab, title.clone()),
                None => browser.titles.remove(&tab),
            };
        }
        let alerts = page.take_alerts();
        if !alerts.is_empty() {
            browser.notice = Some(format!("The page says: {}", alerts.join(" — ")));
        }
        page.next_timer()
    }

    fn start(&mut self, tab: TabId, request: Request) {
        self.generation += 1;
        let state = self.states.entry(tab).or_default();
        state.generation = self.generation;
        state.error = None;
        state.loading = true;
        state.awaiting_images = false;
        state.awaiting_backgrounds = 0;
        if let Err(error) = self.loader.load(tab, self.generation, request) {
            state.loading = false;
            state.error = Some(error);
        }
    }

    /// Takes finished loads and layouts.
    pub fn poll(&mut self, browser: &mut Browser) {
        self.take_layouts();
        while let Some(loaded) = self.loader.poll() {
            let Some(state) = self.states.get_mut(&loaded.tab) else {
                continue;
            };
            if state.generation != loaded.generation {
                continue;
            }
            let (result, more) = match loaded.result {
                Outcome::Page { page, more } => (page, more),
                Outcome::Images(images) => {
                    state.awaiting_images = false;
                    if let Some(page) = &mut state.page {
                        page.add_images(images);
                        // Lay out again, keeping the scroll position.
                        state.revision += 1;
                    }
                    continue;
                }
                Outcome::Backgrounds(loaded) => {
                    state.awaiting_backgrounds = state.awaiting_backgrounds.saturating_sub(1);
                    if let Some(page) = &mut state.page
                        && !loaded.is_empty()
                    {
                        page.add_backgrounds(loaded);
                        state.revision += 1;
                    }
                    continue;
                }
            };
            state.loading = false;
            state.awaiting_images = more;
            state.forget_layout();
            state.scroll = [0.0, 0.0];
            state.offsets.clear();
            browser.titles.remove(&loaded.tab);
            match result {
                Ok(page) => {
                    for note in &page.notes {
                        tracing::info!(url = %page.url, "{note}");
                    }
                    if let Some(title) = &page.title {
                        browser.titles.insert(loaded.tab, title.clone());
                    }
                    // Show where a redirect ended up.
                    let final_url = page.url.to_string();
                    if let Some(tab) = browser.tabs.get_mut(loaded.tab) {
                        tab.replace_url(final_url.clone());
                        state.fragment = fragment(&final_url).map(str::to_owned);
                        state.url = final_url;
                    }
                    state.page = Some(page);
                }
                Err(error) => {
                    tracing::warn!("load failed: {error}");
                    state.page = None;
                    state.error = Some(error);
                }
            }
        }
    }

    fn take_layouts(&mut self) {
        while let Some(done) = self.layouter.poll() {
            let Some(state) = self.states.get_mut(&done.tab) else {
                continue;
            };
            // One for a page that has since been replaced is of no use.
            if state.generation != done.generation || state.requested.is_none() {
                continue;
            }
            state.arrived = Some((done.media, done.revision));
            match done.rendered {
                Some(rendered) => {
                    // A page being replaced asks for nothing more.
                    if let Some(page) = &mut state.page
                        && !state.loading
                    {
                        let urls = page.request_backgrounds(&rendered.backgrounds_wanted);
                        if !urls.is_empty()
                            && self.loader.load_backgrounds(
                                done.tab,
                                state.generation,
                                page.url.clone(),
                                urls,
                            )
                        {
                            state.awaiting_backgrounds += 1;
                        }
                    }
                    state.rendered = Some(rendered);
                }
                None => {
                    state.page = None;
                    state.forget_layout();
                    state.error = Some("Oxide failed while laying out this page".to_owned());
                }
            }
        }
    }

    /// Asks for the tab's page to be laid out for a viewport in CSS pixels, if
    /// that has not been asked, and keeps scrolling within what there is.
    pub fn layout(&mut self, tab: TabId, size: [f32; 2], reduced_motion: bool) {
        let Some(state) = self.states.get_mut(&tab) else {
            return;
        };
        let Some(page) = &state.page else {
            return;
        };
        let media = MediaContext {
            width: size[0],
            height: size[1],
            // Page dark mode needs `color-scheme` support first.
            dark: false,
            reduced_motion,
        };
        let wanted = Some((media, state.revision));
        if state.requested != wanted
            && self.layouter.send(Job {
                tab,
                generation: state.generation,
                revision: state.revision,
                media,
                page: page.snapshot(),
            })
        {
            state.requested = wanted;
        }
        if let Some(rendered) = &state.rendered {
            if let Some(name) = state.fragment.take()
                && let Some(y) = rendered.anchor(&name)
            {
                state.scroll[1] = y;
            }
            let max = [
                (rendered.display.width - size[0]).max(0.0),
                (rendered.display.height - size[1]).max(0.0),
            ];
            for (offset, max) in state.scroll.iter_mut().zip(max) {
                *offset = offset.clamp(0.0, max);
            }
        }
    }

    /// The fonts and the tab's layout, for drawing.
    pub fn drawable(&mut self, tab: TabId) -> Option<(&mut TextEngine, &Rendered, &PageState)> {
        let state = self.states.get(&tab)?;
        let rendered = state.rendered.as_ref()?;
        let fonts = self.fonts.get_or_insert_with(TextEngine::new);
        Some((fonts, rendered, state))
    }
}
