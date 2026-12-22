//! Local Leon store. Keep only complete event files in the shared budget;
//! never follow a link, replace another writer's file or prune unrelated data.
use super::protocol::{Occurrence, BUDGET};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub(crate) fn directory(common: &Path, create: bool) -> io::Result<PathBuf> {
    if !fs::symlink_metadata(common)?.is_dir() {
        return Err(io::Error::other("expected a real Git directory"));
    }
    let mut path = common.to_owned();
    for component in ["false", "occurrences"] {
        path.push(component);
        if create {
            match fs::create_dir(&path) {
                Ok(()) => continue,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        if !fs::symlink_metadata(&path)?.is_dir() {
            return Err(io::Error::other("expected a real occurrence directory"));
        }
    }
    Ok(path)
}

/// Read only complete, named event files. Retain the usable records on a
/// partial read; the hook must not infer uniqueness from an incomplete set.
pub(super) fn read(common: &Path) -> (Vec<Occurrence>, bool) {
    let dir = match directory(common, false) {
        Ok(dir) => dir,
        Err(e) => return (Vec::new(), e.kind() != io::ErrorKind::NotFound),
    };
    read_records(&dir, Occurrence::valid)
}

// Ohjaa's machine-wide history is never admitted to a clone or pruned by us.
pub(super) fn knowledge(home: &Path) -> (Vec<Occurrence>, bool) {
    let dir = home.join("occurrences");
    for path in [home, &dir] {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (vec![], false),
            _ => return (vec![], true),
        }
    }
    read_records(&dir, |e| e.source == "ohjaa" && e.valid_envelope())
}

fn read_records(dir: &Path, valid: fn(&Occurrence) -> bool) -> (Vec<Occurrence>, bool) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (Vec::new(), true);
    };
    let mut records = Vec::new();
    let mut partial = false;
    for entry in entries {
        let Ok(entry) = entry else {
            partial = true;
            continue;
        };
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        if records.len() >= BUDGET {
            partial = true;
            break;
        }
        let record = (|| {
            if !entry.file_type().ok()?.is_file() || entry.metadata().ok()?.len() > 65536 {
                return None;
            }
            let event: Occurrence = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
            (valid(&event) && path.file_stem()?.to_str()? == event.id).then_some(event)
        })();
        match record {
            Some(event) => records.push(event),
            None => partial = true,
        }
    }
    (records, partial)
}

pub(crate) fn save(common: &Path, event: &Occurrence) -> Result<(), String> {
    if !super::sdlc::writer(&event.source, &event.occurrence_type) {
        return Err("unrecognized local event producer or type".into());
    }
    publish(common, event).map_err(|error| error.to_string())
}

fn publish(common: &Path, event: &Occurrence) -> io::Result<()> {
    if !event.valid() || event.id.contains(['/', '\\', ':']) {
        return Err(io::Error::other("invalid event id"));
    }
    let dir = directory(common, true)?;
    let path = dir.join(format!("{}.json", event.id));
    let bytes = serde_json::to_vec(event)?;
    let now = std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_nanos();
    let temp = dir.join(format!(".event-{}-{now}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&temp)?;
    let result = file.write_all(&bytes).and_then(|()| {
        drop(file);
        fs::hard_link(&temp, &path)
    });
    fs::remove_file(temp)?;
    result?;
    prune(&dir)
}

fn prune(dir: &Path) -> io::Result<()> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "json") && entry.file_type()?.is_file() {
            match entry.metadata() {
                Ok(meta) => files.push((meta.modified()?, path)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            }
        }
    }
    if files.len() <= BUDGET {
        return Ok(());
    }
    files.sort_unstable();
    let mut kept = 0;
    for (_, path) in files.into_iter().rev() {
        // A concurrent producer may already have evicted this record.
        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        // Retention needs the envelope, never a copy of the payload.
        let Ok(event) = serde_json::from_reader::<_, Occurrence<serde::de::IgnoredAny>>(
            io::BufReader::new(file),
        ) else {
            continue;
        };
        if !event.valid() || path.file_stem().and_then(|s| s.to_str()) != Some(event.id.as_str()) {
            continue;
        }
        kept += 1;
        if kept > BUDGET {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}
