//! Mini YAML frontmatter parser (zero-deps, replaces serde_yaml for the
//! SKILL.md frontmatter subset).
//!
//! Supported shapes (what real SKILL.md files use):
//!   key: scalar            plain / single-quoted / double-quoted
//!   key: [a, b, c]         flow sequence (incl. `[]`)
//!   key:                   null value
//!   key: |  /  key: >      block scalar (literal / folded)
//!   key:                   indented `- item` block sequence
//!   key:                   indented child keys (nested maps, any depth)
//!   # comments             full-line and inline (`value # comment`)
//! No unsafe libyaml; plain recursive-descent over lines.

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub enum YamlValue {
    Null,
    Str(String),
    Seq(Vec<YamlValue>),
    Map(HashMap<String, YamlValue>),
}

impl YamlValue {
    pub fn get(&self, key: &str) -> Option<&YamlValue> {
        match self {
            YamlValue::Map(m) => m.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            YamlValue::Str(s) => Some(s),
            _ => None,
        }
    }
}

struct YParser {
    /// (indent, content-without-leading-whitespace) for every non-blank line.
    lines: Vec<(usize, String)>,
    i: usize,
}

/// Parse a YAML document (frontmatter body). Returns a mapping, or a
/// sequence if the document is a bare list. Empty input -> empty map.
pub fn parse_yaml(text: &str) -> Result<YamlValue, String> {
    let mut lines = Vec::new();
    for l in text.lines() {
        if l.trim().is_empty() {
            continue;
        }
        let indent = l.len() - l.trim_start().len();
        let content = l.trim_start().to_string();
        lines.push((indent, content));
    }
    let mut p = YParser { lines, i: 0 };
    if p.lines.is_empty() {
        return Ok(YamlValue::Map(HashMap::new()));
    }
    p.parse_block(p.lines[0].0)
}

impl YParser {
    fn parse_block(&mut self, indent: usize) -> Result<YamlValue, String> {
        if self.i >= self.lines.len() {
            return Ok(YamlValue::Null);
        }
        let (_, content) = &self.lines[self.i];
        if content.starts_with('-') {
            self.parse_seq(indent)
        } else {
            self.parse_map(indent)
        }
    }

    fn parse_map(&mut self, indent: usize) -> Result<YamlValue, String> {
        let mut map = HashMap::new();
        while self.i < self.lines.len() && self.lines[self.i].0 == indent {
            let (_, content) = self.lines[self.i].clone();
            let content = strip_comment(&content);
            self.i += 1;
            if content.trim().is_empty() {
                continue; // comment-only line
            }
            let (key, rest) = split_key(&content)?;
            let rest = rest.trim().to_string();
            if rest.is_empty() {
                if self.i < self.lines.len() && self.lines[self.i].0 > indent {
                    let child_indent = self.lines[self.i].0;
                    let child = self.parse_block(child_indent)?;
                    map.insert(key, child);
                } else if self.i < self.lines.len()
                    && self.lines[self.i].0 == indent
                    && self.lines[self.i].1.starts_with('-')
                {
                    // YAML compact form: a block sequence at the SAME indent
                    // as the key (`platforms:\n- linux`). serde_yaml accepts
                    // this; handle it by parsing a sequence at this indent.
                    let child = self.parse_seq(indent)?;
                    map.insert(key, child);
                } else {
                    map.insert(key, YamlValue::Null);
                }
            } else if rest.starts_with('|') || rest.starts_with('>') {
                // Block scalar: `|` (literal) or `>` (folded), optionally with
                // chomp indicator `+` (keep trailing newline) or `-` (strip).
                let folded = rest.starts_with('>');
                let val = self.parse_block_scalar(indent, folded)?;
                map.insert(key, YamlValue::Str(val));
            } else if rest.starts_with('[') {
                let seq = parse_flow_seq(&rest)?;
                map.insert(key, seq);
            } else {
                map.insert(key, YamlValue::Str(unquote(&rest)));
            }
        }
        Ok(YamlValue::Map(map))
    }

    fn parse_seq(&mut self, indent: usize) -> Result<YamlValue, String> {
        let mut seq = Vec::new();
        while self.i < self.lines.len() && self.lines[self.i].0 == indent {
            let (_, content) = self.lines[self.i].clone();
            let content = strip_comment(&content);
            if content.trim().is_empty() {
                self.i += 1;
                continue; // comment-only line
            }
            let Some(item) = content.strip_prefix('-') else {
                break; // not a sequence item: leave it for the parent map
            };
            self.i += 1;
            let item = item.trim().to_string();
            if item.is_empty() {
                seq.push(YamlValue::Null);
            } else if item.starts_with('[') {
                seq.push(parse_flow_seq(&item)?);
            } else if item.contains(':') && !item.starts_with('"') && !item.starts_with('\'') {
                seq.push(parse_inline_map(&item)?);
            } else {
                seq.push(YamlValue::Str(unquote(&item)));
            }
        }
        Ok(YamlValue::Seq(seq))
    }

