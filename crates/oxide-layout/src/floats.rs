//! Floats: where they go and the room they leave.

use oxide_style::{Clear, Float, Length};

use crate::{
    BoxFragment, Rect,
    block::{Containing, Context, Forced},
    boxes::LayoutBox,
};

/// The floats of one block formatting context.
#[derive(Debug, Default)]
pub(crate) struct Floats {
    /// Margin boxes.
    left: Vec<Rect>,
    right: Vec<Rect>,
    /// No float may start higher than one before it.
    lowest_top: f32,
}

impl Floats {
    /// The space between floats from `y` for `height`, within `left..right`.
    pub(crate) fn range(&self, y: f32, height: f32, left: f32, right: f32) -> (f32, f32) {
        let beside = |r: &&Rect| r.y < y + height.max(0.5) && r.bottom() > y;
        let start = self
            .left
            .iter()
            .filter(beside)
            .fold(left, |x, r| x.max(r.right()));
        let end = self
            .right
            .iter()
            .filter(beside)
            .fold(right, |x, r| x.min(r.x));
        (start, (end - start).max(0.0))
    }

    /// The next height below `y` at which a float ends.
    pub(crate) fn next_edge(&self, y: f32) -> Option<f32> {
        self.left
            .iter()
            .chain(&self.right)
            .map(Rect::bottom)
            .filter(|&bottom| bottom > y)
            .min_by(f32::total_cmp)
    }

    /// The height below the floats that `clear` names, or `None` if none.
    pub(crate) fn below(&self, clear: Clear) -> Option<f32> {
        let (left, right): (&[Rect], &[Rect]) = match clear {
            Clear::None => (&[], &[]),
            Clear::Left => (&self.left, &[]),
            Clear::Right => (&[], &self.right),
            Clear::Both => (&self.left, &self.right),
        };
        left.iter()
            .chain(right)
            .map(Rect::bottom)
            .max_by(f32::total_cmp)
    }

    pub(crate) fn bottom(&self) -> Option<f32> {
        self.below(Clear::Both)
    }

    /// Finds room for a float no higher than `y`, and records it.
    fn place(&mut self, side: Float, size: (f32, f32), y: f32, left: f32, width: f32) -> Rect {
        let mut y = y.max(self.lowest_top);
        let (x, space) = loop {
            let (x, space) = self.range(y, size.1, left, left + width);
            match self.next_edge(y) {
                Some(next) if size.0 > space + 0.01 => y = next,
                _ => break (x, space),
            }
        };
        let rect = Rect {
            x: if side == Float::Right {
                x + space - size.0
            } else {
                x
            },
            y,
            width: size.0,
            height: size.1,
        };
        self.lowest_top = y;
        if side == Float::Right {
            self.right.push(rect);
        } else {
            self.left.push(rect);
        }
        rect
    }
}

/// How much had been recorded at some moment, so that what was added after can
/// be moved along with the box that recorded it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mark {
    anchors: usize,
    waiting: usize,
    fixed: usize,
}

/// A box laid out at the origin, to be moved into place.
#[derive(Debug)]
pub(crate) struct Loose {
    pub fragment: BoxFragment,
    /// Top, right, bottom and left, with `auto` as zero.
    pub margin: [f32; 4],
    start: Mark,
    end: Mark,
}

impl Loose {
    /// The size of the margin box.
    pub(crate) fn outer(&self) -> (f32, f32) {
        let [top, right, bottom, left] = self.margin;
        (
            self.fragment.rect.width + left + right,
            self.fragment.rect.height + top + bottom,
        )
    }
}

