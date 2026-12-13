//! Which cascade layer wins over which.

use std::collections::HashMap;

use oxide_css::{LayerName, Stylesheet};

/// The rank of rules that are in no layer, which win over all that are.
pub(crate) const UNLAYERED: u32 = u32::MAX;

/// The layers of a page's stylesheets, ranked.
#[derive(Default)]
pub(crate) struct Layers(HashMap<LayerName, u32>);

impl Layers {
    /// A later layer outranks an earlier one, and a layer's own rules outrank
    /// those of the layers inside it.
    pub fn new(sheets: &[Stylesheet]) -> Self {
        // The layers directly inside each, in the order first named.
        let mut inside: HashMap<&[_], Vec<&LayerName>> = HashMap::new();
        let mut seen = std::collections::HashSet::new();
        for name in sheets.iter().flat_map(|s| &s.layers) {
            if seen.insert(name) {
                inside
                    .entry(&name[..name.len() - 1])
                    .or_default()
                    .push(name);
            }
        }
        let mut ranks = HashMap::new();
        // Walked without recursion: a name is pushed once to go inside it and
        // again to rank it after.
        let below = |name: &[_]| inside.get(name).into_iter().flatten().rev();
        let mut waiting: Vec<(&LayerName, bool)> = below(&[]).map(|&n| (n, false)).collect();
        while let Some((name, entered)) = waiting.pop() {
            if entered {
                ranks.insert(name.clone(), ranks.len() as u32);
            } else {
                waiting.push((name, true));
                waiting.extend(below(name).map(|&n| (n, false)));
            }
        }
        Self(ranks)
    }

    pub fn rank(&self, layer: Option<&LayerName>) -> u32 {
        layer
            .and_then(|name| self.0.get(name))
            .copied()
            .unwrap_or(UNLAYERED)
    }
}
