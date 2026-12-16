//! Minimal zero-deps JSON value + parser + serializer for the skill-graph
//! accumulator. Replaces serde_json / serde-derive for the fixed accumulator
//! schema and the small priority / alert objects.
//!
//! `JsonValue::Obj` is backed by an insertion-ordered `Vec`, so serializing a
//! struct produces fields in declaration order (byte-compatible with serde's
//! `to_string_pretty` output for the same schema).

use crate::{Accumulator, EdgeBucket, PendingEdge, ResolvedLogEntry, SkillGraphError};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<JsonValue>),
    /// Ordered object so key order round-trips deterministically.
    Obj(Vec<(String, JsonValue)>),
}

impl JsonValue {
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Obj(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Pretty-printed JSON with 2-space indent (serde_json::to_string_pretty).
    pub fn pretty(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0, true);
        out
    }

    /// Compact JSON (serde_json::to_string).
    pub fn compact(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0, false);
        out
    }

    fn write(&self, out: &mut String, depth: usize, pretty: bool) {
        match self {
            JsonValue::Null => out.push_str("null"),
            JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JsonValue::Num(n) => push_num(out, *n),
            JsonValue::Str(s) => write_escaped(out, s),
            JsonValue::Arr(a) => {
                if a.is_empty() {
                    out.push_str("[]");
                } else if pretty {
                    out.push_str("[\n");
                    let n = a.len();
                    for (i, v) in a.iter().enumerate() {
                        indent(out, depth + 1);
                        v.write(out, depth + 1, true);
                        if i + 1 < n {
                            out.push(',');
                        }
                        out.push('\n');
                    }
                    indent(out, depth);
                    out.push(']');
                } else {
                    out.push('[');
                    for (i, v) in a.iter().enumerate() {
                        if i > 0 {
                            out.push(',');
                        }
                        v.write(out, depth, false);
                    }
                    out.push(']');
                }
            }
            JsonValue::Obj(m) => {
                if m.is_empty() {
                    out.push_str("{}");
                } else if pretty {
                    out.push_str("{\n");
                    let n = m.len();
                    for (i, (k, v)) in m.iter().enumerate() {
                        indent(out, depth + 1);
                        write_escaped(out, k);
                        out.push_str(": ");
                        v.write(out, depth + 1, true);
                        if i + 1 < n {
                            out.push(',');
                        }
                        out.push('\n');
                    }
                    indent(out, depth);
                    out.push('}');
                } else {
                    out.push('{');
                    for (i, (k, v)) in m.iter().enumerate() {
                        if i > 0 {
                            out.push(',');
                        }
                        write_escaped(out, k);
                        out.push(':');
                        v.write(out, depth, false);
                    }
                    out.push('}');
                }
            }
        }
    }
}

fn indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn push_num(out: &mut String, v: f64) {
    if v.fract() == 0.0 && v.abs() < 9.2e18 {
        // Integers write without a decimal point, like serde_json.
        out.push_str(&format!("{}", v as i64));
    } else {
        out.push_str(&format!("{v}"));
    }
}

