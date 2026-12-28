//! A systemd scope of its own for the terminal daemon, so one memory kill does not end every agent.
//!
//! A desktop starts each application in a unit of the user's systemd: a scope from the launcher, a
//! service from a login entry. What the application starts lives in there with it, the daemon and
//! every agent included. A unit's `OOMPolicy` is `stop` unless somebody said otherwise: when the
//! kernel kills one program in it for want of memory, a linker in one agent's build, systemd ends
//! all the others too. Leaving the unit is the only way out, since a launcher's scope and a login
//! entry's service are not ours to configure.
//!
//! The scope is also where the terminals' share of the computer is set ([`share_out`]): less of the
//! processor than other applications when both want it, and a ceiling on their memory together, so
//! that builds running side by side end one of themselves instead of dragging the desktop into swap.
//!
//! Best effort throughout. Without systemd, or with one that refuses, the daemon stays where it was.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::daemon::Share;
use crate::settings::TerminalSettings;

const PREFIX: &str = "yardsort-terminals-";
/// How long systemd may take to answer, and then to have moved the process.
const PATIENCE: Duration = Duration::from_secs(2);
/// The scope's part of the processor while others want it too. An application has 100.
const CPU_WEIGHT: u64 = 30;
/// Swap the terminals may use on top of their memory, in percent of the computer's memory. Little,
/// on purpose: with plenty, a build too large for the ceiling grinds through swap for minutes and
/// slows everything, where with this the kernel ends one program within a second or so.
const SWAP_PERCENT: u64 = 10;
/// systemd's word for no limit.
const INFINITY: u64 = u64::MAX;

/// Move the process `pid`, which has started nothing yet, to a scope where a memory kill ends only
/// the program it hit. Says whether it moved.
pub(crate) fn give(pid: u32) -> bool {
    let Ok(own) = std::fs::read_to_string("/proc/self/cgroup") else {
        return false;
    };
    slice_to_leave_for(&own).is_some_and(|slice| move_to_scope(pid, &slice))
}

/// The slice the new scope goes in, which is the one we are in: a session manager that stops its
/// slice at logout goes on stopping the agents with it. `None` when we should stay.
fn slice_to_leave_for(cgroup: &str) -> Option<String> {
    // `0::<path>` is the unified hierarchy, the only one a user's systemd manages units in.
    let path = cgroup.lines().find_map(|line| line.strip_prefix("0::"))?;
    // Outside the user's own systemd, as in a container or a plain login, there is no such policy.
    path.split('/').find(|part| part.starts_with("user@"))?;
    let mut parts = path.rsplit('/');
    let unit = parts.next()?;
    let leave = if unit.ends_with(".scope") {
        // Already in one: this was started from an agent's terminal.
        !unit.starts_with(PREFIX)
    } else {
        // An application's service is the desktop's doing. Any other was written by somebody, as
        // `yardsort-host.service` was, and says for itself what it wants.
        unit.starts_with("app-") && unit.ends_with(".service")
    };
    leave.then(|| {
        parts
            .next()
            .filter(|part| part.ends_with(".slice"))
            .unwrap_or("app.slice")
            .to_owned()
    })
}

/// This computer's memory in bytes, when the daemon `pid` is in the scope made for it, which is
/// what can be limited.
pub(crate) fn memory_to_share(pid: u32) -> Option<u64> {
    is_its_own(&cgroup_of(pid)?, pid)
        .then(total_memory)
        .flatten()
}

/// Whether a daemon's cgroup is the scope made for it. One started from an agent's terminal is in
/// another daemon's, whose share is not this one's to set.
fn is_its_own(cgroup: &str, pid: u32) -> bool {
    cgroup.rsplit('/').next() == Some(&format!("{PREFIX}{pid}.scope"))
}

fn cgroup_of(pid: u32) -> Option<String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    let path = text.lines().find_map(|line| line.strip_prefix("0::"))?;
    Some(path.to_owned())
}

/// Set what the terminals of the daemon `pid` may use of this computer. Can be asked again at any
/// time: a daemon an earlier version started takes it too, and so does one with agents at work.
pub(crate) fn share_out(pid: u32, settings: &TerminalSettings) -> Share {
    let Some(cgroup) = cgroup_of(pid).filter(|path| is_its_own(path, pid)) else {
        return Share::NoScope;
    };
    let ceiling = settings
        .memory_share()
        .zip(total_memory())
        .map(|(percent, total)| (total / 100 * u64::from(percent), total / 100 * SWAP_PERCENT));
    set_share(pid, &cgroup, ceiling)
}

