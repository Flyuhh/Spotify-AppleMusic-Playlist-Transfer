//! Talks to ListenBrainz, which holds the Spotify and Apple Music connections.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::model::{About, Account, Found, Playlist, Service, Songs, Track};
use crate::plan::{encode, public_link};
use crate::{names, picture};

const RECORDING: &str = "https://musicbrainz.org/recording/";

/// Why an export did not report success.
#[derive(Debug)]
pub enum ExportError {
    /// Nothing was created.
    Rejected(String),
    /// The playlist may exist, so trying again could make a duplicate.
    Uncertain(String),
}

pub trait Backend: Send + Sync {
    fn account(&self) -> Result<Account>;
    fn playlists(&self, service: Service) -> Result<Vec<Playlist>>;
    /// The song count, description and picture of a published Apple Music playlist.
    fn details(&self, playlist: &Playlist) -> Result<(Option<usize>, About)>;
    fn tracks(&self, service: Service, playlist: &Playlist) -> Result<Songs>;
    /// Finds each song on Spotify, in the same order.
    fn match_ids(&self, tracks: &[Track]) -> Result<Vec<Option<Found>>>;
    /// Downloads a playlist's picture.
    fn picture(&self, url: &str) -> Result<Vec<u8>>;
    /// Creates a private Spotify playlist and returns a link to it.
    fn create(&self, name: &str, description: &str, tracks: &[Track]) -> Result<String, ExportError>;
}

/// Creates a playlist. If the result is unclear, looks for the new playlist
/// rather than trying again, because a second try could make a duplicate.
pub fn create_checked(
    backend: &dyn Backend,
    name: &str,
    description: &str,
    tracks: &[Track],
) -> Result<String, ExportError> {
    let before = backend
        .playlists(Service::Spotify)
        .map_err(|e| ExportError::Rejected(format!("{e:#}")))?;
    match backend.create(name, description, tracks) {
        Err(ExportError::Uncertain(reason)) => {
            let made = backend.playlists(Service::Spotify).ok().and_then(|after| {
                after
                    .into_iter()
                    .find(|p| p.name == name && !before.iter().any(|b| b.id == p.id))
            });
            Err(ExportError::Uncertain(match made {
                Some(_) => format!(
                    "\"{name}\" was created in Spotify, but some songs may not have been added. ({reason})"
                ),
                None => format!(
                    "ListenBrainz did not confirm the transfer. Look for \"{name}\" in Spotify before trying again, so you don't end up with two. ({reason})"
                ),
            }))
        }
        other => other,
    }
}

pub struct ListenBrainz {
    agent: ureq::Agent,
    token: String,
    api: String,
    labs: String,
    spotify: String,
    /// ListenBrainz asks apps to make at most one call per second.
    last_call: Mutex<Option<Instant>>,
    gap: Duration,
}

struct Reply {
    status: u16,
    body: Value,
}

impl Reply {
    fn error(&self) -> String {
        match self.body["error"].as_str() {
            Some(text) => text.to_string(),
            None => format!("ListenBrainz returned error {}", self.status),
        }
    }
}

impl ListenBrainz {
    pub fn new(token: &str) -> Self {
        Self::at(
            token,
            "https://api.listenbrainz.org/1",
            "https://labs.api.listenbrainz.org",
            "https://open.spotify.com",
            Duration::from_secs(1),
        )
    }

    fn at(token: &str, api: &str, labs: &str, spotify: &str, gap: Duration) -> Self {
        let agent = ureq::Agent::config_builder()
            // Large playlists are read in a single slow request.
            .timeout_global(Some(Duration::from_secs(300)))
            .http_status_as_error(false)
            .user_agent("PlaylistTransfer/0.1")
            .build()
            .into();
        Self {
            agent,
            token: token.trim().to_string(),
            api: api.into(),
            labs: labs.into(),
            spotify: spotify.into(),
            last_call: Mutex::new(None),
            gap,
        }
    }

