-- The original answer/state check was unnamed in migration 002.
ALTER TABLE host_turns DROP CONSTRAINT host_turns_check2;
ALTER TABLE host_turns ADD CONSTRAINT host_turns_answer_state CHECK (
    (state <> 'answered' OR answer IS NOT NULL)
    AND (answer IS NULL OR state IN ('answered','released'))
);