/// `ceiling` is the memory and the swap, in bytes.
fn set_share(pid: u32, cgroup: &str, ceiling: Option<(u64, u64)>) -> Share {
    // A ceiling below what is in use ends programs the moment it is set.
    let held = std::fs::read_to_string(format!("/sys/fs/cgroup{cgroup}/memory.stat"))
        .map_or(0, |stat| held_memory(&stat));
    let too_low = ceiling.is_some_and(|(memory, _)| held >= memory);
    let mut properties = vec![("CPUWeight", CPU_WEIGHT)];
    if !too_low {
        let (memory, swap) = ceiling.unwrap_or((INFINITY, INFINITY));
        properties.extend([("MemoryMax", memory), ("MemorySwapMax", swap)]);
    }
    let mut args = vec![
        "SetUnitProperties".to_owned(),
        "sba(sv)".to_owned(),
        format!("{PREFIX}{pid}.scope"),
        // For as long as the scope lasts, which is all there is of it.
        "true".to_owned(),
        properties.len().to_string(),
    ];
    for (name, value) in properties {
        args.extend([name.to_owned(), "t".to_owned(), value.to_string()]);
    }
    if !ask_systemd(&args) {
        Share::Refused
    } else if too_low {
        Share::InUse
    } else {
        Share::Set
    }
}

fn total_memory() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?;
    let kib: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kib * 1024)
}

/// What a group's programs hold that cannot simply be dropped, from its `memory.stat`. The rest is
/// the disk's cache, which the kernel gives back when asked.
fn held_memory(stat: &str) -> u64 {
    stat.lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(name, _)| matches!(*name, "anon" | "shmem"))
        .filter_map(|(_, bytes)| bytes.parse::<u64>().ok())
        .sum()
}

