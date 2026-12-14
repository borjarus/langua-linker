-- LanguaLinker schema v12: deck study order (2026-12-14).
--
-- `sequential = 1` introduces the deck's new cards in their own order (content
-- `studyOrder: "sequential"`), whatever the preset's new-card order says. `study_first = 1` puts
-- the deck's cards at the start of every session, also of a session over another deck of the
-- same language pair (content `studyFirst`, e.g. an alphabet before words and sentences).

ALTER TABLE decks ADD COLUMN sequential INTEGER NOT NULL DEFAULT 0 CHECK (sequential IN (0, 1));
ALTER TABLE decks ADD COLUMN study_first INTEGER NOT NULL DEFAULT 0 CHECK (study_first IN (0, 1));
