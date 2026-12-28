//! Works out what a transfer will do, before anything is changed.

use std::collections::HashSet;

use crate::model::{Found, Track};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// Songs found on the destination, in playlist order.
    pub ready: Vec<(Track, Found)>,
    /// Songs with no known match on the destination.
    pub missing: Vec<Track>,
    /// Songs the destination playlist already has.
    pub already_there: Vec<Track>,
    /// Songs lost while reading the source, whose names are not available.
    pub unread: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Starter {
    pub song: Track,
    /// The songs to paste, in order.
    pub paste: Vec<(Track, Found)>,
    /// Whether `song` must be removed before pasting.
    pub remove_song: bool,
}

/// `found` holds the match for each track, in the same order.
pub fn build(
    tracks: Vec<Track>,
    found: Vec<Option<Found>>,
    source_count: Option<usize>,
    existing: &[Track],
) -> Plan {
    let mut plan = Plan {
        unread: source_count.map(|total| total.saturating_sub(tracks.len())),
        ..Plan::default()
    };
    let existing: HashSet<&str> = existing.iter().map(|t| t.mbid.as_str()).filter(|m| !m.is_empty()).collect();
    let mut found = found.into_iter();
    for (i, mut track) in tracks.into_iter().enumerate() {
        track.position = i + 1;
        let found = found.next().flatten();
        if existing.contains(track.mbid.as_str()) {
            plan.already_there.push(track);
        } else if let Some(found) = found {
            plan.ready.push((track, found));
        } else {
            plan.missing.push(track);
        }
    }
    plan
}

impl Plan {
    /// How many songs were read from the source.
    pub fn total(&self) -> usize {
        self.ready.len() + self.missing.len() + self.already_there.len()
    }

    /// Songs ListenBrainz can add by itself.
    pub fn automatic(&self) -> Vec<Track> {
        self.ready.iter().filter(|(_, f)| f.automatic).map(|(t, _)| t.clone()).collect()
    }

    /// Songs that were found, but that the user has to add.
    pub fn manual(&self) -> Vec<(Track, Found)> {
        self.ready.iter().filter(|(_, f)| !f.automatic).cloned().collect()
    }

    /// Splits the songs for making a playlist that the user then pastes into.
    /// ListenBrainz can't make an empty one, so it gets the first song that it
    /// can add. If that is the first in the playlist, only the rest need
    /// pasting. Otherwise the user removes it and pastes everything, so that
    /// the playlist starts with the right song.
    pub fn starter(&self) -> Option<Starter> {
        let at = self.ready.iter().position(|(_, f)| f.automatic)?;
        let paste = if at == 0 { &self.ready[1..] } else { &self.ready[..] };
        Some(Starter { song: self.ready[at].0.clone(), paste: paste.to_vec(), remove_song: at > 0 })
    }

    /// Uses a link the user found for an unmatched song.
    pub fn link(&mut self, index: usize, id: String) {
        if index < self.missing.len() {
            let track = self.missing.remove(index);
            let at = self.ready.partition_point(|(t, _)| t.position < track.position);
            self.ready.insert(at, (track, Found { id, automatic: false, by_user: true }));
        }
    }

    /// Takes back a link the user added.
    pub fn unlink(&mut self, index: usize) {
        if self.ready.get(index).is_some_and(|(_, f)| f.by_user) {
            let track = self.ready.remove(index).0;
            let at = self.missing.partition_point(|t| t.position < track.position);
            self.missing.insert(at, track);
        }
    }

    pub fn missing_text(&self) -> String {
        let lines: Vec<String> = self
            .missing
            .iter()
            .map(|t| format!("{} - {}", t.artist, t.title))
            .collect();
        lines.join("\n")
    }
}

/// Links to paste into a Spotify playlist, one per line.
pub fn spotify_links(songs: &[(Track, Found)]) -> String {
    let links: Vec<String> = songs.iter().map(|(_, f)| song_url(&f.id)).collect();
    links.join("\n")
}

pub fn song_url(id: &str) -> String {
    format!("https://open.spotify.com/track/{id}")
}

