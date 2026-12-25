//! What a window should know about the runs under way, seen from outside them: a run is another
//! process's work ([`super::apart`]), perhaps one an earlier window started, so its rows and its
//! output files are looked at rather than anything it says.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use super::exec;
use crate::error::IpcResult;
use crate::store::{Store, TestStepRow};

/// Something about runs changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// A run or a step changed state: whoever lists runs should look again.
    Runs,
    /// A step's output file grew: whoever tails it should read on.
    Output { run_id: String, step_id: String },
}

/// How the runs under way were at the last look.
#[derive(Debug, Default)]
pub struct Progress(Mutex<HashMap<String, Run>>);

#[derive(Debug, Default, PartialEq)]
struct Run {
    status: String,
    cancelling: bool,
    steps: Vec<Step>,
}

#[derive(Debug, PartialEq)]
struct Step {
    id: String,
    status: String,
    note: Option<String>,
    screenshots: usize,
    /// The sizes of its stdout and stderr files.
    wrote: (u64, u64),
}

impl Progress {
    /// What changed since the last look. The first finds everything new.
    pub fn look(&self, store: &Store) -> IpcResult<Vec<Notice>> {
        let mut now = HashMap::new();
        for run in store.active_test_runs()? {
            let steps = match (run.status.as_str(), &run.output_dir) {
                ("running", Some(dir)) => store
                    .test_steps(&run.id)?
                    .into_iter()
                    .map(|step| seen(step, Path::new(dir)))
                    .collect(),
                _ => Vec::new(),
            };
            now.insert(
                run.id,
                Run {
                    status: run.status,
                    cancelling: run.cancel_requested_at.is_some(),
                    steps,
                },
            );
        }
        let mut before = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut notices = Vec::new();
        let mut moved = before.len() != now.len();
        for (id, run) in &now {
            let was = before.get(id);
            moved |= was.is_none_or(|was| !was.same_state(run));
            for step in &run.steps {
                let wrote = was
                    .and_then(|was| was.steps.iter().find(|before| before.id == step.id))
                    .map_or((0, 0), |before| before.wrote);
                if step.wrote != wrote {
                    notices.push(Notice::Output {
                        run_id: id.clone(),
                        step_id: step.id.clone(),
                    });
                }
            }
        }
        *before = now;
        if moved {
            notices.insert(0, Notice::Runs);
        }
        Ok(notices)
    }

    /// Whether any run was going at the last look: the next is worth taking soon.
    pub fn any_going(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|run| run.status != "awaiting_approval")
    }
}

impl Run {
    /// Whether nothing but output differs.
    fn same_state(&self, other: &Self) -> bool {
        self.status == other.status
            && self.cancelling == other.cancelling
            && self.steps.len() == other.steps.len()
            && self.steps.iter().zip(&other.steps).all(|(a, b)| {
                a.id == b.id
                    && a.status == b.status
                    && a.note == b.note
                    && a.screenshots == b.screenshots
            })
    }
}

fn seen(step: TestStepRow, output_dir: &Path) -> Step {
    Step {
        screenshots: step.screenshots().len(),
        wrote: exec::written(output_dir, &step.step_id),
        id: step.step_id,
        status: step.status,
        note: step.note,
    }
}