    /// `body` of `None` sends a GET.
    fn call(&self, url: &str, body: Option<&Value>, auth: bool) -> Result<Reply> {
        for attempt in 0.. {
            {
                let mut last = self.last_call.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(wait) = last.and_then(|t| self.gap.checked_sub(t.elapsed())) {
                    std::thread::sleep(wait);
                }
                *last = Some(Instant::now());
            }
            let header = format!("Token {}", self.token);
            let sent = match body {
                None => {
                    let mut request = self.agent.get(url);
                    if auth {
                        request = request.header("Authorization", &header);
                    }
                    request.call()
                }
                Some(body) => {
                    let mut request = self.agent.post(url);
                    if auth {
                        request = request.header("Authorization", &header);
                    }
                    request.send_json(body)
                }
            };
            let mut response = sent.context("Could not reach ListenBrainz")?;
            let status = response.status().as_u16();
            // A rate-limited request was not carried out, so repeating it is safe.
            if status == 429 && attempt < 3 {
                let wait = response
                    .headers()
                    .get("X-RateLimit-Reset-In")
                    .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                    .unwrap_or(5);
                std::thread::sleep(Duration::from_secs(wait.min(60)));
                continue;
            }
            let text = response
                .body_mut()
                .with_config()
                .limit(50 * 1024 * 1024)
                .read_to_string()
                .context("The reply from ListenBrainz was cut off")?;
            let body = serde_json::from_str(&text).unwrap_or(Value::Null);
            return Ok(Reply { status, body });
        }
        unreachable!()
    }

    fn get(&self, path: &str) -> Result<Value> {
        let reply = self.call(&format!("{}{path}", self.api), None, true)?;
        if reply.status != 200 {
            bail!(reply.error());
        }
        Ok(reply.body)
    }

    /// Asks one of ListenBrainz's public lookup services, which need no token.
    fn lookup(&self, name: &str, ask: Vec<Value>) -> Result<Vec<Value>> {
        let reply = self.call(&format!("{}/{name}/json", self.labs), Some(&Value::from(ask)), false)?;
        match reply.body {
            Value::Array(rows) if reply.status == 200 => Ok(rows),
            _ => bail!(reply.error()),
        }
    }

    /// Looks up several spellings of each waiting song. `accept` is given the
    /// answers in order of preference until it takes one.
    fn try_spellings(
        &self,
        name: &str,
        waiting: Vec<usize>,
        spellings: impl Fn(usize) -> Vec<Value>,
        mut accept: impl FnMut(usize, &Value) -> bool,
    ) -> Result<()> {
        let asks: Vec<(usize, Value)> = waiting.into_iter().flat_map(|i| spellings(i).into_iter().map(move |ask| (i, ask))).collect();
        let mut done = HashSet::new();
        for chunk in asks.chunks(100) {
            let rows = self.lookup(name, chunk.iter().map(|(_, ask)| ask.clone()).collect())?;
            // Some services leave out songs they don't know, and number the rest.
            let numbered = rows.iter().any(|r| r["index"].is_u64());
            if !numbered && !rows.is_empty() && rows.len() != chunk.len() {
                bail!("ListenBrainz sent an unexpected list of matches");
            }
            let mut answers: Vec<(usize, &Value)> = rows
                .iter()
                .enumerate()
                .map(|(at, row)| (row["index"].as_u64().map_or(at, |n| n as usize), row))
                .collect();
            answers.sort_by_key(|(at, _)| *at);
            for (at, row) in answers {
                if let Some((i, _)) = chunk.get(at)
                    && !done.contains(i)
                    && accept(*i, row)
                {
                    done.insert(*i);
                }
            }
        }
        Ok(())
    }

    /// Fills in the MusicBrainz ID of each song.
    fn identify(&self, tracks: &mut [Track]) -> Result<()> {
        let names: Vec<(String, String)> = tracks.iter().map(|t| (t.title.clone(), t.artist.clone())).collect();
        self.try_spellings(
            "acr-lookup",
            (0..names.len()).collect(),
            |i| {
                names::for_musicbrainz(&names[i].0, &names[i].1)
                    .into_iter()
                    .map(|(title, artist)| json!({ "recording_name": title, "artist_credit_name": artist }))
                    .collect()
            },
            |i, row| {
                let mbid = row["recording_mbid"].as_str();
                tracks[i].mbid = mbid.unwrap_or("").to_string();
                if tracks[i].album.is_empty() {
                    tracks[i].album = row["release_name"].as_str().unwrap_or("").to_string();
                }
                mbid.is_some()
            },
        )
    }

    /// Reads the first songs from the page Spotify makes for embedding a playlist.
    fn spotify_page(&self, id: &str) -> Result<Vec<Track>> {
        let mut response = self.agent.get(format!("{}/embed/playlist/{}", self.spotify, encode(id))).call()?;
        if response.status().as_u16() != 200 {
            bail!("Spotify returned error {}", response.status());
        }
        let page = response.body_mut().with_config().limit(50 * 1024 * 1024).read_to_string()?;
        parse_spotify_page(&page).context("the page listed no songs")
    }

