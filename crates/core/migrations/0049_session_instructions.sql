-- Whether a conversation or its parent ever received standing instructions.
-- A launch with snapshot off does not replace the original snapshot.
-- A resume of an agent that keeps the system prompt a conversation began with (Claude Code
-- snapshots it) reads this to tell it the instructions were switched off, rather than leaving the
-- old ones in force. See `crate::instructions`.
ALTER TABLE sessions ADD COLUMN given_instructions INTEGER NOT NULL DEFAULT 0;
