//! Messages waiting to be typed into an agent that is busy ([`crate::smoke::deliver`]).

use rusqlite::params;

use super::{now_ms, Store, StoreResult};
use crate::smoke::deliver::Delivery;

impl Store {
    /// Keep a message until its agent is quiet.
    pub fn keep_waiting(&self, delivery: &Delivery) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO waiting_messages (terminal, run_id, text, created_at)
             VALUES (?, ?, ?, ?)",
            params![
                delivery.session_id,
                delivery.run_id,
                delivery.text,
                now_ms()
            ],
        )?;
        Ok(())
    }

    /// Every waiting message, oldest first, by its id.
    pub fn waiting_messages(&self) -> StoreResult<Vec<(i64, Delivery)>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare("SELECT id, terminal, run_id, text FROM waiting_messages ORDER BY id")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get(0)?,
                Delivery {
                    session_id: row.get(1)?,
                    run_id: row.get(2)?,
                    text: row.get(3)?,
                },
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Take one out, to be typed or let go of. False when it was taken already.
    pub fn take_waiting(&self, id: i64) -> StoreResult<bool> {
        Ok(self
            .conn()
            .execute("DELETE FROM waiting_messages WHERE id = ?", [id])?
            > 0)
    }
}