    /// Reads the full song list from a published Apple Music playlist's page.
    fn public_songs(&self, link: &str) -> Result<Songs> {
        let mut response = self.agent.get(link).call().context("Could not reach Apple Music")?;
        if response.status().as_u16() != 200 {
            bail!("Apple Music couldn't find this playlist. Check that it's published on your profile, then copy its share link again.");
        }
        let page = response.body_mut().with_config().limit(50 * 1024 * 1024).read_to_string().context("The page from Apple Music was cut off")?;
        parse_public_page(&page).context("Apple Music's page didn't list any songs")
    }

    /// Reading a playlist leaves a copy on ListenBrainz. This removes that copy.
    fn delete_copy(&self, mbid: &str) {
        let is_uuid = mbid.len() == 36 && mbid.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
        if is_uuid {
            let url = format!("{}/playlist/{mbid}/delete", self.api);
            if let Err(e) = self.call(&url, Some(&json!({})), true) {
                eprintln!("could not remove the temporary ListenBrainz playlist: {e:#}");
            }
        }
    }
}

impl Backend for ListenBrainz {
    fn account(&self) -> Result<Account> {
        let reply = self.get("/validate-token")?;
        if reply["valid"].as_bool() != Some(true) {
            bail!("ListenBrainz did not accept this token. Copy it again from your settings page.");
        }
        let user = reply["user_name"].as_str().context("ListenBrainz sent no user name")?;
        let linked = self.get(&format!("/user/{}/services", encode(user)))?;
        let linked: Vec<&str> = linked["services"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        Ok(Account {
            user: user.to_string(),
            services: Service::ALL
                .into_iter()
                .filter(|s| linked.iter().any(|l| l.eq_ignore_ascii_case(s.slug()) || (*s == Service::AppleMusic && *l == "apple")))
                .collect(),
        })
    }

    fn playlists(&self, service: Service) -> Result<Vec<Playlist>> {
        let reply = self.get(&format!("/playlist/import/{}", service.slug()))?;
        let items = reply.as_array().context("ListenBrainz sent an unexpected playlist list")?;
        Ok(items.iter().filter_map(|item| parse_playlist(service, item)).collect())
    }

    fn details(&self, playlist: &Playlist) -> Result<(Option<usize>, About)> {
        let songs = self.public_songs(playlist.link.as_ref().context("This playlist isn't published")?)?;
        Ok((songs.total, songs.about))
    }

    fn tracks(&self, service: Service, playlist: &Playlist) -> Result<Songs> {
        // ListenBrainz silently drops songs it can't identify, so the public
        // page is the better source when there is one.
        if let Some(link) = &playlist.link {
            match self.public_songs(link) {
                Ok(mut songs) => {
                    self.identify(&mut songs.tracks)?;
                    if songs.about.description.is_empty() {
                        songs.about.description = playlist.about.description.clone();
                    }
                    songs.about.picture = songs.about.picture.take().or(playlist.about.picture.clone());
                    return Ok(songs);
                }
                Err(e) if playlist.id.is_empty() => return Err(e),
                Err(e) => eprintln!("could not read the public playlist page: {e:#}"),
            }
        }
        let mut front = vec![];
        if service == Service::Spotify {
            // Only used to find songs that are already in the playlist.
            match self.spotify_page(&playlist.id) {
                Ok(tracks) => front = tracks,
                Err(e) => eprintln!("could not read the public playlist page: {e:#}"),
            }
            self.identify(&mut front)?;
            let complete = playlist.song_count.map_or(front.len() < SPOTIFY_PAGE, |total| front.len() >= total);
            if !front.is_empty() && complete {
                return Ok(Songs { total: Some(front.len()), tracks: front, about: playlist.about.clone() });
            }
        }
        let reply = self.get(&format!("/playlist/{}/{}/tracks", service.slug(), encode(&playlist.id)))?;
        if let Some(mbid) = reply["identifier"].as_str() {
            self.delete_copy(mbid);
        }
        let tracks = reply["playlist"]["track"]
            .as_array()
            .ok_or_else(|| anyhow!("ListenBrainz sent no songs for this playlist"))?;
        let tracks = join(front, tracks.iter().filter_map(parse_track).collect());
        Ok(Songs { tracks, total: playlist.song_count, about: playlist.about.clone() })
    }

    fn match_ids(&self, tracks: &[Track]) -> Result<Vec<Option<Found>>> {
        let mut by_mbid: HashMap<String, String> = HashMap::new();
        let known: Vec<&Track> = tracks.iter().filter(|t| !t.mbid.is_empty()).collect();
        for chunk in known.chunks(100) {
            let ask = chunk.iter().map(|t| json!({ "recording_mbid": t.mbid })).collect();
            for row in self.lookup("spotify-id-from-mbid", ask)? {
                if let (Some(mbid), Some(id)) = (row["recording_mbid"].as_str(), row["spotify_track_ids"][0].as_str()) {
                    by_mbid.insert(mbid.to_string(), id.to_string());
                }
            }
        }
        let mut found: Vec<Option<Found>> = tracks
            .iter()
            .map(|t| by_mbid.get(&t.mbid).map(|id| Found { id: id.clone(), automatic: true, by_user: false }))
            .collect();
        // The rest may still be listed under the service's own spelling. A song
        // found this way can't be exported, only linked to.
        let waiting = (0..tracks.len()).filter(|i| found[*i].is_none() && !tracks[*i].album.is_empty()).collect();
        self.try_spellings(
            "spotify-id-from-metadata",
            waiting,
            |i| {
                let t = &tracks[i];
                names::for_spotify(&t.title, &t.artist, &t.album)
                    .into_iter()
                    .map(|(title, artist, album)| json!({ "track_name": title, "artist_name": artist, "release_name": album }))
                    .collect()
            },
            |i, row| {
                let id = row["spotify_track_ids"][0].as_str();
                found[i] = id.map(|id| Found { id: id.to_string(), automatic: false, by_user: false });
                id.is_some()
            },
        )?;
        Ok(found)
    }

    fn picture(&self, url: &str) -> Result<Vec<u8>> {
        // The picture is on the music service's own site, so no token is sent.
        let request = self.agent.get(url).config().timeout_global(Some(Duration::from_secs(30))).build();
        let mut response = request.call().context("Could not download the picture")?;
        if response.status().as_u16() != 200 {
            bail!("The playlist's picture is no longer available");
        }
        response.body_mut().with_config().limit(20 * 1024 * 1024).read_to_vec().context("The picture was cut off")
    }

    fn create(&self, name: &str, description: &str, tracks: &[Track]) -> Result<String, ExportError> {
        let songs: Vec<Value> = tracks
            .iter()
            .map(|t| json!({ "title": t.title, "identifier": [format!("{RECORDING}{}", t.mbid)] }))
            .collect();
        let body = json!({ "title": name, "annotation": description, "track": songs });
        let url = format!("{}/playlist/export-jspf/spotify?is_public=false", self.api);
        let reply = self
            .call(&url, Some(&body), true)
            .map_err(|e| ExportError::Uncertain(format!("{e:#}")))?;
        match reply.status {
            200 => Ok(playlist_link(reply.body["external_url"].as_str().unwrap_or(""))),
            400..=499 => Err(ExportError::Rejected(reply.error())),
            _ => Err(ExportError::Uncertain(reply.error())),
        }
    }
}

fn parse_playlist(service: Service, item: &Value) -> Option<Playlist> {
    let id = item["id"].as_str()?.to_string();
    Some(match service {
        Service::Spotify => Playlist {
            id,
            link: None,
            name: item["name"].as_str()?.to_string(),
            // Spotify renamed this field from "tracks" to "items" in 2026.
            song_count: item["items"]["total"].as_u64().or(item["tracks"]["total"].as_u64()).map(|n| n as usize),
            editable: item["owner"]["id"].as_str() != Some("spotify"),
            about: about(&item["description"], &item["images"][0]["url"]),
        },
        Service::AppleMusic => Playlist {
            id,
            // Only published playlists have a public ID.
            link: item["attributes"]["playParams"]["globalId"].as_str().and_then(|id| public_link(&format!("music.apple.com/playlist/{id}"))),
            name: item["attributes"]["name"].as_str()?.to_string(),
            song_count: None,
            editable: item["attributes"]["canEdit"].as_bool().unwrap_or(true),
            about: about(&item["attributes"]["description"]["standard"], &item["attributes"]["artwork"]["url"]),
        },
    })
}

fn about(description: &Value, picture: &Value) -> About {
    About {
        description: plain_text(description.as_str().unwrap_or("")),
        picture: picture_link(picture, 1000),
    }
}

fn picture_link(url: &Value, size: usize) -> Option<String> {
    url.as_str().filter(|url| url.starts_with("https://")).map(|url| picture::address(url, size))
}

/// Descriptions can contain HTML, such as `<b>` and `&amp;`.
fn plain_text(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        // A "<" that doesn't start a tag, as in "<3", is part of the text.
        let tag = rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        match rest.find('>') {
            Some(end) if tag => rest = &rest[end + 1..],
            _ => {
                text.push('<');
                rest = &rest[1..];
            }
        }
    }
    text.push_str(rest);
    // "&amp;" comes last, so "&amp;lt;" becomes "&lt;" and not "<".
    for (code, character) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#x27;", "'"), ("&#39;", "'"), ("&#x2F;", "/"), ("&amp;", "&")] {
        text = text.replace(code, character);
    }
    text.trim().to_string()
}

