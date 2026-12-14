//! Export of a deck as a deck archive (`exportDeck` format `deck`): the layout the Transfer
//! screen imports and `content-pack sets` writes — `MANIFEST`, `<stem>.json`, `<stem>.ndjson`.
//!
//! - The archive carries content only: notes, tags, associations, grammar tips, word links and
//!   chapters. Progress and history stay in the collection (the backup is the lossless copy).
//! - The exported deck takes its subdecks' notes. A sentence deck brings the word decks its links
//!   point to, so the archive imports on its own; links into the exported deck itself, into a
//!   deck of another language or to a missing word are left out and counted.
//! - Manifests declare `source: "import"` with an `origin`; deck, note, association and tip GUIDs
//!   are kept, so importing the archive again updates the same decks instead of copying them.
//! - The archive is checked with the import rules before it is written; content the importer
//!   would refuse fails the export with the rule's code.

use std::collections::{BTreeMap, HashMap, HashSet};

use langualinker_content::Mode;
use langualinker_content::deck_set::{self, DeckSet};
use langualinker_content::format::{
    AssociationRecord, ContentKind, DeckManifest, License, NoteRecord, Origin, Review,
    ReviewStatus, SCHEMA_VERSION, SectionRecord, SourceKind, StudyOrder, TipRecord, WordLinkRecord,
};
use langualinker_content::reader::sha256_hex;
use langualinker_domain::card::{Card, CardState};
use langualinker_domain::content::{ModerationStatus, WordLinkResolution};
use langualinker_domain::deck::{Deck, DeckType};
use langualinker_domain::note::{Note, NoteTypeKind};
use langualinker_domain::text::utf16_slice;
use langualinker_domain::{DeckId, NoteId, NoteTypeId, ValidationError};
use langualinker_interop::anki::{Loss, Losses};

use crate::management;
use crate::repositories::Repositories;
use crate::{AppError, AppResult};

/// A written deck archive.
#[derive(Debug, Clone, PartialEq)]
pub struct DeckArchive {
    pub bytes: Vec<u8>,
    /// Cards the archive generates on import (all decks).
    pub cards: u32,
    pub losses: Losses,
}

/// Who wrote the archive (`origin.tool`) and when (`YYYY-MM-DD`, also the content version of
/// decks that have none).
#[derive(Debug, Clone)]
pub struct ExportStamp {
    pub tool: String,
    pub date: String,
    pub file_name: String,
}

pub fn deck_type_name(deck_type: DeckType) -> &'static str {
    match deck_type {
        DeckType::Simple => "Simple",
        DeckType::TextWithAssociations => "TextWithAssociations",
        DeckType::Linguistic => "Linguistic",
    }
}

pub fn note_type_name(kind: NoteTypeKind) -> &'static str {
    match kind {
        NoteTypeKind::Basic => "Basic",
        NoteTypeKind::BasicAndReversed => "BasicAndReversed",
        NoteTypeKind::Sentence => "Sentence",
        NoteTypeKind::SentenceAndReversed => "SentenceAndReversed",
    }
}

/// File stem of a deck: `bundled-de-words-a1` → `de_words_a1`, otherwise
/// `<language>_<words|sentences>_<first 12 GUID characters>`.
fn stem(deck: &Deck, kind: ContentKind) -> String {
    if let Some(rest) = deck.guid.as_str().strip_prefix("bundled-") {
        return rest.replace('-', "_").to_lowercase();
    }
    let kind = match kind {
        ContentKind::Words => "words",
        ContentKind::Sentences => "sentences",
    };
    let short: String = deck
        .guid
        .as_str()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect::<String>()
        .to_lowercase();
    format!("{}_{kind}_{short}", deck.target_language.code())
}

