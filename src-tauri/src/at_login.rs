//! The entry that starts this computer's keeper as its person logs in ([`remote_host::keeper`]), so
//! that it is reachable, and its schedules fire, before Yardsort is first opened. One file or registry value, for this user
//! alone, which runs the app's executable with the keeper's flag and nothing else.
//!
//! Written and removed by the app that has the profile ([`crate::keeper::settle`]), and written
//! again at each start in case the app moved. Never for a profile a variable names: a login would
//! not have the variable, and tests and development builds leave a person's login alone.

use std::path::Path;

use tauri::AppHandle;
use yardsort_core::legacy;

use remote_host::keeper::FLAG;

/// Have the entry, or not. What could not be done is said, and changes nothing else.
pub fn set(app: &AppHandle, wanted: bool) {
    if legacy::env_var_os("DATA_DIR").is_some() || legacy::env_var_os("CONFIG_DIR").is_some() {
        return;
    }
    let done = if wanted {
        // For an AppImage the image itself, whose mount is gone once it ends.
        yardsort_core::activity::claude::hook_executable()
            .and_then(|program| entry::write(app, &program))
    } else {
        entry::remove(app)
    };
    if let Err(error) = done {
        eprintln!("could not change what starts at login: {error}");
    }
}

#[cfg(not(windows))]
fn remove_file(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Put `text` at `path`, unless that is what is there.
#[cfg(not(windows))]
fn write_file(path: &Path, text: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|there| there == text) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

/// `~/.config/autostart`, which desktops read as a session starts.
#[cfg(target_os = "linux")]
mod entry {
    use std::io;
    use std::path::{Path, PathBuf};

    use tauri::{AppHandle, Manager};

    fn path(app: &AppHandle) -> io::Result<PathBuf> {
        let config = app.path().config_dir().map_err(io::Error::other)?;
        Ok(config.join("autostart/dev.yardsort.app.keeper.desktop"))
    }

    pub fn write(app: &AppHandle, program: &Path) -> io::Result<()> {
        let path = path(app)?;
        // Desktops turn an entry off by a line in it, which is a person's choice to keep.
        if std::fs::read_to_string(&path).is_ok_and(|there| super::turned_off(&there)) {
            return Ok(());
        }
        let Some(text) = super::desktop_entry(program) else {
            return Err(io::Error::other("the app's path is not text"));
        };
        super::write_file(&path, &text)
    }

    pub fn remove(app: &AppHandle) -> io::Result<()> {
        super::remove_file(&path(app)?)
    }
}

/// A launch agent of this user's.
#[cfg(target_os = "macos")]
mod entry {
    use std::io;
    use std::path::{Path, PathBuf};

    use tauri::{AppHandle, Manager};

    fn path(app: &AppHandle) -> io::Result<PathBuf> {
        let home = app.path().home_dir().map_err(io::Error::other)?;
        Ok(home.join("Library/LaunchAgents/dev.yardsort.app.keeper.plist"))
    }

    pub fn write(app: &AppHandle, program: &Path) -> io::Result<()> {
        // Opened where it was downloaded, macOS runs a copy from a folder that will be gone.
        if program
            .components()
            .any(|part| part.as_os_str() == "AppTranslocation")
        {
            return Ok(());
        }
        let Some(text) = super::launch_agent(program) else {
            return Err(io::Error::other("the app's path is not text"));
        };
        super::write_file(&path(app)?, &text)
    }

    pub fn remove(app: &AppHandle) -> io::Result<()> {
        super::remove_file(&path(app)?)
    }
}

/// The user's `Run` key. The value has the app's name, which the uninstaller takes away.
#[cfg(windows)]
mod entry {
    use std::io;
    use std::path::Path;

    use tauri::AppHandle;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
    use winreg::RegKey;

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE: &str = "Yardsort";

    pub fn write(_: &AppHandle, program: &Path) -> io::Result<()> {
        let Some(line) = super::run_value(program) else {
            return Err(io::Error::other("the app's path is not text"));
        };
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN)?;
        key.set_value(VALUE, &line)
    }

    pub fn remove(_: &AppHandle) -> io::Result<()> {
        let removed = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN, KEY_SET_VALUE)
            .and_then(|key| key.delete_value(VALUE));
        match removed {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// By the Desktop Entry Specification: an argument is quoted, then the line is escaped as any
/// string is. With `TryExec`, a desktop passes over the entry once the app is gone.
///
/// systemd and GLib look for the program by the quoted path as it stands, `%%` and all, and find
/// none: one with a `%` in its path is an argument of `env`, where they do read it as one.
#[cfg(any(target_os = "linux", test))]
fn desktop_entry(program: &Path) -> Option<String> {
    let program = program.to_str().filter(|p| !p.contains(['\n', '\r']))?;
    let mut quoted = String::new();
    for c in program.chars() {
        match c {
            '"' | '`' | '$' | '\\' => quoted.extend(['\\', c]),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    let string = |s: &str| s.replace('\\', r"\\");
    let env = if program.contains('%') {
        "/usr/bin/env "
    } else {
        ""
    };
    Some(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Yardsort in the background\n\
         Comment=Keeps this computer reachable from your other devices while Yardsort is closed\n\
         Exec={env}\"{}\" {FLAG}\n\
         TryExec={}\n\
         Icon=yardsort\n\
         Terminal=false\n\
         NoDisplay=true\n",
        string(&quoted),
        string(program),
    ))
}

/// Whether a desktop's own settings turned the entry off.
#[cfg(any(target_os = "linux", test))]
fn turned_off(entry: &str) -> bool {
    entry.lines().any(|line| {
        let line: String = line.split_whitespace().collect();
        line == "Hidden=true" || line == "X-GNOME-Autostart-enabled=false"
    })
}

/// `Interactive`, since agents started from a phone run under it and launchd would slow them down;
/// `AbandonProcessGroup`, since they outlive it. Not `KeepAlive`: it gives way to the window.
#[cfg(any(target_os = "macos", test))]
fn launch_agent(program: &Path) -> Option<String> {
    let program = program
        .to_str()?
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Some(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>dev.yardsort.app.keeper</string>
	<key>AssociatedBundleIdentifiers</key>
	<string>{}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{program}</string>
		<string>{FLAG}</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>ProcessType</key>
	<string>Interactive</string>
	<key>AbandonProcessGroup</key>
	<true/>
</dict>
</plist>
"#,
        yardsort_core::paths::IDENTIFIER
    ))
}

/// A path has no quotation mark in it on Windows.
#[cfg(any(windows, test))]
fn run_value(program: &Path) -> Option<String> {
    Some(format!("\"{}\" {FLAG}", program.to_str()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_entry_quotes_the_app_wherever_it_is() {
        let plain = desktop_entry(Path::new("/usr/bin/yardsort")).unwrap();
        assert!(plain.contains("\nExec=\"/usr/bin/yardsort\" --yardsort-keeper\n"));
        assert!(plain.contains("\nTryExec=/usr/bin/yardsort\n"));
        assert!(!turned_off(&plain));

        let odd = desktop_entry(Path::new(r#"/home/ana/My $apps/100% "Yard\sort".AppImage"#));
        let odd = odd.unwrap();
        // Escaped as an argument, and that escaped as a string.
        assert!(
            odd.contains(
                r#"Exec=/usr/bin/env "/home/ana/My \\$apps/100%% \\"Yard\\\\sort\\".AppImage" --y"#
            ),
            "{odd}"
        );
        assert!(
            odd.contains(r#"TryExec=/home/ana/My $apps/100% "Yard\\sort".AppImage"#),
            "{odd}"
        );
        // A line of its own could say anything.
        assert!(desktop_entry(Path::new("/tmp/a\nExec=b")).is_none());
    }

    #[test]
    fn an_entry_turned_off_in_the_desktops_settings_is_seen() {
        let entry = desktop_entry(Path::new("/usr/bin/yardsort")).unwrap();
        assert!(turned_off(&format!("{entry}Hidden=true\n")));
        assert!(turned_off(&format!(
            "{entry}X-GNOME-Autostart-enabled = false\n"
        )));
        assert!(!turned_off(&format!(
            "{entry}Hidden=false\nX-GNOME-Autostart-enabled=true\n"
        )));
    }

    /// The parsers the systems themselves use, where they are.
    #[test]
    fn the_systems_own_checkers_accept_the_entries() {
        let dir = tempfile::tempdir().unwrap();
        let check = |program: &str, args: &[&str], name: &str, text: String| {
            let file = dir.path().join(name);
            std::fs::write(&file, text).unwrap();
            let Ok(out) = std::process::Command::new(program)
                .args(args)
                .arg(&file)
                .output()
            else {
                return;
            };
            assert!(out.status.success(), "{program}: {out:?}");
        };
        let odd = Path::new(r#"/Users/ana/R&D <new>/$x/Yardsort"#);
        check(
            "desktop-file-validate",
            &[],
            "a.desktop",
            desktop_entry(odd).unwrap(),
        );
        check("plutil", &["-lint"], "a.plist", launch_agent(odd).unwrap());
    }

    #[test]
    fn a_launch_agent_escapes_the_app_and_does_not_slow_agents_down() {
        let agent = launch_agent(Path::new("/Users/ana/R&D/Yardsort.app/x")).unwrap();
        assert!(agent.contains("<string>/Users/ana/R&amp;D/Yardsort.app/x</string>"));
        assert!(agent.contains("<string>Interactive</string>"));
    }

    #[test]
    fn a_run_value_quotes_the_app() {
        assert_eq!(
            run_value(Path::new(r"C:\Users\Ana M\Yardsort\yardsort.exe")).unwrap(),
            r#""C:\Users\Ana M\Yardsort\yardsort.exe" --yardsort-keeper"#
        );
    }
}
