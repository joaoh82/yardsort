//! `yardsort-host ask-first on|off`: whether a new device of this computer's account waits for an
//! answer here (`remote_host::account::asks_first`).

use yardsort_core::settings::SettingsFile;

use crate::control::{self, Ask, Reply};
use crate::profile::Profile;

/// What the setting now does, in words.
pub fn said(ask: bool) -> &'static str {
    if ask {
        "A new device now waits for your answer: run `yardsort-host pair` to give it. The devices \
         already let in still reach this computer; `yardsort-host devices` lists them."
    } else {
        "Every device signed in to this computer's account can now use it, to watch and to type, \
         without asking. `yardsort-host devices` lists them, and `yardsort-host ask-first on` \
         asks again."
    }
}

pub async fn run(profile: Profile, ask: bool) -> Result<(), String> {
    match control::ask_once(&profile, Ask::NewDevices { ask_first: ask }).await {
        Ok(Reply::Done { message }) => println!("{message}"),
        Ok(_) => return Err("The host answered something else.".into()),
        // Not serving: asking first is only a setting to write. Letting devices in is for the
        // running host, which checks who asks.
        Err(why) if ask && control::not_serving(&why) => {
            let _lock = crate::sign_in::hold(&profile, "set this")?;
            save(&profile)?;
            println!("{}", said(true));
        }
        Err(why) => return Err(why),
    }
    Ok(())
}

/// Write down that this computer asks first. Only while holding the profile.
pub fn save(profile: &Profile) -> Result<(), String> {
    SettingsFile::load(profile.settings())
        .update(|s| s.remote.ask_first = Some(true))
        .map(|_| ())
        .map_err(|e| format!("Could not write {}: {e}", profile.settings().display()))
}
