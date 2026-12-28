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
    // The whole group, which the program leads: on Linux a single process means a single thread
    // of it, and it may have started others by now.
    // Safety: takes plain numbers, and reports failure by its return value.
    unsafe {
        libc::setpriority(libc::PRIO_PGRP, pid as _, NICE);
    }
    // Where no cgroup shares the processor out, Linux does it by session, and `nice` counts only
    // within one. Each terminal is a session of its own, so the session is lowered too.
    #[cfg(target_os = "linux")]
    let _ = std::fs::write(format!("/proc/{pid}/autogroup"), NICE.to_string());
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
