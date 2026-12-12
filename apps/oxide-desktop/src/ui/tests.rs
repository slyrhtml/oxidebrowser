//! Drives the whole interface with synthetic input: the same frames the window
//! runs, without a window or a GPU.

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Vec2};

use super::*;

struct Harness {
    ctx: egui::Context,
    ui: Ui,
}

impl Harness {
    fn open(fixture: &str) -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(fixture)
            .canonicalize()
            .expect("the fixture exists");
        let mut harness = Self {
            ctx: egui::Context::default(),
            ui: Ui::new(Arc::new(|| {})),
        };
        let url = oxide_engine::Url::from_file_path(path).unwrap();
        harness.ui.browser.apply(Action::Navigate(url.into()));
        harness.settle();
        harness
    }

    fn frame(&mut self, events: Vec<Event>) {
        let modifiers = events
            .iter()
            .find_map(|e| match e {
                Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let input = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(900.0, 700.0),
            )),
            events,
            modifiers,
            // Real frame timing: a slower clock would turn clicks into long presses.
            predicted_dt: 1.0 / 60.0,
            ..Default::default()
        };
        // Output is only needed by a renderer.
        let _ = self.ui.run(&self.ctx, input);
    }

    /// Runs frames until no page is loading and layout is up to date.
    fn settle(&mut self) {
        let started = Instant::now();
        loop {
            self.frame(Vec::new());
            if !self.ui.pages.loading() {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "load timed out"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.frame(Vec::new());
        self.frame(Vec::new());
    }

    fn url(&self) -> &str {
        self.ui.browser.tabs.active().url()
    }

    fn scroll(&self) -> f32 {
        let tab = self.ui.browser.tabs.active().id;
        self.ui.pages.state(tab).unwrap().scroll[1]
    }

    /// Where on screen the first link whose address ends with `suffix` is.
    fn link(&self, suffix: &str) -> Pos2 {
        let tab = self.ui.browser.tabs.active().id;
        let state = self.ui.pages.state(tab).unwrap();
        let (rect, _) = state
            .rendered()
            .expect("a layout")
            .links
            .iter()
            .find(|(_, url)| url.as_str().ends_with(suffix))
            .expect("the link");
        let view = self.ui.view.expect("a page view");
        // The harness runs at one pixel per point and no zoom.
        Pos2::new(
            view.origin[0] + rect.x + rect.width / 2.0 - state.scroll[0],
            view.origin[1] + rect.y + rect.height / 2.0 - state.scroll[1],
        )
    }

    fn click(&mut self, pos: Pos2) {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.settle();
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.frame(vec![event(true)]);
        self.frame(vec![event(false)]);
        self.settle();
    }
}

#[test]
fn clicking_a_link_loads_the_next_page_and_back_returns() {
    let mut harness = Harness::open("index.html");
    let tab = harness.ui.browser.tabs.active().id;
    assert_eq!(harness.ui.browser.titles[&tab], "Oxide test page");

    let link = harness.link("second.html");
    harness.click(link);
    assert!(harness.url().ends_with("second.html"), "{}", harness.url());
    assert_eq!(harness.ui.browser.titles[&tab], "Second page");

    harness.key(Key::OpenBracket, Modifiers::COMMAND);
    assert!(harness.url().ends_with("index.html"));
}

#[test]
fn fragment_links_scroll_within_the_page() {
    let mut harness = Harness::open("index.html");
    assert_eq!(harness.scroll(), 0.0);
    let link = harness.link("#details");
    harness.click(link);
    assert!(harness.url().ends_with("index.html#details"));
    assert!(harness.scroll() > 500.0, "{}", harness.scroll());

    harness.key(Key::OpenBracket, Modifiers::COMMAND);
    assert_eq!(harness.scroll(), 0.0);
}

#[test]
fn keyboard_and_wheel_scroll_and_stay_in_bounds() {
    let mut harness = Harness::open("index.html");
    harness.key(Key::PageDown, Modifiers::NONE);
    let paged = harness.scroll();
    assert!(paged > 300.0);
    harness.key(Key::End, Modifiers::NONE);
    let end = harness.scroll();
    assert!(end > paged);
    harness.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(harness.scroll(), end);
    harness.key(Key::Home, Modifiers::NONE);
    assert_eq!(harness.scroll(), 0.0);

    harness.frame(vec![Event::PointerMoved(Pos2::new(400.0, 400.0))]);
    harness.frame(vec![Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, -120.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    }]);
    for _ in 0..30 {
        harness.frame(Vec::new());
    }
    assert!(harness.scroll() > 50.0, "{}", harness.scroll());
}

#[test]
fn typing_an_address_navigates() {
    let mut harness = Harness::open("index.html");
    let second = harness.url().replace("index.html", "second.html");
    harness.key(Key::L, Modifiers::COMMAND);
    harness.frame(vec![Event::Text(second.clone())]);
    harness.key(Key::Enter, Modifiers::NONE);
    assert_eq!(harness.url(), second);
}

#[test]
fn zoom_narrows_the_layout() {
    let mut harness = Harness::open("index.html");
    let width = |h: &Harness| {
        let tab = h.ui.browser.tabs.active().id;
        h.ui.pages
            .state(tab)
            .unwrap()
            .rendered()
            .unwrap()
            .display
            .height
    };
    let before = width(&harness);
    for _ in 0..6 {
        harness.key(Key::Plus, Modifiers::COMMAND);
    }
    assert!(harness.ui.browser.settings.zoom > 1.9);
    // Fewer CSS pixels across means more wrapping, so a taller page.
    assert!(width(&harness) > before);
}

#[test]
fn a_missing_file_shows_an_error() {
    let mut harness = Harness::open("index.html");
    harness
        .ui
        .browser
        .apply(Action::Navigate("file:///no/such/oxide/file.html".into()));
    harness.settle();
    let tab = harness.ui.browser.tabs.active().id;
    let state = harness.ui.pages.state(tab).unwrap();
    assert!(state.page.is_none());
    assert!(state.error.as_deref().is_some_and(|e| e.contains("file")));
}