    /// Consume the indented body of a `key: |` / `key: >` block scalar.
    fn parse_block_scalar(&mut self, parent_indent: usize, folded: bool) -> Result<String, String> {
        let mut body: Vec<String> = Vec::new();
        while self.i < self.lines.len() && self.lines[self.i].0 > parent_indent {
            body.push(self.lines[self.i].1.clone());
            self.i += 1;
        }
        if folded {
            Ok(body.join(" ").trim_end().to_string())
        } else {
            Ok(body.join("\n"))
        }
    }
}

/// Strip a `#` comment that starts at a word boundary outside quotes/brackets.
fn strip_comment(s: &str) -> String {
    let mut out = String::new();
    let mut in_sq = false;
    let mut in_dq = false;
    let mut depth: i32 = 0;
    let mut prev_ws = true;
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_sq {
            if c == '\'' {
                if i + 1 < chars.len() && chars[i + 1] == '\'' {
                    out.push(c);
                    out.push(chars[i + 1]);
                    i += 2;
                    prev_ws = false;
                    continue;
                }
                in_sq = false;
            }
            out.push(c);
            i += 1;
            prev_ws = false;
            continue;
        }
        if in_dq {
            if c == '\\' && i + 1 < chars.len() {
                out.push(c);
                out.push(chars[i + 1]);
                i += 2;
                prev_ws = false;
                continue;
            }
            if c == '"' {
                in_dq = false;
            }
            out.push(c);
            i += 1;
            prev_ws = false;
            continue;
        }
        match c {
            '\'' => {
                in_sq = true;
                out.push(c);
                prev_ws = false;
            }
            '"' => {
                in_dq = true;
                out.push(c);
                prev_ws = false;
            }
            '[' | '{' => {
                depth += 1;
                out.push(c);
                prev_ws = false;
            }
            ']' | '}' => {
                depth = (depth - 1).max(0);
                out.push(c);
                prev_ws = false;
            }
            '#' if depth == 0 && prev_ws => break,
            c => {
                out.push(c);
                prev_ws = c == ' ' || c == '\t';
            }
        }
        i += 1;
    }
    out
}

/// Split `key: rest` at the first colon outside quotes/brackets.
fn split_key(s: &str) -> Result<(String, String), String> {
    let mut in_sq = false;
    let mut in_dq = false;
    let mut depth: i32 = 0;
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '\'' if !in_dq => in_sq = !in_sq,
            '"' if !in_sq => in_dq = !in_dq,
            '[' | '{' if !in_sq && !in_dq => depth += 1,
            ']' | '}' if !in_sq && !in_dq => depth = (depth - 1).max(0),
            ':' if !in_sq && !in_dq && depth == 0 => {
                let key: String = chars[..i].iter().collect();
                let key = key.trim().to_string();
                if key.is_empty() {
                    return Err(format!("empty key in line: {s}"));
                }
                let rest: String = chars[i + 1..].iter().collect();
                return Ok((key, rest));
            }
            _ => {}
        }
    }
    Err(format!("no ':' separator in line: {s}"))
}

/// Parse an inline flow sequence `[a, b, "c"]` (strings only).
fn parse_flow_seq(s: &str) -> Result<YamlValue, String> {
    let s = s.trim();
    if s == "[]" {
        return Ok(YamlValue::Seq(Vec::new()));
    }
    if !(s.starts_with('[') && s.ends_with(']')) {
        return Err(format!("malformed flow sequence: {s}"));
    }
    let inner = &s[1..s.len() - 1];
    let mut seq = Vec::new();
    for item in split_flow_items(inner)? {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        seq.push(YamlValue::Str(unquote(item)));
    }
    Ok(YamlValue::Seq(seq))
}

