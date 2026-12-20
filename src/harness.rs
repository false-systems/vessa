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
    /// Where its sessions live, when fixed. Not read yet: the importer
    /// mapping that consults this lands with the first importer.
    #[serde(default)]
    #[allow(dead_code)]
    pub paths: Option<Vec<String>>,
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
];

impl Harnesses {
    /// Load built-in, global and repository profiles and merge them. The
    /// importer mapping (a format to the parser that reads it) lands with the
    /// first importer that consults the profiles; until then this reader
    /// declares the trace facet and the profiles stay unified with the other
    /// tools.
    #[allow(dead_code)]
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
    #[allow(dead_code)]
    pub fn formats(&self, program: &str) -> Option<&[String]> {
        self.by_name
            .get(basename(program))
            .and_then(|sourced| sourced.profile.trace.as_ref())
            .map(|trace| trace.formats.as_slice())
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
    if profile.name.trim().is_empty() {
        return Err(invalid("name is blank: profiles merge by name".to_string()));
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
    fn a_profile_that_fails_validation_fails_at_load() {
        let bad = "schema: harness.v2\nname: vibe\n";
        assert!(parse_profile(bad, Path::new("bad.yaml"))
            .unwrap_err()
            .contains("schema"));
    }
}
