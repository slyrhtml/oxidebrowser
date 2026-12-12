//! Regions that clip, scroll or stay put, and where their content lands once
//! scroll positions are known.

use std::collections::HashMap;

use oxide_dom::NodeId;
use oxide_layout::Rect;

use crate::DisplayList;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FrameKind {
    /// Cuts content off.
    Clip,
    /// Cuts content off, and can be scrolled up to `max` in each direction.
    Scroll { node: NodeId, max: [f32; 2] },
    /// Stays where it is in the viewport.
    Fixed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub parent: Option<usize>,
    /// The clip, in the parent's coordinates. Unused for `Fixed`.
    pub rect: Rect,
    pub kind: FrameKind,
}

/// A clickable area, or one that covers what is under it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub rect: Rect,
    pub frame: Option<usize>,
    /// The link, control or label clicked, or `None` for a box that only covers.
    pub target: Option<NodeId>,
}

/// How far each scrolling element has been scrolled.
pub type ScrollOffsets = HashMap<NodeId, [f32; 2]>;

/// Where the content of a frame lands, in document coordinates: add `offset` to
/// its positions, then cut to `clip`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub offset: [f32; 2],
    /// `None` means nothing is cut.
    pub clip: Option<Rect>,
}

impl Placement {
    const PAGE: Self = Self {
        offset: [0.0, 0.0],
        clip: None,
    };

    pub fn apply(&self, rect: Rect) -> Rect {
        Rect {
            x: rect.x + self.offset[0],
            y: rect.y + self.offset[1],
            ..rect
        }
    }

    /// The part of `rect` that can be seen.
    pub fn visible(&self, rect: Rect) -> Option<Rect> {
        let moved = self.apply(rect);
        match self.clip {
            Some(clip) => intersect(moved, clip),
            None => Some(moved),
        }
    }
}

/// The overlap of two rectangles, if they have one.
pub fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let width = a.right().min(b.right()) - x;
    let height = a.bottom().min(b.bottom()) - y;
    (width > 0.0 && height > 0.0).then_some(Rect {
        x,
        y,
        width,
        height,
    })
}

/// An empty clip, which hides everything. `None` would hide nothing.
const NOTHING: Rect = Rect {
    x: 0.0,
    y: 0.0,
    width: 0.0,
    height: 0.0,
};

impl DisplayList {
    /// One placement per frame. `page_scroll` and `viewport` place fixed frames.
    pub fn placements(
        &self,
        page_scroll: [f32; 2],
        viewport: [f32; 2],
        offsets: &ScrollOffsets,
    ) -> Vec<Placement> {
        let mut out: Vec<Placement> = Vec::with_capacity(self.frames.len());
        for frame in &self.frames {
            let parent = frame.parent.map_or(Placement::PAGE, |p| out[p]);
            let clip = || Some(parent.visible(frame.rect).unwrap_or(NOTHING));
            out.push(match frame.kind {
                FrameKind::Clip => Placement {
                    offset: parent.offset,
                    clip: clip(),
                },
                FrameKind::Scroll { node, max } => {
                    let at = offsets.get(&node).copied().unwrap_or_default();
                    Placement {
                        offset: [
                            parent.offset[0] - at[0].clamp(0.0, max[0]),
                            parent.offset[1] - at[1].clamp(0.0, max[1]),
                        ],
                        clip: clip(),
                    }
                }
                FrameKind::Fixed => Placement {
                    offset: page_scroll,
                    clip: Some(Rect {
                        x: page_scroll[0],
                        y: page_scroll[1],
                        width: viewport[0],
                        height: viewport[1],
                    }),
                },
            });
        }
        out
    }

    /// The clip on a frame's content with nothing scrolled, or `None` if it
    /// cannot widen the page.
    pub(crate) fn page_clip(&self, frame: usize) -> Option<Rect> {
        let mut clip = None;
        let mut next = Some(frame);
        while let Some(index) = next {
            let frame = &self.frames[index];
            if frame.kind == FrameKind::Fixed {
                return None;
            }
            clip = Some(match clip {
                None => frame.rect,
                Some(clip) => intersect(clip, frame.rect)?,
            });
            next = frame.parent;
        }
        clip
    }

    /// What would be clicked at a point in document coordinates.
    pub fn target_at(&self, point: [f32; 2], placements: &[Placement]) -> Option<NodeId> {
        // Later items paint on top, so search from the end.
        self.hits
            .iter()
            .rev()
            .find(|hit| {
                let placement = hit.frame.map_or(Placement::PAGE, |f| placements[f]);
                placement
                    .visible(hit.rect)
                    .is_some_and(|r| r.contains(point[0], point[1]))
            })
            .and_then(|hit| hit.target)
    }

    /// The innermost element under a point that can still scroll by `delta`,
    /// and how far it can go.
    pub fn scroller_at(
        &self,
        point: [f32; 2],
        delta: [f32; 2],
        placements: &[Placement],
        offsets: &ScrollOffsets,
    ) -> Option<(NodeId, [f32; 2])> {
        // Children come after parents, so the last match is the innermost.
        self.frames
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, frame)| {
                let FrameKind::Scroll { node, max } = frame.kind else {
                    return None;
                };
                let under = placements[index]
                    .clip
                    .is_some_and(|c| c.contains(point[0], point[1]));
                let at = offsets.get(&node).copied().unwrap_or_default();
                let moves = |axis: usize| {
                    (delta[axis] > 0.0 && at[axis] < max[axis])
                        || (delta[axis] < 0.0 && at[axis] > 0.0)
                };
                (under && (moves(0) || moves(1))).then_some((node, max))
            })
    }
}
