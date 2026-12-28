//! Types shared by the backends and the interface.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Spotify,
    AppleMusic,
}

impl Service {
    pub const ALL: [Service; 2] = [Service::Spotify, Service::AppleMusic];

    pub fn name(self) -> &'static str {
        match self {
            Service::Spotify => "Spotify",
            Service::AppleMusic => "Apple Music",
        }
    }

    /// The name ListenBrainz uses in its URLs.
    pub fn slug(self) -> &'static str {
        match self {
            Service::Spotify => "spotify",
            Service::AppleMusic => "apple_music",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub user: String,
    pub services: Vec<Service>,
}

/// What a playlist says about itself, besides its name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub description: String,
    /// Web address of the picture.
    pub picture: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playlist {
    /// Empty when only a public link is known.
    pub id: String,
    /// The public web page, if the playlist is published.
    pub link: Option<String>,
    pub name: String,
    /// Apple Music leaves this out of its playlist list. `Backend::details` finds it.
    pub song_count: Option<usize>,
    pub editable: bool,
    pub about: About,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    /// The MusicBrainz ID. Empty if MusicBrainz doesn't know the song.
    pub mbid: String,
    pub title: String,
    pub artist: String,
    /// Empty when the source doesn't say.
    pub album: String,
    /// Web address of a small picture, if the source gives one.
    pub picture: Option<String>,
    /// Place in the source playlist, from 1. Set by `plan::build`.
    pub position: usize,
}

/// The songs read from a playlist, and how many it really has, if known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Songs {
    pub tracks: Vec<Track>,
    pub total: Option<usize>,
    pub about: About,
}

/// A song found on Spotify.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    /// Whether ListenBrainz can add it to a playlist. If not, the user must.
    pub automatic: bool,
    /// Whether the user supplied the link.
    pub by_user: bool,
}
