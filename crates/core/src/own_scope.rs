//! A systemd scope of its own for the terminal daemon, so one memory kill does not end every agent.
//!
//! A desktop starts each application in a unit of the user's systemd: a scope from the launcher, a
//! service from a login entry. What the application starts lives in there with it, the daemon and
//! every agent included. A unit's `OOMPolicy` is `stop` unless somebody said otherwise: when the
//! kernel kills one program in it for want of memory, a linker in one agent's build, systemd ends
//! all the others too. Leaving the unit is the only way out, since a launcher's scope and a login
//! entry's service are not ours to configure.
//!
//! Best effort throughout. Without systemd, or with one that refuses, the daemon stays where it was.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PREFIX: &str = "yardsort-terminals-";
/// How long systemd may take to answer, and then to have moved the process.
const PATIENCE: Duration = Duration::from_secs(2);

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
            "StartTransientUnit",
            "ssa(sv)a(sa(sv))",
            name,
            "fail",
        ])
        .arg(count.to_string())
        .args(properties)
        .arg("0")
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
