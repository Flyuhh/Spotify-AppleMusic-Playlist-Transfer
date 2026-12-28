//! Sample data, so the app can be tried without any accounts.

use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;

use crate::backend::{Backend, ExportError};
use crate::model::{About, Account, Found, Playlist, Service, Songs, Track};

const SONGS: [(&str, &str); 8] = [
    ("Morning Static", "The Paper Lanterns"),
    ("Glass Harbour", "Nadia Voss"),
    ("Slow Orbit", "Tidewater"),
    ("Café del Sur", "Los Faroles"),
    ("Half a Mile Home", "June & the Wires"),
    ("Neon Orchard", "Kaito Mori"),
    ("Basement Tape No. 4", "Unlisted"),
    ("Long Way Down", "Tidewater"),
];

#[derive(Default)]
pub struct Demo {
    created: Mutex<Vec<Playlist>>,
}

const PICTURES: [&str; 3] = ["sunset", "ocean", "night"];

/// Every fourth one has no picture, as in real playlists.
fn sample_picture(n: usize) -> Option<String> {
    PICTURES.get(n % 4).map(|name| name.to_string())
}

fn pause() {
    if !cfg!(test) {
        std::thread::sleep(Duration::from_millis(700));
    }
}

impl Backend for Demo {
    fn account(&self) -> Result<Account> {
        Ok(Account { user: "demo".into(), services: Service::ALL.to_vec() })
    }

    fn playlists(&self, service: Service) -> Result<Vec<Playlist>> {
        pause();
        let names: &[&str] = match service {
            Service::Spotify => &["Road trip", "Focus", "Summer 2026"],
            Service::AppleMusic => &["Gym", "Late night", "Family party"],
        };
        let count = |n| (service == Service::Spotify).then_some(n);
        let mut list: Vec<Playlist> = names
            .iter()
            .enumerate()
            .map(|(i, name)| Playlist {
                id: i.to_string(),
                // The second one isn't published.
                link: (service == Service::AppleMusic && i != 1).then(|| format!("sample {i}")),
                name: name.to_string(),
                song_count: count(8),
                editable: true,
                about: About { description: "A sample playlist".into(), picture: sample_picture(if service == Service::Spotify { i + 2 } else { i }) },
            })
            .collect();
        let created = self.created.lock().unwrap_or_else(|e| e.into_inner());
        if service == Service::Spotify {
            list.extend(created.iter().cloned());
        }
        Ok(list)
    }

    fn details(&self, playlist: &Playlist) -> Result<(Option<usize>, About)> {
        pause();
        Ok((Some(6), playlist.about.clone()))
    }

    fn tracks(&self, service: Service, playlist: &Playlist) -> Result<Songs> {
        pause();
        // The two services share some songs, to show duplicates being skipped.
        let songs = match service {
            Service::Spotify => [&SONGS[..7], &[]],
            Service::AppleMusic => [&SONGS[..3], &SONGS[5..]],
        };
        let mut songs = songs.concat();
        if playlist.name == "Family party" {
            songs.rotate_left(3);
        }
        let tracks = songs
            .iter()
            .enumerate()
            .map(|(i, (title, artist))| Track {
                mbid: title.to_string(),
                title: title.to_string(),
                artist: artist.to_string(),
                picture: sample_picture(i),
                ..Track::default()
            })
            .collect();
        Ok(Songs { tracks, total: playlist.song_count, about: playlist.about.clone() })
    }

    fn match_ids(&self, tracks: &[Track]) -> Result<Vec<Option<Found>>> {
        pause();
        Ok(tracks.iter().map(|t| (t.artist != "Unlisted").then(|| Found { id: t.mbid.replace(' ', ""), automatic: t.artist != "Kaito Mori", by_user: false })).collect())
    }

    fn picture(&self, name: &str) -> Result<Vec<u8>> {
        let bytes: &[u8] = match name {
            "sunset" => include_bytes!("../assets/demo/sunset.png"),
            "ocean" => include_bytes!("../assets/demo/ocean.png"),
            _ => include_bytes!("../assets/demo/night.png"),
        };
        Ok(bytes.to_vec())
    }

    fn create(&self, name: &str, description: &str, tracks: &[Track]) -> Result<String, ExportError> {
        pause();
        let mut created = self.created.lock().unwrap_or_else(|e| e.into_inner());
        let playlist = Playlist {
            id: format!("new{}", created.len()),
            link: None,
            name: name.into(),
            song_count: Some(tracks.len()),
            editable: true,
            about: About { description: description.into(), picture: None },
        };
        created.push(playlist);
        Ok("https://open.spotify.com".into())
    }
}
