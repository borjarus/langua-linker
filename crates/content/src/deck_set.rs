//! Deck archives: one unencrypted 7-Zip file holding one or more decks of the content format
//! (`<stem>.json` manifest + `<stem>.ndjson` notes) and a `MANIFEST` with the directory tree:
//!
//! ```text
//! .
//! ├── MANIFEST
//! ├── de_sentences_a1.json
//! ├── de_sentences_a1.ndjson
//! ├── de_words_a1.json
//! └── de_words_a1.ndjson
//!
//! nativeLanguage: pl
//! targetLanguage: de
//! ```
//!
//! The `key: value` lines after the tree (2026-12-07) name the languages of the archive's decks;
//! they are written when all decks share them and, when present, must match every deck manifest.
//! Archives without them stay valid.
//! The app imports them on the Transfer screen and writes them when a deck is exported in the
//! `deck` format; `content-pack sets` cuts the bundled content into one archive per language.
//! Decks are imported in dependency order (word decks before the sentence decks linking to them);
//! a deck may depend only on decks of the same archive.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, BufRead, Cursor, Read};
use std::sync::Arc;

use sevenz_rust2::{ArchiveEntry, ArchiveWriter, EncoderMethod, Password};

use crate::archive::unpack_limited;
use crate::check::{DeckChecker, Issues, Mode, check_manifest};
use crate::format::DeckManifest;
use crate::reader::NoteReader;
use crate::source::{ContentSource, is_plain_file_name};

/// The tree listing inside every deck archive.
pub const MANIFEST_FILE: &str = "MANIFEST";
/// File extension of deck archives.
pub const EXTENSION: &str = "7z";
/// Largest unpacked content accepted from one archive.
pub const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;
/// Largest manifest accepted (same limit as the bundled catalog's manifests).
const MAX_MANIFEST_BYTES: usize = 64 * 1024;

const SIGNATURE: &[u8] = b"7z\xBC\xAF\x27\x1C";

/// Why bytes could not be opened as a deck archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetError {
    /// Password-protected (the bundled `decks.7z` is; deck archives never are).
    Encrypted,
    /// Damaged, truncated or larger than [`MAX_UNPACKED_BYTES`] when unpacked.
    Unreadable,
}

/// Whether `bytes` start with the 7-Zip signature.
pub fn is_archive(bytes: &[u8]) -> bool {
    bytes.starts_with(SIGNATURE)
}

/// `MANIFEST` key for the language of the translation side of every deck in the archive.
pub const NATIVE_LANGUAGE_KEY: &str = "nativeLanguage";
/// `MANIFEST` key for the language every deck in the archive teaches.
pub const TARGET_LANGUAGE_KEY: &str = "targetLanguage";

/// What a `MANIFEST` says: the files of its tree and the languages listed after it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestInfo {
    pub names: Vec<String>,
    pub native_language: Option<String>,
    pub target_language: Option<String>,
}

/// The `MANIFEST` text for these file names (sorted by byte value, like `tree` in the C locale),
/// followed by the languages when given (`(native, target)`).
pub fn manifest_text(names: &[&str], languages: Option<(&str, &str)>) -> String {
    let mut text = tree(names);
    if let Some((native, target)) = languages {
        text.push_str(&format!(
            "\n{NATIVE_LANGUAGE_KEY}: {native}\n{TARGET_LANGUAGE_KEY}: {target}\n"
        ));
    }
    text
}

/// The `MANIFEST` tree alone for these file names (sorted by byte value, like `tree` in the C
/// locale).
pub fn tree(names: &[&str]) -> String {
    let mut sorted: Vec<&str> = names.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut text = String::from(".\n");
    for (index, name) in sorted.iter().enumerate() {
        let branch = if index + 1 == sorted.len() {
            "└── "
        } else {
            "├── "
        };
        text.push_str(branch);
        text.push_str(name);
        text.push('\n');
    }
    text
}

/// File names listed by a `MANIFEST` tree; `None` when it is not a flat tree (see
/// [`parse_manifest`]).
pub fn parse_tree(text: &str) -> Option<Vec<String>> {
    parse_manifest(text).map(|info| info.names)
}

