//! Title level: one work across its reissues.
use super::loose_key;

/// Words that mark a reissue or packaging of the same recordings.
const EDITION_WORDS: [&str; 11] = [
    "anniversary",
    "bonus",
    "deluxe",
    "edition",
    "expanded",
    "reissue",
    "reissued",
    "remaster",
    "remastered",
    "remastering",
    "remasters",
];

/// Words that mark different recordings; a decoration naming one is kept.
const DISTINCT_WORDS: [&str; 13] = [
    "acoustic",
    "demo",
    "demos",
    "edit",
    "instrumental",
    "instrumentals",
    "karaoke",
    "live",
    "mix",
    "remix",
    "remixes",
    "session",
    "sessions",
];

/// [`loose_key`] of a title without trailing reissue decorations:
/// "OK Computer (Remastered)" and "Song - 2011 Remaster" become "ok computer"
/// and "song". Live, demo, remix, and similar versions keep their decoration
/// ("Abbey Road (2019 Mix)") because they are different recordings. Used to
/// decide whether an album is already owned; stored identities keep the full
/// [`loose_key`].
pub(crate) fn edition_title_key(value: &str) -> String {
    let mut title = value.trim();
    while let Some(base) = without_edition_suffix(title) {
        title = base;
    }
    let key = loose_key(title);
    if key.is_empty() {
        loose_key(value)
    } else {
        key
    }
}

/// `title` before its last bracketed group or ` - ` suffix, when that suffix
/// is only a reissue decoration.
fn without_edition_suffix(title: &str) -> Option<&str> {
    let (base, decoration) = split_bracket_suffix(title).or_else(|| split_dash_suffix(title))?;
    let base = base.trim_end();
    (!base.is_empty() && is_edition_decoration(decoration)).then_some(base)
}

fn split_bracket_suffix(title: &str) -> Option<(&str, &str)> {
    let close = title.chars().next_back()?;
    let open = match close {
        ')' => '(',
        ']' => '[',
        _ => return None,
    };
    let mut depth = 0_usize;
    for (index, character) in title.char_indices().rev() {
        if character == close {
            depth += 1;
        } else if character == open {
            depth -= 1;
            if depth == 0 {
                return Some((&title[..index], &title[index + 1..title.len() - 1]));
            }
        }
    }
    None
}

fn split_dash_suffix(title: &str) -> Option<(&str, &str)> {
    [" - ", " \u{2013} ", " \u{2014} "]
        .iter()
        .filter_map(|separator| {
            title
                .rfind(separator)
                .map(|index| (index, &title[index + separator.len()..]))
        })
        .max_by_key(|(index, _)| *index)
        .map(|(index, decoration)| (&title[..index], decoration))
}

fn is_edition_decoration(decoration: &str) -> bool {
    let key = loose_key(decoration);
    let words = key.split(' ').collect::<Vec<_>>();
    words.iter().any(|word| EDITION_WORDS.contains(word))
        && !words.iter().any(|word| DISTINCT_WORDS.contains(word))
}

/// Phrases that say what kind of record a soundtrack or cast album is, not which one it is.
const MEDIA_PHRASES: [&str; 15] = [
    "soundtrack",
    "motion picture",
    "original score",
    "music from",
    "songs from",
    "music inspired by",
    "cast recording",
    "original cast",
    "broadway cast",
    "london cast",
    "original series",
    "tv special",
    "tv specials",
    "the film",
    "video game",
];

fn is_media_decoration(decoration: &str) -> bool {
    let key = format!(" {} ", loose_key(decoration));
    MEDIA_PHRASES.iter().any(|phrase| key.contains(&format!(" {phrase} ")))
        // Store reissue tags that edition_title_key does not know: "(2019 Digital Master)".
        || (key.contains(" master ") && !key.split(' ').any(|word| DISTINCT_WORDS.contains(&word)))
}

