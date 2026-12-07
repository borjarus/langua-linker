-- LanguaLinker schema v10: deck daily limit and weight (2026-12-07).
--
-- `daily_limit` caps the cards (new and review together) a deck and its subdecks give a day, on
-- top of the preset limits; NULL means no extra cap. `weight` (1–10) is the deck's share of
-- the cards in a session over its parent deck.

ALTER TABLE decks ADD COLUMN daily_limit INTEGER CHECK (daily_limit IS NULL OR daily_limit BETWEEN 1 AND 9999);
ALTER TABLE decks ADD COLUMN weight INTEGER NOT NULL DEFAULT 5 CHECK (weight BETWEEN 1 AND 10);
