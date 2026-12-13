//! Fetching and decoding the images of a page.

use std::{
    collections::HashMap,
    io::Cursor,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use oxide_dom::{Document, NodeId};
use oxide_network::{Client, Purpose, Url};
use oxide_paint::{Bitmap, Images, Rasterize};

/// Most different images loaded for one page.
pub(crate) const MAX_IMAGES: usize = 200;
/// Images fetched at once.
const AT_ONCE: usize = 6;
/// Longest side of an image as it is kept; larger ones are scaled down.
const MAX_SIDE: u32 = 4096;
/// Longest side that will be decoded at all.
const MAX_DECODED_SIDE: u32 = 16_384;
/// Memory one image may take while being decoded.
const MAX_DECODE_BYTES: u64 = 128 * 1024 * 1024;
/// Pixels kept for one page.
pub(crate) const MAX_PAGE_BYTES: usize = 256 * 1024 * 1024;

/// An image one or more elements ask for.
#[derive(Debug, Clone)]
pub struct ImageRequest {
    pub url: Url,
    nodes: Vec<NodeId>,
}

/// What a page's `<img>` elements refer to, each address once.
pub(crate) fn requests(doc: &Document, base: &Url) -> Vec<ImageRequest> {
    let mut found: Vec<ImageRequest> = Vec::new();
    let mut seen: HashMap<Url, usize> = HashMap::new();
    for node in doc.elements_by_tag("img") {
        let Some(element) = doc.element(node) else {
            continue;
        };
        // Without a `src`, the first of the `srcset` candidates will do.
        let source = element
            .attr("src")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                element
                    .attr("srcset")?
                    .split(',')
                    .next()?
                    .split_whitespace()
                    .next()
            });
        let Some(url) = source.and_then(|s| base.join(s).ok()) else {
            continue;
        };
        match seen.get(&url) {
            Some(&index) => found[index].nodes.push(node),
            None if found.len() < MAX_IMAGES => {
                seen.insert(url.clone(), found.len());
                found.push(ImageRequest {
                    url,
                    nodes: vec![node],
                });
            }
            None => {}
        }
    }
    found
}

/// An SVG picture, to be drawn at whatever size it is shown.
struct Drawing(oxide_svg::Scene);

impl Rasterize for Drawing {
    fn rasterize(&self, width: u32, height: u32) -> Vec<u8> {
        self.0.rasterize(width, height)
    }

    fn bytes(&self) -> usize {
        self.0.bytes()
    }
}

pub(crate) fn vector(scene: oxide_svg::Scene) -> Bitmap {
    let (width, height) = scene.natural();
    let side = |length: f32| length.ceil().clamp(0.0, MAX_DECODED_SIDE as f32) as u32;
    Bitmap::vector((side(width), side(height)), Box::new(Drawing(scene)))
}

/// Decodes PNG, JPEG, GIF (first frame), WebP and SVG.
pub(crate) fn decode(bytes: &[u8]) -> Result<Bitmap, String> {
    if oxide_svg::is_svg(bytes) {
        return oxide_svg::parse(bytes)
            .map(vector)
            .ok_or_else(|| "no <svg> element".to_owned());
    }
    let fail = |e: image::ImageError| e.to_string();
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODED_SIDE);
    limits.max_image_height = Some(MAX_DECODED_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(fail)?;
    let (width, height) = decoder.dimensions();
    // The decoder does not count its output against the limit itself.
    if decoder.total_bytes() > MAX_DECODE_BYTES {
        return Err(format!("{width}x{height} is too large"));
    }
    let orientation = decoder.orientation().map_err(fail)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(fail)?;
    // Cameras store photos sideways and say which way is up.
    image.apply_orientation(orientation);
    let natural = (image.width(), image.height());
    if natural.0 > MAX_SIDE || natural.1 > MAX_SIDE {
        image = image.thumbnail(MAX_SIDE, MAX_SIDE);
    }
    let pixels = image.into_rgba8();
    Ok(Bitmap::new(
        pixels.width(),
        pixels.height(),
        natural,
        pixels.into_raw(),
    ))
}