fn write_escaped(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

// ===== Parser =====

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

/// Parse any JSON text into a `JsonValue`.
pub fn parse_json(text: &str) -> Result<JsonValue, String> {
    let mut p = Parser {
        s: text.as_bytes(),
        i: 0,
    };
    p.skip_ws();
    let v = p.value()?;
    p.skip_ws();
    if p.i != p.s.len() {
        return Err(format!("trailing data at byte {}", p.i));
    }
    Ok(v)
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b == b' ' || b == b'\n' || b == b'\r' || b == b'\t' {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn expect(&mut self, b: u8) -> Result<(), String> {
        if self.peek() == Some(b) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at {}", b as char, self.i))
        }
    }

    fn value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        match self.peek() {
            None => Err("unexpected end of input".to_string()),
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => Ok(JsonValue::Str(self.string()?)),
            Some(b't') => {
                self.literal("true")?;
                Ok(JsonValue::Bool(true))
            }
            Some(b'f') => {
                self.literal("false")?;
                Ok(JsonValue::Bool(false))
            }
            Some(b'n') => {
                self.literal("null")?;
                Ok(JsonValue::Null)
            }
            Some(_) => self.number(),
        }
    }

    fn literal(&mut self, lit: &str) -> Result<(), String> {
        for &c in lit.as_bytes() {
            if self.peek() != Some(c) {
                return Err(format!("invalid literal, expected {lit}"));
            }
            self.i += 1;
        }
        Ok(())
    }

    fn object(&mut self) -> Result<JsonValue, String> {
        self.expect(b'{')?;
        self.skip_ws();
        let mut m = Vec::new();
        if self.peek() == Some(b'}') {
            self.i += 1;
            return Ok(JsonValue::Obj(m));
        }
        loop {
            self.skip_ws();
            let key = self.string()?;
            self.skip_ws();
            self.expect(b':')?;
            self.skip_ws();
            let val = self.value()?;
            m.push((key, val));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    break;
                }
                _ => return Err(format!("expected ',' or '}}' at byte {}", self.i)),
            }
        }
        Ok(JsonValue::Obj(m))
    }

    fn array(&mut self) -> Result<JsonValue, String> {
        self.expect(b'[')?;
        self.skip_ws();
        let mut a = Vec::new();
        if self.peek() == Some(b']') {
            self.i += 1;
            return Ok(JsonValue::Arr(a));
        }
        loop {
            self.skip_ws();
            a.push(self.value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    break;
                }
                _ => return Err(format!("expected ',' or ']' at byte {}", self.i)),
            }
        }
        Ok(JsonValue::Arr(a))
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            match self.peek() {
                None => return Err("unterminated string".to_string()),
                Some(b'"') => {
                    self.i += 1;
                    break;
                }
                Some(b'\\') => {
                    self.i += 1;
                    match self.peek() {
                        None => return Err("unterminated escape".to_string()),
                        Some(b'"') => {
                            out.push('"');
                            self.i += 1;
                        }
                        Some(b'\\') => {
                            out.push('\\');
                            self.i += 1;
                        }
                        Some(b'/') => {
                            out.push('/');
                            self.i += 1;
                        }
                        Some(b'b') => {
                            out.push('\u{8}');
                            self.i += 1;
                        }
                        Some(b'f') => {
                            out.push('\u{c}');
                            self.i += 1;
                        }
                        Some(b'n') => {
                            out.push('\n');
                            self.i += 1;
                        }
                        Some(b'r') => {
                            out.push('\r');
                            self.i += 1;
                        }
                        Some(b't') => {
                            out.push('\t');
                            self.i += 1;
                        }
                        Some(b'u') => {
                            self.i += 1;
                            out.push(self.unicode_escape()?);
                        }
                        Some(_) => return Err("invalid escape sequence".to_string()),
                    }
                }
                Some(b) if b < 0x20 => return Err("unescaped control character".to_string()),
                Some(_) => {
                    // Copy a run of literal bytes. Safe: '"' and '\\' are ASCII
                    // and never occur inside a multibyte UTF-8 sequence, so the
                    // slice stays char-aligned.
                    let start = self.i;
                    while self.i < self.s.len() {
                        let c = self.s[self.i];
                        if c == b'"' || c == b'\\' || c < 0x20 {
                            break;
                        }
                        self.i += 1;
                    }
                    let decoded = std::str::from_utf8(&self.s[start..self.i])
                        .map_err(|_| "invalid UTF-8 in string".to_string())?;
                    out.push_str(decoded);
                }
            }
        }
        Ok(out)
    }

    fn unicode_escape(&mut self) -> Result<char, String> {
        let mut cp: u32 = 0;
        for _ in 0..4 {
            match self.peek() {
                Some(b) if b.is_ascii_hexdigit() => {
                    cp = cp * 16 + (b as char).to_digit(16).unwrap();
                    self.i += 1;
                }
                _ => return Err("invalid \\u escape".to_string()),
            }
        }
        char::from_u32(cp).ok_or_else(|| "invalid unicode code point".to_string())
    }

    fn number(&mut self) -> Result<JsonValue, String> {
        let start = self.i;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() || b == b'-' || b == b'+' || b == b'.' || b == b'e' || b == b'E' {
                self.i += 1;
            } else {
                break;
            }
        }
        if self.i == start {
            return Err(format!("invalid value at byte {start}"));
        }
        let tok = std::str::from_utf8(&self.s[start..self.i])
            .map_err(|_| "invalid number bytes".to_string())?;
        let v: f64 = tok.parse().map_err(|_| format!("invalid number {tok}"))?;
        Ok(JsonValue::Num(v))
    }
}

