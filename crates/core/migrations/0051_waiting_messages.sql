-- What waits to be typed into an agent that is busy: a smoke test's result (Send to agent), or what
-- an agent is told about `ys workspace done`. Kept here, and not in the program that was asked, so
-- that it is still typed after the profile changes hands (docs/design/53-runs-when-closed.md).
CREATE TABLE waiting_messages (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    -- The terminal it is for, as the daemon names it. When that is gone the message goes too.
    terminal   TEXT NOT NULL,
    -- The smoke test run whose result it is. NULL for anything else.
    run_id     TEXT,
    text       TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