/// Reads a `MANIFEST`: `.`, the flat tree, then optional `key: value` lines. Blank lines and the
/// `N directories, M files` summary that `tree` prints are ignored. `None` when the tree is not
/// flat, a tree line follows the keys, a key repeats or a language is not a plain code; keys this
/// version does not know are skipped, so later versions can add some.
pub fn parse_manifest(text: &str) -> Option<ManifestInfo> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty());
    if lines.next()? != "." {
        return None;
    }
    let mut info = ManifestInfo::default();
    let mut keys = HashSet::new();
    for line in lines {
        if line.contains(" directories, ") || line.contains(" directory, ") {
            continue;
        }
        if let Some(name) = line
            .strip_prefix("├── ")
            .or_else(|| line.strip_prefix("└── "))
        {
            if !keys.is_empty() || !is_plain_file_name(name) {
                return None;
            }
            info.names.push(name.to_owned());
            continue;
        }
        let (key, value) = line.split_once(": ")?;
        let value = value.trim();
        if key.is_empty()
            || !key.bytes().all(|byte| byte.is_ascii_alphanumeric())
            || !keys.insert(key.to_owned())
        {
            return None;
        }
        let language = match key {
            NATIVE_LANGUAGE_KEY => &mut info.native_language,
            TARGET_LANGUAGE_KEY => &mut info.target_language,
            _ => continue,
        };
        if value.is_empty()
            || value.len() > 16
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return None;
        }
        *language = Some(value.to_owned());
    }
    Some(info)
}

/// The languages every deck manifest among `files` shares, `(native, target)`; `None` when there
/// is no readable manifest or they differ.
fn shared_languages(files: &BTreeMap<String, Vec<u8>>) -> Option<(String, String)> {
    let mut shared: Option<(String, String)> = None;
    for (name, bytes) in files {
        if !name.ends_with(".json") {
            continue;
        }
        let manifest = serde_json::from_slice::<DeckManifest>(bytes).ok()?;
        let languages = (manifest.native_language, manifest.target_language);
        match &shared {
            Some(current) if *current != languages => return None,
            Some(_) => {}
            None => shared = Some(languages),
        }
    }
    shared
}

/// Packs deck files (`<stem>.json`, `<stem>.ndjson`) into an unencrypted archive and adds the
/// `MANIFEST`, with the languages when all decks share them. LZMA2, file order by name.
pub fn pack(files: &BTreeMap<String, Vec<u8>>) -> io::Result<Vec<u8>> {
    let mut names: Vec<&str> = files.keys().map(String::as_str).collect();
    names.push(MANIFEST_FILE);
    let languages = shared_languages(files);
    let manifest = manifest_text(
        &names,
        languages
            .as_ref()
            .map(|(native, target)| (native.as_str(), target.as_str())),
    );
    let mut all: BTreeMap<&str, &[u8]> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    all.insert(MANIFEST_FILE, manifest.as_bytes());
    let mut writer = ArchiveWriter::new(Cursor::new(Vec::new())).map_err(io::Error::other)?;
    writer.set_content_methods(vec![EncoderMethod::LZMA2.into()]);
    for (name, bytes) in all {
        if !is_plain_file_name(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a plain file name: {name}"),
            ));
        }
        writer
            .push_archive_entry(ArchiveEntry::new_file(name), Some(bytes))
            .map_err(io::Error::other)?;
    }
    Ok(writer.finish()?.into_inner())
}

/// Serializes a manifest the way the content directory stores it (pretty JSON, final newline).
pub fn manifest_json(manifest: &DeckManifest) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(manifest).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

/// What one deck of the archive holds, from [`DeckSet::check`].
#[derive(Debug, Default)]
pub struct DeckStats {
    pub notes: u32,
    pub cards: u32,
    pub scheduled: u32,
    pub suspended: u32,
    pub reviews: u32,
    pub note_guids: HashSet<String>,
}

/// Result of checking every deck of an archive.
#[derive(Debug, Default)]
pub struct SetCheck {
    pub issues: Issues,
    /// Per deck, in [`DeckSet::decks`] order.
    pub decks: Vec<DeckStats>,
}

/// An opened deck archive: its files in memory and its manifests in import order.
#[derive(Debug, Clone)]
pub struct DeckSet {
    files: Arc<HashMap<String, Vec<u8>>>,
    /// Manifests in dependency order: every deck after the decks it depends on.
    pub decks: Vec<DeckManifest>,
}

