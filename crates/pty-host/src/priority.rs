//! Programs in terminals give way to the rest of the computer.
//!
//! An agent's build starts a compiler for every core, and several agents build at once. At the
//! same priority as everything else they leave the browser, the editor and the desktop itself a
//! small share each. Below it, they still use every core nobody else wants.
//!
//! Best effort: a program that cannot be lowered runs as it always did. What a program starts
//! inherits this, so lowering the first one is enough.

use portable_pty::Child;

/// How far below the usual, on the scale of `nice`: 0 is the usual and 19 the lowest.
#[cfg(unix)]
pub(crate) const NICE: i32 = 10;

#[cfg(unix)]
pub(crate) fn lower(child: &(dyn Child + Send + Sync)) {
    let Some(pid) = child.process_id() else {
        return;
    };
    lower_group(pid);
    // macOS starts a program in a copy of the process, and puts the copy in its place at the end.
    // We hear that it started before that, and what is set in between goes with the original.
    #[cfg(target_os = "macos")]
    std::thread::spawn(move || {
        for wait in [10, 100, 1000] {
            std::thread::sleep(std::time::Duration::from_millis(wait));
            lower_group(pid);
        }
    });
    // Where no cgroup shares the processor out, Linux does it by session, and `nice` counts only
    // within one. Each terminal is a session of its own, so the session is lowered too.
    #[cfg(target_os = "linux")]
    if lower_session(pid) == Lowered::AskAgain {
        std::thread::spawn(move || {
            for _ in 0..SESSION_TRIES {
                std::thread::sleep(SESSION_WAIT);
                if lower_session(pid) == Lowered::Done {
                    return;
                }
            }
        });
    }
}

/// Linux takes one such change about every 100 ms from the whole computer, and refuses the rest, so
/// terminals started together wait for one another. Enough tries for a good many of them.
#[cfg(target_os = "linux")]
const SESSION_WAIT: std::time::Duration = std::time::Duration::from_millis(110);
#[cfg(target_os = "linux")]
const SESSION_TRIES: u32 = 100;

#[cfg(target_os = "linux")]
#[derive(PartialEq, Eq)]
enum Lowered {
    /// Or never will be: the program is gone, or this kernel has no such thing.
    Done,
    AskAgain,
}

#[cfg(target_os = "linux")]
fn lower_session(pid: u32) -> Lowered {
    match std::fs::write(format!("/proc/{pid}/autogroup"), NICE.to_string()) {
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Lowered::AskAgain,
        _ => Lowered::Done,
    }
}

/// The whole group, which the program leads: on Linux a single process means a single thread of it,
/// and it may have started others by now. One that is as low already, or lower, is left alone.
#[cfg(unix)]
fn lower_group(pid: u32) {
    // Safety: both take plain numbers, and report failure by their return value.
    unsafe {
        if libc::getpriority(libc::PRIO_PGRP, pid as _) < NICE {
            libc::setpriority(libc::PRIO_PGRP, pid as _, NICE);
        }
    }
}

#[cfg(windows)]
pub(crate) fn lower(child: &(dyn Child + Send + Sync)) {
    use windows_sys::Win32::System::Threading::{SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS};
    if let Some(handle) = child.as_raw_handle() {
        // Safety: the handle is the child's own, open for as long as `child` is.
        unsafe {
            SetPriorityClass(handle as _, BELOW_NORMAL_PRIORITY_CLASS);
        }
    }
}