fn parse_track(item: &Value) -> Option<Track> {
    let identifier = item["identifier"].as_str().or_else(|| item["identifier"][0].as_str())?;
    Some(Track {
        mbid: identifier.rsplit('/').next()?.to_string(),
        title: item["title"].as_str().unwrap_or("Unknown song").to_string(),
        artist: item["creator"].as_str().unwrap_or("Unknown artist").to_string(),
        album: item["album"].as_str().unwrap_or("").to_string(),
        picture: None,
        position: 0,
    })
}

/// The most songs Spotify puts on the page for embedding.
const SPOTIFY_PAGE: usize = 100;

fn parse_spotify_page(page: &str) -> Option<Vec<Track>> {
    let data = page.split("id=\"__NEXT_DATA__\"").nth(1)?;
    let data = data.split_once('>')?.1.split("</script>").next()?;
    let data: Value = serde_json::from_str(data).ok()?;
    let tracks: Vec<Track> = data
        .pointer("/props/pageProps/state/data/entity/trackList")?
        .as_array()?
        .iter()
        .filter_map(|item| {
            Some(Track {
                title: item["title"].as_str()?.to_string(),
                artist: item["subtitle"].as_str()?.replace('\u{a0}', " "),
                ..Track::default()
            })
        })
        .collect();
    (!tracks.is_empty()).then_some(tracks)
}