/// `title` without bracketed soundtrack/score/cast descriptors (anywhere) and without such a
/// descriptor after a final ": " or " - ". Unbalanced brackets leave the title as it is.
fn without_media_decorations(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut group = String::new();
    let mut closers: Vec<char> = Vec::new();
    for character in title.chars() {
        match character {
            '(' | '[' => {
                closers.push(if character == '(' { ')' } else { ']' });
                group.push(character);
            }
            ')' | ']' if closers.last() == Some(&character) => {
                closers.pop();
                group.push(character);
                if closers.is_empty() {
                    if !is_media_decoration(&group[1..group.len() - 1]) {
                        out.push_str(&group);
                    }
                    group.clear();
                }
            }
            _ if closers.is_empty() => out.push(character),
            _ => group.push(character),
        }
    }
    if !closers.is_empty() {
        return title.to_owned();
    }
    let mut result = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let suffix = [": ", " - ", " \u{2013} ", " \u{2014} "]
        .iter()
        .filter_map(|separator| result.rfind(separator).map(|index| (index, index + separator.len())))
        .max_by_key(|(index, _)| *index);
    if let Some((index, after)) = suffix {
        if index > 0 && is_media_decoration(&result[after..]) {
            result.truncate(index);
        }
    }
    result.trim().to_owned()
}

/// [`edition_title_key`] that also ignores soundtrack, score and cast-recording descriptors:
/// "Dune: Part Two (Original Motion Picture Soundtrack)" and "Grand Theft Auto VI: Original
/// Score" become "dune part two" and "grand theft auto vi", as a library usually files them.
/// Store catalogs (Apple Music) keep those descriptors; owned-album checks compare both keys.
pub(crate) fn media_title_key(value: &str) -> String {
    let stripped = without_media_decorations(value);
    if stripped.is_empty() {
        edition_title_key(value)
    } else {
        edition_title_key(&stripped)
    }
}

#[cfg(test)]
mod media_tests {
    use super::*;

    #[test]
    fn soundtrack_descriptors_are_ignored() {
        let key = media_title_key;
        assert_eq!(key("Dune: Part Two (Original Motion Picture Soundtrack)"), "dune part two");
        assert_eq!(key("Ray Gunn (Soundtrack from the Netflix Film by Skydance Animation)"), "ray gunn");
        assert_eq!(key("Grand Theft Auto VI: Original Score"), "grand theft auto vi");
        assert_eq!(key("Home Alone (Original Motion Picture Soundtrack) [Anniversary Edition]"), "home alone");
        assert_eq!(key("The Nightmare Before Christmas (Special Edition) [Original Motion Picture Soundtrack]"), "the nightmare before christmas");
        assert_eq!(key("Wicked (Original Broadway Cast Recording)"), "wicked");
        assert_eq!(key("This Christmas - Songs From The Motion Picture"), "this christmas");
        assert_eq!(key("The Gilded Age: Season 4 (Soundtrack from the HBO® Original Series)"), "the gilded age season 4");
        assert_eq!(key("Peanuts Greatest Hits (Music from the TV Specials)"), "peanuts greatest hits");
        assert_eq!(key("Unknown Pleasures (2019 Digital Master)"), "unknown pleasures");
    }

    #[test]
    fn real_titles_are_kept() {
        let key = media_title_key;
        // The phrase is the title itself, not a descriptor after it.
        assert_eq!(key("Music from the Elder"), "music from the elder");
        assert_eq!(key("Songs from the Big Chair"), "songs from the big chair");
        assert_eq!(key("Soundtrack"), "soundtrack");
        // Subtitles that are not descriptors stay.
        assert_eq!(key("Star Wars: The Force Awakens (Original Motion Picture Soundtrack)"), "star wars the force awakens");
        // Live and other different recordings keep their decoration, as in edition_title_key.
        assert_eq!(key("Abbey Road (2019 Mix)"), edition_title_key("Abbey Road (2019 Mix)"));
        assert_eq!(key("Supercycle (Live)"), "supercycle live");
        assert_eq!(key("Master of Puppets"), "master of puppets");
        assert_eq!(key("Album (Live Master Tapes)"), edition_title_key("Album (Live Master Tapes)"));
        // Unbalanced brackets are left alone.
        assert_eq!(key("Broken (Soundtrack"), edition_title_key("Broken (Soundtrack"));
    }
}