impl DeckSet {
    /// Unpacks the archive and reads `MANIFEST` and the deck manifests. Archive-level problems
    /// are `Err`; layout and manifest problems come back as issues.
    pub fn parse(bytes: &[u8]) -> Result<Result<Self, Issues>, SetError> {
        let files =
            unpack_limited(bytes, Password::empty(), MAX_UNPACKED_BYTES).map_err(|error| {
                if error.to_string().contains("Password") {
                    SetError::Encrypted
                } else {
                    SetError::Unreadable
                }
            })?;
        Ok(Self::from_files(files))
    }

    /// Builds a set from unpacked files (also used by tests and `content-pack`).
    pub fn from_files(files: BTreeMap<String, Vec<u8>>) -> Result<Self, Issues> {
        let mut issues = Issues::default();
        if let Some(name) = files.keys().find(|name| !is_plain_file_name(name)) {
            issues.error(
                "set.fileName",
                name,
                None,
                "archive entries are plain file names without folders",
            );
            return Err(issues);
        }
        let Some(manifest) = files.get(MANIFEST_FILE) else {
            issues.error(
                "set.manifest",
                MANIFEST_FILE,
                None,
                "the archive has no MANIFEST",
            );
            return Err(issues);
        };
        let info = std::str::from_utf8(manifest).ok().and_then(parse_manifest);
        let listed = info
            .as_ref()
            .map(|info| info.names.iter().cloned().collect::<HashSet<_>>());
        let present: HashSet<String> = files.keys().cloned().collect();
        match listed {
            None => issues.error(
                "set.manifest",
                MANIFEST_FILE,
                None,
                "MANIFEST is not a flat directory tree",
            ),
            Some(listed) if listed != present => {
                let mut differing: Vec<&String> = listed.symmetric_difference(&present).collect();
                differing.sort();
                issues.error(
                    "set.manifest",
                    MANIFEST_FILE,
                    None,
                    format!("MANIFEST and the archive differ in {differing:?}"),
                );
            }
            Some(_) => {}
        }
        let mut decks = Vec::new();
        let mut notes_files = HashSet::new();
        for (name, bytes) in &files {
            if name == MANIFEST_FILE || name.ends_with(".ndjson") {
                continue;
            }
            if !name.ends_with(".json") {
                issues.error(
                    "set.unexpectedFile",
                    name,
                    None,
                    "a deck archive holds MANIFEST, *.json and *.ndjson only",
                );
                continue;
            }
            if bytes.len() > MAX_MANIFEST_BYTES {
                issues.error(
                    "file.tooLarge",
                    name,
                    None,
                    "manifest is larger than 64 KiB",
                );
                continue;
            }
            match serde_json::from_slice::<DeckManifest>(bytes) {
                Ok(manifest) => {
                    if !files.contains_key(&manifest.notes_file) {
                        issues.error(
                            "file.missing",
                            name,
                            None,
                            format!("notesFile {} is not in the archive", manifest.notes_file),
                        );
                    }
                    notes_files.insert(manifest.notes_file.clone());
                    if let Some(info) = &info {
                        for (key, listed, own) in [
                            (
                                NATIVE_LANGUAGE_KEY,
                                &info.native_language,
                                &manifest.native_language,
                            ),
                            (
                                TARGET_LANGUAGE_KEY,
                                &info.target_language,
                                &manifest.target_language,
                            ),
                        ] {
                            if let Some(listed) = listed.as_ref().filter(|listed| *listed != own) {
                                issues.error(
                                    "set.manifest",
                                    name,
                                    None,
                                    format!("MANIFEST says {key} {listed}, the deck has {own}"),
                                );
                            }
                        }
                    }
                    decks.push(manifest);
                }
                Err(error) => {
                    let code = if error.to_string().starts_with("unknown field") {
                        "manifest.unknownField"
                    } else {
                        "manifest.malformed"
                    };
                    issues.error(code, name, Some(error.line() as u32), error.to_string());
                }
            }
        }
        for name in files.keys().filter(|name| name.ends_with(".ndjson")) {
            if !notes_files.contains(name) {
                issues.error(
                    "set.unexpectedFile",
                    name,
                    None,
                    "no manifest names this notes file",
                );
            }
        }
        if decks.is_empty() && !issues.has_errors() {
            issues.error(
                "set.empty",
                MANIFEST_FILE,
                None,
                "the archive holds no deck",
            );
        }
        if issues.has_errors() {
            return Err(issues);
        }
        Ok(Self {
            files: Arc::new(files.into_iter().collect()),
            decks: dependency_order(decks),
        })
    }

