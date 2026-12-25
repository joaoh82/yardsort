//! What is answered when a run is queued here: the agents set up and found on `PATH`, and the
//! pull request from `gh`.

use std::sync::Arc;

use crate::env::ShellEnv;
use crate::forge::{Gh, PrLook, PullRequest};
use crate::git::Git;
use crate::harness::{self, HarnessOverride};
use crate::store::{Store, TrackedPullRequestRow, WorkspaceRow};
use crate::trigger::watch;
use crate::workflow::runs::{self, Look, PrFacts};

pub struct Looking<'a> {
    pub store: &'a Store,
    pub env: Arc<ShellEnv>,
    /// The agents as the settings have them.
    pub harnesses: Vec<HarnessOverride>,
}

impl<'a> Looking<'a> {
    pub(super) fn at(home: &'a dyn super::Home) -> Self {
        Self {
            store: home.store(),
            env: home.env(),
            harnesses: home.settings().harnesses,
        }
    }

    fn git(&self) -> Result<Git, String> {
        Git::new(&self.env).map_err(|error| error.to_string())
    }
}

impl Look for Looking<'_> {
    fn harness(&self, wanted: &str) -> Result<String, String> {
        let def = harness::resolve_all(&self.harnesses)
            .into_iter()
            .map(|resolved| resolved.def)
            .find(|def| def.id.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| format!("No agent called {wanted:?} is set up in Yardsort."))?;
        let cwd = std::env::current_dir().unwrap_or_default();
        if self.env.find_program(&def.command, &cwd).is_none() {
            return Err(format!(
                "{} is set up, but `{}` is not on your PATH.",
                def.id, def.command
            ));
        }
        Ok(def.id)
    }

    fn pull_request(&self, workspace: &WorkspaceRow) -> Result<Option<PullRequest>, String> {
        runs::pull_request_of(Gh::find(&self.env).as_ref(), &self.git()?, workspace)
    }

    fn watch_pull_request(
        &self,
        workspace: &WorkspaceRow,
        number: Option<u32>,
    ) -> Result<Option<PrLook>, String> {
        watch::watch_pull_request_of(
            Gh::find(&self.env).as_ref(),
            &self.git()?,
            workspace,
            number,
        )
    }

    fn watch_tracked_pull_request(
        &self,
        workspace: &WorkspaceRow,
        tracked: &TrackedPullRequestRow,
    ) -> Result<PrLook, String> {
        watch::watch_tracked_of(Gh::find(&self.env).as_ref(), self.store, workspace, tracked)
    }

    fn tracked_pull_request(
        &self,
        workspace: &WorkspaceRow,
        tracked: &TrackedPullRequestRow,
    ) -> Result<PrFacts, String> {
        crate::tracked::for_a_run(self.store, &self.env, &workspace.id, &tracked.id)
            .map_err(|error| error.message)
    }
}
