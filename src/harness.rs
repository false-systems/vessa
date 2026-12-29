//! harness.v1 profiles: what a harness is, declared as data instead of a
//! closed table in code. Shape: false-brain `agent-tooling/contracts/harness.v1.md`;
//! rationale and discovery rules: `agent-tooling/harness-contract.md`.
//!
//! Vessa reads the `trace` facet only — which transcript formats a harness
//! writes, so a format maps to the importer that parses it, and where its
//! sessions live. The `launch`, `instructions` and `review` facets are other
//! tools' data: a profile carrying them loads here unchanged.
//!
//! Discovery merges by `name`, most specific wins, sharing the paths Toimija
//! defines (one profile feeds every tool):
//!
//! 1. **Built-in** — `src/harnesses/*.yaml`, compiled in with `include_str!`.
//! 2. **Global** — `$XDG_CONFIG_HOME/toimija/harnesses/*.yaml`.
//! 3. **Repository** — `.toimija/harnesses/*.yaml`.
//!
//! A format a profile names but vessa has no importer for stays `unknown`
//! (untraced): a parser is code, and the profile only maps a harness to the
//! formats it writes.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// The schema literal every profile declares.
pub const SCHEMA: &str = "harness.v1";

/// Where a profile came from; the merge order is Builtin < Global < Repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    Builtin,
    Global,
    Repository,
}

/// One harness.v1 profile. Facets other than `trace` are ignored here.
#[derive(Debug, Clone, Deserialize)]
pub struct HarnessProfile {
    pub schema: String,
    pub name: String,
    #[allow(dead_code)]
    pub display: Option<String>,
    pub trace: Option<TraceFacet>,
}

/// The `trace` facet: the transcript formats a harness writes, each naming
/// a vessa importer, and where its sessions live.
#[derive(Debug, Clone, Deserialize)]
pub struct TraceFacet {
    /// Transcript formats this harness writes; each names a vessa importer.
    #[serde(default)]
    pub formats: Vec<String>,
    /// Where its sessions live, when fixed: each a path, relative to `$HOME`
    /// when not absolute. Read for a harness whose format maps to the JSONL
    /// importer; opencode's store is found by its own rules, not here.
    #[serde(default)]
    pub paths: Option<Vec<String>>,
}

/// The importer vessa ships for a transcript format. A format is a parser,
/// which is code, not data: `trace.formats` names it, and a name not mapped
/// here is untraced, never invented.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Importer {
    /// opencode's SQLite store, read by [`crate::opencode`] with `sqlite3`.
    OpencodeStore,
    /// A native JSONL transcript: claude, codex or pi, read by the JSONL
    /// importer in [`crate::import`], which tells them apart by content.
    Jsonl,
    /// Mistral Vibe's unified session store: one directory per session,
    /// read by [`crate::vibe`].
    VibeJournal,
}

