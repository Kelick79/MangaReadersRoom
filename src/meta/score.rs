//! How well a search result fits the series: names compared ignoring case, spaces and
//! punctuation, then the book's kind (comic or novel) checked against the result's format.

use super::Candidate;
use crate::library::Kind;
use crate::naming;

/// Auto-apply only above this, and only when the runner-up is clearly behind.
pub const SURE: f32 = 0.9;
pub const MARGIN: f32 = 0.08;
/// Below this a candidate is not worth showing.
pub const SHOW: f32 = 0.35;

/// Similarity of two names, 0..=1: equal (ignoring spacing/punctuation) is 1, otherwise
/// the Dice coefficient of character pairs, with a bonus when one name contains the other.
pub fn similarity(a: &str, b: &str) -> f32 {
    let (a, b) = (naming::compact(a), naming::compact(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let pairs = |s: &str| -> Vec<(char, char)> {
        let c: Vec<char> = s.chars().collect();
        if c.len() == 1 {
            return vec![(c[0], ' ')];
        }
        c.windows(2).map(|w| (w[0], w[1])).collect()
    };
    let (pa, mut pb) = (pairs(&a), pairs(&b));
    let total = (pa.len() + pb.len()) as f32;
    let mut hit = 0usize;
    for p in &pa {
        if let Some(i) = pb.iter().position(|q| q == p) {
            pb.swap_remove(i);
            hit += 1;
        }
    }
    let dice = 2.0 * hit as f32 / total;
    // "진격의 거인" vs "진격의 거인 Before the Fall" is close but not the same work
    let contains = a.contains(&b) || b.contains(&a);
    let (la, lb) = (a.chars().count() as f32, b.chars().count() as f32);
    let ratio = la.min(lb) / la.max(lb);
    if contains {
        (0.6 + 0.35 * ratio).max(dice)
    } else {
        dice
    }
}

fn format_fits(kind: Kind, format: &str) -> Option<bool> {
    let f = format.to_lowercase();
    if f.is_empty() {
        return None;
    }
    let novel = f.contains("novel");
    Some(match kind {
        Kind::Novel => novel,
        Kind::Comic => !novel,
    })
}

/// Score of one candidate for a query: the best name match, adjusted by format.
pub fn score(query: &str, kind: Kind, c: &Candidate) -> f32 {
    let best = c
        .titles
        .iter()
        .map(|t| similarity(query, t))
        .fold(0.0f32, f32::max);
    match format_fits(kind, &c.format) {
        Some(true) => best,
        Some(false) => best - 0.2,
        None => best - 0.02,
    }
}

/// Candidates sorted best first with their scores.
pub fn rank(query: &str, kind: Kind, cands: Vec<Candidate>) -> Vec<(f32, Candidate)> {
    let mut v: Vec<(f32, Candidate)> = cands
        .into_iter()
        .map(|c| (score(query, kind, &c), c))
        .collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v
}

/// The winner, if it is sure enough to apply without asking.
pub fn sure(ranked: &[(f32, Candidate)]) -> Option<&Candidate> {
    let (s, c) = ranked.first()?;
    let runner = ranked.get(1).map(|r| r.0).unwrap_or(0.0);
    (*s >= SURE && s - runner >= MARGIN).then_some(c)
}

/// Do two candidates (from different sources) describe the same work? They share a name
/// exactly, and their years (when both known) are within one.
pub fn same_work(a: &Candidate, b: &Candidate) -> bool {
    let years_ok = match (a.year, b.year) {
        (Some(x), Some(y)) => x.abs_diff(y) <= 1,
        _ => true,
    };
    years_ok
        && a.titles.iter().any(|x| {
            let k = naming::compact(x);
            !k.is_empty() && b.titles.iter().any(|y| naming::compact(y) == k)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(titles: &[&str], format: &str) -> Candidate {
        Candidate {
            titles: titles.iter().map(|s| s.to_string()).collect(),
            format: format.into(),
            ..Default::default()
        }
    }

    #[test]
    fn names() {
        assert_eq!(similarity("진격의 거인", "진격의거인"), 1.0);
        assert!(similarity("진격의 거인", "진격의 거인 Before the Fall") < SURE);
        assert!(similarity("Berserk", "Berserk of Gluttony") < SURE);
        assert!(similarity("몬스터", "몬스터 헌터") < SURE);
        assert!(similarity("abc", "xyz") < 0.1);
    }

    #[test]
    fn format_breaks_ties_between_manga_and_novel() {
        let r = rank(
            "늑대와 향신료",
            Kind::Novel,
            vec![
                c(&["Ookami to Koushinryou", "늑대와 향신료"], "MANGA"),
                c(&["Ookami to Koushinryou", "늑대와 향신료"], "NOVEL"),
            ],
        );
        assert_eq!(r[0].1.format, "NOVEL");
        assert!(sure(&r).is_some());
    }

    #[test]
    fn two_exact_matches_are_not_sure() {
        let r = rank(
            "Monster",
            Kind::Comic,
            vec![c(&["Monster"], "MANGA"), c(&["Monster"], "ONE_SHOT")],
        );
        assert!(sure(&r).is_none());
    }

    #[test]
    fn same_work_across_sources() {
        let mut a = c(&["Shingeki no Kyojin", "進撃の巨人"], "MANGA");
        a.year = Some(2009);
        let mut b = c(&["Attack on Titan", "進撃の巨人", "진격의 거인"], "Manga");
        b.year = Some(2009);
        assert!(same_work(&a, &b));
        b.year = Some(2015);
        assert!(!same_work(&a, &b));
    }
}
