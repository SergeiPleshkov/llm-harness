//! What the program carries inside for a new computer: the scripts for Claude Code, the server's scripts and settings.
//! build.rs lists the files of the repository.

use std::path::Path;

include!(concat!(env!("OUT_DIR"), "/files.rs"));

pub fn text(name: &str) -> &'static str {
    let bytes = FILES.iter().find(|(n, _)| *n == name).map(|(_, bytes)| *bytes).unwrap_or_default();
    std::str::from_utf8(bytes).unwrap_or_default().trim_start_matches('\u{feff}')
}

const VERSION_FILE: &str = ".version";

/// Writes them into `folder`.
pub fn unpack(folder: &Path) -> Result<(), String> {
    let write = |name: &str, bytes: &[u8]| {
        let file = folder.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).and_then(|()| std::fs::write(&file, bytes)).map_err(|e| format!("{}: {e}", file.display()))
    };
    FILES.iter().try_for_each(|(name, bytes)| write(name, bytes))?;
    write(VERSION_FILE, env!("CARGO_PKG_VERSION").as_bytes())
}

/// After an update of the program; true if the files were written anew. A computer that was set up from a clone of the repository has no such folder.
pub fn refresh(folder: &Path) -> Result<bool, String> {
    match std::fs::read_to_string(folder.join(VERSION_FILE)) {
        Ok(version) if version != env!("CARGO_PKG_VERSION") => unpack(folder).map(|()| true),
        _ => Ok(false),
    }
}
