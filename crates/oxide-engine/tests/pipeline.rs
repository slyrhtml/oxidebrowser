//! Fixture files through the engine: load, style, lay out and paint.

use std::path::Path;

use oxide_engine::{DisplayItem, Engine, Font, MediaContext, Request, TextMeasurer, Url};

struct Fixed;

impl TextMeasurer for Fixed {
    fn width(&mut self, text: &str, font: Font) -> f32 {
        text.chars().count() as f32 * font.size / 2.0
    }
}

fn fixture(name: &str) -> Url {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
        .canonicalize()
        .unwrap();
    Url::from_file_path(path).unwrap()
}

/// The address of a file among the fixtures that may not be there.
fn fixture_address(name: &str) -> Url {
    fixture("index.html").join(name).unwrap()
}

fn load(name: &str) -> oxide_engine::Page {
    Engine::new()
        .load(&Request {
            url: fixture(name).into(),
            from: None,
            form: None,
        })
        .unwrap()
}

#[test]
fn the_index_fixture_renders() {
    let page = load("index.html");
    assert_eq!(page.title.as_deref(), Some("Oxide test page"));
    assert_eq!(page.notes, Vec::<String>::new());
    let rendered = page.render(&MediaContext::default(), &mut Fixed);

    let text: String = rendered
        .display
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, .. } => Some(format!("{text} ")),
            _ => None,
        })
        .collect();
    assert!(text.contains("Oxide renders this page"));
    assert!(text.contains("<tag> & é € →"));
    assert!(!text.contains("must never appear"));
    assert!(!text.contains("--accent"), "stylesheets are not shown");

    let (offsets, size) = (Default::default(), [800.0, 600.0]);
    let found = rendered.display.hits.iter().any(|hit| {
        let point = [hit.rect.x + 1.0, hit.rect.y + 1.0];
        rendered.link_at(point, [0.0, 0.0], size, &offsets) == Some(&fixture("second.html"))
    });
    assert!(found, "the link to the second page can be clicked");
    assert!(rendered.anchor("details").unwrap() > 500.0);
    assert_eq!(rendered.anchor("top"), Some(0.0));
    assert_eq!(rendered.anchor("nowhere"), None);
    // The external stylesheet set the canvas color.
    assert_eq!(rendered.display.canvas.r, 0xfb);
}

#[test]
fn plain_text_is_not_parsed_as_markup() {
    let rendered = load("text.txt").render(&MediaContext::default(), &mut Fixed);
    assert!(
        rendered
            .display
            .items
            .iter()
            .any(|item| matches!(item, DisplayItem::Text { text, .. } if text.contains("<b>This")))
    );
}

#[test]
fn web_links_to_local_files_are_blocked() {
    let request = Request {
        url: fixture("index.html").into(),
        from: Some(Url::parse("https://example.com/").unwrap()),
        form: None,
    };
    let error = Engine::new().load(&request).map(|p| p.title).unwrap_err();
    assert!(error.to_string().contains("local files"), "{error}");
}

#[test]
fn images_are_loaded_and_drawn_at_their_size() {
    let engine = Engine::new();
    let mut page = load("images.html");
    let images = |page: &oxide_engine::Page| -> Vec<(f32, f32)> {
        page.render(&MediaContext::default(), &mut Fixed)
            .display
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Image { rect, .. } => Some((rect.width, rect.height)),
                _ => None,
            })
            .collect()
    };
    assert!(images(&page).is_empty(), "nothing is drawn before loading");

    let requests = page.image_requests();
    assert_eq!(requests.len(), 3, "each address once");
    page.add_images(engine.load_images(&page.url, &requests, &|| false));
    let sizes = images(&page);
    for expected in [(320.0, 180.0), (160.0, 90.0), (24.0, 24.0)] {
        assert!(sizes.contains(&expected), "{expected:?} in {sizes:?}");
    }
    assert_eq!(sizes.len(), 9, "the missing ones are not drawn");
}

#[test]
fn background_images_are_asked_for_by_painting_and_then_drawn() {
    let engine = Engine::new();
    let mut page = load("backgrounds.html");
    assert_eq!(page.notes, Vec::<String>::new());
    let drawn = |page: &oxide_engine::Page| {
        let rendered = page.render(&MediaContext::default(), &mut Fixed);
        let images = rendered
            .display
            .items
            .iter()
            .filter(|item| matches!(item, DisplayItem::Image { .. }))
            .count();
        (images, rendered.backgrounds_wanted)
    };
    let (images, wanted) = drawn(&page);
    assert_eq!(images, 0, "nothing is drawn before loading");
    // Each address once, relative to the stylesheet that named it.
    let mut expected = ["ring.png", "landscape.png", "no-such-file.png"].map(fixture_address);
    expected.sort();
    let mut asked = wanted.clone();
    asked.sort();
    assert_eq!(asked, expected);

    let urls = page.request_backgrounds(&wanted);
    assert_eq!(urls.len(), 3);
    assert!(page.request_backgrounds(&wanted).is_empty(), "asked once");
    let loaded = engine.load_backgrounds(&page.url, &urls, &|| false);
    assert_eq!(loaded.len(), 2);
    page.add_backgrounds(loaded);
    let (images, wanted) = drawn(&page);
    // Eight boxes with one image each, and one with two.
    assert_eq!(images, 9);
    assert_eq!(wanted, [fixture_address("no-such-file.png")]);
    assert!(page.request_backgrounds(&wanted).is_empty());
}

#[test]
fn svg_elements_and_files_are_drawn_at_the_size_shown() {
    let engine = Engine::new();
    let mut page = load("svg.html");
    let pictures = |page: &oxide_engine::Page| -> Vec<(f32, f32, u32)> {
        page.render(&MediaContext::default(), &mut Fixed)
            .display
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Image { rect, bitmap, .. } => {
                    Some((rect.width, rect.height, bitmap.width))
                }
                _ => None,
            })
            .collect()
    };
    // The elements in the page need nothing loaded.
    let inline = pictures(&page);
    assert!(inline.contains(&(16.0, 16.0, 32)), "{inline:?}");
    assert!(inline.contains(&(32.0, 32.0, 64)), "{inline:?}");
    assert!(inline.contains(&(420.0, 110.0, 840)), "{inline:?}");

    page.add_images(engine.load_images(&page.url, &page.image_requests(), &|| false));
    let loaded = pictures(&page);
    for side in [120.0, 60.0, 24.0] {
        let expected = (side, side, side as u32 * 2);
        assert!(loaded.contains(&expected), "{expected:?} in {loaded:?}");
    }
}

#[test]
fn what_is_inside_svg_is_not_shown_as_text() {
    let page = oxide_engine::Page::from_html(
        fixture("svg.html"),
        "<p>a<svg width=20 height=10><text>hidden</text><title>also</title></svg>b</p>",
    );
    let rendered = page.render(&MediaContext::default(), &mut Fixed);
    let text: String = rendered
        .display
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "ab");
}