// ===== Accumulator conversion =====

fn member<'a>(m: &'a [(String, JsonValue)], k: &str) -> Option<&'a JsonValue> {
    m.iter().find(|(kk, _)| kk == k).map(|(_, v)| v)
}

fn as_obj<'a>(v: &'a JsonValue, what: &str) -> Result<&'a [(String, JsonValue)], String> {
    match v {
        JsonValue::Obj(m) => Ok(m),
        _ => Err(format!("{what}: expected object")),
    }
}

fn str_of(v: Option<&JsonValue>) -> String {
    match v {
        Some(JsonValue::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

fn opt_str(v: Option<&JsonValue>) -> Option<String> {
    match v {
        Some(JsonValue::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

fn int_of(v: Option<&JsonValue>, default: u64) -> u64 {
    match v {
        Some(JsonValue::Num(n)) if n.fract() == 0.0 && *n >= 0.0 && *n < 9.2e18 => *n as u64,
        Some(JsonValue::Str(s)) => s.parse().unwrap_or(default),
        _ => default,
    }
}

fn str_list(v: Option<&JsonValue>) -> Vec<String> {
    match v {
        Some(JsonValue::Arr(a)) => a
            .iter()
            .filter_map(|e| match e {
                JsonValue::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn opt_path(v: Option<&JsonValue>) -> Option<PathBuf> {
    match v {
        Some(JsonValue::Str(s)) => Some(PathBuf::from(s)),
        _ => None,
    }
}

/// Parse the Accumulator JSON (load_accumulator). Missing optional fields
/// (e.g. `attempts`, `hint`) default like serde's `#[serde(default)]`, so
/// legacy accumulator files load unchanged.
pub fn json_parse_accumulator(text: &str) -> Result<Accumulator, SkillGraphError> {
    let v = parse_json(text).map_err(SkillGraphError::Json)?;
    let m = as_obj(&v, "accumulator").map_err(SkillGraphError::Json)?;
    let pending_vec = match member(&m, "pending") {
        Some(JsonValue::Arr(a)) => {
            let mut out = Vec::with_capacity(a.len());
            for e in a {
                out.push(pending_from_json(e)?);
            }
            out
        }
        None => Vec::new(),
        Some(_) => return Err(SkillGraphError::Json("pending: expected array".to_string())),
    };
    let resolved_vec = match member(&m, "resolved_log") {
        Some(JsonValue::Arr(a)) => {
            let mut out = Vec::with_capacity(a.len());
            for e in a {
                out.push(resolved_from_json(e)?);
            }
            out
        }
        None => Vec::new(),
        Some(_) => {
            return Err(SkillGraphError::Json(
                "resolved_log: expected array".to_string(),
            ))
        }
    };
    Ok(Accumulator {
        version: int_of(member(&m, "version"), 1) as u32,
        updated_at: str_of(member(&m, "updated_at")),
        total_pending: int_of(member(&m, "total_pending"), pending_vec.len() as u64) as usize,
        pending: pending_vec,
        resolved_log: resolved_vec,
    })
}

fn pending_from_json(v: &JsonValue) -> Result<PendingEdge, SkillGraphError> {
    let m = as_obj(v, "pending").map_err(SkillGraphError::Json)?;
    let bucket = EdgeBucket::from_tag(&str_of(member(&m, "bucket"))).unwrap_or(EdgeBucket::Broken);
    Ok(PendingEdge {
        target: str_of(member(&m, "target")),
        bucket,
        sources: str_list(member(&m, "sources")),
        first_seen: str_of(member(&m, "first_seen")),
        last_seen: str_of(member(&m, "last_seen")),
        archive_path: opt_path(member(&m, "archive_path")),
        archive_date: opt_str(member(&m, "archive_date")),
        hint: opt_str(member(&m, "hint")),
        attempts: int_of(member(&m, "attempts"), 0) as u32,
    })
}

fn resolved_from_json(v: &JsonValue) -> Result<ResolvedLogEntry, SkillGraphError> {
    let m = as_obj(v, "resolved_log").map_err(SkillGraphError::Json)?;
    let bucket = EdgeBucket::from_tag(&str_of(member(&m, "bucket"))).unwrap_or(EdgeBucket::Broken);
    Ok(ResolvedLogEntry {
        target: str_of(member(&m, "target")),
        sources: str_list(member(&m, "sources")),
        bucket,
        resolved_at: str_of(member(&m, "resolved_at")),
        action: str_of(member(&m, "action")),
        heir: opt_str(member(&m, "heir")),
        batch_id: str_of(member(&m, "batch_id")),
    })
}

/// `skill_graph_daily.broken_priority` JSON: [{target, attempts, sources}].
pub fn broken_priority_json(broken: &[&crate::BrokenTarget]) -> String {
    let arr: Vec<JsonValue> = broken
        .iter()
        .map(|bt| {
            JsonValue::Obj(vec![
                ("target".to_string(), JsonValue::Str(bt.target.clone())),
                ("attempts".to_string(), JsonValue::Num(bt.attempts as f64)),
                (
                    "sources".to_string(),
                    JsonValue::Arr(
                        bt.sources
                            .iter()
                            .map(|s| JsonValue::Str(s.clone()))
                            .collect(),
                    ),
                ),
            ])
        })
        .collect();
    JsonValue::Arr(arr).compact()
}

/// Serialize the accumulator to pretty JSON (serde-`to_string_pretty` shape).
pub fn json_write_accumulator(acc: &Accumulator) -> String {
    accumulator_to_json(acc).pretty()
}

fn accumulator_to_json(acc: &Accumulator) -> JsonValue {
    JsonValue::Obj(vec![
        ("version".to_string(), JsonValue::Num(acc.version as f64)),
        ("updated_at".to_string(), JsonValue::Str(acc.updated_at.clone())),
        (
            "total_pending".to_string(),
            JsonValue::Num(acc.total_pending as f64),
        ),
        (
            "pending".to_string(),
            JsonValue::Arr(acc.pending.iter().map(pending_to_json).collect()),
        ),
        (
            "resolved_log".to_string(),
            JsonValue::Arr(acc.resolved_log.iter().map(resolved_to_json).collect()),
        ),
    ])
}

fn pending_to_json(p: &PendingEdge) -> JsonValue {
    JsonValue::Obj(vec![
        ("target".to_string(), JsonValue::Str(p.target.clone())),
        (
            "bucket".to_string(),
            JsonValue::Str(p.bucket.tag().to_string()),
        ),
        (
            "sources".to_string(),
            JsonValue::Arr(
                p.sources
                    .iter()
                    .map(|s| JsonValue::Str(s.clone()))
                    .collect(),
            ),
        ),
        ("first_seen".to_string(), JsonValue::Str(p.first_seen.clone())),
        ("last_seen".to_string(), JsonValue::Str(p.last_seen.clone())),
        (
            "archive_path".to_string(),
            match &p.archive_path {
                Some(pb) => JsonValue::Str(pb.display().to_string()),
                None => JsonValue::Null,
            },
        ),
        (
            "archive_date".to_string(),
            match &p.archive_date {
                Some(s) => JsonValue::Str(s.clone()),
                None => JsonValue::Null,
            },
        ),
        (
            "hint".to_string(),
            match &p.hint {
                Some(s) => JsonValue::Str(s.clone()),
                None => JsonValue::Null,
            },
        ),
        ("attempts".to_string(), JsonValue::Num(p.attempts as f64)),
    ])
}

fn resolved_to_json(e: &ResolvedLogEntry) -> JsonValue {
    JsonValue::Obj(vec![
        ("target".to_string(), JsonValue::Str(e.target.clone())),
        (
            "sources".to_string(),
            JsonValue::Arr(
                e.sources
                    .iter()
                    .map(|s| JsonValue::Str(s.clone()))
                    .collect(),
            ),
        ),
        (
            "bucket".to_string(),
            JsonValue::Str(e.bucket.tag().to_string()),
        ),
        (
            "resolved_at".to_string(),
            JsonValue::Str(e.resolved_at.clone()),
        ),
        ("action".to_string(), JsonValue::Str(e.action.clone())),
        (
            "heir".to_string(),
            match &e.heir {
                Some(s) => JsonValue::Str(s.clone()),
                None => JsonValue::Null,
            },
        ),
        ("batch_id".to_string(), JsonValue::Str(e.batch_id.clone())),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_object_and_array() {
        assert_eq!(parse_json("{}").unwrap(), JsonValue::Obj(vec![]));
        assert_eq!(parse_json("[]").unwrap(), JsonValue::Arr(vec![]));
        assert_eq!(JsonValue::Obj(vec![]).compact(), "{}");
        assert_eq!(JsonValue::Arr(vec![]).compact(), "[]");
    }

    #[test]
    fn scalar_types() {
        assert_eq!(parse_json("true").unwrap(), JsonValue::Bool(true));
        assert_eq!(parse_json("false").unwrap(), JsonValue::Bool(false));
        assert_eq!(parse_json("null").unwrap(), JsonValue::Null);
        assert_eq!(parse_json("42").unwrap(), JsonValue::Num(42.0));
        assert_eq!(parse_json("-3.5e2").unwrap(), JsonValue::Num(-350.0));
        assert_eq!(
            parse_json("\"hi\\n\\u00e9\"").unwrap(),
            JsonValue::Str("hi\né".to_string())
        );
    }

    #[test]
    fn escapes_and_unicode() {
        let v = parse_json(r#"{"a":"x\"y\\z\n"}"#).unwrap();
        assert_eq!(v.get("a").and_then(|x| x.as_str()), Some("x\"y\\z\n"));
    }

    #[test]
    fn nested_object_array() {
        let v = parse_json(r#"{"a":[1,2,{"b":"c"}],"d":{}}"#).unwrap();
        assert_eq!(
            v.get("a").unwrap(),
            &JsonValue::Arr(vec![
                JsonValue::Num(1.0),
                JsonValue::Num(2.0),
                JsonValue::Obj(vec![("b".to_string(), JsonValue::Str("c".to_string()))]),
            ])
        );
    }

    #[test]
    fn accumulator_roundtrip() {
        let iso = "2026-08-06T03:00:00Z".to_string();
        let acc = Accumulator {
            version: 1,
            updated_at: iso.clone(),
            total_pending: 1,
            pending: vec![PendingEdge {
                target: "mcp-hub".to_string(),
                bucket: EdgeBucket::Broken,
                sources: vec!["crt".to_string()],
                first_seen: iso.clone(),
                last_seen: iso,
                archive_path: None,
                archive_date: None,
                hint: None,
                attempts: 5,
            }],
            resolved_log: vec![],
        };
        let json = json_write_accumulator(&acc);
        let back = json_parse_accumulator(&json).unwrap();
        assert_eq!(back.version, 1);
        assert_eq!(back.total_pending, 1);
        assert_eq!(back.pending.len(), 1);
        assert_eq!(back.pending[0].target, "mcp-hub");
        assert_eq!(back.pending[0].attempts, 5);
        assert_eq!(back.pending[0].bucket, EdgeBucket::Broken);
    }

    #[test]
    fn legacy_accumulator_missing_optional_fields() {
        // An old-format accumulator without `attempts` / `hint` fields.
        let json = r#"{
          "version": 1,
          "updated_at": "2026-08-05T03:00:00Z",
          "total_pending": 1,
          "pending": [
            {"target": "ghost", "bucket": "broken", "sources": ["a"],
             "first_seen": "2026-08-05T00:00:00Z", "last_seen": "2026-08-05T01:00:00Z",
             "archive_path": null, "archive_date": null, "hint": null}
          ],
          "resolved_log": []
        }"#;
        let acc = json_parse_accumulator(json).unwrap();
        assert_eq!(acc.pending.len(), 1);
        assert_eq!(acc.pending[0].attempts, 0); // serde(default)
        assert!(acc.pending[0].hint.is_none());
    }
}