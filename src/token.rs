//! Keeps the ListenBrainz token in Windows Credential Manager or macOS Keychain.

use anyhow::Result;
use keyring::Entry;

const NAME: &str = "ListenBrainz token";

fn entry(name: &str) -> Result<Entry> {
    Ok(Entry::new("Playlist Transfer", name)?)
}

pub fn load() -> Option<String> {
    entry(NAME).ok()?.get_password().ok()
}

pub fn save(token: &str) -> Result<()> {
    Ok(entry(NAME)?.set_password(token)?)
}

pub fn forget() {
    if let Ok(entry) = entry(NAME) {
        let _ = entry.delete_credential();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses its own entry, so a saved token is never touched.
    #[test]
    #[ignore = "uses this computer's password storage"]
    fn storage_keeps_and_removes_a_value() {
        let name = "self test";
        entry(name).unwrap().set_password("value").unwrap();
        assert_eq!(entry(name).unwrap().get_password().unwrap(), "value");
        entry(name).unwrap().delete_credential().unwrap();
        assert!(entry(name).unwrap().get_password().is_err());
    }
}
