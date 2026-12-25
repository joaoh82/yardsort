//! What there is to do on this profile with nobody at the window: whether something fires by
//! itself, and what is under way.

use super::{Store, StoreResult};

/// Runs begun, or about to begin.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnderWay {
    pub workflows: usize,
    /// A test waiting to be approved is not one: it does nothing until a person says so.
    pub tests: usize,
}

impl UnderWay {
    pub fn any(&self) -> bool {
        self.workflows + self.tests > 0
    }
}

impl Store {
    /// Whether a schedule has a time to come, or a trigger is on.
    pub fn fires_by_itself(&self) -> StoreResult<bool> {
        const LIVE: &str = "project_id IN (SELECT id FROM projects WHERE removed = 0)";
        Ok(self.conn().query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM schedules
                                WHERE enabled = 1 AND next_at IS NOT NULL AND {LIVE})
                     OR EXISTS (SELECT 1 FROM triggers WHERE enabled = 1 AND {LIVE})"
            ),
            [],
            |row| row.get(0),
        )?)
    }

    pub fn under_way(&self) -> StoreResult<UnderWay> {
        let count = |table: &str| -> StoreResult<usize> {
            let sql = format!("SELECT count(*) FROM {table} WHERE status IN ('queued', 'running')");
            let n: i64 = self.conn().query_row(&sql, [], |row| row.get(0))?;
            Ok(usize::try_from(n).unwrap_or(0))
        };
        Ok(UnderWay {
            workflows: count("workflow_runs")?,
            tests: count("test_runs")?,
        })
    }

    /// Whether somebody has to be there for this profile's own work: to fire what fires by itself,
    /// to carry on what is under way, or to give an agent the message that waits for it.
    pub fn has_work(&self) -> StoreResult<bool> {
        Ok(self.fires_by_itself()?
            || self.under_way()?.any()
            || !self.waiting_messages()?.is_empty())
    }

    /// Cancel every run under way, for the same `reason`. How many there were.
    pub fn cancel_under_way(&self, reason: &str) -> StoreResult<UnderWay> {
        let mut cancelled = UnderWay::default();
        // The workflows first: one that waits for a test would go on with how it ended.
        for run in self.active_workflow_runs()? {
            cancelled.workflows += usize::from(self.cancel_workflow_run(&run.id, reason)?);
        }
        for run in self.active_test_runs()? {
            if run.status != "awaiting_approval" {
                cancelled.tests += usize::from(self.cancel_test_run(&run.id, reason)?);
            }
        }
        Ok(cancelled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_with_nothing_on_and_nothing_under_way_has_no_work() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("yardsort.db")).unwrap();
        assert!(!store.has_work().unwrap());
        assert_eq!(store.under_way().unwrap(), UnderWay::default());
        let waits = crate::smoke::deliver::Delivery {
            session_id: "pty-1".into(),
            run_id: Some("run-1".into()),
            text: "It passed.".into(),
        };
        store.keep_waiting(&waits).unwrap();
        assert!(store.has_work().unwrap(), "somebody has to type it");
        assert!(!store.fires_by_itself().unwrap());
    }
}