/// Joins the complete start of a playlist with a list of the whole playlist
/// that has gaps. Skips the part of `whole` that `front` already covers.
fn join(mut front: Vec<Track>, whole: Vec<Track>) -> Vec<Track> {
    let mut covered = 0;
    for track in front.iter().filter(|t| !t.mbid.is_empty()) {
        // A song further ahead is probably a repeat, not the same entry.
        if let Some(ahead) = whole[covered..].iter().take(10).position(|t| t.mbid == track.mbid) {
            covered += ahead + 1;
        }
    }
    front.extend(whole.into_iter().skip(covered));
    front
}

fn parse_public_page(page: &str) -> Option<Songs> {
    let data = page.split("id=\"serialized-server-data\"").nth(1)?;
    let data = data.split_once('>')?.1.split("</script>").next()?;
    let data: Value = serde_json::from_str(data).ok()?;
    let mut songs = Songs::default();
    collect_songs(&data, &mut songs);
    (!songs.tracks.is_empty()).then_some(songs)
}

fn collect_songs(value: &Value, songs: &mut Songs) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| collect_songs(item, songs)),
        Value::Object(fields) => {
            // The playlist's own header comes before any related playlists.
            if songs.total.is_none() {
                songs.total = value["trackCount"].as_u64().map(|n| n as usize);
            }
            if songs.about == About::default() && value["id"].as_str().is_some_and(|id| id.starts_with("playlist-detail-header")) {
                songs.about = about(&value["modalPresentationDescriptor"]["paragraphText"], &value["artwork"]["dictionary"]["url"]);
            }
            if value["id"].as_str().is_some_and(|id| id.starts_with("track-lockup"))
                && let (Some(title), Some(artist)) = (value["title"].as_str(), value["artistName"].as_str())
            {
                songs.tracks.push(Track {
                    mbid: String::new(),
                    title: title.to_string(),
                    artist: artist.to_string(),
                    album: value["tertiaryLinks"][0]["title"].as_str().unwrap_or("").to_string(),
                    picture: picture_link(&value["artwork"]["dictionary"]["url"], 96),
                    position: 0,
                });
                return;
            }
            fields.values().for_each(|field| collect_songs(field, songs));
        }
        _ => {}
    }
}