fn split_flow_items(s: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_sq = false;
    let mut in_dq = false;
    let mut depth: i32 = 0;
    for c in s.chars() {
        match c {
            '\'' if !in_dq => in_sq = !in_sq,
            '"' if !in_sq => in_dq = !in_dq,
            '[' | '{' if !in_sq && !in_dq => depth += 1,
            ']' | '}' if !in_sq && !in_dq => depth = (depth - 1).max(0),
            ',' if !in_sq && !in_dq && depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    Ok(out)
}

/// A `- name: value` item inside a block sequence (rare in frontmatter).
fn parse_inline_map(s: &str) -> Result<YamlValue, String> {
    let (key, rest) = split_key(s)?;
    let rest = rest.trim();
    let val = if rest.is_empty() {
        YamlValue::Null
    } else if rest.starts_with('[') {
        parse_flow_seq(rest)?
    } else {
        YamlValue::Str(unquote(rest))
    };
    let mut m = HashMap::new();
    m.insert(key, val);
    Ok(YamlValue::Map(m))
}

/// Strip surrounding quotes; unescape common double-quote escapes.
fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let inner = &s[1..s.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        s[1..s.len() - 1].replace("''", "'")
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_scalars_and_comments() {
        let v = parse_yaml(
            "# comment\nname: my-skill\ndescription: \"A skill\"\nversion: 1.0.0 # inline\n",
        )
        .unwrap();
        assert_eq!(v.get("name").and_then(|x| x.as_str()), Some("my-skill"));
        assert_eq!(v.get("description").and_then(|x| x.as_str()), Some("A skill"));
        assert_eq!(v.get("version").and_then(|x| x.as_str()), Some("1.0.0"));
    }

    #[test]
    fn flow_sequence_and_empty() {
        let v = parse_yaml("tags: [a, b, \"c,d\"]\nrelated_skills: []\n").unwrap();
        let tags = v.get("tags").unwrap();
        let items: Vec<&str> = match tags {
            YamlValue::Seq(s) => s.iter().filter_map(|x| x.as_str()).collect(),
            _ => vec![],
        };
        assert_eq!(items, ["a", "b", "c,d"]);
        assert_eq!(v.get("related_skills").unwrap(), &YamlValue::Seq(vec![]));
    }

    #[test]
    fn nested_metadata_hermes() {
        let v = parse_yaml(
            "name: x\nmetadata:\n  hermes:\n    tags: [rust, zig]\n    category: software\n",
        )
        .unwrap();
        let hermes = v.get("metadata").unwrap().get("hermes").unwrap();
        let tags = match hermes.get("tags").unwrap() {
            YamlValue::Seq(s) => s.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>(),
            _ => vec![],
        };
        assert_eq!(tags, ["rust", "zig"]);
        assert_eq!(
            hermes.get("category").and_then(|x| x.as_str()),
            Some("software")
        );
    }

    #[test]
    fn block_sequence() {
        let v = parse_yaml("allowed-tools:\n  - Read\n  - Bash\n").unwrap();
        let tools = match v.get("allowed-tools").unwrap() {
            YamlValue::Seq(s) => s.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>(),
            _ => vec![],
        };
        assert_eq!(tools, ["Read", "Bash"]);
    }

    #[test]
    fn block_scalar_literal_and_folded() {
        let v = parse_yaml("description: |\n  Line one\n  Line two\ntrigger: >\n  Folded\n  text\n")
            .unwrap();
        assert_eq!(
            v.get("description").and_then(|x| x.as_str()),
            Some("Line one\nLine two")
        );
        assert_eq!(v.get("trigger").and_then(|x| x.as_str()), Some("Folded text"));
    }

    #[test]
    fn compact_sequence_same_indent_as_key() {
        // YAML allows `key:` + `- item` at the SAME indent (serde_yaml
        // accepts this; kvm/SKILL.md and bliss-os-vm/SKILL.md use it).
        let v = parse_yaml("name: kvm\nplatforms:\n- linux\nmetadata:\n  hermes:\n    tags:\n    - kvm\n    - qemu\n    version: 1.1.0\n")
            .unwrap();
        assert_eq!(v.get("name").and_then(|x| x.as_str()), Some("kvm"));
        let platforms = match v.get("platforms").unwrap() {
            YamlValue::Seq(s) => s.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>(),
            _ => vec![],
        };
        assert_eq!(platforms, ["linux"]);
        let hermes = v.get("metadata").unwrap().get("hermes").unwrap();
        let tags = match hermes.get("tags").unwrap() {
            YamlValue::Seq(s) => s.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>(),
            _ => vec![],
        };
        assert_eq!(tags, ["kvm", "qemu"]);
        assert_eq!(
            hermes.get("version").and_then(|x| x.as_str()),
            Some("1.1.0")
        );
    }

    #[test]
    fn empty_document() {
        assert_eq!(parse_yaml("").unwrap(), YamlValue::Map(HashMap::new()));
    }
}