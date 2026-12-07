-- Each podcast:liveValue of a live item, in feed sequence (ADR 0125 section 3).
-- A stored row with a relay link gets a list with that one value.
ALTER TABLE live_events ADD COLUMN live_values TEXT NOT NULL DEFAULT '[]';
UPDATE live_events
SET live_values = json_array(json_object('uri', live_value_uri, 'protocol', live_value_protocol))
WHERE live_value_uri IS NOT NULL AND live_value_uri <> '';