fn playlist_link(url: &str) -> String {
    if url.starts_with("https://") { url.to_string() } else { "https://open.spotify.com/collection/playlists".into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    type Log = Arc<Mutex<Vec<(String, String)>>>;

    /// Serves `replies` (path prefix, status, body) and records each request.
    fn serve(replies: Vec<(&'static str, u16, Value)>) -> (ListenBrainz, Log) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let log: Log = Arc::default();
        let seen = log.clone();
        std::thread::spawn(move || {
            let mut replies = replies;
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut first, mut length, mut chunked, mut auth) = (String::new(), 0, false, false);
                reader.read_line(&mut first).unwrap();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let line = line.trim().to_ascii_lowercase();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(n) = line.strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    chunked |= line.starts_with("transfer-encoding: chunked");
                    auth |= line == "authorization: token secret";
                }
                let mut body = Vec::new();
                if chunked {
                    loop {
                        let mut size = String::new();
                        reader.read_line(&mut size).unwrap();
                        let size = usize::from_str_radix(size.trim(), 16).unwrap();
                        let mut part = vec![0; size + 2];
                        reader.read_exact(&mut part).unwrap();
                        if size == 0 {
                            break;
                        }
                        body.extend_from_slice(&part[..size]);
                    }
                } else {
                    body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                }
                let request = first.trim_end_matches(" HTTP/1.1\r\n").to_string();
                let marked = if auth { format!("{request} +auth") } else { request.clone() };
                seen.lock().unwrap().push((marked, String::from_utf8(body).unwrap()));
                let at = replies.iter().position(|(p, ..)| request.starts_with(p));
                let (status, reply) = match at {
                    Some(i) => {
                        let (_, status, body) = replies.remove(i);
                        (status, body.to_string())
                    }
                    None => (404, json!({ "error": "no such page" }).to_string()),
                };
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nX-RateLimit-Reset-In: 0\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                )
                .unwrap();
            }
        });
        (ListenBrainz::at(" secret ", &base, &base, &base, Duration::ZERO), log)
    }

    fn track(mbid: &str) -> Track {
        Track { mbid: mbid.into(), title: "T".into(), artist: "A".into(), ..Track::default() }
    }

    fn playlist(id: &str, link: Option<String>) -> Playlist {
        Playlist { id: id.into(), link, name: "P".into(), song_count: Some(5), editable: true, ..Playlist::default() }
    }

    #[test]
    fn account_lists_linked_services() {
        let (lb, _) = serve(vec![
            ("GET /validate-token", 200, json!({ "valid": true, "user_name": "some one" })),
            ("GET /user/some%20one/services", 200, json!({ "services": ["spotify", "critiquebrainz"] })),
        ]);
        let account = lb.account().unwrap();
        assert_eq!(account, Account { user: "some one".into(), services: vec![Service::Spotify] });
    }

    #[test]
    fn a_bad_token_is_explained() {
        let (lb, _) = serve(vec![("GET /validate-token", 200, json!({ "valid": false }))]);
        assert!(lb.account().unwrap_err().to_string().contains("did not accept"));
    }

    #[test]
    fn reads_both_kinds_of_playlist_list() {
        let (lb, _) = serve(vec![
            (
                "GET /playlist/import/spotify",
                200,
                json!([
                    { "id": "1", "name": "Old", "tracks": { "total": 7 }, "owner": { "id": "me" } },
                    null,
                    { "id": "2", "name": "New", "items": { "total": 9 }, "owner": { "id": "spotify" } }
                ]),
            ),
            (
                "GET /playlist/import/apple_music",
                200,
                json!([{ "id": "p.x", "attributes": { "name": "Mix", "canEdit": false } }]),
            ),
        ]);
        let spotify = lb.playlists(Service::Spotify).unwrap();
        assert_eq!(spotify.iter().map(|p| p.song_count).collect::<Vec<_>>(), [Some(7), Some(9)]);
        assert_eq!(spotify.iter().map(|p| p.editable).collect::<Vec<_>>(), [true, false]);
        let apple = lb.playlists(Service::AppleMusic).unwrap();
        assert_eq!((apple[0].name.as_str(), apple[0].song_count, apple[0].editable), ("Mix", None, false));
    }

    #[test]
    fn reading_removes_only_its_own_copy() {
        let copy = "11111111-2222-3333-4444-555555555555";
        let (lb, log) = serve(vec![
            (
                "GET /playlist/spotify/abc/tracks",
                200,
                json!({ "identifier": copy, "playlist": { "track": [
                    { "title": "One", "creator": "X", "identifier": [format!("{RECORDING}m1")] },
                    { "title": null, "identifier": format!("{RECORDING}m2") }
                ] } }),
            ),
            ("POST /playlist/", 200, json!({ "status": "ok" })),
        ]);
        let songs = lb.tracks(Service::Spotify, &playlist("abc", None)).unwrap();
        assert_eq!(songs.total, Some(5));
        let tracks = songs.tracks;
        assert_eq!((tracks[0].mbid.as_str(), tracks[0].title.as_str(), tracks[0].artist.as_str()), ("m1", "One", "X"));
        assert_eq!(tracks[1].title, "Unknown song");
        let log = log.lock().unwrap();
        assert_eq!(log[0].0, "GET /embed/playlist/abc", "the public page must not get the token");
        assert_eq!(log.len(), 3);
        assert_eq!(log[2].0, format!("POST /playlist/{copy}/delete +auth"));
    }

    #[test]
    fn matches_by_song_not_position_and_keeps_the_token_private() {
        let (lb, log) = serve(vec![(
            "POST /spotify-id-from-mbid/json",
            200,
            json!([
                { "recording_mbid": "c", "spotify_track_ids": ["s3", "s9"] },
                { "recording_mbid": "a", "spotify_track_ids": ["s1"] },
                { "recording_mbid": "b", "spotify_track_ids": [] }
            ]),
        )]);
        let ids = lb.match_ids(&[track("a"), track("b"), track("c")]).unwrap();
        let ids: Vec<Option<&str>> = ids.iter().map(|f| f.as_ref().map(|f| f.id.as_str())).collect();
        assert_eq!(ids, [Some("s1"), None, Some("s3")]);
        assert!(!log.lock().unwrap()[0].0.contains("+auth"));
    }

    #[test]
    fn creates_a_private_playlist() {
        let (lb, log) = serve(vec![(
            "POST /playlist/export-jspf/spotify",
            200,
            json!({ "external_url": "https://open.spotify.com/playlist/abc" }),
        )]);
        let url = lb.create("Mix", "My songs", &[track("m1")]).unwrap();
        assert_eq!(url, "https://open.spotify.com/playlist/abc");
        let log = log.lock().unwrap();
        assert!(log[0].0.contains("is_public=false"));
        let body: Value = serde_json::from_str(&log[0].1).unwrap();
        assert_eq!(body["title"], "Mix");
        assert_eq!(body["track"][0]["identifier"][0], format!("{RECORDING}m1"));
    }

    #[test]
    fn an_unclear_result_is_checked_and_never_repeated() {
        let (lb, log) = serve(vec![
            ("GET /playlist/import/spotify", 200, json!([{ "id": "old", "name": "Mix" }])),
            ("POST /playlist/export-jspf/spotify", 500, json!({ "error": "oops" })),
            ("GET /playlist/import/spotify", 200, json!([{ "id": "old", "name": "Mix" }, { "id": "new", "name": "Mix" }])),
        ]);
        let result = create_checked(&lb, "Mix", "", &[track("m1")]);
        assert!(matches!(result, Err(ExportError::Uncertain(m)) if m.contains("was created")));
        let posts = log.lock().unwrap().iter().filter(|(r, _)| r.starts_with("POST")).count();
        assert_eq!(posts, 1);
    }

    #[test]
    fn a_refused_export_reports_the_reason() {
        let (lb, _) = serve(vec![
            ("GET /playlist/import/spotify", 200, json!([])),
            ("POST /playlist/export-jspf/spotify", 400, json!({ "error": "not linked" })),
        ]);
        let result = create_checked(&lb, "Mix", "", &[track("m1")]);
        assert!(matches!(result, Err(ExportError::Rejected(m)) if m == "not linked"));
    }

    #[test]
    fn waits_out_the_rate_limit() {
        let (lb, log) = serve(vec![
            ("GET /playlist/import/spotify", 429, json!({ "error": "slow down" })),
            ("GET /playlist/import/spotify", 200, json!([])),
        ]);
        assert!(lb.playlists(Service::Spotify).unwrap().is_empty());
        assert_eq!(log.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_public_page_gives_every_song() {
        let song = |t: &str, a: &str| json!({ "id": "track-lockup - 1", "title": t, "artistName": a, "artwork": { "dictionary": { "url": "https://x.example/{w}x{h}{c}.{f}" } }, "tertiaryLinks": [{ "title": "Album" }] });
        let page = json!({ "data": [{ "items": [{ "id": "playlist-detail-header - pl.1", "trackCount": 3, "modalPresentationDescriptor": { "paragraphText": "<b>Loud</b> &amp; fun <3" }, "artwork": { "dictionary": { "url": "https://x.example/{w}x{h}bb.{f}" } } }] }, { "items": [song("One", "X"), song("Two (feat. Z)", "Y"), song("Odd", "Y")] }, { "trackCount": 99 }] });
        let html = format!("<script type=\"application/json\" id=\"serialized-server-data\">{page}</script>");
        let songs = parse_public_page(&html).unwrap();
        assert_eq!((songs.tracks.len(), songs.total), (3, Some(3)));
        assert_eq!(songs.tracks[1].album, "Album");
        assert_eq!(songs.tracks[1].picture.as_deref(), Some("https://x.example/96x96bb.jpg"));
        assert_eq!(songs.about, About { description: "Loud & fun <3".into(), picture: Some("https://x.example/1000x1000bb.jpg".into()) });
        assert_eq!(parse_public_page("<html></html>"), None);

        let (lb, _) = serve(vec![(
            "POST /acr-lookup/json",
            200,
            // Out of order, with the unknown spellings left out.
            json!([{ "index": 2, "recording_mbid": "m2" }, { "index": 0, "recording_mbid": "m1" }]),
        )]);
        let mut tracks = songs.tracks;
        lb.identify(&mut tracks).unwrap();
        assert_eq!(tracks.iter().map(|t| t.mbid.as_str()).collect::<Vec<_>>(), ["m1", "m2", ""]);
    }

    #[test]
    fn reads_the_start_of_a_spotify_playlist() {
        let page = json!({ "props": { "pageProps": { "state": { "data": { "entity": { "trackList": [
            { "uri": "spotify:track:s1", "title": "Starboy", "subtitle": "The Weeknd,\u{a0}Daft Punk" }
        ] } } } } } });
        let tracks = parse_spotify_page(&format!("<script id=\"__NEXT_DATA__\" type=\"application/json\">{page}</script>")).unwrap();
        assert_eq!((tracks[0].title.as_str(), tracks[0].artist.as_str()), ("Starboy", "The Weeknd, Daft Punk"));
        assert_eq!(parse_spotify_page("<html></html>"), None);
    }

    #[test]
    fn joins_a_complete_start_with_a_list_that_has_gaps() {
        let list = |ids: &[&str]| ids.iter().map(|id| track(id)).collect::<Vec<_>>();
        let ids = |tracks: Vec<Track>| tracks.into_iter().map(|t| t.mbid).collect::<Vec<_>>();
        // "b" and "" are songs ListenBrainz dropped. "a" is in the playlist twice.
        assert_eq!(ids(join(list(&["a", "b", "", "c"]), list(&["a", "c", "d", "a"]))), ["a", "b", "", "c", "d", "a"]);
        assert_eq!(ids(join(vec![], list(&["a", "b"]))), ["a", "b"]);
    }

    #[test]
    fn a_failed_public_page_falls_back() {
        let (lb, _) = serve(vec![
            ("GET /page", 404, json!({})),
            ("GET /playlist/apple_music/p.1/tracks", 200, json!({ "playlist": { "track": [{ "title": "One", "identifier": "x/m1" }] } })),
        ]);
        let link = Some(format!("{}/page", lb.api));
        assert_eq!(lb.tracks(Service::AppleMusic, &playlist("p.1", link.clone())).unwrap().tracks.len(), 1);
        assert!(lb.tracks(Service::AppleMusic, &playlist("", link)).is_err());
    }

    #[test]
    fn finds_songs_by_the_services_own_spelling() {
        let (lb, _) = serve(vec![(
            "POST /spotify-id-from-metadata/json",
            200,
            json!([{ "spotify_track_ids": [] }, { "spotify_track_ids": ["s1"] }]),
        )]);
        let song = Track { title: "One".into(), artist: "X & Y".into(), album: "Album".into(), ..Track::default() };
        let found = lb.match_ids(&[song]).unwrap();
        assert_eq!(found, [Some(Found { id: "s1".into(), automatic: false, by_user: false })]);
    }

    /// Checks the real matching service. Needs the internet, but no account.
    #[test]
    #[ignore = "uses the internet"]
    fn live_matching_works() {
        let lb = ListenBrainz::new("");
        let song = [track("b1a9c0e9-d987-4042-ae91-78d6a3267d69")];
        assert!(lb.match_ids(&song).unwrap()[0].is_some());
    }

    /// Reads a real 300-song playlist full of guests, remixes and re-recordings.
    #[test]
    #[ignore = "uses the internet"]
    fn live_large_public_playlist() {
        let lb = ListenBrainz::new("");
        let link = public_link("https://music.apple.com/us/playlist/x/pl.41fe486ba11648a2918b6e5c6281c9f0");
        let songs = lb.tracks(Service::AppleMusic, &playlist("", link)).unwrap();
        assert_eq!(Some(songs.tracks.len()), songs.total);
        assert!(!songs.about.description.is_empty());
        assert!(lb.picture(songs.about.picture.as_deref().unwrap()).unwrap().starts_with(&[0xff, 0xd8]));
        let known = songs.tracks.iter().filter(|t| !t.mbid.is_empty()).count();
        let total = songs.tracks.len();
        let found = lb.match_ids(&songs.tracks).unwrap();
        let plan = crate::plan::build(songs.tracks, found, songs.total, &[]);
        println!("{total} songs, {known} identified, {} automatic, {} by link", plan.automatic().len(), plan.manual().len());
        println!("missing:\n{}", plan.missing_text());
        assert!(plan.ready.len() * 100 >= total * 90);
    }
}