/// Live notes of the decks' live, unarchived cards, with their note type kind.
fn live_notes(tx: &mut dyn Repositories, decks: &[DeckId]) -> AppResult<Vec<(Note, NoteTypeKind)>> {
    let cards: Vec<Card> = tx
        .cards_of_decks(decks)?
        .into_iter()
        .filter(|card| card.archived_at.is_none())
        .collect();
    let mut order: Vec<NoteId> = Vec::new();
    let mut seen = HashSet::new();
    let mut by_position: Vec<&Card> = cards.iter().collect();
    by_position.sort_by_key(|card| (card.position, card.id.0));
    for card in by_position {
        if seen.insert(card.note_id) {
            order.push(card.note_id);
        }
    }
    let mut kinds: HashMap<NoteTypeId, NoteTypeKind> = HashMap::new();
    let mut notes = Vec::with_capacity(order.len());
    for id in order {
        let Some(note) = tx.note(id)? else { continue };
        if note.deleted_at.is_some() {
            continue;
        }
        let kind = match kinds.get(&note.note_type_id) {
            Some(kind) => *kind,
            None => {
                let kind = tx
                    .note_type_by_id(note.note_type_id)?
                    .map_or(NoteTypeKind::Basic, |note_type| note_type.kind);
                kinds.insert(note.note_type_id, kind);
                kind
            }
        };
        notes.push((note, kind));
    }
    Ok(notes)
}

/// The most frequent kind among `notes` that fits `sentences` (ties: the earlier kind).
fn main_kind(notes: &[(Note, NoteTypeKind)], sentences: bool) -> NoteTypeKind {
    let candidates: &[NoteTypeKind] = if sentences {
        &[NoteTypeKind::SentenceAndReversed, NoteTypeKind::Sentence]
    } else {
        &[NoteTypeKind::BasicAndReversed, NoteTypeKind::Basic]
    };
    let count = |kind: NoteTypeKind| notes.iter().filter(|(_, k)| *k == kind).count();
    candidates
        .iter()
        .copied()
        .max_by(|a, b| count(*a).cmp(&count(*b)).then(std::cmp::Ordering::Greater))
        .unwrap_or(candidates[0])
}

/// The deck of a live word note's first live card, with the note's GUID.
fn first_card_deck(tx: &mut dyn Repositories, word: NoteId) -> AppResult<Option<(DeckId, String)>> {
    let Some(note) = tx.note(word)?.filter(|note| note.deleted_at.is_none()) else {
        return Ok(None);
    };
    Ok(tx
        .cards_of_note(word)?
        .into_iter()
        .filter(|card| card.archived_at.is_none())
        .min_by_key(|card| card.template_ordinal)
        .map(|card| (card.deck_id, note.guid.as_str().to_owned())))
}

struct DeckPlan {
    deck: Deck,
    content_kind: ContentKind,
    note_type: NoteTypeKind,
    notes: Vec<(Note, NoteTypeKind)>,
    depends_on: Vec<DeckId>,
}