/// Gets the public page out of a pasted Apple Music share link.
pub fn public_link(text: &str) -> Option<String> {
    let link = text.trim().split(['?', '#']).next()?;
    let path = link.strip_prefix("https://").unwrap_or(link).strip_prefix("music.apple.com/")?;
    let id = path.trim_end_matches('/').rsplit('/').next()?;
    let valid = id.strip_prefix("pl.").is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    let country = path.split('/').next().filter(|c| c.len() == 2 && c.chars().all(|c| c.is_ascii_lowercase()));
    valid.then(|| match country {
        Some(country) => format!("https://music.apple.com/{country}/playlist/{id}"),
        None => format!("https://music.apple.com/playlist/{id}"),
    })
}

/// Gets the ID out of a link to a playlist in the user's Apple Music library.
/// Published playlists have a different kind of link, see `public_link`.
pub fn playlist_id(text: &str) -> Option<String> {
    let last = text.trim().split(['?', '#']).next()?.trim_end_matches('/');
    let id = last.rsplit('/').next()?;
    let valid = id.strip_prefix("p.").is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric()));
    valid.then(|| id.to_string())
}

/// Gets a Spotify song ID out of a pasted link.
pub fn song_id(text: &str) -> Option<String> {
    let address = text.trim().split(['?', '#']).next()?.trim_end_matches('/');
    let id = match address.strip_prefix("spotify:track:") {
        Some(id) => id,
        None => {
            let address = address.strip_prefix("https://").or(address.strip_prefix("http://")).unwrap_or(address);
            address.strip_prefix("open.spotify.com/")?.split("track/").nth(1)?
        }
    };
    (id.len() == 22 && id.chars().all(|c| c.is_ascii_alphanumeric())).then(|| id.to_string())
}

/// A web page that searches Spotify for the song.
pub fn search_url(track: &Track) -> String {
    format!("https://open.spotify.com/search/{}", encode(&format!("{} {}", track.artist, track.title)))
}

