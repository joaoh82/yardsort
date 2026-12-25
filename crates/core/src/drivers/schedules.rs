//! The schedules' thread: every second it looks for schedules whose time has come, asks for their
//! runs, and tells the person how the runs it started ended. See [`fire`] for the rules.
//!
//! A thread of its own, not the workflows': queueing a workflow that works with a pull request
//! asks the forge, and a slow forge must not stall every run in the profile. Nor may it stall
//! every other schedule for long: that question is given a limit
//! ([`crate::workflow::runs::PULL_REQUEST_LIMIT`]), since this is the only thread that fires
//! schedules and tells how their runs ended.

use super::{run_queued, Change, Home, Looking, Woken, Workflows, TICK};
use crate::error::IpcResult;
use crate::schedule::{clock, fire};

pub(super) fn look(home: &dyn Home, workflows: &Workflows, woken: &Woken) {
    let store = home.store();
    // The machine's offset from UTC the last time round. `None` at start, so times of day are
    // worked out once for the zone this started in.
    let mut offset = None;
    // What the list looked like the last time round, so a schedule `ys` added, switched or
    // removed is shown without waiting for one to fire. The first look counts as a change: one can
    // have been added since the home last read the list.
    let mut stamp = None;
    while woken.wait(TICK) {
        let now = clock::now();
        let mut changed = false;

        let here = clock::utc_offset_seconds(&now);
        if offset != Some(here) {
            offset = Some(here);
            match fire::rezone(store, &now) {
                Ok(moved) => changed |= moved,
                Err(error) => eprintln!("schedules: cannot read schedules: {}", error.message),
            }
        }

        match tick(home, &now) {
            Ok(fired) => {
                changed |= !fired.is_empty();
                for notice in fired.iter().filter_map(|fired| fired.notice.as_ref()) {
                    tell(home, notice);
                }
                if fired.iter().any(|fired| fired.run.run_id.is_some()) {
                    run_queued(home, workflows);
                }
            }
            Err(error) => eprintln!("schedules: cannot read schedules: {}", error.message),
        }

        match fire::settle(store) {
            Ok(settled) => {
                changed |= settled.changed;
                for notice in &settled.notices {
                    tell(home, notice);
                }
            }
            Err(error) => eprintln!("schedules: cannot read runs: {}", error.message),
        }

        if let Ok(now) = store.schedules_stamp() {
            changed |= stamp != Some(now);
            stamp = Some(now);
        }

        if changed {
            home.changed(Change::Schedules);
        }
    }
}

/// Act on what is due, with what a schedule needs to make a workspace: git, the worktree
/// root and the workspace settings as they are now.
fn tick(home: &dyn Home, now: &clock::Now) -> IpcResult<Vec<fire::Fired>> {
    let env = home.env();
    let git = crate::git::Git::new(&env)?;
    let settings = home.settings().workspaces;
    let root = crate::workspaces::worktree_root(&settings, &env)?;
    fire::tick(
        home.store(),
        home.data_dir(),
        &Looking::at(home),
        &crate::workspaces::Workspaces {
            env: &env,
            store: home.store(),
            git: &git,
            worktree_root: &root,
            settings: &settings,
        },
        now,
    )
}

fn tell(home: &dyn Home, notice: &fire::Notice) {
    if let Err(why) = home.notify(&notice.title, Some(&notice.body)) {
        eprintln!("schedules: {why}");
    }
}
