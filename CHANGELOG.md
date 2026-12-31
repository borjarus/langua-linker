# Changelog

All notable changes to LanguaLinker. Versions follow `X.Y.Z` / `X.Y.Z-(alpha|beta|rc).N`; a tag `vX…` publishes the entry below as the release notes (`.github/workflows/release.yml`), and `scripts/release-check.mjs --tag` refuses a tag without its entry. Entries describe what testers and users see; engineering detail stays in the plan and the ADRs.

## [Unreleased]

## [0.6.3-beta.1] — 2026-12-31

GitHub pre-release for testers, like 0.6.2-beta.1: not for store upload. No content update; progress stays.

### Added
- The rating buttons show the exact number of days under an interval rounded to months, such as "2 months (52 days)": Hard and Good could both read "2 months" while being weeks apart.
- Rating by holding the card: press and hold a free spot of the study card and four icons (Again, Hard, Good, Easy) open above the finger; tapping one rates the card. Holding the question shows the answer first. Holding text still selects it.
- The study screen splits the cards left into new and review cards in the colors of their tags, such as "19 cards left (N:5, R:14)"; cards in learning are added (L) when there are any.

### Changed
- The Edit button of the study card moved to the line with the deck name.

### Fixed
- Grammar tips, extended associations and cards show the rest of Markdown too: strikethrough (`~~in~~`), nested, numbered and task lists, tables, code, links (as text) and `_italics_`.

## [0.6.2-beta.1] — 2026-12-14

GitHub pre-release for testers, like 0.6.1-beta.1: not for store upload. No content update; progress stays. Russian deck archives from the decks repository need this version to import.

### Added
- Extended associations from the AI provider, including the built-in Bielik model: under Associations choose **Basic**, **Extended** or **Both** before Generate. The extended version (pronunciation or key words, a story, practice sentences, grammar) is added to the favorite association and shows collapsed under it; on the phone it takes a few minutes and studying goes on meanwhile. Contract 1.15.
- Deleting several decks at once: Home → Decks → Select, tick the decks, then Delete. One confirmation names the decks (subdecks included) and cards that go.
- AI generation queue: Settings → **Generation queue** lists every requested association and extended text. Requests now run one at a time, in the order shown; you can pause and resume the queue, move a waiting request up, down or to the top, cancel it, try a failed one again, generate a finished one again and clear finished ones. Tapping a request opens the card it generates for. Contract 1.16.
- While the queue works, a pulsing sparkle at the top of the screen leads to it, and on Android an ongoing notification ("Generating associations") shows that associations are being generated in the background; tapping it opens the queue. The notification also keeps the app alive while it generates in the background. Android 13 and newer show it only with notifications allowed; the queue screen offers to allow them.

- Russian as a language to learn (decks, speech, deck archives). Contract 1.17.
- Russian as your language (Settings → Languages): explanations and generated associations in Russian.
- The app speaks German, Spanish and Russian besides Polish and English (Settings → Languages → App language), study reminders included. On first start it follows the device language when it is one of these.
- Deck archives can fix the study order: a deck marked `studyOrder: "sequential"` introduces new cards in its own order, whatever the preset says, and a deck marked `studyFirst` (such as the Russian alphabet) opens every session of its language: its cards come first, also when you study the words or sentences deck of the same language.

### Changed
- Grammar tips show their Markdown formatting (bold, italics, lists, paragraphs) on the Grammar screen and on the card, instead of the raw `**` and `-` marks.
- The study button "Undo last rating" is now a yellow **Undo** button.
- Several Generate taps no longer run side by side: each request waits for the previous one (the built-in Bielik model was slowed down by parallel requests).
- Pausing the queue or cancelling a request stops the built-in Bielik model within a few seconds, also while it is still reading a long prompt.
- The onboarding wizard ("Set up languages and decks") is hidden for now. With no decks yet, Home leads to Settings → Import and export to import deck archives; deleting everything also returns to Home.

## [0.6.1-beta.1] — 2026-12-08

GitHub pre-release for testers, like 0.6.0-beta.1: not for store upload. No content update; progress stays. Deck archives from the decks repository now name their languages and need this version to import.

