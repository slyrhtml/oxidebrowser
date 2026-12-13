//! Decoded images.

use std::{
    collections::HashMap,
    fmt,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use oxide_dom::NodeId;

/// The image shown by each element that has one.
pub type Images = HashMap<NodeId, Arc<Bitmap>>;

/// The most pixels a vector picture is drawn with along one side.
const MAX_DRAWN_SIDE: f32 = 2048.0;
/// Pixels drawn for each CSS pixel, so that dense screens stay sharp.
const OVERSAMPLE: f32 = 2.0;
/// Sizes of one vector picture that are kept.
const KEPT: usize = 4;

/// A picture that can be drawn at any size.
pub trait Rasterize: Send + Sync {
    /// `width * height * 4` bytes of straight RGBA.
    fn rasterize(&self, width: u32, height: u32) -> Vec<u8>;
    /// About how much memory the picture takes before it is drawn.
    fn bytes(&self) -> usize;
}

struct Vector {
    source: Box<dyn Rasterize>,
    drawn: Mutex<Vec<Arc<Bitmap>>>,
}

/// Pixels as straight RGBA bytes, row by row.
pub struct Bitmap {
    id: u64,
    pub width: u32,
    pub height: u32,
    /// The size the image asks to be shown at, which is larger than the pixel
    /// size if it was scaled down on loading.
    pub natural: (u32, u32),
    pub rgba: Vec<u8>,
    /// Set for a picture that has no pixels until it is given a size.
    vector: Option<Vector>,
}

impl Bitmap {
    /// `rgba` must hold `width * height * 4` bytes.
    pub fn new(width: u32, height: u32, natural: (u32, u32), rgba: Vec<u8>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        debug_assert_eq!(rgba.len(), width as usize * height as usize * 4);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            width,
            height,
            natural,
            rgba,
            vector: None,
        }
    }

    /// A vector picture. It has no pixels of its own: paint it with what
    /// [`sized`](Self::sized) gives.
    pub fn vector(natural: (u32, u32), source: Box<dyn Rasterize>) -> Self {
        let mut bitmap = Self::new(0, 0, natural, Vec::new());
        bitmap.vector = Some(Vector {
            source,
            drawn: Mutex::default(),
        });
        bitmap
    }

    pub fn is_vector(&self) -> bool {
        self.vector.is_some()
    }

    /// The memory held for the picture, not counting the sizes drawn from it.
    pub fn bytes(&self) -> usize {
        self.rgba.len() + self.vector.as_ref().map_or(0, |v| v.source.bytes())
    }

    /// The pixels to show the picture at a size in CSS pixels. Those of a
    /// vector picture are drawn when first asked for.
    pub fn sized(self: &Arc<Self>, width: f32, height: f32) -> Arc<Self> {
        let Some(vector) = &self.vector else {
            return self.clone();
        };
        // Shrunk as a whole if too big, to keep its shape.
        let longest = width.max(height).max(1.0);
        let scale = OVERSAMPLE.min(MAX_DRAWN_SIDE / longest);
        let side = |length: f32| (length * scale).ceil().clamp(1.0, MAX_DRAWN_SIDE) as u32;
        let (width, height) = (side(width), side(height));
        let mut drawn = vector.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = drawn
            .iter()
            .find(|b| (b.width, b.height) == (width, height))
        {
            return found.clone();
        }
        let pixels = vector.source.rasterize(width, height);
        let bitmap = Arc::new(Self::new(width, height, self.natural, pixels));
        if drawn.len() == KEPT {
            drawn.remove(0);
        }
        drawn.push(bitmap.clone());
        bitmap
    }

    /// Tells bitmaps apart, so that each is uploaded once.
    pub fn id(&self) -> u64 {
        self.id
    }
}

impl PartialEq for Bitmap {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for Bitmap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Bitmap({}x{})", self.width, self.height)
    }
}
