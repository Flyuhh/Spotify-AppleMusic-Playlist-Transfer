//! Playlist pictures: their addresses, and saving one to the Downloads folder.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};

/// Fills in the blanks Apple leaves in its picture addresses for the size and format.
pub fn address(url: &str, size: usize) -> String {
    let size = size.to_string();
    url.replace("{w}", &size).replace("{h}", &size).replace("{c}", "bb").replace("{f}", "jpg")
}

/// A smaller version of a playlist's picture, where the service offers one.
pub fn thumbnail(url: &str) -> String {
    url.replace("/1000x1000bb.", "/400x400bb.")
}

/// The Downloads folder, or the home folder if there isn't one.
pub fn folder() -> Result<PathBuf> {
    let home = std::env::home_dir().context("Couldn't find your home folder")?;
    let downloads = home.join("Downloads");
    Ok(if downloads.is_dir() { downloads } else { home })
}

/// Never replaces a file that is already there.
pub fn save(folder: &Path, playlist: &str, bytes: &[u8]) -> Result<PathBuf> {
    let kind = match bytes {
        [0xff, 0xd8, ..] => "jpg",
        [0x89, b'P', b'N', b'G', ..] => "png",
        _ => bail!("The playlist's picture isn't a JPEG or PNG image"),
    };
    // Windows doesn't allow some of the characters people use in names, like "<3".
    let name: String = playlist.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c)).take(80).collect();
    let name = format!("{} cover", name.trim());
    for n in 1..1000 {
        let number = if n == 1 { String::new() } else { format!(" ({n})") };
        let path = folder.join(format!("{}{number}.{kind}", name.trim()));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(bytes).context("Couldn't save the picture")?;
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e).context("Couldn't save the picture"),
        }
    }
    bail!("There are too many copies of this picture in {}", folder.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_without_replacing_anything() {
        let folder = std::env::temp_dir().join(format!("playlist-transfer-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let first = save(&folder, "taylor <3 x2", &[0xff, 0xd8, 1]).unwrap();
        let second = save(&folder, "taylor <3 x2", &[0xff, 0xd8, 2]).unwrap();
        let odd = save(&folder, "???", &[0x89, b'P', b'N', b'G']).unwrap();
        let not_a_picture = save(&folder, "x", b"<html>");
        let kept = std::fs::read(&first).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(first.file_name().unwrap(), "taylor 3 x2 cover.jpg");
        assert_eq!(second.file_name().unwrap(), "taylor 3 x2 cover (2).jpg");
        assert_eq!(odd.file_name().unwrap(), "cover.png");
        assert_eq!(kept, [0xff, 0xd8, 1]);
        assert!(not_a_picture.is_err());
    }
}
