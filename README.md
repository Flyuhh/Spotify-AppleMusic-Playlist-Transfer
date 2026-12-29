# Playlist Transfer

A desktop app for Windows and Mac that copies playlists from Apple Music to Spotify. It's free to use and doesn't need Spotify Premium or an Apple developer account.

It works through [ListenBrainz](https://listenbrainz.org), a free, non-profit music service that connects to both.

To go from Spotify to Apple Music, use Apple's own free tool: [Transfer music from other music services](https://support.apple.com/en-us/118249).

## Set up

The app shows this guide the first time you open it.

1. Create a free account at [listenbrainz.org](https://listenbrainz.org/login/).
2. On the [music services page](https://listenbrainz.org/settings/music-services/details/), connect Spotify and Apple Music. Choose **Play music on ListenBrainz**. Avoid the options that record your listening history, because other people can see it.
3. Copy your user token from [your settings](https://listenbrainz.org/settings/) and paste it into the app. It works like a password. The app keeps it in Windows Credential Manager or macOS Keychain.

Spotify has to be reconnected every six months.

To look around without an account, choose **Try it with sample playlists**.

## Opening the app the first time

The app isn't signed with a paid certificate, so your computer will warn you.

- **Windows:** choose **More info**, then **Run anyway**.
- **Mac:** open the `.dmg`, drag the app to Applications and try to open it. Then go to **System Settings > Privacy & Security** and choose **Open Anyway**.

## Limits

- **Apple Music playlists:** publish the playlist first by turning on **Publish on profile and in search** in Apple Music. The app can then read every song from the playlist's public page. Without that, ListenBrainz silently leaves out songs it can't identify. The public page may stop at 300 songs.
- **Unmatched songs:** the app lists these by name. Choose **Link song** and paste the song's link to include it. Some songs can be found but not added automatically. The app gives you a link to each one.
- **Keeping the order:** if some songs can't be added to Spotify automatically, choose **Copy all in order**. The app makes the playlist with its title, description and one song, because ListenBrainz can't make an empty one. It then copies the rest for you to paste in. If that isn't the first song in your playlist, the app asks you to remove it before pasting. This needs the free Spotify desktop app, because the web player ignores pasted songs.
- **Pictures:** ListenBrainz isn't allowed to upload playlist pictures. Choose **Save picture** at the end, then set the saved file as the new playlist's picture.
- **Existing playlists:** ListenBrainz can only create new playlists. To add to one you already have, the app copies song links to paste into it in the Spotify desktop app.
- **Privacy:** your playlists pass through ListenBrainz. Reading one leaves a copy in your ListenBrainz account, which the app then deletes. Playlists it creates are private.

## Build

With Rust installed, run `cargo build --release`. Windows also needs the Visual Studio C++ tools, and a Mac needs Xcode.

`cargo.ps1` runs cargo using a copy of Rust kept in `.tools`:

```powershell
.\cargo.ps1 run -- --demo
```

GitHub Actions builds the `.exe` and `.dmg` on every push to `main`. Download them from the [latest release](https://github.com/Flyuhh/Spotify-AppleMusic-Playlist-Transfer/releases/latest).

