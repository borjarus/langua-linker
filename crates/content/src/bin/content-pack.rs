//! Packs and unpacks the encrypted bundled content (`content/decks/decks.7z`).
//!
//! ```text
//! cargo run -p langualinker-content --bin content-pack -- unpack                 # -> content/decks-src
//! cargo run -p langualinker-content --bin content-pack -- pack                   # <- content/decks-src
//! cargo run -p langualinker-content --bin content-pack -- unpack <archive.7z> <dir>
//! cargo run -p langualinker-content --bin content-pack -- pack <dir> <archive.7z>
//! cargo run -p langualinker-content --bin content-pack -- sets <out-dir>             # <- decks.7z
//! cargo run -p langualinker-content --bin content-pack -- sets <archive.7z|dir> <out-dir>
//! ```
//!
//! `sets` writes one unencrypted deck archive per language and level (`de_a1.7z`: MANIFEST,
//! `de_words_a1.json/.ndjson`, `de_sentences_a1.json/.ndjson`), the format the app imports on the
//! Transfer screen. Every archive is checked with the content rules before it is written; an
//! archive whose content is unchanged is left alone.
//!
//! The password comes from `LANGUA_DECKS_PASSWORD` or the repository `.env`. `content/decks-src`
//! is git-ignored: edit there, run `content-lint content/decks-src --update-manifests`, then
//! `pack`. `pack` leaves the archive untouched when its content is unchanged (every pack draws a
//! fresh IV and salt, so the bytes would differ).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use std::collections::BTreeMap;

use langualinker_content::Mode;
use langualinker_content::archive::{
    ARCHIVE_FILE, PASSWORD_VAR, find_password, pack, read_dir_files, unpack, unpack_to_dir,
};
use langualinker_content::deck_set::{self, DeckSet};
use langualinker_content::format::{CATALOG_FILE, Catalog};

const USAGE: &str = "usage: content-pack unpack [<archive.7z> <dir>] | pack [<dir> <archive.7z>] | sets [<archive.7z|dir>] <out-dir>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let default_archive = PathBuf::from("content/decks").join(ARCHIVE_FILE);
    let default_dir = PathBuf::from("content/decks-src");
    let Some(password) = find_password(&std::env::current_dir().unwrap_or_default()) else {
        eprintln!("error: no password — set {PASSWORD_VAR} or add it to .env");
        return ExitCode::FAILURE;
    };
    let result = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["unpack"] => run_unpack(&default_archive, &default_dir, &password),
        ["unpack", archive, dir] => run_unpack(Path::new(archive), Path::new(dir), &password),
        ["pack"] => run_pack(&default_dir, &default_archive, &password),
        ["pack", dir, archive] => run_pack(Path::new(dir), Path::new(archive), &password),
        ["sets", out] => run_sets(&default_archive, Path::new(out), &password),
        ["sets", from, out] => run_sets(Path::new(from), Path::new(out), &password),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_unpack(archive: &Path, dir: &Path, password: &str) -> Result<String, String> {
    unpack_to_dir(archive, dir, password).map_err(|e| format!("{}: {e}", archive.display()))?;
    Ok(format!(
        "unpacked {} -> {}",
        archive.display(),
        dir.display()
    ))
}

fn run_pack(dir: &Path, archive: &Path, password: &str) -> Result<String, String> {
    let files = read_dir_files(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if files.is_empty() {
        return Err(format!("{}: no files to pack", dir.display()));
    }
    if let Ok(existing) = std::fs::read(archive)
        && unpack(&existing, password).is_ok_and(|current| current == files)
    {
        return Ok(format!("{} unchanged", archive.display()));
    }
    let bytes = pack(&files, password).map_err(|e| e.to_string())?;
    std::fs::write(archive, bytes).map_err(|e| format!("{}: {e}", archive.display()))?;
    Ok(format!(
        "packed {} file(s) from {} -> {}",
        files.len(),
        dir.display(),
        archive.display()
    ))
}

/// Splits the bundled content into one deck archive per `<language>_<level>` group.
fn run_sets(from: &Path, out: &Path, password: &str) -> Result<String, String> {
    let files = if from.is_dir() {
        read_dir_files(from)
    } else {
        std::fs::read(from).and_then(|bytes| unpack(&bytes, password))
    }
    .map_err(|e| format!("{}: {e}", from.display()))?;
    let catalog: Catalog = files
        .get(CATALOG_FILE)
        .ok_or_else(|| format!("{}: no {CATALOG_FILE}", from.display()))
        .and_then(|bytes| {
            serde_json::from_slice(bytes).map_err(|e| format!("{CATALOG_FILE}: {e}"))
        })?;
    let mut groups: BTreeMap<String, BTreeMap<String, Vec<u8>>> = BTreeMap::new();
    for stem in &catalog.decks {
        let group = set_name(stem);
        let entry = groups.entry(group).or_default();
        let manifest = format!("{stem}.json");
        let bytes = files
            .get(&manifest)
            .ok_or_else(|| format!("{manifest} is missing"))?;
        let parsed: langualinker_content::format::DeckManifest =
            serde_json::from_slice(bytes).map_err(|e| format!("{manifest}: {e}"))?;
        let notes = files
            .get(&parsed.notes_file)
            .ok_or_else(|| format!("{} is missing", parsed.notes_file))?;
        entry.insert(manifest, bytes.clone());
        entry.insert(parsed.notes_file.clone(), notes.clone());
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut report = Vec::new();
    for (name, files) in groups {
        let target = out.join(format!("{name}.{}", deck_set::EXTENSION));
        let bytes = deck_set::pack(&files).map_err(|e| format!("{name}: {e}"))?;
        let set = DeckSet::parse(&bytes)
            .map_err(|e| format!("{name}: {e:?}"))?
            .map_err(|issues| format!("{name}: {:?}", issues.first_error()))?;
        let check = set.check(Mode::Dev);
        if let Some(issue) = check.issues.first_error() {
            return Err(format!("{name}: {issue}"));
        }
        let unchanged = std::fs::read(&target)
            .ok()
            .and_then(|existing| DeckSet::parse(&existing).ok()?.ok())
            .is_some_and(|existing| {
                existing.names() == set.names()
                    && set
                        .names()
                        .iter()
                        .all(|file| existing.file(file) == set.file(file))
            });
        if unchanged {
            report.push(format!("{} unchanged", target.display()));
            continue;
        }
        std::fs::write(&target, bytes).map_err(|e| format!("{}: {e}", target.display()))?;
        let notes: u32 = check.decks.iter().map(|deck| deck.notes).sum();
        report.push(format!(
            "wrote {} ({} decks, {notes} notes)",
            target.display(),
            set.decks.len()
        ));
    }
    Ok(report.join(
        "
",
    ))
}

/// `de_words_a1` -> `de_a1`; a stem without that shape keeps its language prefix only.
fn set_name(stem: &str) -> String {
    let mut parts = stem.splitn(3, '_');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(language), Some(_kind), Some(rest)) => format!("{language}_{rest}"),
        (Some(language), _, _) => language.to_owned(),
        _ => stem.to_owned(),
    }
}
