//! Two-page spread layout.
//!
//! This is deliberately a pure function of (page count, page sizes, options) so it can be
//! unit-tested and recomputed cheaply whenever page sizes arrive from the background scanner.
//!
//! Navigation in the app is anchored to a *page index*, never to a spread index, so the
//! reader does not jump when the layout changes (e.g. a wide page is detected later, or the
//! user toggles "cover alone").

use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ViewMode {
    Single,
    Double,
    /// Webtoon: one column of pages read by scrolling down.
    Scroll,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LayoutOpts {
    pub mode: ViewMode,
    /// Japanese manga: the first page of a spread goes on the right.
    pub rtl: bool,
    /// Show page 0 alone (books with a cover). Turning this off shifts every pair by one.
    pub cover_alone: bool,
    /// Pages whose width/height ratio exceeds this are treated as an already-joined
    /// two-page image and shown alone.
    pub wide_ratio: f32,
    /// Per-book manual fixes: each page in this set is shown alone, which re-aligns all
    /// pairs after it. This handles a missing or extra page in the middle of a scan.
    pub forced_single: BTreeSet<usize>,
}

impl Default for LayoutOpts {
    fn default() -> Self {
        Self {
            mode: ViewMode::Double,
            rtl: true,
            cover_alone: true,
            wide_ratio: 1.0,
            forced_single: BTreeSet::new(),
        }
    }
}

/// One screenful. `pages` is in *reading order*: `pages[0]` is read first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spread {
    pub first: usize,
    pub second: Option<usize>,
}

impl Spread {
    /// Returns `(left, right)` as they appear on screen.
    pub fn screen_order(&self, rtl: bool) -> (Option<usize>, Option<usize>) {
        match (self.second, rtl) {
            (None, _) => (Some(self.first), None),
            (Some(s), false) => (Some(self.first), Some(s)),
            (Some(s), true) => (Some(s), Some(self.first)),
        }
    }

    pub fn pages(&self) -> impl Iterator<Item = usize> {
        std::iter::once(self.first).chain(self.second)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub spreads: Vec<Spread>,
    /// page index -> spread index
    page_to_spread: Vec<usize>,
}

impl Layout {
    /// `sizes[i]` is `Some((w, h))` once page `i`'s dimensions are known.
    pub fn compute(sizes: &[Option<(u32, u32)>], opts: &LayoutOpts) -> Self {
        let n = sizes.len();
        let wide = |i: usize| match sizes[i] {
            Some((w, h)) if h > 0 => (w as f32 / h as f32) > opts.wide_ratio,
            _ => false,
        };
        let alone =
            |i: usize| (opts.cover_alone && i == 0) || opts.forced_single.contains(&i) || wide(i);

        let mut spreads = Vec::with_capacity(n);
        let mut page_to_spread = vec![0; n];
        let mut i = 0;
        while i < n {
            let pair = opts.mode == ViewMode::Double && i + 1 < n && !alone(i) && !alone(i + 1);
            let s = Spread {
                first: i,
                second: pair.then_some(i + 1),
            };
            for p in s.pages() {
                page_to_spread[p] = spreads.len();
            }
            spreads.push(s);
            i += if pair { 2 } else { 1 };
        }
        Self {
            spreads,
            page_to_spread,
        }
    }

    pub fn len(&self) -> usize {
        self.spreads.len()
    }

    pub fn is_empty(&self) -> bool {
        self.spreads.is_empty()
    }

    pub fn spread_of(&self, page: usize) -> usize {
        self.page_to_spread
            .get(page)
            .copied()
            .unwrap_or_else(|| self.spreads.len().saturating_sub(1))
    }

    /// First page of the spread `delta` spreads away from the one containing `page`.
    pub fn step(&self, page: usize, delta: isize) -> usize {
        if self.spreads.is_empty() {
            return 0;
        }
        let cur = self.spread_of(page) as isize;
        let target = (cur + delta).clamp(0, self.spreads.len() as isize - 1) as usize;
        self.spreads[target].first
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Option<(u32, u32)> = Some((1000, 1500)); // portrait
    const W: Option<(u32, u32)> = Some((2000, 1500)); // wide (joined spread)

    fn firsts(l: &Layout) -> Vec<(usize, Option<usize>)> {
        l.spreads.iter().map(|s| (s.first, s.second)).collect()
    }

    #[test]
    fn cover_alone_then_pairs() {
        let l = Layout::compute(&[P; 5], &LayoutOpts::default());
        assert_eq!(firsts(&l), vec![(0, None), (1, Some(2)), (3, Some(4))]);
    }

    #[test]
    fn no_cover_shifts_pairs() {
        let opts = LayoutOpts {
            cover_alone: false,
            ..Default::default()
        };
        let l = Layout::compute(&[P; 5], &opts);
        assert_eq!(firsts(&l), vec![(0, Some(1)), (2, Some(3)), (4, None)]);
    }

    #[test]
    fn wide_page_is_alone_and_realigns() {
        // 0 cover, 1-2 pair, 3 alone (its partner 4 is wide), 4 wide, 5-6 pair
        let sizes = [P, P, P, P, W, P, P];
        let l = Layout::compute(&sizes, &LayoutOpts::default());
        assert_eq!(
            firsts(&l),
            vec![(0, None), (1, Some(2)), (3, None), (4, None), (5, Some(6))]
        );
    }

    #[test]
    fn unknown_sizes_are_treated_as_portrait() {
        let sizes = [None, None, None];
        let l = Layout::compute(&sizes, &LayoutOpts::default());
        assert_eq!(firsts(&l), vec![(0, None), (1, Some(2))]);
    }

    #[test]
    fn forced_single_fixes_missing_page_mid_book() {
        let mut opts = LayoutOpts::default();
        opts.forced_single.insert(3);
        let l = Layout::compute(&[P; 8], &opts);
        assert_eq!(
            firsts(&l),
            vec![
                (0, None),
                (1, Some(2)),
                (3, None),
                (4, Some(5)),
                (6, Some(7))
            ]
        );
    }

    #[test]
    fn single_mode() {
        let opts = LayoutOpts {
            mode: ViewMode::Single,
            ..Default::default()
        };
        let l = Layout::compute(&[P; 3], &opts);
        assert_eq!(l.len(), 3);
    }

    #[test]
    fn screen_order_rtl() {
        let s = Spread {
            first: 1,
            second: Some(2),
        };
        assert_eq!(s.screen_order(true), (Some(2), Some(1)));
        assert_eq!(s.screen_order(false), (Some(1), Some(2)));
    }

    #[test]
    fn step_is_anchored_to_pages() {
        let l = Layout::compute(&[P; 5], &LayoutOpts::default());
        assert_eq!(l.step(0, 1), 1);
        assert_eq!(l.step(2, 1), 3); // page 2 is in spread (1,2)
        assert_eq!(l.step(4, 1), 3); // clamps at the end
        assert_eq!(l.step(3, -5), 0);
        assert_eq!(l.spread_of(4), 2);
    }
}
