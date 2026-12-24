//! Whether the app is running for a profile.
//!
//! The app holds an exclusive lock on `app.lock` in its data directory for as long as it runs.
//! `ys` asks by trying to take the same lock without waiting: if it cannot, the app has it. The
//! operating system drops the lock when the process ends, however it ends, so a crash never
//! leaves a stale "running" behind — which a file that merely exists would. It is also what keeps
//! a second copy of the app from starting on a profile, and so only one drives its workflow runs.
//!
//! `yardsort-host`, the host for a computer with no screen, takes the same lock, so it and the app
//! never run on one profile at once. So does the keeper, which stands in for the app while its window
//! is closed (`remote_host::keeper`). Whoever holds the lock says which it is ([`Holder`]) and whether
//! it carries out workflow runs, smoke tests, schedules and triggers ([`carried_out`]), in a file
//! beside it: on Windows a locked file cannot be read by others.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

const FILE: &str = "app.lock";
/// Who holds the lock, rewritten by each holder as it takes it. Stale whenever the lock is free,
/// which is why it is read only while the lock is held.
const HOLDER: &str = "app.holder";

/// Which program holds a profile's lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// The desktop app, with its window.
    App,
    /// `yardsort-host`.
    Host,
    /// The app's own background process while its window is closed. It lets go as soon as the app
    /// opens.
    Keeper,
}

impl Holder {
    fn word(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Host => "host",
            Self::Keeper => "keeper",
        }
    }
}

/// After the holder's word, when it carries work out ([`crate::drivers`]). Not said by the app, which
/// always does, nor by a host or a keeper from before they did.
const DRIVES: &str = "drives";

pub fn lock_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

/// Held by the running app. Dropping it releases the lock.
#[derive(Debug)]
pub struct AppLock {
    _file: File,
    data_dir: PathBuf,
    holder: Holder,
}

impl AppLock {
    /// Take the profile's lock, as the app. `Ok(None)` when another process holds it.
    pub fn take(data_dir: &Path) -> std::io::Result<Option<Self>> {
        Self::take_as(data_dir, Holder::App)
    }

    /// Take the profile's lock as `holder`, and say so to whoever asks.
    pub fn take_as(data_dir: &Path, holder: Holder) -> std::io::Result<Option<Self>> {
        let file = open(&lock_path(data_dir))?;
        match file.try_lock() {
            Ok(()) => Self::said(file, data_dir, holder).map(Some),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    /// Wait for the profile's lock, however long another process holds it, and take it as
    /// `holder`. The wait is the operating system's: it costs nothing, and ends the moment the
    /// holder lets go or dies.
    pub fn wait_as(data_dir: &Path, holder: Holder) -> std::io::Result<Self> {
        let file = open(&lock_path(data_dir))?;
        wait(&file)?;
        Self::said(file, data_dir, holder)
    }

    fn said(file: File, data_dir: &Path, holder: Holder) -> std::io::Result<Self> {
        let lock = Self {
            _file: file,
            data_dir: data_dir.to_owned(),
            holder,
        };
        lock.carries_out(false)?;
        Ok(lock)
    }

    /// Say whether this holder carries out what is queued ([`carried_out`]). Said as soon as it is
    /// to, before it has started to: what is queued meanwhile is found by its first look.
    pub fn carries_out(&self, does: bool) -> std::io::Result<()> {
        let word = self.holder.word();
        let said = if does && self.holder != Holder::App {
            format!("{word} {DRIVES}")
        } else {
            word.to_owned()
        };
        std::fs::write(self.data_dir.join(HOLDER), said)
    }
}

/// Wait until this process alone has `path`, for as long as what is returned is kept.
pub fn wait_alone(path: &Path) -> std::io::Result<File> {
    let file = open(path)?;
    wait(&file)?;
    Ok(file)
}

/// Have `path` for this process alone, for as long as what is returned is kept. `Ok(None)` when
/// another already does.
pub fn try_alone(path: &Path) -> std::io::Result<Option<File>> {
    let file = open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn wait(file: &File) -> std::io::Result<()> {
    loop {
        match file.lock() {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            done => return done,
        }
    }
}

/// Whether some process holds the profile's lock, the app or another ([`holder`] says which).
/// Takes the lock for a moment when it is free, and lets it go.
pub fn app_running(data_dir: &Path) -> bool {
    matches!(try_take(data_dir), Ok(None))
}

/// Which program holds the profile's lock, if any. A holder that has not yet said which it is
/// (the moment between taking the lock and writing the file), or an earlier app that never says,
/// is the app.
pub fn holder(data_dir: &Path) -> Option<Holder> {
    held(data_dir).map(|(holder, _)| holder)
}

/// Whether some program carries out what is queued on this profile, and fires its schedules and
/// triggers.
pub fn carried_out(data_dir: &Path) -> bool {
    held(data_dir).is_some_and(|(_, drives)| drives)
}

fn held(data_dir: &Path) -> Option<(Holder, bool)> {
    if !app_running(data_dir) {
        return None;
    }
    let said = std::fs::read_to_string(data_dir.join(HOLDER)).unwrap_or_default();
    let mut words = said.split_whitespace();
    let word = words.next();
    let holder = [Holder::Host, Holder::Keeper]
        .into_iter()
        .find(|holder| Some(holder.word()) == word)
        .unwrap_or(Holder::App);
    Some((
        holder,
        holder == Holder::App || words.next() == Some(DRIVES),
    ))
}

/// Try the lock for a moment, without saying who: asking must not rewrite the holder's word. `None`
/// when another process holds it.
fn try_take(data_dir: &Path) -> std::io::Result<Option<File>> {
    try_alone(&lock_path(data_dir))
}

fn open(path: &Path) -> std::io::Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_is_seen_while_held_and_gone_once_dropped() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!app_running(dir.path()), "nobody holds it yet");
        let held = take_within_a_moment(dir.path()).expect("free, so taken");
        assert!(app_running(dir.path()));
        assert!(
            AppLock::take(dir.path()).unwrap().is_none(),
            "a second app on the same profile does not get it"
        );
        drop(held);
        assert!(
            take_within_a_moment(dir.path()).is_some(),
            "released once the holder is gone"
        );
        assert!(
            lock_path(dir.path()).exists(),
            "the file stays; only the lock matters"
        );
    }

