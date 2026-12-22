-- A phone is told when a device signs in to its account (docs/design/51-one-sign-in.md): the switch
-- for it, and the protocol minor each phone's app speaks, 0 when it did not say, so that an app
-- from before this notice is not sent one it cannot open.
ALTER TABLE notification_preferences ADD COLUMN new_device BOOLEAN NOT NULL DEFAULT TRUE;
ALTER TABLE push_tokens ADD COLUMN minor INTEGER NOT NULL DEFAULT 0;
