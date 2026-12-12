//! Decoded images.

use std::{
    collections::HashMap,
    fmt,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use oxide_dom::NodeId;

/// The image shown by each element that has one.
pub type Images = HashMap<NodeId, Arc<Bitmap>>;

/// Pixels as straight RGBA bytes, row by row.
pub struct Bitmap {
    id: u64,
    pub width: u32,
    pub height: u32,
    /// The size the image asks to be shown at, which is larger than the pixel
    /// size if it was scaled down on loading.
    pub natural: (u32, u32),
    pub rgba: Vec<u8>,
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
        }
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
