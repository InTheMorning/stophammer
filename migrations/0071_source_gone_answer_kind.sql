-- ADR 0110 §10.3: distinguish a gone-source timer from a refusal timer.
ALTER TABLE source_gone_answers
    ADD COLUMN kind TEXT NOT NULL DEFAULT 'gone'
    CHECK (kind IN ('gone', 'refused'));
