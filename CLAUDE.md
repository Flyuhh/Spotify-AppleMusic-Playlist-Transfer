# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Commands

Rust lives in `.tools/` and is not on PATH, so use the wrapper. It also finds the C++ tools when Visual Studio isn't registered.

```powershell
.\cargo.ps1 run -- --demo          # sample data, no account needed
.\cargo.ps1 test
.\cargo.ps1 test reads_playlist_links   # one test
.\cargo.ps1 test -- --ignored      # live checks, no account needed
.\cargo.ps1 clippy --all-targets -- -D warnings
.\cargo.ps1 build --release
```

This folder is on a slow USB drive. Setting `CARGO_TARGET_DIR` to a folder on an SSD makes builds much faster.

The `.dmg` can only be built on a Mac, by `packaging/macos.sh`. GitHub Actions does this.

## Checking the interface

`--features driver` in a debug build accepts commands on stdin when `GPUI_KIT_DRIVER=stdin` is set, such as `click label:Connect` and `screenshot out.png`. It is documented in gpui-kit's `src/driver.rs`. Never enable it in release builds.

## Architecture

The app only copies from Apple Music to Spotify. The other direction was removed because Apple Music has its own tool for it.

The app never uses the Spotify or Apple Music APIs, which need paid accounts. It reads some public web pages, and everything else goes through ListenBrainz, where the user links the two services.

- `backend.rs`: the `Backend` trait and the real ListenBrainz client. `demo.rs` is the sample implementation.
- `names.rs`: the different ways each service spells a song. Never add a rule that drops a guest or remixer, because it would match a different version.
- `plan.rs`: pure logic that decides which songs are ready, missing or already present.
- `look.rs`: the theme, icons and picture tiles. An icon must be listed in `AppIcons` to appear.
- `app.rs`: all screens, in one GPUI entity. `App::run` moves blocking calls to a background thread. `generation` discards results the user has navigated away from. Pictures and song counts load separately, through `load_pictures` and `load_details`, so they never hold up the screen.

## ListenBrainz behaviour that shapes the code

- Reading a playlist (`/playlist/<service>/<id>/tracks`) silently drops songs it can't identify, and saves a copy to the user's account. `delete_copy` removes that copy.
- For published Apple Music playlists, `public_songs` reads the full list from the JSON in the public web page instead, then `identify` finds the MusicBrainz IDs. If the page can't be read, the app falls back to ListenBrainz.
- The Apple Music playlist list has no song counts. `details` reads them from the public page, so playlists that aren't published don't show one.
- Spotify playlists are only read to skip songs that are already in them. `spotify_page` reads the first 100 songs from the public embed page, and `join` adds the rest from ListenBrainz.
- Export matches by MusicBrainz ID and silently drops songs with no match. `match_ids` calls the same lookup first, so the app can name them.
- `Found::automatic` is false for songs that only the service's own spelling matched. Export can't add those, so the interface has the user paste or open links.
- Export only creates playlists and defaults to public. Always send `is_public=false`.
- An export that times out or returns 5xx may still have worked. Never retry it automatically: `create_checked` looks for the new playlist instead.
- Export needs at least one matched song, so `Plan::starter` picks one when making a playlist for the user to paste into.
- Export can set a description but not a picture: ListenBrainz's Spotify login lacks the `ugc-image-upload` permission. `picture.rs` saves the picture for the user to add.
- Songs sent to export must not include `creator`, because the server then requires extra fields.
- Clients may make at most one call per second.
