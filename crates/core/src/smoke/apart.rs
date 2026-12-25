//! A run carried out in a process of its own: this executable started again with a flag, as the
//! terminal daemon and the keeper are. So a test goes on when the window that started it closes,
//! crashes or opens again, and its servers are this process's children and nobody else's.
//!
//! The process is told which run, and given the environment programs are launched in over its
//! standard input: it holds the user's own variables, which do not belong among the arguments every
//! other process can read. Everything else it reads from the store, and all it says is written
//! there, or in the run's output files. See `docs/design/53-runs-when-closed.md`.

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

use super::runner::{carry_out, runs_dir, Job};
use crate::daemon;
use crate::env::ShellEnv;

/// Makes this executable carry out one run. See [`run_and_exit_if_asked`].
const FLAG: &str = "--yardsort-test-run";

/// Start the process that carries out `run_id`. An error is one of starting it: nothing has
/// happened to the run then.
pub(super) fn spawn(data_dir: &Path, run_id: &str, env: &ShellEnv) -> io::Result<Child> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg(FLAG)
        .arg(data_dir)
        .arg(run_id)
        // An update may have put another version in this one's place, which would bring the
        // database up to itself under the program that has it open.
        .arg(env!("CARGO_PKG_VERSION"));
    let log = runs_dir(data_dir).join(run_id).join("runner.log");
    let mut child = daemon::spawn_apart(command.stdin(Stdio::piped()), &log)?;
    let given = serde_json::to_vec(env).map_err(io::Error::other);
    let handed = given.and_then(|given| match child.stdin.take() {
        Some(mut stdin) => stdin.write_all(&given),
        None => Err(io::Error::other("it has no standard input")),
    });
    if let Err(error) = handed {
        // It takes the run only once it has all of this, so it has not.
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(child)
}

/// Carry out one run and never return, when asked to. Called before anything Tauri does.
///
/// `yardsort --yardsort-test-run <data directory> <run> <version>`, as [`spawn`] writes it.
pub fn run_and_exit_if_asked() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(FLAG)) {
        return;
    }
    let (Some(data_dir), Some(run_id), Some(version)) = (args.next(), args.next(), args.next())
    else {
        eprintln!("{FLAG} is Yardsort's own: it is started for a smoke test that was queued");
        std::process::exit(2);
    };
    if version != env!("CARGO_PKG_VERSION") {
        eprintln!("this is another version than the one that started it");
        std::process::exit(1);
    }
    let mut given = Vec::new();
    let env = io::stdin()
        .read_to_end(&mut given)
        .and_then(|_| serde_json::from_slice::<ShellEnv>(&given).map_err(io::Error::other));
    match env {
        Ok(env) => carry_out(&Job {
            data_dir: PathBuf::from(data_dir),
            run_id: run_id.to_string_lossy().into_owned(),
            env: Arc::new(env),
        }),
        Err(error) => {
            eprintln!("cannot read the environment to run in: {error}");
            std::process::exit(1);
        }
    }
    std::process::exit(0);
}