/// Exports `deck_id` (with its subdecks' notes) and the word decks its links need.
pub fn export_deck_archive(
    tx: &mut dyn Repositories,
    deck_id: DeckId,
    stamp: &ExportStamp,
) -> AppResult<DeckArchive> {
    let all = tx.active_decks()?;
    let Some(root) = all.iter().find(|deck| deck.id == deck_id).cloned() else {
        return Err(match tx.deck(deck_id)? {
            Some(_) => AppError::Deleted { entity: "deck" },
            None => AppError::NotFound { entity: "deck" },
        });
    };
    let subtree = management::subtree(&all, deck_id);
    let notes = live_notes(tx, &subtree)?;
    let sentence_notes = notes.iter().filter(|(_, kind)| kind.is_sentence()).count();
    let sentences = sentence_notes * 2 > notes.len();
    let mut losses = Losses::default();
    let mut plans = vec![DeckPlan {
        content_kind: if sentences {
            ContentKind::Sentences
        } else {
            ContentKind::Words
        },
        note_type: main_kind(&notes, sentences),
        deck: root.clone(),
        notes,
        depends_on: Vec::new(),
    }];

    // Word links: the deck of each linked word's first live card becomes a dependency.
    let mut links: HashMap<NoteId, Vec<WordLinkRecord>> = HashMap::new();
    if sentences && root.deck_type.capabilities().word_links {
        let own: HashSet<DeckId> = subtree.iter().copied().collect();
        let mut word_deck: HashMap<NoteId, Option<(DeckId, String)>> = HashMap::new();
        let mut dependencies: Vec<DeckId> = Vec::new();
        for (note, _) in &plans[0].notes {
            let mut records = Vec::new();
            let mut stored = tx.word_links(note.id)?;
            stored.sort_by_key(|link| (link.start_index, link.end_index));
            let mut previous_end = 0;
            for link in stored {
                let usable = matches!(
                    link.resolution,
                    WordLinkResolution::Resolved | WordLinkResolution::UserOverridden
                ) && link.start_index >= previous_end
                    && utf16_slice(&note.fields.front, link.start_index, link.end_index)
                        == Some(link.surface_form.as_str());
                let target = match (usable, link.word_note_id) {
                    (true, Some(word)) => match word_deck.get(&word) {
                        Some(cached) => cached.clone(),
                        None => {
                            let found = first_card_deck(tx, word)?;
                            word_deck.insert(word, found.clone());
                            found
                        }
                    },
                    _ => None,
                };
                let Some((deck, word_guid)) = target else {
                    losses.add(Loss::WordLinks, 1);
                    continue;
                };
                let fits = !own.contains(&deck)
                    && all.iter().any(|other| {
                        other.id == deck && other.target_language == root.target_language
                    });
                if !fits {
                    losses.add(Loss::WordLinks, 1);
                    continue;
                }
                if !dependencies.contains(&deck) {
                    dependencies.push(deck);
                }
                previous_end = link.end_index;
                records.push(WordLinkRecord {
                    start: link.start_index,
                    end: link.end_index,
                    lemma: link
                        .lemma
                        .clone()
                        .filter(|lemma| !lemma.trim().is_empty())
                        .unwrap_or_else(|| link.surface_form.clone()),
                    surface_form: link.surface_form,
                    word_guid,
                });
            }
            if !records.is_empty() {
                links.insert(note.id, records);
            }
        }
        for id in &dependencies {
            let Some(deck) = all.iter().find(|deck| deck.id == *id).cloned() else {
                continue;
            };
            let notes = live_notes(tx, &[deck.id])?;
            plans.push(DeckPlan {
                content_kind: ContentKind::Words,
                note_type: main_kind(&notes, false),
                deck,
                notes,
                depends_on: Vec::new(),
            });
        }
        plans[0].depends_on = dependencies;
    }

    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut stems: HashMap<DeckId, String> = HashMap::new();
    let guids: HashMap<DeckId, String> = plans
        .iter()
        .map(|plan| (plan.deck.id, plan.deck.guid.as_str().to_owned()))
        .collect();
    let mut cards = 0u32;
    for plan in &plans {
        let mut name = stem(&plan.deck, plan.content_kind);
        while stems.values().any(|other| other == &name) {
            name.push('_');
        }
        stems.insert(plan.deck.id, name.clone());
        let capabilities = plan.deck.deck_type.capabilities();
        let mut body = Vec::new();
        let mut fronts: HashSet<(String, String)> = HashSet::new();
        let mut written = 0u32;
        for (note, kind) in &plan.notes {
            let key = (
                note.fields.front.trim().to_lowercase(),
                note.fields.back.clone(),
            );
            if !fronts.insert(key) {
                // The importer refuses exact duplicates; the first copy is kept.
                losses.add(Loss::DuplicateNotes, 1);
                continue;
            }
            if *kind != plan.note_type {
                losses.add(Loss::NoteTypes, 1);
            }
            let mut record = NoteRecord {
                guid: note.guid.as_str().to_owned(),
                front: note.fields.front.clone(),
                back: note.fields.back.clone(),
                tags: note.tags.clone(),
                associations: Vec::new(),
                grammar_tips: Vec::new(),
                word_links: links.remove(&note.id).unwrap_or_default(),
                cards: Vec::new(),
                reviews: Vec::new(),
            };
            if capabilities.associations {
                let mut associations = tx.associations(note.id)?;
                associations.sort_by_key(|association| association.sort_order);
                for association in associations {
                    if association.deleted_at.is_some()
                        || association.moderation == ModerationStatus::Blocked
                        || association.text.trim().is_empty()
                    {
                        continue;
                    }
                    let prompt_version = association.prompt_version.clone();
                    record.associations.push(AssociationRecord {
                        guid: association.guid.as_str().to_owned(),
                        text: association.text,
                        model: prompt_version.as_ref().and(association.model),
                        prompt_version,
                        extended: association.extended.filter(|text| !text.trim().is_empty()),
                    });
                }
            }
            if capabilities.grammar_tips {
                let mut tips = tx.grammar_tips(note.id)?;
                tips.sort_by_key(|tip| tip.sort_order);
                for tip in tips {
                    if tip.deleted_at.is_some() || tip.text.trim().is_empty() {
                        continue;
                    }
                    record.grammar_tips.push(TipRecord {
                        guid: tip.guid.as_str().to_owned(),
                        text: tip.text,
                        translations: tip.translations,
                    });
                }
            }
            let mut line = serde_json::to_vec(&record)
                .map_err(|error| AppError::Internal(format!("deck export: {error}")))?;
            line.push(b'\n');
            body.extend_from_slice(&line);
            written += 1;
        }
        let expected_cards = written * plan.note_type.templates().len() as u32;
        cards += expected_cards;
        let sections = tx
            .deck_sections(plan.deck.id)?
            .into_iter()
            .map(|section| SectionRecord {
                tag: section.tag,
                title: section.title,
                translations: section.title_translations,
            })
            .collect();
        let manifest = DeckManifest {
            schema_version: SCHEMA_VERSION,
            source: SourceKind::Import,
            origin: Some(Origin {
                kind: "langualinker".into(),
                file_name: stamp.file_name.clone(),
                converted_at: stamp.date.clone(),
                tool: stamp.tool.clone(),
                source_decks: vec![plan.deck.name.clone()],
            }),
            deck_guid: plan.deck.guid.as_str().to_owned(),
            content_version: plan
                .deck
                .content_version
                .clone()
                .unwrap_or_else(|| stamp.date.replace('-', ".")),
            name: plan.deck.name.clone(),
            description: plan.deck.description.clone(),
            level: plan.deck.level.clone().unwrap_or_default(),
            sections,
            native_language: plan.deck.native_language.code().to_owned(),
            target_language: plan.deck.target_language.code().to_owned(),
            deck_type: deck_type_name(plan.deck.deck_type).to_owned(),
            note_type: note_type_name(plan.note_type).to_owned(),
            content_kind: plan.content_kind,
            depends_on: plan
                .depends_on
                .iter()
                .filter_map(|id| guids.get(id).cloned())
                .collect(),
            notes_file: format!("{name}.ndjson"),
            sha256: sha256_hex(&body),
            expected_notes: written,
            expected_cards,
            study_order: plan.deck.sequential.then_some(StudyOrder::Sequential),
            study_first: plan.deck.study_first,
            license: License {
                name: "Exported from LanguaLinker".into(),
                attribution: None,
                url: None,
                rights_confirmed: false,
            },
            review: Review {
                status: ReviewStatus::Pending,
                reviewer: None,
                reviewed_at: None,
            },
        };
        files.insert(format!("{name}.json"), deck_set::manifest_json(&manifest));
        files.insert(format!("{name}.ndjson"), body);
    }
    let exported: Vec<DeckId> = subtree
        .iter()
        .copied()
        .chain(plans.iter().skip(1).map(|plan| plan.deck.id))
        .collect();
    let with_progress = tx
        .cards_of_decks(&exported)?
        .iter()
        .filter(|card| card.archived_at.is_none() && card.state != CardState::New)
        .count();
    losses.add(
        Loss::Progress,
        u32::try_from(with_progress).unwrap_or(u32::MAX),
    );

    let bytes = deck_set::pack(&files)
        .map_err(|error| AppError::Internal(format!("deck export: {error}")))?;
    // The archive must import: the same rules as `previewDeckImport`.
    let set = DeckSet::parse(&bytes)
        .map_err(|error| AppError::Internal(format!("deck export: {error:?}")))?
        .map_err(|issues| rejected(&issues))?;
    let check = set.check(Mode::Dev);
    if check.issues.has_errors() {
        return Err(rejected(&check.issues));
    }
    Ok(DeckArchive {
        bytes,
        cards,
        losses,
    })
}

fn rejected(issues: &langualinker_content::Issues) -> AppError {
    let code = issues.first_error().map_or("invalid", |issue| issue.code);
    tracing::warn!(code, "exported deck archive breaks a content rule");
    AppError::Validation(ValidationError::new("content", code))
}
