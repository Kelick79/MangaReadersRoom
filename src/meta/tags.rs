//! The library's own genre and tag list: about 30 tags, the same in every language.
//!
//! AniList's 19 genres and MangaUpdates' 36 genres are fixed lists, and the AniList tags
//! worth showing are a known handful, so synonyms are merged here by a table rather than
//! by an AI: it works offline, costs nothing and gives the same answer every time.
//! Display names come from the locale files (`tag.<id>`).

/// Canonical tag ids in the order the sidebar shows them: genres, then themes, then
/// readership.
pub const TAGS: &[&str] = &[
    "action",
    "adventure",
    "comedy",
    "drama",
    "fantasy",
    "romance",
    "slice_of_life",
    "mystery",
    "thriller",
    "horror",
    "psychological",
    "scifi",
    "supernatural",
    "sports",
    "historical",
    "school",
    "martial_arts",
    "isekai",
    "mecha",
    "music",
    "food",
    "military",
    "work",
    "harem",
    "bl",
    "gl",
    "mature",
    "shounen",
    "shoujo",
    "seinen",
    "josei",
];

/// Map one source label (genre or tag, any source) to a canonical id.
pub fn map(label: &str) -> Option<&'static str> {
    let l = label.trim().to_lowercase().replace(['-', '_'], " ");
    Some(match l.as_str() {
        "action" => "action",
        "adventure" => "adventure",
        "comedy" | "parody" | "gag humor" => "comedy",
        "drama" | "tragedy" => "drama",
        "fantasy" | "magic" | "mahou shoujo" | "urban fantasy" => "fantasy",
        "romance" | "love triangle" => "romance",
        "slice of life" | "iyashikei" => "slice_of_life",
        "mystery" | "detective" => "mystery",
        "thriller" | "crime" | "survival" | "revenge" => "thriller",
        "horror" | "zombie" | "body horror" => "horror",
        "psychological" => "psychological",
        "sci fi" | "scifi" | "science fiction" | "cyberpunk" | "space" | "time manipulation" => {
            "scifi"
        }
        "supernatural" | "ghost" | "youkai" | "vampire" => "supernatural",
        "sports" | "baseball" | "basketball" | "football" | "boxing" | "volleyball" => "sports",
        "historical" | "samurai" => "historical",
        "school" | "school life" | "school club" => "school",
        "martial arts" | "wuxia" => "martial_arts",
        "isekai" | "reincarnation" | "transported" => "isekai",
        "mecha" | "robots" => "mecha",
        "music" | "idol" | "band" => "music",
        "food" | "cooking" | "gourmet" => "food",
        "military" | "war" => "military",
        "workplace" | "office" | "office lady" | "medicine" => "work",
        "harem" | "reverse harem" => "harem",
        "yaoi" | "shounen ai" | "boys' love" | "boys love" => "bl",
        "yuri" | "shoujo ai" | "girls' love" | "girls love" => "gl",
        "adult" | "mature" | "smut" | "ecchi" | "hentai" => "mature",
        "shounen" => "shounen",
        "shoujo" => "shoujo",
        "seinen" => "seinen",
        "josei" => "josei",
        _ => return None,
    })
}

/// AniList tags below this relevance are noise ("a scene in a kitchen" is not cooking).
const TAG_RANK: u8 = 60;

/// Canonical ids for a series: every genre, plus tags that are relevant enough, in the
/// order of [`TAGS`], without duplicates.
pub fn canonical(genres: &[String], tags: &[(String, u8)]) -> Vec<String> {
    let mut found: Vec<&'static str> = genres.iter().filter_map(|g| map(g)).collect();
    found.extend(
        tags.iter()
            .filter(|(_, r)| *r >= TAG_RANK)
            .filter_map(|(t, _)| map(t)),
    );
    TAGS.iter()
        .filter(|t| found.contains(t))
        .map(|t| t.to_string())
        .collect()
}

/// Locale keys of the tags' display names, in the order of [`TAGS`].
const KEYS: &[&str] = &[
    "tag.action",
    "tag.adventure",
    "tag.comedy",
    "tag.drama",
    "tag.fantasy",
    "tag.romance",
    "tag.slice_of_life",
    "tag.mystery",
    "tag.thriller",
    "tag.horror",
    "tag.psychological",
    "tag.scifi",
    "tag.supernatural",
    "tag.sports",
    "tag.historical",
    "tag.school",
    "tag.martial_arts",
    "tag.isekai",
    "tag.mecha",
    "tag.music",
    "tag.food",
    "tag.military",
    "tag.work",
    "tag.harem",
    "tag.bl",
    "tag.gl",
    "tag.mature",
    "tag.shounen",
    "tag.shoujo",
    "tag.seinen",
    "tag.josei",
];

/// Locale key of a tag's display name ("" for an unknown id).
pub fn key(id: &str) -> &'static str {
    TAGS.iter()
        .position(|t| *t == id)
        .map(|i| KEYS[i])
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synonyms_merge_and_order_is_fixed() {
        let g: Vec<String> = ["Shounen Ai", "Comedy", "School Life", "Sci-fi", "Lolicon"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let t = vec![
            ("Cooking".to_string(), 30), // not relevant enough
            ("Isekai".to_string(), 95),
            ("Boys' Love".to_string(), 80),
        ];
        assert_eq!(
            canonical(&g, &t),
            vec!["comedy", "scifi", "school", "isekai", "bl"]
        );
    }

    #[test]
    fn every_tag_has_english_and_korean_names() {
        for lang in ["en", "ko"] {
            let src = std::fs::read_to_string(format!(
                "{}/locales/{lang}.txt",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap();
            for t in TAGS {
                assert!(
                    src.lines().any(|l| l.starts_with(&format!("tag.{t} ="))),
                    "{lang}: tag.{t}"
                );
            }
        }
        assert!(TAGS.len() <= 31);
        assert_eq!(TAGS.len(), KEYS.len());
        for t in TAGS {
            assert_eq!(key(t), format!("tag.{t}"));
        }
    }
}