    /// The lock goes with the file description, and a child another test forks in the same
    /// moment inherits that description until it execs, so a just-dropped lock can be seen held
    /// briefly after the parent drops it. This also applies to the short-lived lock taken by
    /// `app_running` above. Retry acquisition itself, retaining the guard when it succeeds:
    /// checking for freedom and then taking it would introduce another probe/drop race.
    fn take_within_a_moment(dir: &Path) -> Option<AppLock> {
        take_as_within_a_moment(dir, Holder::App)
    }

    fn take_as_within_a_moment(dir: &Path, holder: Holder) -> Option<AppLock> {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if let Some(held) = AppLock::take_as(dir, holder).unwrap() {
                return Some(held);
            }
            if std::time::Instant::now() > until {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn whoever_holds_the_lock_says_which_program_it_is() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(holder(dir.path()), None);
        let host = AppLock::take_as(dir.path(), Holder::Host).unwrap().unwrap();
        assert_eq!(holder(dir.path()), Some(Holder::Host));
        assert_eq!(
            holder(dir.path()),
            Some(Holder::Host),
            "asking leaves the word as it was"
        );
        drop(host);
        let app = take_within_a_moment(dir.path()).expect("free again");
        assert_eq!(holder(dir.path()), Some(Holder::App));
        drop(app);
    }

    /// A host or a keeper from before they carried anything out says only its name.
    #[test]
    fn one_that_is_not_the_app_says_when_it_carries_work_out() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!carried_out(dir.path()), "nobody is there");
        for holder in [Holder::Host, Holder::Keeper] {
            let lock = take_as_within_a_moment(dir.path(), holder).unwrap();
            assert!(!carried_out(dir.path()), "{holder:?} has not said so");
            lock.carries_out(true).unwrap();
            assert!(carried_out(dir.path()));
            assert_eq!(super::holder(dir.path()), Some(holder));
            lock.carries_out(false).unwrap();
            assert!(!carried_out(dir.path()));
        }
        let _app = take_within_a_moment(dir.path()).unwrap();
        assert!(carried_out(dir.path()), "the app always does");
    }

    #[test]
    fn asking_does_not_take_the_lock_away_from_the_next_app() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!app_running(dir.path()));
        assert!(take_within_a_moment(dir.path()).is_some());
    }

    /// The keeper sleeps until the app is gone, and then says that it, not the app, has the
    /// profile.
    #[test]
    fn one_that_waits_has_the_lock_once_its_holder_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let app = take_within_a_moment(dir.path()).unwrap();
        let path = dir.path().to_owned();
        let waiting = std::thread::spawn(move || AppLock::wait_as(&path, Holder::Keeper).unwrap());
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!waiting.is_finished());
        assert_eq!(holder(dir.path()), Some(Holder::App));
        drop(app);
        let _keeper = waiting.join().unwrap();
        assert_eq!(holder(dir.path()), Some(Holder::Keeper));
    }
}