pub fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(n: &str) -> Track {
        Track { mbid: n.into(), title: format!("Song {n}"), artist: "Artist".into(), ..Track::default() }
    }

    fn names(tracks: &[Track]) -> Vec<&str> {
        tracks.iter().map(|t| t.mbid.as_str()).collect()
    }

    fn found(id: &str, automatic: bool) -> Option<Found> {
        Some(Found { id: id.into(), automatic, by_user: false })
    }

    #[test]
    fn sorts_songs_and_keeps_order() {
        let plan = build(
            vec![track("a"), track("b"), track("c"), track("d")],
            vec![found("1", true), None, found("3", true), found("4", false)],
            Some(6),
            &[track("c")],
        );
        assert_eq!(plan.ready.iter().map(|(t, _)| t.mbid.as_str()).collect::<Vec<_>>(), ["a", "d"]);
        assert_eq!(names(&plan.automatic()), ["a"]);
        assert_eq!((plan.manual()[0].0.mbid.as_str(), plan.manual()[0].0.position), ("d", 4));
        assert_eq!(names(&plan.missing), ["b"]);
        assert_eq!(names(&plan.already_there), ["c"]);
        assert_eq!(plan.unread, Some(2));
        assert_eq!(spotify_links(&plan.ready), "https://open.spotify.com/track/1\nhttps://open.spotify.com/track/4");
        assert_eq!(plan.missing_text(), "Artist - Song b");
    }

    #[test]
    fn unidentified_songs_are_not_duplicates_of_each_other() {
        assert!(build(vec![track("")], vec![None], None, &[track("")]).already_there.is_empty());
    }

    #[test]
    fn unknown_source_count_stays_unknown() {
        assert_eq!(build(vec![track("a")], vec![None], None, &[]).unread, None);
    }

    #[test]
    fn a_short_match_list_never_drops_songs() {
        let plan = build(vec![track("a"), track("b")], vec![found("1", true)], None, &[]);
        assert_eq!((plan.ready.len(), plan.missing.len()), (1, 1));
    }

    #[test]
    fn a_linked_song_can_be_added_and_taken_back() {
        let mut plan = build(vec![track("a"), track("b")], vec![found("1", true), None], Some(2), &[]);
        plan.link(5, "x".into());
        plan.link(0, "9".into());
        assert!(plan.missing.is_empty());
        assert_eq!(spotify_links(&plan.manual()), "https://open.spotify.com/track/9");
        assert_eq!((plan.automatic().len(), plan.total()), (1, 2));
        plan.unlink(0);
        assert_eq!(plan.ready.len(), 2, "songs the app matched can't be unlinked");
        plan.unlink(1);
        assert_eq!(names(&plan.missing), ["b"]);
    }

    #[test]
    fn a_starter_playlist_keeps_the_order() {
        let songs = || vec![track("a"), track("b"), track("c")];
        let ids = |s: &Starter| s.paste.iter().map(|(_, f)| f.id.clone()).collect::<Vec<_>>();
        let first = build(songs(), vec![found("1", true), found("2", false), found("3", true)], None, &[]).starter().unwrap();
        assert_eq!((first.song.mbid.as_str(), first.remove_song, ids(&first)), ("a", false, vec!["2".into(), "3".into()]));
        let later = build(songs(), vec![found("1", false), found("2", true), found("3", true)], None, &[]).starter().unwrap();
        assert_eq!((later.song.mbid.as_str(), ids(&later)), ("b", vec!["1".into(), "2".into(), "3".into()]));
        assert!(later.remove_song);
        assert_eq!(build(songs(), vec![found("1", false)], None, &[]).starter(), None);
    }

    #[test]
    fn linked_songs_keep_their_place() {
        let tracks = vec![track("a"), track("b"), track("c"), track("d"), track("e")];
        let mut plan = build(tracks, vec![found("1", true), None, found("3", false), None, found("5", true)], None, &[]);
        plan.link(1, "4".into());
        plan.link(0, "2".into());
        let ids: Vec<&str> = plan.ready.iter().map(|(_, f)| f.id.as_str()).collect();
        assert_eq!(ids, ["1", "2", "3", "4", "5"]);
        plan.unlink(3);
        plan.unlink(1);
        assert_eq!(names(&plan.missing), ["b", "d"]);
    }

    #[test]
    fn reads_song_links() {
        let id = "0DiWol3AO6WpXZgp0goxAV";
        for text in [
            format!(" https://open.spotify.com/track/{id}?si=abc "),
            format!("https://open.spotify.com/intl-es/track/{id}"),
            format!("spotify:track:{id}"),
        ] {
            assert_eq!(song_id(&text).as_deref(), Some(id));
        }
        assert_eq!(song_id(&format!("https://open.spotify.com/album/{id}")), None);
        assert_eq!(song_id(&format!("https://evil.example/track/{id}")), None);
        assert_eq!(song_id(""), None);
    }

    #[test]
    fn reads_share_links() {
        assert_eq!(
            public_link(" https://music.apple.com/es/playlist/taylor-3-x2/pl.u-AbC123?ls=1 ").as_deref(),
            Some("https://music.apple.com/es/playlist/pl.u-AbC123")
        );
        assert_eq!(public_link("music.apple.com/playlist/pl.u-AbC").as_deref(), Some("https://music.apple.com/playlist/pl.u-AbC"));
        assert_eq!(public_link("https://evil.example/us/playlist/pl.u-AbC"), None);
        assert_eq!(public_link("https://music.apple.com/library/playlist/p.AbC"), None);
    }

    #[test]
    fn reads_playlist_links() {
        assert_eq!(playlist_id("https://music.apple.com/library/playlist/p.AbC123?l=en").as_deref(), Some("p.AbC123"));
        for text in ["https://music.apple.com/us/playlist/x/pl.abc", "https://open.spotify.com/playlist/37i9dQZF1DX5Ejj0EkURtP", "../../delete", ""] {
            assert_eq!(playlist_id(text), None);
        }
    }

    #[test]
    fn search_links_are_escaped() {
        let t = Track { title: "Corazón & Más".into(), artist: "Bad Bunny".into(), ..Track::default() };
        assert_eq!(search_url(&t), "https://open.spotify.com/search/Bad%20Bunny%20Coraz%C3%B3n%20%26%20M%C3%A1s");
    }
}
