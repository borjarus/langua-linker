-- LanguaLinker schema v11: the AI generation queue screen (2026-12-10).
--
-- Queued rows run one at a time in `queue_position` order (lowest first); the learner can move a
-- row up or down. A new row goes to the end. `archived` hides a finished row from the queue
-- screen ("Clear finished") without touching its association or the cache keys it used.

ALTER TABLE llm_requests ADD COLUMN queue_position INTEGER NOT NULL DEFAULT 0;
ALTER TABLE llm_requests ADD COLUMN archived INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1));
UPDATE llm_requests SET queue_position = id;
-- Requests older than this version are history: only open ones stay on the queue screen.
UPDATE llm_requests SET archived = 1 WHERE status IN ('done', 'dismissed');
CREATE INDEX idx_llm_requests_queue ON llm_requests (status, queue_position);