fn move_to_scope(pid: u32, slice: &str) -> bool {
    let name = format!("{PREFIX}{pid}.scope");
    // systemd before 253 knows no `OOMPolicy` for a scope, refuses one that names it, and does not
    // stop a scope after a memory kill.
    if !start_scope(&name, pid, slice, true) && !start_scope(&name, pid, slice, false) {
        return false;
    }
    // The answer comes before the move, and what the daemon starts must start in the new place.
    let deadline = Instant::now() + PATIENCE;
    loop {
        match std::fs::read_to_string(format!("/proc/{pid}/cgroup")) {
            Ok(cgroup) if cgroup.trim_end().ends_with(&name) => return true,
            Ok(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => return false,
        }
    }
}

fn start_scope(name: &str, pid: u32, slice: &str, with_policy: bool) -> bool {
    let pid = pid.to_string();
    let mut count = 5;
    let mut args = vec!["StartTransientUnit", "ssa(sv)a(sa(sv))", name, "fail"];
    let mut properties = vec!["Description", "s", "Yardsort's terminals"];
    properties.extend(["PIDs", "au", "1", &pid]);
    properties.extend(["Slice", "s", slice]);
    // Gone once the daemon is, however it ended.
    properties.extend(["CollectMode", "s", "inactive-or-failed"]);
    // A logout or a shutdown does not wait the usual minute and a half.
    properties.extend(["TimeoutStopUSec", "t", "10000000"]);
    if with_policy {
        count += 1;
        properties.extend(["OOMPolicy", "s", "continue"]);
    }
    let count = count.to_string();
    args.push(&count);
    args.extend(properties);
    args.push("0");
    ask_systemd(&args)
}

/// Call a method of the user's systemd: its name, its signature, then the values. Says whether it
/// was done.
fn ask_systemd(call: &[impl AsRef<std::ffi::OsStr>]) -> bool {
    // systemd's own tool, without the libraries an AppImage put on our path.
    let vars: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    Command::new("busctl")
        .env_clear()
        .envs(crate::env::without_appimage(vars))
        .args(["--user", "--quiet"])
        .arg(format!("--timeout={}s", PATIENCE.as_secs()))
        .args([
            "call",
            "org.freedesktop.systemd1",
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
        ])
        .args(call)
        .current_dir(Path::new("/"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "0::/user.slice/user-1000.slice/user@1000.service/app.slice";

    #[test]
    fn a_desktops_unit_is_left_for_a_scope_in_the_same_slice() {
        for unit in [
            "app-graphical.slice/app-Hyprland-yardsort-1a2b.scope",
            "app-graphical.slice/app-dev.yardsort.app.keeper@autostart.service",
        ] {
            assert_eq!(
                slice_to_leave_for(&format!("{USER}/{unit}\n")).as_deref(),
                Some("app-graphical.slice")
            );
        }
        // GNOME's terminal keeps each tab in a scope below its own service's slice.
        assert_eq!(
            slice_to_leave_for(&format!("{USER}/vte-spawn-77.scope\n")).as_deref(),
            Some("app.slice")
        );
    }

    #[test]
    fn it_stays_where_nobody_would_stop_it_or_somebody_chose_the_unit() {
        for cgroup in [
            // Ours already, a service somebody wrote, a plain login, a container, the old hierarchy.
            format!("{USER}/yardsort-terminals-42.scope\n"),
            format!("{USER}/yardsort-host.service\n"),
            "0::/user.slice/user-1000.slice/session-2.scope\n".to_owned(),
            "0::/\n".to_owned(),
            "4:memory:/user.slice\n".to_owned(),
            String::new(),
        ] {
            assert_eq!(slice_to_leave_for(&cgroup), None, "{cgroup}");
        }
    }

    #[test]
    fn a_daemon_is_only_given_a_share_in_the_scope_made_for_it() {
        assert!(is_its_own("/a/app.slice/yardsort-terminals-42.scope", 42));
        // Another daemon's, whose terminal this one was started from, and a unit of somebody's.
        assert!(!is_its_own("/a/app.slice/yardsort-terminals-7.scope", 42));
        assert!(!is_its_own("/a/app.slice/yardsort-host.service", 42));
        // This test's own process is in no such scope.
        let pid = std::process::id();
        assert_eq!(share_out(pid, &TerminalSettings::default()), Share::NoScope);
        assert_eq!(memory_to_share(pid), None);
    }

    #[test]
    fn what_programs_hold_leaves_the_disks_cache_out() {
        assert_eq!(held_memory("anon 40\nfile 9000\nshmem 2\nanon_thp 7\n"), 42);
    }

    /// The real thing: the ceiling is set and lifted, and never below what is in use.
    #[test]
    fn the_scope_takes_its_share_but_never_less_than_its_programs_hold() {
        // Holds some 100 MB, and says so once it does.
        let dir = tempfile::tempdir().unwrap();
        let mut holder = Command::new("sh")
            .arg("-c")
            .arg("x=$(head -c 100000000 /dev/zero | tr '\\0' x); echo > held; read _; echo ${#x}")
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = holder.id();
        if !move_to_scope(pid, "app.slice") {
            eprintln!("skipped: no systemd of the user's here");
            let _ = holder.kill();
            let _ = holder.wait();
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        while !dir.path().join("held").exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let cgroup = cgroup_of(pid).unwrap();
        let read = |file: &str| {
            std::fs::read_to_string(format!("/sys/fs/cgroup{cgroup}/{file}"))
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        let low = set_share(pid, &cgroup, Some((20 << 20, 1 << 20)));
        let after_low = (read("memory.max"), read("cpu.weight"));
        let set = set_share(pid, &cgroup, Some((1 << 30, 64 << 20)));
        let after_set = (read("memory.max"), read("memory.swap.max"));
        let by_settings = share_out(pid, &TerminalSettings::default());
        let after_settings = read("memory.max");
        let off = TerminalSettings {
            limit_memory: false,
            ..TerminalSettings::default()
        };
        let lifted = share_out(pid, &off);
        let after_lifted = (read("memory.max"), read("memory.swap.max"));
        let alive = holder.try_wait().unwrap().is_none();
        let _ = holder.kill();
        let _ = holder.wait();

        assert_eq!(low, Share::InUse);
        assert_eq!(after_low, ("max".into(), CPU_WEIGHT.to_string()));
        assert_eq!(set, Share::Set);
        assert_eq!(after_set, ((1 << 30).to_string(), (64 << 20).to_string()));
        assert_eq!(by_settings, Share::Set);
        let (share, total) = (
            after_settings.parse::<u64>().unwrap(),
            total_memory().unwrap(),
        );
        assert!(
            share.abs_diff(total / 100 * 75) < 1 << 20,
            "{share} of {total}"
        );
        assert_eq!(lifted, Share::Set);
        assert_eq!(after_lifted, ("max".into(), "max".into()));
        assert!(alive, "setting a share ended the program");
    }

    /// The real thing: one program is killed for want of memory, and its neighbour lives on.
    #[test]
    fn a_memory_kill_in_the_scope_ends_only_the_program_it_hit() {
        let systemctl = |args: &[&str]| {
            Command::new("systemctl")
                .arg("--user")
                .args(args)
                .output()
                .ok()
                .filter(|output| output.status.success())
                .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        };
        if systemctl(&["show", "-p", "Version"]).is_none() {
            eprintln!("skipped: no systemd of the user's here");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        // `dd` fills a buffer larger than the limit, until the kernel ends it. One program and not a
        // pipe: the other end, still writing, can meet the limit again before the first is gone,
        // and the kernel then kills the shell.
        let mut neighbour = Command::new("sh")
            .arg("-c")
            .arg(
                "while [ ! -e go ]; do sleep 0.05; done
                 dd if=/dev/zero of=/dev/null bs=400000000 count=1; echo $? > ended
                 exec sleep 60",
            )
            .current_dir(dir.path())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let moved = move_to_scope(neighbour.id(), "app.slice");
        let scope = format!("{PREFIX}{}.scope", neighbour.id());
        let limited = systemctl(&[
            "set-property",
            "--runtime",
            &scope,
            "MemoryMax=60M",
            "MemorySwapMax=0",
        ]);
        std::fs::write(dir.path().join("go"), "").unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let ended = loop {
            match std::fs::read_to_string(dir.path().join("ended")) {
                Ok(code) if !code.trim().is_empty() => break code.trim().to_owned(),
                _ if Instant::now() > deadline => break "nothing".to_owned(),
                _ => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        // Long enough for systemd to hear of the kill and stop the scope, were it going to.
        std::thread::sleep(Duration::from_secs(1));
        let alive = neighbour.try_wait().unwrap().is_none();
        let _ = neighbour.kill();
        let _ = neighbour.wait();
        assert!(moved, "systemd did not move it");
        assert!(limited.is_some(), "the scope took no memory limit");
        assert_eq!(ended, "137", "the kernel should have killed `dd`");
        assert!(alive, "the neighbour was stopped with it");
    }
}