fn fetch(client: &Client, url: &Url, page: &Url) -> Result<Bitmap, String> {
    let response = client
        .fetch(url, Purpose::Subresource { from: page })
        .map_err(|e| e.to_string())?;
    if response.status >= 400 {
        return Err(format!("status {}", response.status));
    }
    decode(&response.body)
}

/// Loads the images asked for, several at a time. Stops early if `cancelled`.
/// Those that fail are left out and keep their alternative text.
pub(crate) fn load(
    client: &Client,
    page: &Url,
    requests: &[ImageRequest],
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Images {
    let urls: Vec<&Url> = requests.iter().map(|r| &r.url).collect();
    let mut images = Images::new();
    for (index, bitmap) in fetch_all(client, page, &urls, cancelled) {
        for &node in &requests[index].nodes {
            images.insert(node, bitmap.clone());
        }
    }
    images
}

/// Fetches and decodes each address, giving those that worked with their place
/// in `urls`.
pub(crate) fn fetch_all(
    client: &Client,
    page: &Url,
    urls: &[&Url],
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Vec<(usize, Arc<Bitmap>)> {
    let next = AtomicUsize::new(0);
    let kept = AtomicUsize::new(0);
    let loaded = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(urls.len()) {
            scope.spawn(|| {
                while !cancelled() && kept.load(Ordering::Relaxed) < MAX_PAGE_BYTES {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&url) = urls.get(index) else {
                        break;
                    };
                    // A panic in a decoder costs one image, not the page.
                    let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        fetch(client, url, page)
                    }));
                    let bitmap = match decoded {
                        Ok(Ok(bitmap)) => Arc::new(bitmap),
                        Ok(Err(error)) => {
                            tracing::debug!(%url, "image: {error}");
                            continue;
                        }
                        Err(_) => continue,
                    };
                    kept.fetch_add(bitmap.bytes(), Ordering::Relaxed);
                    if let Ok(mut loaded) = loaded.lock() {
                        loaded.push((index, bitmap));
                    }
                }
            });
        }
    });
    loaded.into_inner().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(format: image::ImageFormat, width: u32, height: u32) -> Vec<u8> {
        let pixels = image::RgbImage::from_pixel(width, height, image::Rgb([200, 30, 30]));
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(pixels)
            .write_to(&mut bytes, format)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn decodes_the_common_formats() {
        use image::ImageFormat::{Gif, Jpeg, Png, WebP};
        for format in [Png, Jpeg, Gif, WebP] {
            let bitmap = decode(&encode(format, 3, 2)).unwrap();
            assert_eq!((bitmap.width, bitmap.height), (3, 2), "{format:?}");
            assert_eq!(bitmap.rgba.len(), 24);
            assert!(bitmap.rgba[0] > 150, "{format:?}");
        }
        let svg = decode(br#"<?xml version="1.0"?><svg width="3" height="2"/>"#).unwrap();
        assert_eq!((svg.is_vector(), svg.natural), (true, (3, 2)));
        assert!(decode(b"<p>not a picture</p>").is_err());
        assert!(decode(&encode(Png, 20, 20)[..30]).is_err());
    }

    #[test]
    fn large_images_are_scaled_down_but_keep_their_size() {
        let bitmap = decode(&encode(image::ImageFormat::Png, 5000, 10)).unwrap();
        assert_eq!((bitmap.width, bitmap.natural), (4096, (5000, 10)));
    }

    #[test]
    fn each_address_is_requested_once() {
        let doc = oxide_html::parse(
            "<img src=a.png><img src=' a.png '><img srcset='b.png 1x, c.png 2x'><img>",
        );
        let base = Url::parse("https://example.com/dir/").unwrap();
        let found = requests(&doc, &base);
        let urls: Vec<&str> = found.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://example.com/dir/a.png",
                "https://example.com/dir/b.png"
            ]
        );
        assert_eq!(found[0].nodes.len(), 2);
    }
}