    /// Every content rule, deck by deck in import order: manifests (dependencies must come from
    /// this archive), records, cross-deck GUIDs, links into the dependency decks, counts and
    /// checksums.
    pub fn check(&self, mode: Mode) -> SetCheck {
        let mut result = SetCheck::default();
        let mut seen = HashSet::new();
        let mut checked: Vec<(&DeckManifest, HashSet<String>)> = Vec::new();
        for deck in &self.decks {
            let file = format!("{} (manifest)", deck.notes_file);
            let earlier: Vec<&DeckManifest> =
                checked.iter().map(|(manifest, _)| *manifest).collect();
            check_manifest(deck, &file, &earlier, mode, &mut result.issues);
            let dependencies: HashSet<String> = checked
                .iter()
                .filter(|(manifest, _)| deck.depends_on.contains(&manifest.deck_guid))
                .flat_map(|(_, guids)| guids.iter().cloned())
                .collect();
            let mut stats = DeckStats {
                cards: deck.expected_cards,
                ..DeckStats::default()
            };
            match self.open(&deck.notes_file) {
                Ok(reader) => {
                    let mut checker = DeckChecker::new(deck, &mut seen, &dependencies);
                    let mut reader = NoteReader::new(reader);
                    for (line, record) in &mut reader {
                        match record {
                            Ok(record) => checker.record(line, &record, &mut result.issues),
                            Err(error) => result.issues.error(
                                error.code,
                                &deck.notes_file,
                                Some(line),
                                error.message,
                            ),
                        }
                    }
                    stats.notes = checker.notes;
                    stats.scheduled = checker.scheduled;
                    stats.suspended = checker.suspended;
                    stats.reviews = checker.reviews;
                    stats.note_guids = std::mem::take(&mut checker.note_guids);
                    checker.finish(&reader.sha256_hex(), &mut result.issues);
                }
                Err(error) => {
                    result
                        .issues
                        .error("file.missing", &deck.notes_file, None, error.to_string())
                }
            }
            checked.push((deck, stats.note_guids.clone()));
            result.decks.push(stats);
        }
        result
    }

    /// File names in the archive, sorted.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.files.keys().cloned().collect();
        names.sort_unstable();
        names
    }

    /// The raw bytes of one file.
    pub fn file(&self, name: &str) -> Option<&[u8]> {
        self.files.get(name).map(Vec::as_slice)
    }
}

impl ContentSource for DeckSet {
    fn open(&self, name: &str) -> io::Result<Box<dyn BufRead + Send + '_>> {
        if !is_plain_file_name(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a plain file name: {name}"),
            ));
        }
        self.files
            .get(name)
            .map(|bytes| Box::new(bytes.as_slice()) as Box<dyn BufRead + Send>)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, name.to_owned()))
    }
}

/// Word decks before the decks that depend on them; otherwise word decks first, then by GUID.
/// A dependency missing from the archive leaves its deck in place (the check reports it).
fn dependency_order(mut decks: Vec<DeckManifest>) -> Vec<DeckManifest> {
    use crate::format::ContentKind;
    decks.sort_by(|a, b| {
        let rank = |deck: &DeckManifest| u8::from(deck.content_kind != ContentKind::Words);
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.deck_guid.cmp(&b.deck_guid))
    });
    let mut ordered: Vec<DeckManifest> = Vec::with_capacity(decks.len());
    while !decks.is_empty() {
        let ready = decks.iter().position(|deck| {
            deck.depends_on.iter().all(|dependency| {
                ordered.iter().any(|done| &done.deck_guid == dependency)
                    || !decks.iter().any(|other| &other.deck_guid == dependency)
            })
        });
        // A cycle: take the next deck as it is; the check reports the dependency.
        ordered.push(decks.remove(ready.unwrap_or(0)));
    }
    ordered
}