/// The importer for a `trace.formats` name, if vessa ships one.
pub fn importer(format: &str) -> Option<Importer> {
    match format {
        "opencode-store" => Some(Importer::OpencodeStore),
        "claude-jsonl" | "codex-jsonl" | "pi-jsonl" => Some(Importer::Jsonl),
        "vibe-journal" => Some(Importer::VibeJournal),
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct SourcedProfile {
    profile: HarnessProfile,
    #[allow(dead_code)]
    origin: Origin,
}

/// The merged profiles a command resolves harnesses against.
#[derive(Debug, Clone)]
pub struct Harnesses {
    by_name: BTreeMap<String, SourcedProfile>,
}

/// The built-in profiles, as data files compiled into the crate.
const BUILTIN: &[(&str, &str)] = &[
    ("claude", include_str!("harnesses/claude.yaml")),
    ("codex", include_str!("harnesses/codex.yaml")),
    ("gemini", include_str!("harnesses/gemini.yaml")),
    ("pi", include_str!("harnesses/pi.yaml")),
    ("opencode", include_str!("harnesses/opencode.yaml")),
    ("vibe", include_str!("harnesses/vibe.yaml")),
];

impl Harnesses {
    /// Load built-in, global and repository profiles and merge them. Each
    /// command that resolves a harness (against a profile's `trace` facet, to
    /// find its sessions) loads once through here.
    pub fn load(repo_root: Option<&Path>) -> Result<Self, String> {
        let global = global_dir();
        let repository = repo_root.map(|root| root.join(".toimija/harnesses"));
        Self::merge(global.as_deref(), repository.as_deref())
    }

    fn merge(global_dir: Option<&Path>, repository_dir: Option<&Path>) -> Result<Self, String> {
        let mut harnesses = Self {
            by_name: BTreeMap::new(),
        };
        for (name, text) in BUILTIN {
            let profile = parse_profile(text, &builtin_path(name))?;
            harnesses.insert(profile, Origin::Builtin);
        }
        if let Some(dir) = global_dir {
            harnesses.read_dir(dir, Origin::Global)?;
        }
        if let Some(dir) = repository_dir {
            harnesses.read_dir(dir, Origin::Repository)?;
        }
        Ok(harnesses)
    }

    fn read_dir(&mut self, dir: &Path, origin: Origin) -> Result<(), String> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(format!(
                    "cannot read profile directory {}: {error}",
                    dir.display()
                ))
            }
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| {
                matches!(
                    path.extension().and_then(|extension| extension.to_str()),
                    Some("yaml" | "yml")
                )
            })
            .collect();
        files.sort();
        let mut seen: BTreeMap<String, PathBuf> = BTreeMap::new();
        for file in files {
            let text = fs::read_to_string(&file)
                .map_err(|error| format!("cannot read profile {}: {error}", file.display()))?;
            let profile = parse_profile(&text, &file)?;
            if let Some(first) = seen.get(&profile.name) {
                return Err(format!(
                    "two profiles name `{}` in one directory ({} and {}); merge by name needs one",
                    profile.name,
                    first.display(),
                    file.display()
                ));
            }
            seen.insert(profile.name.clone(), file.clone());
            self.insert(profile, origin);
        }
        Ok(())
    }

    fn insert(&mut self, profile: HarnessProfile, origin: Origin) {
        self.by_name
            .insert(profile.name.clone(), SourcedProfile { profile, origin });
    }

    /// The transcript formats a harness writes, by basename. Each format
    /// names a vessa importer; a format with no importer is untraced.
    pub fn formats(&self, program: &str) -> Option<&[String]> {
        self.by_name
            .get(basename(program))
            .and_then(|sourced| sourced.profile.trace.as_ref())
            .map(|trace| trace.formats.as_slice())
    }

    /// Every harness that declares a `trace` facet, built-ins in their
    /// declared order (the order its sources were tried before) then
    /// non-builtin harnesses in name order.
    pub fn traces(&self) -> Vec<(&str, &TraceFacet)> {
        let mut traced = Vec::new();
        for (name, _) in BUILTIN {
            if let Some(facet) = self
                .by_name
                .get(*name)
                .and_then(|s| s.profile.trace.as_ref())
            {
                traced.push((*name, facet));
            }
        }
        for (name, sourced) in &self.by_name {
            if !BUILTIN.iter().any(|(builtin, _)| builtin == name) {
                if let Some(facet) = sourced.profile.trace.as_ref() {
                    traced.push((name.as_str(), facet));
                }
            }
        }
        traced
    }

    /// Whether vessa traces this program: its profile declares a trace facet
    /// naming at least one format vessa ships an importer for. A harness
    /// whose formats are all unknown is untraced, never invented.
    pub fn traced(&self, program: &str) -> bool {
        self.formats(program)
            .is_some_and(|formats| formats.iter().any(|format| importer(format).is_some()))
    }

    /// Built-in profiles only, no discovery: unit tests stay hermetic.
    #[cfg(test)]
    pub fn builtin() -> Self {
        Self::merge(None, None).expect("built-in profiles validate")
    }
}

/// The program's basename: profiles match by the name a CLI resolves by.
pub(crate) fn basename(program: &str) -> &str {
    Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program)
}

fn builtin_path(name: &str) -> PathBuf {
    PathBuf::from(format!("built-in profile {name}"))
}

/// The global profile directory, shared with Toimija:
/// `$XDG_CONFIG_HOME/toimija/harnesses`, or `~/.config/toimija/harnesses`.
fn global_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(xdg).join("toimija").join("harnesses"));
    }
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".config")
                .join("toimija")
                .join("harnesses")
        })
}

fn parse_profile(text: &str, path: &Path) -> Result<HarnessProfile, String> {
    let profile: HarnessProfile = serde_yaml::from_str(text)
        .map_err(|error| format!("{}: does not parse: {error}", path.display()))?;
    validate(&profile, path)?;
    Ok(profile)
}

fn validate(profile: &HarnessProfile, path: &Path) -> Result<(), String> {
    let invalid = |message: String| format!("{}: {message}", path.display());
    if profile.schema != SCHEMA {
        return Err(invalid(format!(
            "schema must be `{SCHEMA}`, got `{}`",
            profile.schema
        )));
    }
    validate_name(&profile.name).map_err(|why| invalid(why.to_string()))?;
    Ok(())
}

fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err("name is blank: profiles merge by name");
    }
    // Profiles travel between platforms, including Windows drive-relative paths.
    let drive = matches!(name.as_bytes(), [b'a'..=b'z' | b'A'..=b'Z', b':', ..]);
    if drive || matches!(name, "." | "..") || name.contains(['/', '\\']) {
        return Err("name must be a program basename, not a path");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_formats_name_the_importers() {
        let harnesses = Harnesses::builtin();
        assert_eq!(
            harnesses.formats("claude"),
            Some(&["claude-jsonl".to_string()][..])
        );
        assert_eq!(
            harnesses.formats("codex"),
            Some(&["codex-jsonl".to_string()][..])
        );
        assert_eq!(
            harnesses.formats("opencode"),
            Some(&["opencode-store".to_string()][..])
        );
        assert_eq!(harnesses.formats("gemini"), None);
    }

    #[test]
    fn importer_maps_a_format_to_the_parser() {
        assert_eq!(importer("opencode-store"), Some(Importer::OpencodeStore));
        assert_eq!(importer("claude-jsonl"), Some(Importer::Jsonl));
        assert_eq!(importer("codex-jsonl"), Some(Importer::Jsonl));
        assert_eq!(importer("pi-jsonl"), Some(Importer::Jsonl));
        assert_eq!(importer("vibe-journal"), Some(Importer::VibeJournal));
        assert_eq!(importer("gemini-jsonl"), None);
    }

    #[test]
    fn a_harness_without_a_shipped_format_is_untraced() {
        let harnesses = Harnesses::builtin();
        assert!(harnesses.traced("claude"));
        assert!(harnesses.traced("codex"));
        assert!(harnesses.traced("pi"));
        assert!(harnesses.traced("opencode"));
        // gemini has a profile but no trace facet: untraced.
        assert!(!harnesses.traced("gemini"));
        // vibe declares `vibe-journal`, which an importer ships: traced
        // from the declaration alone.
        assert!(harnesses.traced("vibe"));
        assert_eq!(
            harnesses.formats("vibe"),
            Some(&["vibe-journal".to_string()][..])
        );
    }

    #[test]
    fn traces_orders_builtins_first_then_named() {
        let harnesses = Harnesses::builtin();
        let names: Vec<&str> = harnesses.traces().iter().map(|(name, _)| *name).collect();
        // The former try order: claude, codex, pi, then opencode (gemini has
        // no trace facet); vibe declares its format last.
        assert_eq!(names, ["claude", "codex", "pi", "opencode", "vibe"]);
    }

    #[test]
    fn profile_names_are_program_basenames() {
        for name in [
            "bin/vibe",
            "/bin/vibe",
            "vibe/",
            ".",
            "..",
            r"bin\vibe",
            "C:vibe",
        ] {
            let text = format!("schema: harness.v1\nname: '{name}'\n");
            let error = parse_profile(&text, Path::new("agent.yaml")).unwrap_err();
            assert!(error.to_string().contains("name"), "{error}");
        }
    }

    #[test]
    fn a_profile_that_fails_validation_fails_at_load() {
        let bad = "schema: harness.v2\nname: vibe\n";
        assert!(parse_profile(bad, Path::new("bad.yaml"))
            .unwrap_err()
            .contains("schema"));
    }

    /// The golden fixture of the contract, vendored from false-brain
    /// `agent-tooling/contracts/harness.v1.fixture.json`. Vessa's reader must
    /// load it and read its `trace` facet: `vibe` declares `vibe-journal`,
    /// which an importer ships, so the declaration alone traces it.
    #[test]
    fn the_golden_fixture_loads_and_delivers() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join("harness.v1.fixture.json");
        let text = fs::read_to_string(&path).unwrap();
        // Through the production reader (serde_yaml), not a JSON-only parse.
        let profile = parse_profile(&text, &path).unwrap();
        assert_eq!(profile.name, "vibe");
        let trace = profile.trace.as_ref().unwrap();
        assert_eq!(trace.formats, ["vibe-journal".to_string()]);
        assert_eq!(trace.paths, None);
        // An importer ships for `vibe-journal`: traced from the declaration.
        assert_eq!(importer("vibe-journal"), Some(Importer::VibeJournal));
        let mut harnesses = Harnesses::builtin();
        harnesses.insert(profile, Origin::Repository);
        assert!(harnesses.traced("vibe"));
        // Positive control: the built-in claude is traced, so the assertion
        // just above is not vacuous.
        assert!(harnesses.traced("claude"));
    }
}
