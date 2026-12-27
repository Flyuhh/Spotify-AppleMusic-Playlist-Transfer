//! Services write the same song differently. Apple Music has "exile (feat. Bon
//! Iver)" by Taylor Swift, MusicBrainz has "exile" by "Taylor Swift feat. Bon
//! Iver", and Spotify lists both people as artists. These functions produce the
//! other spellings. None of them drops a guest or remixer, because that would
//! match a different version of the song.

struct Guest {
    /// The title without the "(feat. ...)" part.
    title: String,
    names: String,
}

fn guest(title: &str) -> Option<Guest> {
    for (start, open) in title.char_indices().filter(|(_, c)| matches!(c, '(' | '[')) {
        let inner = &title[start + 1..];
        let lower = inner.to_ascii_lowercase();
        let Some(skip) = ["feat. ", "feat ", "ft. ", "featuring ", "with "].iter().find(|p| lower.starts_with(**p)).map(|p| p.len()) else {
            continue;
        };
        let close = if open == '(' { ')' } else { ']' };
        let mut depth = 1;
        for (i, c) in inner.char_indices() {
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
            }
            if depth == 0 {
                let rest = format!("{} {}", title[..start].trim_end(), inner[i + 1..].trim_start());
                return Some(Guest { title: rest.trim().to_string(), names: inner[skip..i].trim().to_string() });
            }
        }
    }
    None
}

fn people(names: &str) -> Vec<String> {
    names.replace(" & ", ", ").split(", ").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect()
}

fn round(title: &str) -> String {
    title.replace('[', "(").replace(']', ")")
}

/// Where the first " (" or " [" starts, or the end.
fn first_bracket(text: &str) -> usize {
    [" (", " ["].iter().filter_map(|b| text.find(b)).min().unwrap_or(text.len())
}

/// Deluxe editions often share their songs with the plain album, so this drops
/// notes like "[Deluxe]". It keeps "(Taylor's Version)", which is a different album.
fn plain_album(album: &str) -> String {
    let (name, notes) = album.split_at(first_bracket(album));
    let mut plain = name.to_string();
    for note in round(notes).split_inclusive(')') {
        let lower = note.to_lowercase().replace('’', "'");
        if lower.contains("'s version") {
            plain.push_str(note);
        }
    }
    plain
}

fn push(list: &mut Vec<(String, String)>, title: String, artist: String) {
    if !list.contains(&(title.clone(), artist.clone())) {
        list.push((title, artist));
    }
}

/// (title, artist) spellings to look up in MusicBrainz, most exact first.
pub fn for_musicbrainz(title: &str, artist: &str) -> Vec<(String, String)> {
    let mut list = vec![(title.to_string(), artist.to_string())];
    if let Some(guest) = guest(title) {
        let short = guest.names.split(" of ").next().unwrap_or("").to_string();
        for names in [&guest.names, &short] {
            push(&mut list, guest.title.clone(), format!("{artist} feat. {names}"));
            push(&mut list, round(&guest.title), format!("{artist} feat. {names}"));
        }
    } else if let Some(main) = without_remixer(title, artist) {
        push(&mut list, title.to_string(), main);
    }
    list
}

/// "Taylor Swift & ILLENIUM" becomes "Taylor Swift" when the title already names
/// the remixer. Other shared credits are left whole, since many are band names.
fn without_remixer(title: &str, artist: &str) -> Option<String> {
    let (main, other) = artist.rsplit_once(" & ")?;
    title.to_lowercase().contains(&other.to_lowercase()).then(|| main.to_string())
}

/// (title, artist, album) spellings for the streaming services' own names.
pub fn for_streaming(title: &str, artist: &str, album: &str) -> Vec<(String, String, String)> {
    let mut names = Vec::new();
    if let Some(guest) = guest(title) {
        let everyone = [people(artist), people(&guest.names)].concat().join(", ");
        let short = guest.names.split(" of ").next().unwrap_or("");
        let everyone_short = [people(artist), people(short)].concat().join(", ");
        // Spotify puts the guest straight after the song's name.
        let (song, version) = guest.title.split_at(first_bracket(&guest.title));
        let moved = format!("{} (feat. {}) {}", song.trim(), guest.names, round(version).trim()).trim().to_string();
        for artist in [everyone, everyone_short, artist.to_string()] {
            push(&mut names, title.to_string(), artist.clone());
            push(&mut names, moved.clone(), artist);
        }
    } else {
        push(&mut names, title.to_string(), artist.to_string());
        push(&mut names, title.to_string(), people(artist).join(", "));
    }
    let album = album.trim_end_matches(" - Single").trim_end_matches(" - EP");
    let plain = plain_album(album);
    let mut list: Vec<(String, String, String)> = names.iter().map(|(t, a)| (t.clone(), a.clone(), album.to_string())).collect();
    if plain != album {
        list.extend(names.into_iter().map(|(t, a)| (t, a, plain.clone())));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(list: &[(String, String)], title: &str, artist: &str) -> bool {
        list.iter().any(|(t, a)| t == title && a == artist)
    }

    #[test]
    fn moves_the_guest_to_the_artist() {
        assert!(has(&for_musicbrainz("exile (feat. Bon Iver)", "Taylor Swift"), "exile", "Taylor Swift feat. Bon Iver"));
        assert!(has(
            &for_musicbrainz("ME! (feat. Brendon Urie of Panic! At The Disco)", "Taylor Swift"),
            "ME!",
            "Taylor Swift feat. Brendon Urie"
        ));
        assert!(has(
            &for_musicbrainz("Run (Taylor's Version) (From The Vault) [feat. Ed Sheeran]", "Taylor Swift"),
            "Run (Taylor's Version) (From The Vault)",
            "Taylor Swift feat. Ed Sheeran"
        ));
    }

    #[test]
    fn never_loses_a_guest_or_remixer() {
        for (title, artist) in for_musicbrainz("Karma (feat. Ice Spice)", "Taylor Swift") {
            assert!(format!("{title} {artist}").contains("Ice Spice"));
        }
        for (title, artist, _) in for_streaming("Karma (feat. Ice Spice)", "Taylor Swift", "Midnights") {
            assert!(format!("{title} {artist}").contains("Ice Spice"));
        }
        let remix = for_musicbrainz("Anti-Hero (ILLENIUM Remix)", "Taylor Swift & ILLENIUM");
        assert!(has(&remix, "Anti-Hero (ILLENIUM Remix)", "Taylor Swift"));
        assert_eq!(for_musicbrainz("Dog Days Are Over", "Florence & The Machine").len(), 1);
    }

    #[test]
    fn writes_names_the_way_spotify_does() {
        let list = for_streaming("Run (Taylor’s Version) (From The Vault) [feat. Ed Sheeran]", "Taylor Swift", "Red (Taylor’s Version) [Video Deluxe]");
        let wanted = (
            "Run (feat. Ed Sheeran) (Taylor’s Version) (From The Vault)".to_string(),
            "Taylor Swift, Ed Sheeran".to_string(),
            "Red (Taylor’s Version)".to_string(),
        );
        assert!(list.contains(&wanted), "{list:#?}");
    }

    #[test]
    fn odd_titles_are_safe() {
        for title in ["", "(", "[feat. ", "(feat. X", "é (feat. ñ (ü)) ß", "(I Can't Get No) Satisfaction", "日本語（ライブ）"] {
            assert!(!for_musicbrainz(title, "A & B").is_empty());
            assert!(!for_streaming(title, "", "İ (Version)").is_empty());
        }
    }
}
