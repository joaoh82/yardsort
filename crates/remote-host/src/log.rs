//! What the connector says about its link: connected, waiting and why, stopped and why.
//!
//! Each line goes to standard error, as it always has: a headless host's terminal or service
//! manager keeps it. An app started from a desktop launcher has its standard error pointed at
//! nothing, so it also gives a file ([`write_to`]), and each line goes there too, with the time.
//! That is how a link that stopped can be told apart afterwards: the reason the server gave is
//! there, where a person can read it and send it along. What a device sees or types is never
//! written: only the link's own state.
//!
//! The file is kept small. Past [`KEEP_BYTES`] it is moved to `<name>.1`, replacing the one
//! before, and a new one is started.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

/// How large the file grows before it is moved aside.
pub const KEEP_BYTES: u64 = 256 * 1024;

static FILE: OnceLock<Mutex<PathBuf>> = OnceLock::new();

/// Also write every line to `path`. The first call decides; a later one changes nothing.
pub fn write_to(path: PathBuf) {
    let _ = FILE.set(Mutex::new(path));
}

/// Say `line`: to standard error, and to the file, when there is one. Never fails: a file that
/// cannot be written to is left alone.
pub(crate) fn note(line: &str) {
    eprintln!("{line}");
    if let Some(path) = FILE.get() {
        let path = path.lock().unwrap_or_else(PoisonError::into_inner);
        append(&path, line);
    }
}

fn append(path: &Path, line: &str) {
    if fs::metadata(path).is_ok_and(|m| m.len() >= KEEP_BYTES) {
        let mut aside = path.as_os_str().to_owned();
        aside.push(".1");
        let _ = fs::rename(path, aside);
    }
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let at = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
    let _ = writeln!(file, "{at} {line}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_line_is_written_with_its_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remote.log");
        append(&path, "remote: connected to the relay");
        append(
            &path,
            "remote: not connecting to the relay again: signed out",
        );
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(
            lines[0].ends_with("Z remote: connected to the relay"),
            "{text}"
        );
        assert!(lines[1].ends_with("again: signed out"), "{text}");
        assert_eq!(lines[0].len(), "2026-11-29T01:39:32Z ".len() + 30);
    }

    #[test]
    fn a_full_file_is_moved_aside_and_a_new_one_started() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remote.log");
        fs::write(&path, vec![b'x'; usize::try_from(KEEP_BYTES).unwrap()]).unwrap();
        append(&path, "remote: connected to the relay");
        let aside = fs::metadata(dir.path().join("remote.log.1")).unwrap();
        assert_eq!(aside.len(), KEEP_BYTES);
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.ends_with("remote: connected to the relay\n"));
    }

    #[test]
    fn a_file_that_cannot_be_written_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        // A directory where the file should be: opening it to append fails, quietly.
        let path = dir.path().join("remote.log");
        fs::create_dir(&path).unwrap();
        append(&path, "remote: connected to the relay");
        assert!(path.is_dir());
    }
}