impl<'t> Context<'_, 't> {
    pub(crate) fn mark(&self) -> Mark {
        Mark {
            anchors: self.anchors.len(),
            waiting: self.pending.last().map_or(0, Vec::len),
            fixed: self.fixed.len(),
        }
    }

    /// Moves what was recorded between two marks.
    pub(crate) fn shift(&mut self, start: Mark, end: Mark, dx: f32, dy: f32) {
        for anchor in &mut self.anchors[start.anchors..end.anchors] {
            anchor.1 += dy;
        }
        if let Some(waiting) = self.pending.last_mut() {
            for deferred in &mut waiting[start.waiting..end.waiting] {
                deferred.shift(dx, dy);
            }
        }
        for deferred in &mut self.fixed[start.fixed..end.fixed] {
            deferred.shift(dx, dy);
        }
    }

    /// Lays out a float or `inline-block`, as narrow as its content allows.
    pub(crate) fn loose(&mut self, node: &'t LayoutBox, containing: Containing) -> Loose {
        let style = &node.style;
        let margin = [
            style.margin.top,
            style.margin.right,
            style.margin.bottom,
            style.margin.left,
        ]
        .map(|m: Option<Length>| m.map_or(0.0, |l| l.resolve(containing.width)));
        let width = self.shrink_to_fit(node, containing.width);
        let mut loose = self.lay(node, containing, width, None);
        loose.margin = margin;
        loose
    }

    /// Lays a box out at the origin with the content size given.
    pub(crate) fn lay(
        &mut self,
        node: &'t LayoutBox,
        containing: Containing,
        width: f32,
        height: Option<f32>,
    ) -> Loose {
        let start = self.mark();
        let forced = Forced {
            width: Some(width),
            height,
            isolated: true,
        };
        let fragment = self.block(node, 0.0, 0.0, containing, forced, false);
        Loose {
            fragment,
            margin: [0.0; 4],
            start,
            end: self.mark(),
        }
    }

    /// The height `lay` would give a box, leaving no trace of having tried.
    pub(crate) fn probe(
        &mut self,
        node: &'t LayoutBox,
        containing: Containing,
        width: f32,
        height: Option<f32>,
    ) -> f32 {
        // Cached, since containers nest and each tries its items.
        let key = (
            std::ptr::from_ref(node),
            width.to_bits(),
            containing.width.to_bits(),
            containing.height.map(f32::to_bits),
        );
        if let Some(&tried) = self.probes.get(&key) {
            return tried;
        }
        let loose = self.lay(node, containing, width, height);
        self.forget(loose.start);
        let tall = loose.fragment.rect.height;
        self.probes.insert(key, tall);
        tall
    }

    /// Drops what was recorded after a mark.
    fn forget(&mut self, mark: Mark) {
        self.anchors.truncate(mark.anchors);
        if let Some(waiting) = self.pending.last_mut() {
            waiting.truncate(mark.waiting);
        }
        self.fixed.truncate(mark.fixed);
    }

    /// Moves a loose box so its margin box starts at `(x, y)`.
    pub(crate) fn settle(&mut self, loose: Loose, x: f32, y: f32) -> BoxFragment {
        let Loose {
            mut fragment,
            margin,
            start,
            end,
        } = loose;
        let dx = x + margin[3] - fragment.rect.x;
        let dy = y + margin[0] - fragment.rect.y;
        fragment.translate(dx, dy);
        self.shift(start, end, dx, dy);
        fragment
    }

    /// Lays out a float and puts it no higher than `y` in the containing block
    /// that starts at `left`.
    pub(crate) fn float(
        &mut self,
        node: &'t LayoutBox,
        left: f32,
        y: f32,
        containing: Containing,
    ) -> BoxFragment {
        let loose = self.loose(node, containing);
        self.place_float(loose, node, left, y, containing)
    }

    /// Places a float already laid out. Laying a box out twice to place it once
    /// would double the work at every level of nesting.
    pub(crate) fn place_float(
        &mut self,
        loose: Loose,
        node: &'t LayoutBox,
        left: f32,
        y: f32,
        containing: Containing,
    ) -> BoxFragment {
        let size = loose.outer();
        let at = match self.floats.last_mut() {
            Some(floats) => {
                let y = floats.below(node.style.clear).map_or(y, |b| y.max(b));
                floats.place(node.style.float, size, y, left, containing.width)
            }
            None => Rect {
                x: left,
                y,
                width: size.0,
                height: size.1,
            },
        };
        self.settle(loose, at.x, at.y)
    }
}
