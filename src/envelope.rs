//! The CL-01 canonical form, and the SHA-256 it identities with.
//!
//! The canonical form is the one the owner chose at the 2026-12-28 contract
//! review (false-brain `agent-tooling/contracts/envelope.v1.md` §2 and §9,
//! OQ-1…OQ-5), adopted verbatim from sykli (`src/canonical.rs`) and landed
//! first in ohjaa (`src/envelope.rs`, CL-02-O):
//!
//! - the canonical bytes are **exactly serde_json's compact serialization**
//!   of the code-point-sorted value (OQ-1) — serde_json's map is a BTreeMap,
//!   so keys sort at every depth with no producer-side choice;
//! - **duplicate keys are rejected** at every depth, never last-wins, and
//!   **all floating-point numbers are rejected** (OQ-1), by the `Unique`
//!   visitor below and by a producer-side guard in [`canonical`];
//! - a document that is not valid UTF-8 is not a canonical document;
//! - the identity is **`sha256:<64 lowercase hex>`** over
//!   `domain ‖ 0x00 ‖ canonical bytes`, the domain being the schema ID string
//!   (OQ-2); the `id` field is **excluded from its own hash input**, and
//!   `previous`, `coverage` and attestation sit **inside** the hashed bytes
//!   (OQ-3);
//! - non-UTF-8 payload bytes travel as a JSON array of byte integers 0…255
//!   (OQ-5), never as a lossy string.
//!
//! The SHA-256 is implemented here, per FIPS 180-4, rather than imported:
//! vessa's CL-02-V boundary is that it stays dependency-free (the killpg
//! follow-up's `libc` was declined; direct-child kill and bounded drains
//! stand), and no SHA-256 crate is among its dependencies. The
//! implementation is pinned against the FIPS 180-4 example vectors, against
//! block-boundary inputs cross-checked with an independent tool
//! (`shasum -a 256`), and against the contract's own golden digests below,
//! so its correctness is checked against bytes it does not choose itself.
//! Existing identity domains and artifacts never change (X-1): this module
//! touches nothing `vessa-collected.v4`, `vessa-digest-cursor.v2`,
//! `vessa-digest.v2`, `vessa-team-trace.v1` or the hook's trailers hold
//! (V-8); every new envelope rides the default-off shadow gate (X-2).

use std::fmt;

use serde::de::{MapAccess, SeqAccess, Visitor};
use serde_json::Value;

fn err(e: impl fmt::Display) -> String {
    e.to_string()
}

/// The default-off shadow gate (X-2, ratified 2026-12-28): while
/// `VESSA_ENVELOPES` is not `1`, every producer emits today's artifacts
/// byte-identically and writes no envelope, and the new readers keep
/// today's version negotiations exactly (a v5 snapshot or v3 cursor is an
/// unknown schema, failed closed). With it set, the new envelopes are
/// emitted beside the existing artifacts and the previous versions read as
/// legacy, said. The default producer switch stays a separate explicit
/// decision (X-2).
pub fn shadow_gate() -> bool {
    std::env::var_os("VESSA_ENVELOPES").is_some_and(|value| value == "1")
}

// ---- SHA-256 (FIPS 180-4) ------------------------------------------------

/// The FIPS 180-4 round constants: the first 32 bits of the fractional parts
/// of the cube roots of the first 64 primes.
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// The FIPS 180-4 initial hash values: the first 32 bits of the fractional
/// parts of the square roots of the first 8 primes.
const H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// The SHA-256 of `bytes`, as 64 lowercase hex digits (FIPS 180-4 §5.3.3;
/// padding per §5.1.1: a `1` bit, then `0` bits, then the length in bits as
/// a 64-bit big-endian integer, forever filling whole 512-bit blocks).
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hash = H0;
    // The message with its padding: whole 64-byte blocks.
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    let mut padded = bytes.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    for block in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = hash;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (state, working) in hash.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *state = state.wrapping_add(working);
        }
    }
    let mut hex = String::with_capacity(64);
    for word in hash {
        hex.push_str(&format!("{word:08x}"));
    }
    hex
}

