-- A trigger goes with its workspace. 0023 kept a trigger whose workspace was deleted, with the
-- workspace's name and nothing to listen to; now deleting a workspace removes its triggers and
-- their history, as removing each one would. Archiving a workspace, or forgetting it with its
-- history kept, leaves its row and so its triggers. See docs/design/36-triggers.md.
--
-- BEFORE, not AFTER: `triggers.workspace_id` is ON DELETE SET NULL, so once the row is gone the
-- triggers no longer say whose they were.
CREATE TRIGGER workspace_deleted_takes_its_triggers
BEFORE DELETE ON workspaces
BEGIN
    DELETE FROM triggers WHERE workspace_id = OLD.id;
END;

-- The triggers an earlier version already left without a workspace stay: they show as
-- **no workspace**, and Edit… gives them another workspace, or they are removed by hand. An
-- upgrade removes nothing the person can still see and use.
