//! Sample data, so the app can be tried without any accounts.

use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;

use crate::backend::{Backend, ExportError};
use crate::model::{Account, Found, Playlist, Service, Songs, Track};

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
    created: Mutex<Vec<(Service, Playlist)>>,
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
            .map(|(i, name)| Playlist { id: i.to_string(), link: None, name: name.to_string(), song_count: count(8), editable: true })
            .collect();
        let created = self.created.lock().unwrap_or_else(|e| e.into_inner());
        list.extend(created.iter().filter(|(s, _)| *s == service).map(|(_, p)| p.clone()));
        Ok(list)
    }

    fn tracks(&self, service: Service, playlist: &Playlist) -> Result<Songs> {
        pause();
        // The two services share some songs, to show duplicates being skipped.
        let songs = match service {
            Service::Spotify => [&SONGS[..7], &[]],
            Service::AppleMusic => [&SONGS[..3], &SONGS[5..]],
        };
        let tracks = songs
            .concat()
            .iter()
            .map(|(title, artist)| Track { mbid: title.to_string(), title: title.to_string(), artist: artist.to_string(), album: String::new() })
            .collect();
        Ok(Songs { tracks, total: playlist.song_count })
    }

    fn match_ids(&self, _: Service, tracks: &[Track]) -> Result<Vec<Option<Found>>> {
        pause();
        Ok(tracks.iter().map(|t| (t.artist != "Unlisted").then(|| Found { id: t.mbid.replace(' ', ""), automatic: t.artist != "Kaito Mori", by_user: false })).collect())
    }

    fn create(&self, service: Service, name: &str, tracks: &[Track]) -> Result<String, ExportError> {
        pause();
        let mut created = self.created.lock().unwrap_or_else(|e| e.into_inner());
        let playlist = Playlist {
            id: format!("new{}", created.len()),
            link: None,
            name: name.into(),
            song_count: Some(tracks.len()),
            editable: true,
        };
        created.push((service, playlist));
        Ok(match service {
            Service::Spotify => "https://open.spotify.com".into(),
            Service::AppleMusic => "https://music.apple.com".into(),
        })
    }
}