// ---- the canonical form ---------------------------------------------------

// serde_json::Value normally keeps the last duplicate key. Reject duplicates
// before deserializing any identity-bearing document, including nested maps,
// and reject every floating-point number: the visitor implements no
// `visit_f64` (mirroring sykli `src/canonical.rs` and ohjaa
// `src/envelope.rs`).
struct Unique(Value);
impl<'de> serde::Deserialize<'de> for Unique {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("JSON without duplicate keys or floating-point identities")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Unique, M::Error> {
                let mut values = serde_json::Map::new();
                while let Some((key, value)) = map.next_entry::<String, Unique>()? {
                    if values.insert(key.clone(), value.0).is_some() {
                        return Err(serde::de::Error::custom(format!("duplicate key {key:?}")));
                    }
                }
                Ok(Unique(Value::Object(values)))
            }
            fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Unique, S::Error> {
                let mut values = Vec::new();
                while let Some(value) = seq.next_element::<Unique>()? {
                    values.push(value.0);
                }
                Ok(Unique(Value::Array(values)))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Unique, E> {
                Ok(Unique(Value::String(v.into())))
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(Value::Bool(v)))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// Decode JSON, rejecting duplicate keys (nested included), floating-point
/// numbers and invalid UTF-8 — never repaired into a different valid-looking
/// document.
pub fn decode(bytes: &[u8]) -> Result<Value, String> {
    let value: Unique = serde_json::from_slice(bytes).map_err(err)?;
    Ok(value.0)
}

/// The producer-side guard of OQ-1: a canonical document carries no
/// floating-point number, at any depth.
fn reject_floats(value: &Value) -> Result<(), String> {
    match value {
        Value::Number(number) if number.is_f64() => {
            Err("a floating-point number in a canonical document".to_owned())
        }
        Value::Array(values) => {
            for value in values {
                reject_floats(value)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for value in map.values() {
                reject_floats(value)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Canonical bytes: sorted object keys at every depth, no insignificant
/// whitespace — exactly serde_json's compact serialization of the value
/// (OQ-1). Floating-point numbers are rejected (OQ-1).
pub fn canonical(value: &Value) -> Result<Vec<u8>, String> {
    reject_floats(value)?;
    serde_json::to_vec(value).map_err(err)
}

/// The value without its `id` field: the hash input (OQ-3 — a hash over bytes
/// containing itself would be circular).
pub fn without_id(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut map = map.clone();
            map.remove("id");
            Value::Object(map)
        }
        other => other.clone(),
    }
}

/// Whether `text` is an envelope id: `sha256:` and 64 lowercase hex digits.
pub fn valid_id(text: &str) -> bool {
    let Some(hex) = text.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The bare SHA-256 of `bytes` as `sha256:<64 lowercase hex>`, for content
/// identities that are not envelope ids (a source transcript's hash, a
/// repository identity hash).
pub fn content_digest(bytes: &[u8]) -> String {
    format!("sha256:{}", sha256_hex(bytes))
}

/// The domain-separated identity (OQ-2+OQ-3): `sha256:<64 lowercase hex>`
/// over `domain ‖ 0x00 ‖ canonical bytes` of the value **without** its `id`
/// field; `previous`, `coverage` and attestation sit inside the hashed bytes.
pub fn identity(domain: &str, value: &Value) -> Result<String, String> {
    let mut bytes = domain.as_bytes().to_vec();
    bytes.push(0);
    bytes.extend(canonical(&without_id(value))?);
    Ok(content_digest(&bytes))
}

/// Read a stored envelope: strict decode, the schema match, a well-formed id,
/// and the id recomputed over the canonical bytes without the id field. Any
/// failure means the envelope is corrupt — quarantined by the reader, never
/// silently promoted and never silently dropped (ARC-009/D-13, X-5).
pub fn verify(bytes: &[u8], schema: &str) -> Result<Value, String> {
    let value = decode(bytes)?;
    let object = value
        .as_object()
        .ok_or_else(|| "an envelope is a JSON object".to_owned())?;
    match object.get("schema").and_then(Value::as_str) {
        Some(found) if found == schema => {}
        Some(found) => return Err(format!("schema {found:?} is not {schema:?}")),
        None => return Err(format!("no schema field, expected {schema:?}")),
    }
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "no id field".to_owned())?;
    if !valid_id(id) {
        return Err(format!("invalid id {id:?}"));
    }
    let expected = identity(schema, &value)?;
    if id != expected {
        return Err(format!("id {id:?} does not match the envelope's contents"));
    }
    Ok(value)
}

/// Whether `text` is an RFC 3339 timestamp, and its normalized form: the
/// same instant written with a `Z` offset, so one instant always has one
/// shape inside an envelope's hashed bytes (two spellings of one instant
/// would be two identities). `None` when the text is not RFC 3339.
pub fn normalize_rfc3339(text: &str) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(text).ok()?;
    Some(
        at.with_timezone(&chrono::Utc)
            .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
    )
}

/// Now as an RFC 3339 UTC timestamp with second precision, the shape the
/// contract's golden envelopes carry (`2026-12-28T12:00:00Z`). `None` when
/// the clock is unavailable: a said gap, never a panic (CUR-008), as
/// `line::now` reads it.
#[allow(dead_code)] // consumed by the gated collect/hook wiring (X-2)
pub fn now_rfc3339() -> Option<String> {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    let at = chrono::DateTime::from_timestamp(i64::try_from(seconds).ok()?, 0)?;
    Some(at.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

// ---- the gap vocabulary (V-7) ---------------------------------------------

/// The schema of a structured gap in a new vessa structure (V-7, ratified
/// 2026-12-28): `vessa-gap.v1` code tokens replace the free-text warnings
/// the existing structures carry. The existing structures themselves never
/// change (V-8, X-1); only new envelopes and new versions carry these.
pub const GAP_SCHEMA: &str = "vessa-gap.v1";

/// The ratified gap-code tokens (V-7), each with its CL-01 gap kind
/// (envelope.v1.md §4: `unreadable`, `unsupported`, `conflicting`,
/// `unavailable`, `invalid`, `incomplete`). A token maps to its kind
/// everywhere, so a reader never guesses what a code means.
pub mod gap_code {
    /// A source transcript could not be read (kind `unreadable`).
    pub const UNREADABLE_SOURCE: &str = "unreadable_source";
    /// No record places the session in time (kind `incomplete`): coverage
    /// is partial, never an empty window.
    pub const UNPLACED_SESSION: &str = "unplaced_session";
    /// The session id is outside the versioned grammar; the identity is
    /// quarantined, never flattened into a different one (kind `invalid`).
    pub const UNSAFE_SESSION_ID: &str = "unsafe_session_id";
    /// A document names a schema version this reader does not know:
    /// fail-closed, never a silent downgrade (kind `unsupported`; X-5).
    pub const UNSUPPORTED_SCHEMA: &str = "unsupported_schema";
    /// The digest cursor exists but cannot be read (kind `unreadable`;
    /// CUR-006: unreadable, never absent).
    pub const UNREADABLE_CURSOR: &str = "unreadable_cursor";
    /// The collected snapshot exists but cannot be read (kind
    /// `unreadable`; CUR-006).
    pub const UNREADABLE_SNAPSHOT: &str = "unreadable_snapshot";
    /// A stored fact fails verification (kind `unreadable`; ARC-009/D-13:
    /// quarantined, never silently promoted or dropped).
    pub const UNREADABLE_FACT: &str = "unreadable_fact";
    /// A pointer's trailer names no fact (kind `unavailable`; V-4
    /// `unresolved`): said, never guessed.
    pub const UNRESOLVED_POINTER: &str = "unresolved_pointer";
    /// A pointer's trailer names more than one fact (kind `conflicting`;
    /// V-4 `ambiguous`): both preserved, no winner picked (ARC-005).
    pub const AMBIGUOUS_POINTER: &str = "ambiguous_pointer";
}

/// The CL-01 kind of each ratified code token. An unrecognized code is
/// refused, never mapped to a guessed kind (X-5).
pub fn gap_kind(code: &str) -> Option<&'static str> {
    use gap_code::*;
    Some(match code {
        UNREADABLE_SOURCE | UNREADABLE_CURSOR | UNREADABLE_SNAPSHOT | UNREADABLE_FACT => {
            "unreadable"
        }
        UNPLACED_SESSION => "incomplete",
        UNSAFE_SESSION_ID => "invalid",
        UNSUPPORTED_SCHEMA => "unsupported",
        UNRESOLVED_POINTER => "unavailable",
        AMBIGUOUS_POINTER => "conflicting",
        _ => return None,
    })
}

/// One structured gap of a new vessa structure: a `vessa-gap.v1` code token
/// with its CL-01 kind, a safe scope token and an optional safe subject
/// identifier — never free text and never a path (X-6). Rendering maps the
/// code to a sentence at the terminal boundary; the gap itself is data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    pub code: &'static str,
    pub kind: &'static str,
    /// What the gap affects: `session`, `commit`, `snapshot`, `cursor` or
    /// `fact-store`.
    pub scope: &'static str,
    /// A safe identifier of the affected subject (a session key, a record
    /// basename), when one names it; validated as one grammar component.
    pub subject: Option<String>,
}

/// Whether `text` is a safe subject identifier for a gap: non-empty and
/// bounded, every character visible (`render::shown`), no whitespace, never
/// changed by a scrub (no secret-looking token), and not an absolute path
/// (X-6). A session key (`claude/<id>`) is an identity, not a path, and
/// passes; `/Users/…` does not.
fn safe_subject(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= crate::session_id::MAX_COMPONENT.saturating_mul(2)
        && !text.starts_with(['/', '~'])
        && text
            .chars()
            .all(|c| crate::render::shown(c) && !c.is_whitespace())
        && !crate::scrub::would_change(text)
}

impl Gap {
    /// A gap of a ratified code; `None` when the code is not ratified or
    /// the subject is not one safe identifier (fail-closed, X-5/X-6).
    pub fn new(code: &'static str, scope: &'static str, subject: Option<&str>) -> Option<Gap> {
        let kind = gap_kind(code)?;
        if !matches!(
            scope,
            "session" | "commit" | "snapshot" | "cursor" | "fact-store"
        ) {
            return None;
        }
        let subject = match subject {
            Some(subject) if safe_subject(subject) => Some(subject.to_owned()),
            Some(_) => return None,
            None => None,
        };
        Some(Gap {
            code,
            kind,
            scope,
            subject,
        })
    }

    /// The gap as its canonical JSON value, inside an envelope's
    /// `coverage.gaps`.
    pub fn to_value(&self) -> Value {
        let mut map = serde_json::Map::new();
        map.insert("schema".to_owned(), Value::String(GAP_SCHEMA.to_owned()));
        map.insert("code".to_owned(), Value::String(self.code.to_owned()));
        map.insert("kind".to_owned(), Value::String(self.kind.to_owned()));
        map.insert("scope".to_owned(), Value::String(self.scope.to_owned()));
        if let Some(subject) = &self.subject {
            map.insert("subject".to_owned(), Value::String(subject.clone()));
        }
        Value::Object(map)
    }

    /// Read a gap back, fail-closed: an unrecognized code, kind, scope or
    /// an unsafe subject is refused, never repaired (X-5, X-6).
    pub fn from_value(value: &Value) -> Result<Gap, String> {
        let object = value
            .as_object()
            .ok_or_else(|| "a gap is a JSON object".to_owned())?;
        if object.get("schema").and_then(Value::as_str) != Some(GAP_SCHEMA) {
            return Err("a gap names no vessa-gap.v1 schema".to_owned());
        }
        let code = object
            .get("code")
            .and_then(Value::as_str)
            .ok_or_else(|| "a gap names no code".to_owned())?;
        let kind = gap_kind(code).ok_or_else(|| format!("unrecognized gap code {code:?}"))?;
        if object.get("kind").and_then(Value::as_str) != Some(kind) {
            return Err(format!("gap {code:?} carries a kind that is not {kind:?}"));
        }
        let scope = object
            .get("scope")
            .and_then(Value::as_str)
            .ok_or_else(|| "a gap names no scope".to_owned())?;
        let subject = object.get("subject").and_then(Value::as_str);
        // Leak-free: the tokens are the module's own constants, found by
        // matching the code, so the reconstructed gap borrows them.
        let code: &'static str = match code {
            gap_code::UNREADABLE_SOURCE => gap_code::UNREADABLE_SOURCE,
            gap_code::UNPLACED_SESSION => gap_code::UNPLACED_SESSION,
            gap_code::UNSAFE_SESSION_ID => gap_code::UNSAFE_SESSION_ID,
            gap_code::UNSUPPORTED_SCHEMA => gap_code::UNSUPPORTED_SCHEMA,
            gap_code::UNREADABLE_CURSOR => gap_code::UNREADABLE_CURSOR,
            gap_code::UNREADABLE_SNAPSHOT => gap_code::UNREADABLE_SNAPSHOT,
            gap_code::UNREADABLE_FACT => gap_code::UNREADABLE_FACT,
            gap_code::UNRESOLVED_POINTER => gap_code::UNRESOLVED_POINTER,
            gap_code::AMBIGUOUS_POINTER => gap_code::AMBIGUOUS_POINTER,
            _ => return Err(format!("unrecognized gap code {code:?}")),
        };
        let scope: &'static str = match scope {
            "session" => "session",
            "commit" => "commit",
            "snapshot" => "snapshot",
            "cursor" => "cursor",
            "fact-store" => "fact-store",
            other => return Err(format!("unrecognized gap scope {other:?}")),
        };
        Gap::new(code, scope, subject).ok_or_else(|| "a gap with an unsafe subject".to_owned())
    }
}

/// The coverage of a new envelope: `complete` when no gap was recorded,
/// `partial` when one was — a producer assertion, never inferred by a
/// consumer (envelope.v1.md §5).
pub fn coverage(gaps: &[Gap]) -> Value {
    let mut map = serde_json::Map::new();
    map.insert(
        "gaps".to_owned(),
        Value::Array(gaps.iter().map(Gap::to_value).collect()),
    );
    map.insert(
        "state".to_owned(),
        Value::String(
            if gaps.is_empty() {
                "complete"
            } else {
                "partial"
            }
            .to_owned(),
        ),
    );
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- SHA-256, pinned against vectors this implementation does not
    // choose itself ------------------------------------------------------

    /// FIPS 180-4 §7.3 and the block-boundary inputs cross-checked with
    /// `shasum -a 256` on 2026-12-29: the padding edge cases (55/56/63/64/65
    /// and 119/120/128 bytes) are where a hand-rolled padding rule breaks.
    #[test]
    fn sha256_matches_the_fips_and_boundary_vectors() {
        let cases: &[(&[u8], &str)] = &[
            (
                b"",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                b"abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
                "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
            ),
            (
                b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu",
                "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(&sha256_hex(input), expected, "input {input:?}");
        }
        for (len, expected) in [
            (
                55usize,
                "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318",
            ),
            (
                56,
                "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a",
            ),
            (
                63,
                "7d3e74a05d7db15bce4ad9ec0658ea98e3f06eeecf16b4c6fff2da457ddc2f34",
            ),
            (
                64,
                "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb",
            ),
            (
                65,
                "635361c48bb9eab14198e76ea8ab7f1a41685d6ad62aa9146d301d4f17eb0ae0",
            ),
            (
                119,
                "31eba51c313a5c08226adf18d4a359cfdfd8d2e816b13f4af952f7ea6584dcfb",
            ),
            (
                120,
                "2f3d335432c70b580af0e8e1b3674a7c020d683aa5f73aaaedfdc55af904c21c",
            ),
            (
                128,
                "6836cf13bac400e9105071cd6af47084dfacad4e5e302c94bfed24e013afb73e",
            ),
        ] {
            let input = vec![b'a'; len];
            assert_eq!(sha256_hex(&input), expected, "{len} bytes of 'a'");
        }
    }

    // ---- the contract's golden group, pinned verbatim from false-brain
    // `agent-tooling/contracts/envelope.v1.vectors.json` (2026-12-28): the
    // domain is the contract's own schema ID, so these vectors check this
    // implementation against the contract's bytes, not against itself.

    const GOLDEN_DOMAIN: &str = "false-protocol/envelope.v1";

    fn golden_input() -> Value {
        decode(
            br#"{"schema":"false-protocol/envelope.v1","producer":{"domain":"false-systems/sykli","instance":"review-1"},"subject":{"type":"tree","id":"cafe02da4b"},"observed_at":"2026-12-28T12:00:00Z","recorded_at":"2026-12-28T12:00:01Z","payload":{"verdict":"passed"},"coverage":{"state":"complete","gaps":[]}}"#,
        )
        .unwrap()
    }

    #[test]
    fn golden_minimal_envelope() {
        let value = golden_input();
        assert_eq!(
            String::from_utf8(canonical(&value).unwrap()).unwrap(),
            r#"{"coverage":{"gaps":[],"state":"complete"},"observed_at":"2026-12-28T12:00:00Z","payload":{"verdict":"passed"},"producer":{"domain":"false-systems/sykli","instance":"review-1"},"recorded_at":"2026-12-28T12:00:01Z","schema":"false-protocol/envelope.v1","subject":{"id":"cafe02da4b","type":"tree"}}"#
        );
        assert_eq!(
            identity(GOLDEN_DOMAIN, &value).unwrap(),
            "sha256:bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb"
        );
    }

    #[test]
    fn golden_subject_type_changes_the_id() {
        let mut value = golden_input();
        value["subject"]["type"] = Value::String("commit".to_owned());
        assert_eq!(
            identity(GOLDEN_DOMAIN, &value).unwrap(),
            "sha256:eef582e693969329f95fa97f08deb712b9c3ed56b3bcced1749014c803913f71"
        );
    }

    #[test]
    fn golden_non_utf8_payload_as_byte_array() {
        let mut value = golden_input();
        value["payload"] = decode(br#"{"data":[0,255,10]}"#).unwrap();
        assert_eq!(
            String::from_utf8(canonical(&value["payload"]).unwrap()).unwrap(),
            r#"{"data":[0,255,10]}"#
        );
        assert_eq!(
            identity(GOLDEN_DOMAIN, &value).unwrap(),
            "sha256:148b220e96aba1d9270c603a5e8f67f93713417c0f1d65a014b8aceddd89559a"
        );
    }

    #[test]
    fn golden_id_field_excluded_from_its_own_hash() {
        let mut value = golden_input();
        value["id"] = Value::String(
            "sha256:bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb".to_owned(),
        );
        assert_eq!(
            identity(GOLDEN_DOMAIN, &value).unwrap(),
            "sha256:bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb"
        );
    }

    #[test]
    fn golden_previous_field_inside_hash() {
        let mut value = golden_input();
        value["previous"] = Value::Array(vec![Value::String(
            "sha256:0000000000000000000000000000000000000000000000000000000000000000".to_owned(),
        )]);
        assert_eq!(
            identity(GOLDEN_DOMAIN, &value).unwrap(),
            "sha256:67f90b3925ce2c4f07e16860edbf8a665c373afc7b217bdf7f4d530691d0092d"
        );
    }

    #[test]
    fn golden_coverage_change_changes_the_id() {
        let mut value = golden_input();
        value["coverage"] =
            decode(br#"{"state":"partial","gaps":[{"kind":"unreadable"}]}"#).unwrap();
        assert_eq!(
            identity(GOLDEN_DOMAIN, &value).unwrap(),
            "sha256:7cbc0362eb637e789ac024ca5c59e392f60cdc241aa98bdc469dba92ed2248a3"
        );
    }

    #[test]
    fn golden_attestation_field_inside_hash() {
        let mut value = golden_input();
        value["attestation"] = decode(br#"{"kind":"person-review","by":"yair"}"#).unwrap();
        assert_eq!(
            identity(GOLDEN_DOMAIN, &value).unwrap(),
            "sha256:3659e74000398fea8736513dddb90feb466413e58e2cdf4fc5b9628cce6ab0c9"
        );
    }

    // ---- the canonicalization group -------------------------------------

    #[test]
    fn key_order_is_sorted_at_every_depth() {
        let value = decode(br#"{"b":1,"a":2,"c":{"z":0,"y":1}}"#).unwrap();
        assert_eq!(
            String::from_utf8(canonical(&value).unwrap()).unwrap(),
            r#"{"a":2,"b":1,"c":{"y":1,"z":0}}"#
        );
    }

    #[test]
    fn duplicate_keys_are_rejected() {
        assert!(decode(br#"{"a":1,"a":2}"#).is_err());
        assert!(decode(br#"{"a":{"x":1,"x":2}}"#).is_err());
        assert!(decode(br#"[{"a":1,"a":2}]"#).is_err());
    }

    #[test]
    fn floating_point_numbers_are_rejected() {
        assert!(decode(br#"{"a":1.5}"#).is_err());
        assert!(decode(br#"{"a":{"b":2.0}}"#).is_err());
        // The producer-side guard binds native values too, which JSON text
        // cannot carry NaN or Infinity as.
        let mut value = golden_input();
        value["payload"] = Value::from(1.5);
        assert!(canonical(&value).is_err());
        assert!(identity(GOLDEN_DOMAIN, &value).is_err());
    }

    #[test]
    fn a_document_must_be_valid_utf8() {
        assert!(decode(&[0xFF, 0xFE, 0x00]).is_err());
    }

    #[test]
    fn domain_separation() {
        let value = golden_input();
        let one = identity(GOLDEN_DOMAIN, &value).unwrap();
        // The same canonical bytes under another schema never collide.
        assert_ne!(identity("vessa-session-fact.v1", &value).unwrap(), one);
        // The same domain and bytes always agree.
        assert_eq!(identity(GOLDEN_DOMAIN, &value).unwrap(), one);
    }

    #[test]
    fn a_corrupt_envelope_is_refused() {
        let value = golden_input();
        let bytes = canonical(&value).unwrap();
        // Another schema fails closed (ARC-007, X-5).
        assert!(verify(&bytes, "other-schema.v1").is_err());
        // Not an object, no id, a malformed id.
        assert!(verify(br#"[1,2]"#, GOLDEN_DOMAIN).is_err());
        assert!(verify(br#"{"schema":"false-protocol/envelope.v1"}"#, GOLDEN_DOMAIN).is_err());
        let mut bad_id = value.clone();
        bad_id["id"] = Value::String("sha256:XYZ".to_owned());
        assert!(verify(&canonical(&bad_id).unwrap(), GOLDEN_DOMAIN).is_err());
        // A tampered payload no longer matches its id.
        let mut tampered = value.clone();
        tampered["id"] = Value::String(identity(GOLDEN_DOMAIN, &value).unwrap());
        tampered["payload"]["verdict"] = Value::String("failed".to_owned());
        assert!(verify(&canonical(&tampered).unwrap(), GOLDEN_DOMAIN).is_err());
        // Duplicate keys and floats are refused at read time too.
        assert!(verify(br#"{"a":1,"a":2}"#, GOLDEN_DOMAIN).is_err());
    }

    #[test]
    fn envelope_ids_are_well_formed() {
        let id = "sha256:bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb";
        assert!(valid_id(id));
        assert!(!valid_id("sha256:short"));
        assert!(!valid_id(
            "bf69914b999ddc8bc8129e7f0d19b364351c368f47b35a99b7638b68600620eb"
        ));
        assert!(!valid_id(
            "sha256:BF69914B999DDC8BC8129E7F0D19B364351C368F47B35A99B7638B68600620EB"
        ));
    }

    // ---- the gap vocabulary (V-7) ---------------------------------------

    #[test]
    fn gap_codes_carry_their_ratified_kinds() {
        use gap_code::*;
        assert_eq!(gap_kind(UNREADABLE_SOURCE), Some("unreadable"));
        assert_eq!(gap_kind(UNPLACED_SESSION), Some("incomplete"));
        assert_eq!(gap_kind(UNSAFE_SESSION_ID), Some("invalid"));
        assert_eq!(gap_kind(UNSUPPORTED_SCHEMA), Some("unsupported"));
        assert_eq!(gap_kind(UNREADABLE_CURSOR), Some("unreadable"));
        assert_eq!(gap_kind(UNREADABLE_SNAPSHOT), Some("unreadable"));
        assert_eq!(gap_kind(UNREADABLE_FACT), Some("unreadable"));
        assert_eq!(gap_kind(UNRESOLVED_POINTER), Some("unavailable"));
        assert_eq!(gap_kind(AMBIGUOUS_POINTER), Some("conflicting"));
        // An unrecognized code is refused, never guessed (X-5).
        assert_eq!(gap_kind("something_else"), None);
    }

    #[test]
    fn a_gap_round_trips_through_its_canonical_value() {
        let gap = Gap::new(gap_code::UNPLACED_SESSION, "session", Some("claude/s-1")).unwrap();
        let value = gap.to_value();
        assert_eq!(
            String::from_utf8(canonical(&value).unwrap()).unwrap(),
            r#"{"code":"unplaced_session","kind":"incomplete","schema":"vessa-gap.v1","scope":"session","subject":"claude/s-1"}"#
        );
        assert_eq!(Gap::from_value(&value).unwrap(), gap);
    }

    #[test]
    fn a_gap_refuses_what_is_not_ratified_or_not_safe() {
        use gap_code::*;
        // An unrecognized code, kind or scope fails closed (X-5).
        assert!(Gap::new("not_a_code", "session", None).is_none());
        assert!(Gap::new(UNREADABLE_SOURCE, "everywhere", None).is_none());
        // A subject that is not one safe component is refused (X-6): no
        // paths, no free text in a gap.
        assert!(Gap::new(UNREADABLE_SOURCE, "session", Some("/Users/yair/x")).is_none());
        assert!(Gap::new(UNREADABLE_SOURCE, "session", Some("two words")).is_none());
        let mut forged = Gap::new(UNREADABLE_SOURCE, "session", None)
            .unwrap()
            .to_value();
        forged["kind"] = Value::String("conflicting".to_owned());
        assert!(Gap::from_value(&forged).is_err());
        let mut unknown = Gap::new(UNREADABLE_SOURCE, "session", None)
            .unwrap()
            .to_value();
        unknown["code"] = Value::String("invented".to_owned());
        assert!(Gap::from_value(&unknown).is_err());
    }

    #[test]
    fn coverage_is_complete_only_over_no_gaps() {
        assert_eq!(
            String::from_utf8(canonical(&coverage(&[])).unwrap()).unwrap(),
            r#"{"gaps":[],"state":"complete"}"#
        );
        let gaps = vec![Gap::new(gap_code::UNREADABLE_SOURCE, "session", None).unwrap()];
        let value = coverage(&gaps);
        assert_eq!(value["state"], Value::String("partial".to_owned()));
        assert_eq!(value["gaps"].as_array().unwrap().len(), 1);
    }
}