/// Reads a whole file of the set as text (for tools).
pub fn read_text(set: &DeckSet, name: &str) -> io::Result<String> {
    let mut text = String::new();
    set.open(name)?.read_to_string(&mut text)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{ContentKind, License, Review, ReviewStatus, SourceKind};
    use crate::reader::sha256_hex;

    fn manifest(
        guid: &str,
        stem: &str,
        kind: ContentKind,
        notes: &[u8],
        count: u32,
    ) -> DeckManifest {
        let sentences = kind == ContentKind::Sentences;
        DeckManifest {
            schema_version: 2,
            source: SourceKind::Bundled,
            origin: None,
            deck_guid: guid.into(),
            content_version: "2026.12.01".into(),
            name: format!("Deck {guid}"),
            description: "Test".into(),
            level: "A1".into(),
            sections: Vec::new(),
            native_language: "pl".into(),
            target_language: "de".into(),
            deck_type: "Linguistic".into(),
            note_type: if sentences { "Sentence" } else { "Basic" }.into(),
            content_kind: kind,
            depends_on: if sentences {
                vec!["w".into()]
            } else {
                Vec::new()
            },
            notes_file: format!("{stem}.ndjson"),
            sha256: sha256_hex(notes),
            expected_notes: count,
            expected_cards: count,
            license: License {
                name: "Test".into(),
                attribution: None,
                url: None,
                rights_confirmed: false,
            },
            review: Review {
                status: ReviewStatus::Pending,
                reviewer: None,
                reviewed_at: None,
            },
            study_order: None,
            study_first: false,
        }
    }

    fn sample() -> BTreeMap<String, Vec<u8>> {
        let words = b"{\"guid\":\"w1\",\"front\":\"Haus\",\"back\":\"dom\",\"associations\":[{\"guid\":\"w1-a1\",\"text\":\"Hau\xc5\x9b\",\"promptVersion\":null,\"model\":null}]}\n".to_vec();
        let sentences = b"{\"guid\":\"s1\",\"front\":\"Das Haus.\",\"back\":\"Dom.\",\"wordLinks\":[{\"start\":4,\"end\":8,\"surfaceForm\":\"Haus\",\"lemma\":\"Haus\",\"wordGuid\":\"w1\"}]}\n".to_vec();
        BTreeMap::from([
            (
                "de_sentences_a1.json".to_owned(),
                manifest_json(&manifest(
                    "s",
                    "de_sentences_a1",
                    ContentKind::Sentences,
                    &sentences,
                    1,
                )),
            ),
            ("de_sentences_a1.ndjson".to_owned(), sentences),
            (
                "de_words_a1.json".to_owned(),
                manifest_json(&manifest("w", "de_words_a1", ContentKind::Words, &words, 1)),
            ),
            ("de_words_a1.ndjson".to_owned(), words),
        ])
    }

    #[test]
    fn tree_round_trips_and_matches_the_documented_layout() {
        let text = tree(&[
            "de_words_a1.ndjson",
            "MANIFEST",
            "de_sentences_a1.json",
            "de_words_a1.json",
            "de_sentences_a1.ndjson",
        ]);
        assert_eq!(
            text,
            ".\n├── MANIFEST\n├── de_sentences_a1.json\n├── de_sentences_a1.ndjson\n├── de_words_a1.json\n└── de_words_a1.ndjson\n"
        );
        assert_eq!(parse_tree(&text).unwrap().len(), 5);
        assert_eq!(
            parse_tree(".\n└── a.json\n\n0 directories, 1 file\n").unwrap(),
            ["a.json"]
        );
        assert!(parse_tree(".\n├── dir\n│   └── a.json\n").is_none());
        assert!(parse_tree("a.json\n").is_none());
    }

    #[test]
    fn manifest_languages_follow_the_tree() {
        let text = manifest_text(&["MANIFEST", "a.json"], Some(("en", "pl")));
        assert_eq!(
            text,
            ".\n├── MANIFEST\n└── a.json\n\nnativeLanguage: en\ntargetLanguage: pl\n"
        );
        let info = parse_manifest(&text).unwrap();
        assert_eq!(info.names, ["MANIFEST", "a.json"]);
        assert_eq!(info.native_language.as_deref(), Some("en"));
        assert_eq!(info.target_language.as_deref(), Some("pl"));
        // Unknown keys are skipped; repeated keys, tree lines after keys and bad values are not.
        assert!(parse_manifest(".\n└── a.json\nlevel: A1\n").is_some());
        assert!(
            parse_manifest(".\n└── a.json\nnativeLanguage: en\nnativeLanguage: de\n").is_none()
        );
        assert!(parse_manifest(".\nnativeLanguage: en\n└── a.json\n").is_none());
        assert!(parse_manifest(".\n└── a.json\nnativeLanguage: e n\n").is_none());
        assert!(parse_manifest(".\n└── a.json\nnative language: en\n").is_none());
    }

    #[test]
    fn packed_set_is_plain_ordered_and_valid() {
        let bytes = pack(&sample()).unwrap();
        assert!(is_archive(&bytes));
        // Not encrypted: file names are readable in the archive header.
        let set = DeckSet::parse(&bytes).unwrap().unwrap();
        assert_eq!(set.names()[0], MANIFEST_FILE);
        let manifest = std::str::from_utf8(set.file(MANIFEST_FILE).unwrap()).unwrap();
        assert!(manifest.ends_with("\nnativeLanguage: pl\ntargetLanguage: de\n"));
        assert_eq!(
            set.decks
                .iter()
                .map(|d| d.deck_guid.as_str())
                .collect::<Vec<_>>(),
            ["w", "s"]
        );
        let check = set.check(Mode::Dev);
        assert!(!check.issues.has_errors(), "{:?}", check.issues);
        assert_eq!(check.decks[1].notes, 1);
    }

    #[test]
    fn manifest_must_list_exactly_the_files() {
        let mut files = sample();
        files.insert(
            MANIFEST_FILE.into(),
            b".\n\xe2\x94\x94\xe2\x94\x80\xe2\x94\x80 de_words_a1.json\n".to_vec(),
        );
        let issues = DeckSet::from_files(files).unwrap_err();
        assert_eq!(issues.first_error().unwrap().code, "set.manifest");
        let mut files = sample();
        files.remove(MANIFEST_FILE);
        assert!(DeckSet::from_files(files).is_err());
    }

    #[test]
    fn manifest_languages_must_match_the_decks() {
        let mut files = sample();
        let names: Vec<String> = files.keys().cloned().collect();
        let mut names: Vec<&str> = names.iter().map(String::as_str).collect();
        names.push(MANIFEST_FILE);
        files.insert(
            MANIFEST_FILE.into(),
            manifest_text(&names, Some(("pl", "de"))).into_bytes(),
        );
        assert!(DeckSet::from_files(files.clone()).is_ok());
        files.insert(
            MANIFEST_FILE.into(),
            manifest_text(&names, Some(("en", "de"))).into_bytes(),
        );
        let issues = DeckSet::from_files(files.clone()).unwrap_err();
        assert_eq!(issues.first_error().unwrap().code, "set.manifest");
        // Without the keys the archive stays valid (archives written before 2026-12-07).
        files.insert(MANIFEST_FILE.into(), tree(&names).into_bytes());
        assert!(DeckSet::from_files(files).is_ok());
    }

    #[test]
    fn missing_dependency_is_reported() {
        let mut files = sample();
        files.remove("de_words_a1.json");
        files.remove("de_words_a1.ndjson");
        let names: Vec<&str> = files
            .keys()
            .map(String::as_str)
            .chain([MANIFEST_FILE])
            .collect();
        let text = tree(&names);
        files.insert(MANIFEST_FILE.into(), text.into_bytes());
        let set = DeckSet::from_files(files).unwrap();
        let check = set.check(Mode::Dev);
        assert!(
            check
                .issues
                .0
                .iter()
                .any(|issue| issue.code == "deck.dependency")
        );
    }

    #[test]
    fn encrypted_archives_are_refused() {
        let mut files = sample();
        files.insert(MANIFEST_FILE.into(), b".\n".to_vec());
        let encrypted = crate::archive::pack(&files, "secret").unwrap();
        assert_eq!(DeckSet::parse(&encrypted).unwrap_err(), SetError::Encrypted);
        assert_eq!(
            DeckSet::parse(b"7z\xBC\xAF\x27\x1Cbroken").unwrap_err(),
            SetError::Unreadable
        );
    }
}
