-- Remote: one sign-in per computer (docs/design/51-one-sign-in.md, slice 3). A desktop that was
-- signed in before a computer let its own account's devices in asks about each new one. It is
-- moved over once, by itself, and its person is told once:
--   0  signed in before, and not moved yet: every row there is when this runs
--   1  nothing to do or to say: every sign-in from now on
--   2  moved, and its person has not been told
-- Kept here and not with the setting itself, so that a settings file that was lost or could not be
-- read is never taken for a computer to move: without the setting, it asks.
ALTER TABLE remote_host ADD COLUMN opened INTEGER NOT NULL DEFAULT 0;
