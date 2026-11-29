-- An intent's origin says its kind. Every origin stored before this was a
-- feedback submission's, so each becomes {"feedback": <origin>}. A value
-- that is not JSON (edited by hand, or cut short) is left as it is, and the
-- daemon reads it as no origin: what a row holds never fails the migration,
-- which would stop every start of the daemon.
UPDATE intents SET origin_json = json_object('feedback', json(origin_json))
WHERE origin_json IS NOT NULL AND json_valid(origin_json);
