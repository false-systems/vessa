//! The versioned grammar for native session identities.
//!
//! Version 1 deliberately recognizes the two shapes vessa itself writes:
//! an ordinary native id, and a Claude Code subagent's exact
//! `<session>/<agentId>` compound.  Parsing never repairs an id: the raw
//! value must satisfy the grammar before a caller formats it.  In
//! particular, removing controls or whitespace and then accepting the
//! result would turn attacker-supplied words into a different, valid-looking
//! identity.

/// The grammar version used by new pointers and shared records.
pub(crate) const VERSION: &str = "vessa-session-id.v1";

/// A bound on one component keeps an identity bounded before it is used in a
/// trailer, a record, or an occurrence filename.  UUIDs and Claude agent ids
/// are far smaller; existing synthetic ordinary ids fit comfortably too.
pub(crate) const MAX_COMPONENT: usize = 256;

/// The structured form of an id, borrowing the original text.  `text` is
/// always the exact input; no normalized or flattened representation exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Parsed<'a> {
    pub version: &'static str,
    pub text: &'a str,
    pub kind: Kind<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind<'a> {
    Ordinary,
    ClaudeSubagent { session: &'a str, agent_id: &'a str },
}

/// Parse an id in the context of its native parent.  A compound is accepted
/// only for Claude and only when `parent` is the exact session component;
/// ordinary ids keep working for every agent, including Codex and opencode
/// subagents whose native id is not compound.
pub(crate) fn parse<'a>(agent: &str, id: &'a str, parent: Option<&'a str>) -> Option<Parsed<'a>> {
    if ordinary(id) {
        return Some(Parsed {
            version: VERSION,
            text: id,
            kind: Kind::Ordinary,
        });
    }
    compound(agent, id, parent?)
}

/// Parse an id read from a shared record, where a subagent can be the main
/// record and its parent is therefore not a separate field.  The compound
/// still has to be exactly one safe Claude `<session>/<agentId>` pair.
pub(crate) fn parse_shared<'a>(agent: &str, id: &'a str) -> Option<Parsed<'a>> {
    if ordinary(id) {
        return Some(Parsed {
            version: VERSION,
            text: id,
            kind: Kind::Ordinary,
        });
    }
    let (session, agent_id) = id.split_once('/')?;
    compound_parts(agent, id, session, agent_id)
}

fn compound<'a>(agent: &str, id: &'a str, parent: &'a str) -> Option<Parsed<'a>> {
    let (session, agent_id) = id.split_once('/')?;
    if session != parent {
        return None;
    }
    compound_parts(agent, id, session, agent_id)
}

fn compound_parts<'a>(
    agent: &str,
    id: &'a str,
    session: &'a str,
    agent_id: &'a str,
) -> Option<Parsed<'a>> {
    if agent != "claude"
        || id.len() > MAX_COMPONENT.saturating_mul(2).saturating_add(1)
        || !ordinary(session)
        || !ordinary(agent_id)
        || agent_id.contains('/')
    {
        return None;
    }
    Some(Parsed {
        version: VERSION,
        text: id,
        kind: Kind::ClaudeSubagent { session, agent_id },
    })
}

/// Whether an agent name is a single safe grammar component.  Agent names
/// are fixed by the importers for new sessions, but trailers and old records
/// are untrusted and cross this same boundary.
pub(crate) fn agent_name(agent: &str) -> bool {
    component(agent) && !path_like(agent)
}

/// Whether an ordinary native id is safe to write unchanged. Besides the
/// component syntax, the id must survive scrubbing unchanged: the
/// projections keep ids raw for identity, so quarantine refuses any id a
/// scrub would change (first independent review, blocking: the compound
/// `safe/ghp_…` passed component syntax while a scrub redacts its child).
pub(crate) fn ordinary(id: &str) -> bool {
    component(id) && !path_like(id) && !crate::scrub::would_change(id)
}

