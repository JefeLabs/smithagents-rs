-- The mode the person sent a message in (ask, plan or agent); NULL on every other
-- message and on one stored before this, which ran as agent.
ALTER TABLE messages ADD COLUMN mode TEXT;