### Added
- Options presets can be duplicated and deleted from the preset picker (Deck → Options preset). Decks using a deleted preset switch to the default preset; the built-in preset cannot be deleted. Contract 1.14 (`deletePreset`).
- An Edit button on the study card opens the note in the editor (it was only in the More actions menu).
- `scripts/build.ps1`: one command for the Android APK and the desktop app (see the script's help).

### Changed
- Study-free days also move reviews already scheduled: marking a day free moves its reviews to the nearest study day, and on a free day the reviews still due (overdue ones too) spread over the next study days instead of waiting as a backlog.
- Deck archives (.7z) name their languages in the MANIFEST (`nativeLanguage`, `targetLanguage`, after the file list); the import checks that every deck matches them. Archives exported from this version cannot be imported by 0.6.0-beta.1 and older.

## [0.6.0-beta.1] — 2026-12-07

GitHub pre-release for testers, like 0.5.4-beta.1: not for store upload. No content update; progress stays. The app now ships the on-device association engine in local builds too.

### Added
- Your language can be English, German or Spanish besides Polish (Settings → Languages, and the first setup). Polish can be learned as a target language. New decks and generated associations follow your language; the decks you have keep theirs. Ready-made A1 decks for English, German and Spanish speakers (German, English, Spanish and Polish, words and sentences) come as deck archives (.7z) to import on the "Import & export" screen; they have no associations yet: generate them with AI.
- A daily card limit per deck (Deck settings → "Cards a day at most"): new and review cards together, from the deck and its subdecks, on top of the preset limits.
- Parent decks with weights: a new deck can be created inside another one (for example "English A" holding "English A1" and "English A2"), and each subdeck has a weight from 1 to 10. Studying the parent deck takes cards from every subdeck in proportion to the weights. Decks nest at most 3 levels deep.
- Settings → "Note type of a new card": the type a new card starts with, or the one used last. A new card also opens in the deck of the last card you added.

### Changed
- Adding a card: the note type is folded to the chosen type (tap to change), associations and grammar tips start collapsed, and the smaller Save / Save and add next / Cancel buttons stay at the bottom of the screen, so you can save from anywhere.
- Settings no longer list Licences and attributions (still under About), the component gallery or the native diagnostics.

### Fixed
- The on-device association model (Bielik) is offered under AI settings again in builds made on the release PC: they now include the llama.cpp engine.

## [0.5.4-beta.1] — 2026-12-02

GitHub pre-release for testers, like 0.5.3-beta.1: not for store upload. No content update; progress stays.

### Added
- Deck archives (.7z): the deck import on the Transfer screen also reads an unencrypted 7-Zip archive with a MANIFEST and one or more decks (for example a word deck and its sentence deck) and imports them together, words first.
- Export a deck as a deck archive (.7z) in the same layout: notes, associations, grammar tips, word links and chapters, plus the word decks a sentence deck links to. Progress stays in the app.
- Reorder the decks on the dashboard ("Reorder", then the arrows). The order is remembered on this device; "Restore the default order" brings back the built-in one.

### Changed
- Card state chips are coloured: "New" blue, "Review" yellow.
- Every deck on the dashboard can be collapsed to its name with the arrow next to it. Decks you study start open; reference-only decks start collapsed.

## [0.5.3-beta.1] — 2026-11-22

GitHub pre-release for testers, like 0.5.2-beta.2: not for store upload. No content update; progress stays.

### Added
- Study-free days (Settings → Study-free days): weekdays that repeat every week (every Sunday, say) and single dates such as a holiday. On a free day there is no reminder and the streak does not break; new review dates avoid free days by moving 1–3 days, earlier when possible. Studying on a free day is still allowed, and the dashboard says when today is one. Reviews already scheduled keep their dates.
- Backups can be deleted from the backup list, after a confirmation.

### Changed
- Decks you study come first on the dashboard, in alphabetical order, followed by reference-only decks (also alphabetical).

## [0.5.2-beta.2] — 2026-11-20

GitHub pre-release for testers: on-device association model Bielik 1.5B (GGUF Q4_K_M) published in the catalog.

### Added
- On-device AI provider ("On this device") with `Bielik 1.5B (skojarzenia)` in the catalog: downloads over HTTPS with checksum verification from GitHub Releases, runs locally via llama.cpp without an API key or network traffic. Tested and verified on Samsung Galaxy A56 (Android 17).

## [0.5.2-beta.1] — 2026-11-20

GitHub pre-release for testers, like 0.5.1-beta.1: not for store upload. Installed decks are updated to content version 2026.11.20 (English grammar texts) on the first start; progress stays.

### Added
- The study card names the deck the card comes from, also in a session over a parent deck or all decks.
- A word of a sentence that the deck left without a link can be tapped like a linked one: the sheet links it to a word you already have or to a new word. Pronunciations in slashes (`/ʃiː ɪz/`) and the rest of a contraction whose first part is linked ("m" of "I'm") are never offered.
- Grammar tips and chapter titles of the bundled sentence decks follow the app language: with English selected they are shown in English. A tip you edit keeps your text.
- New app icon: "LL" on the app's green.
- Groundwork for an optional association model that runs on the phone (Android). It stays hidden until the first model is published; nothing is downloaded unless you choose it.

### Fixed
- Punctuation after a tappable word no longer wraps onto the next line on its own ("fine" / ", and").

## [0.5.1-beta.1] — 2026-11-19

GitHub pre-release for testers, like 0.5.0-beta.1: no link to the published privacy policy yet, not for store upload. Installed decks are updated to content version 2026.11.19 (chapters and levels) on the first start; progress stays.

### Added
- Optimize a preset's FSRS weights on your own answers, on the device: the screen compares the current and the proposed weights on answers held out from training, previews the daily workload, and applies the proposal only when you choose. Earlier weights can be restored; no card is rescheduled and your history never leaves the device.
- Grammar tab: every grammar tip of your sentence decks in one place, grouped into chapters that follow the course order, with a search over tips and sentences and a link from each tip to its card. Decks link to it too.
- Decks show their CEFR level (Spanish decks: A1–A2, the others: A1).
- Word associations have an extended version (sound split, story, quick hook, alternative route, chain, example sentences, grammar, a culture scene, related words). It sits under the short association and starts collapsed.
- A word of a sentence that is not in your decks yet can be added from the study card: the sheet offers matching words you already have, or a new word pre-filled with its base form, and links it to the sentence without leaving the session.
- Decks can be kept out of study sessions ("Reference only" in the deck settings): their cards are neither studied nor counted as due, but sentences still link to their words. Progress is kept.
- Study cards show how many associations and grammar tips a card has; after the answer, tapping the count opens that section.

### Changed
- Sentence decks study both directions: from the target language, and from Polish into the target language. An update adds the missing reverse cards; existing progress stays.
- New cards of a session come half from the front side and half from the reverse side, each from a different note.
- The studied word or sentence uses a smaller font, and the four rating buttons fit in one row on phones.
- "Rename or move…" on the deck screen is now "Edit deck…".

### Fixed
- Card details show the asked side with its formatting instead of raw `**` marks.
- The descriptions of the bundled sentence decks shown during setup.

## [0.5.0-beta.1] — 2026-11-17

GitHub pre-release for testers: this build has no link to the published privacy policy yet and is not for store upload.

### Added
- Report an AI-generated or bundled association (offensive, wrong, unclear): the app shows the message and opens your mail app addressed to the developer.
- Privacy screen explains what leaves the device (only the card text you send for an AI association, to the provider you chose) and how to keep your data elsewhere; a link to the privacy policy in store builds.
- Licences screen lists every bundled third-party component with its licence (generated report).

### Changed
- Android: targets Android 16 (API 36) as Google Play requires; content is laid out around the system bars and the keyboard (edge-to-edge).
- Android: no longer offered on Android TV.
- Links to web pages open in the system browser instead of inside the app.

### Fixed
- A build made on Windows could refuse to open a collection (or a backup) created on Android, macOS or Linux.
- Android: the status and navigation bars follow a light/dark system theme change while the app is open.

## [0.4.0-beta.1] — 2026-11-16

### Added
- Daily study reminders on Android (only when something is due, in the app language; tap opens the home screen).
- Native text to speech on Android with audio focus; Web Speech elsewhere.
- CSV import and Anki `.apkg` export.
- Gemini as an AI provider.

### Fixed
- Android build, a startup race and paging in Browse.

## [0.3.0-beta.2] — 2026-11-05

### Fixed
- Release packaging of the first beta.

## [0.3.0-beta.1] — 2026-11-05

### Added
- FSRS-6 scheduling and real study sessions connected to the screens.

## [0.2.0] — 2026-11-04

### Added
- Bundled decks, deck package import and the Anki converter.

## [0.1.0] — 2026-11-03

### Added
- First installable build: the complete GUI with demonstration data.