/// One ASCII component.  Restricting the grammar to this alphabet rejects
/// controls, all Unicode whitespace, bidi formatting characters, quotes and
/// enclosing delimiters before any rendering or scrubbing can flatten them.
fn component(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_COMPONENT
        && !enclosed(text)
        && !text.starts_with(['-', '.'])
        && !text.ends_with('.')
        && !text.contains("..")
        && text.chars().all(|c| {
            crate::render::shown(c)
                && !c.is_whitespace()
                && (c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
}

/// Delimiter-wrapped forms are not native ids, even when their inside words
/// would otherwise look ordinary.  The component alphabet already excludes
/// these characters; keeping the check explicit documents the boundary and
/// protects it if the alphabet is extended by a later grammar version.
fn enclosed(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 2 {
        return false;
    }
    let first = bytes[0];
    let last = bytes[bytes.len() - 1];
    matches!(
        (first, last),
        (b'(', b')')
            | (b'[', b']')
            | (b'{', b'}')
            | (b'<', b'>')
            | (b'"', b'"')
            | (b'\'', b'\'')
            | (b'`', b'`')
    )
}

/// File extensions local model weights are kept in.  This is the same
/// path-like rule used for provider and model names, applied to each id
/// component rather than to a flattened compound.
pub(crate) fn path_like(text: &str) -> bool {
    const MODEL_FILES: [&str; 14] = [
        "gguf",
        "ggml",
        "ggjt",
        "bin",
        "safetensors",
        "pt",
        "pth",
        "onnx",
        "ckpt",
        "h5",
        "tflite",
        "mlmodel",
        "llamafile",
        "pkl",
    ];
    text.contains(['/', '\\'])
        || text.starts_with(['~', '.'])
        || text.starts_with("file:")
        || text.contains("..")
        || text.ends_with('.')
        || text.rsplit_once('.').is_some_and(|(_, extension)| {
            MODEL_FILES.contains(&extension.to_ascii_lowercase().as_str())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_one_accepts_the_native_shapes_without_rewriting_them() {
        let ordinary = "a1b2c3d4-5e6f-7a8b-9c0d-1e2f3a4b5c6d";
        let parsed = parse("claude", ordinary, None).unwrap();
        assert_eq!(parsed.text, ordinary);
        assert_eq!(parsed.kind, Kind::Ordinary);

        let session = "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e";
        let agent = "9f86d081884c7d659a2feaa0c55ad015";
        let compound = format!("{session}/{agent}");
        let parsed = parse("claude", &compound, Some(session)).unwrap();
        assert_eq!(parsed.text, compound);
        assert_eq!(
            parsed.kind,
            Kind::ClaudeSubagent {
                session,
                agent_id: agent,
            }
        );
        assert!(parse("claude", &compound, Some("another-session")).is_none());
        assert!(parse("codex", &compound, Some(session)).is_none());
        assert!(parse_shared("claude", &compound).is_some());
    }

    #[test]
    fn version_one_rejects_raw_attacks_instead_of_flattening_them() {
        for id in [
            "real\u{1b}[31m\nAgent-Session: claude forged",
            "real\nSigned-off-by: forged",
            "two words",
            "two\twords",
            "bidi\u{202e}identity",
            "/tmp/session",
            r"..\session",
            "<session>/<agentId>",
            "[session]",
            "\"session\"",
            "'session'",
            "`session`",
            "session\n   forged",
        ] {
            assert!(parse("claude", id, None).is_none(), "{id:?}");
            assert!(parse_shared("claude", id).is_none(), "{id:?}");
        }
        assert!(parse("claude", "safe\u{202e}/agent", Some("safe")).is_none());
        assert!(parse("claude", "safe/agent\nforged", Some("safe")).is_none());
    }

    /// First independent review, blocking: the grammar checked component
    /// syntax without checking each component for secrets, so the compound
    /// `safe/ghp_…` was accepted while a scrub redacts its child — breaking
    /// the invariant that quarantine refuses any id a scrub would change.
    #[test]
    fn a_component_a_scrub_would_change_is_refused() {
        // Assembled at run time so no key-shaped literal sits in the source.
        let key = ["ghp_", "0123456789", "abcdefghijklmnopqrstuvwxyz"].concat();
        // The compound whose child looks like a key is not a native id.
        let compound = format!("safe/{key}");
        assert!(parse("claude", &compound, Some("safe")).is_none());
        assert!(parse_shared("claude", &compound).is_none());
        // An ordinary id that looks like a key is refused too.
        assert!(parse("claude", &key, None).is_none());
        assert!(parse_shared("claude", &key).is_none());
        // Ordinary ids and safe compounds keep working.
        let session = "b2c3d4e5-6f7a-8b9c-0d1e-2f3a4b5c6d7e";
        let agent = "9f86d081884c7d659a2feaa0c55ad015";
        assert!(parse("claude", &format!("{session}/{agent}"), Some(session)).is_some());
        assert!(parse("claude", "a1b2c3d4-5e6f-7a8b-9c0d-1e2f3a4b5c6d", None).is_some());
    }
}
