//! Common types for skill-graph repair system.
//! Used by both crawler and dispatcher.

pub mod json;
pub mod sqlite;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub enum SkillGraphError {
    Io(std::io::Error),
    Json(String),
    Sqlite(String),
    Frontmatter(String),
    Config(String),
}

impl std::fmt::Display for SkillGraphError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SkillGraphError::Io(e) => write!(f, "IO error: {e}"),
            SkillGraphError::Json(e) => write!(f, "JSON error: {e}"),
            SkillGraphError::Sqlite(e) => write!(f, "SQLite error: {e}"),
            SkillGraphError::Frontmatter(s) => write!(f, "Frontmatter parse error: {s}"),
            SkillGraphError::Config(s) => write!(f, "Config error: {s}"),
        }
    }
}

impl std::error::Error for SkillGraphError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SkillGraphError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for SkillGraphError {
    fn from(e: std::io::Error) -> Self {
        SkillGraphError::Io(e)
    }
}

// ===== Time Helpers (chrono replacement) =====

/// RFC3339 UTC timestamp, chrono-`to_rfc3339()`-compatible (AutoSi: trailing
/// zeros trimmed, fraction omitted when whole-second). Replaces
/// `Utc::now().to_rfc3339()` and `Utc::now()` in serde String fields.
pub fn iso_now() -> String {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    fmt_rfc3339(d.as_secs() as i64, d.subsec_nanos())
}

/// Current Unix epoch seconds. Replaces `Utc::now().timestamp()`.
pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Format epoch seconds as RFC3339 (whole seconds, `Z` suffix).
/// Replaces `DateTime::to_rfc3339()` for non-now instants.
pub fn epoch_to_rfc3339(secs: i64) -> String {
    fmt_rfc3339(secs, 0)
}

fn fmt_rfc3339(secs: i64, nanos: u32) -> String {
    let (y, mo, da, h, mi, s) = epoch_to_civil(secs);
    if nanos == 0 {
        format!("{y:04}-{mo:02}-{da:02}T{h:02}:{mi:02}:{s:02}Z")
    } else {
        let mut frac = format!("{nanos:09}");
        while frac.ends_with('0') {
            frac.pop();
        }
        format!("{y:04}-{mo:02}-{da:02}T{h:02}:{mi:02}:{s:02}.{frac}Z")
    }
}

/// Parse an RFC3339 timestamp ("2026-08-05T03:00:00.000+00:00" or `Z`).
/// Returns (year, month, day, hour, minute, second, epoch_secs) in UTC.
/// Replaces `DateTime::parse_from_rfc3339` + `.weekday()`/`.hour()`.
pub fn parse_rfc3339(s: &str) -> Option<(i64, u32, u32, u32, u32, u32, i64)> {
    if s.len() < 20
        || s.as_bytes().get(4) != Some(&b'-')
        || s.as_bytes().get(7) != Some(&b'-')
        || s.as_bytes().get(10) != Some(&b'T')
        || s.as_bytes().get(13) != Some(&b':')
        || s.as_bytes().get(16) != Some(&b':')
    {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;
    let hour: u32 = s[11..13].parse().ok()?;
    let minute: u32 = s[14..16].parse().ok()?;
    let second: u32 = s[17..19].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let rest = &s[19..];
    let mut offset_secs: i64 = 0;
    if rest.ends_with('Z') {
        offset_secs = 0;
    } else if rest.len() >= 6 {
        let tail = &rest[rest.len() - 6..];
        if tail.starts_with('+') || tail.starts_with('-') {
            let oh: i64 = tail[1..3].parse().ok()?;
            let om: i64 = tail[4..6].parse().ok()?;
            offset_secs = (oh * 3600 + om * 60) * if tail.starts_with('-') { -1 } else { 1 };
        }
    }
    let days = days_from_civil(year, month, day);
    let secs = days * 86400 + hour as i64 * 3600 + minute as i64 * 60 + second as i64 - offset_secs;
    Some((year, month, day, hour, minute, second, secs))
}

/// (weekday 0=Mon..6=Sun, UTC hour) from epoch seconds. Replaces
/// `weekday().num_days_from_monday()` + `hour()`.
pub fn epoch_weekday_hour(secs: i64) -> (u32, u32) {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let wd = (days + 3).rem_euclid(7) as u32; // 1970-01-01 was a Thursday
    (wd, (rem / 3600) as u32)
}

/// UTC civil components (year, month, day, hour, minute, second) from epoch
/// seconds. Replaces `Utc::now().date_naive()` / `.format("%Y%m%d-%H%M")`.
pub fn epoch_to_civil(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, mo, da) = civil_from_days(days);
    (
        y,
        mo,
        da,
        (rem / 3600) as u32,
        ((rem % 3600) / 60) as u32,
        (rem % 60) as u32,
    )
}

/// Days since 1970-01-01 -> (year, month, day). Howard Hinnant's
/// civil_from_days algorithm (std-only, no chrono).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = (if z >= 0 { z } else { z - 146096 }) / 146097;
    let doe = z - era * 146097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

/// (year, month, day) -> days since 1970-01-01. Hinnant's days_from_civil.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400; // [0, 399]
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + i64::from(doy); // [0, 146096]
    era * 146097 + doe - 719468
}

// ===== Directory Walk (walkdir replacement) =====

/// Recursively collect every `SKILL.md` under `root`, skipping directories
/// whose name is in `excluded`. Follows symlinks (with cycle guard via
/// canonicalized visited set). Replaces
/// `walkdir::WalkDir::new(root).follow_links(true)` + SKILL.md filter.
pub fn walk_skills(root: &Path, excluded: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut visited: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if let Some(name) = entry.file_name().to_str() {
                if excluded.contains(&name) {
                    continue;
                }
            }
            // fs::metadata follows symlinks; dangling links are skipped.
            let Ok(ft) = fs::metadata(&path) else {
                continue;
            };
            if ft.is_dir() {
                // Loop guard for symlink cycles.
                if let Ok(canon) = fs::canonicalize(&path) {
                    if visited.insert(canon) {
                        stack.push(path);
                    }
                } else {
                    stack.push(path);
                }
            } else if entry.file_name() == "SKILL.md" {
                out.push(path);
            }
        }
    }
    out
}

// ===== Skill Catalog Types =====

#[derive(Debug, Clone)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub category: Option<String>,
    pub path: PathBuf,
    pub tags: Vec<String>,
    pub related_skills: Vec<String>,
    pub profile: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ArchiveSkill {
    pub name: String,
    pub archive_path: PathBuf,
    pub archive_date: String,
}

// ===== Classification Types =====

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EdgeBucket {
    Live,
    Archived,
    Broken,
}

impl EdgeBucket {
    /// Lowercase JSON tag, matching the old `#[serde(rename_all = "lowercase")]`.
    pub fn tag(&self) -> &'static str {
        match self {
            EdgeBucket::Live => "live",
            EdgeBucket::Archived => "archived",
            EdgeBucket::Broken => "broken",
        }
    }

    pub fn from_tag(s: &str) -> Option<EdgeBucket> {
        match s {
            "live" => Some(EdgeBucket::Live),
            "archived" => Some(EdgeBucket::Archived),
            "broken" => Some(EdgeBucket::Broken),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EdgeClassification {
    pub source_skill: String,
    pub target: String,
    pub bucket: EdgeBucket,
    pub category: Option<String>,
    pub archive_path: Option<PathBuf>,
    pub archive_date: Option<String>,
    pub attempts: u32, // repair weight: how often agents tried/seen this target (ok=0 transitions)
}

#[derive(Debug, Clone)]
pub struct ScanResult {
    pub total_edges: usize,
    pub live: usize,
    pub archived: usize,
    pub broken: usize,
    pub by_source: HashMap<String, Vec<EdgeClassification>>,
    pub broken_targets: Vec<BrokenTarget>,
    pub archived_targets: Vec<ArchivedTarget>,
}

#[derive(Debug, Clone)]
pub struct BrokenTarget {
    pub target: String,
    pub sources: Vec<String>,
    pub first_seen: String, // RFC3339 (iso_now)
    pub last_seen: String,  // RFC3339 (iso_now)
    pub attempts: u32, // repair priority weight from skill_transitions ok=0
}

#[derive(Debug, Clone)]
pub struct ArchivedTarget {
    pub target: String,
    pub sources: Vec<String>,
    pub archive_path: PathBuf,
    pub archive_date: String,
    pub first_seen: String, // RFC3339 (iso_now)
    pub last_seen: String,  // RFC3339 (iso_now)
}

// ===== Accumulator Types =====

#[derive(Debug, Clone)]
pub struct PendingEdge {
    pub target: String,
    pub bucket: EdgeBucket,
    pub sources: Vec<String>,
    pub first_seen: String, // RFC3339 (iso_now)
    pub last_seen: String,  // RFC3339 (iso_now)
    pub archive_path: Option<PathBuf>,
    pub archive_date: Option<String>,
    pub hint: Option<String>,
    pub attempts: u32, // repair priority: ok=0 transition count (absent in old JSON -> 0)
}

#[derive(Debug, Clone)]
pub struct ResolvedLogEntry {
    pub target: String,
    pub sources: Vec<String>,
    pub bucket: EdgeBucket,
    pub resolved_at: String, // RFC3339 (iso_now)
    pub action: String,
    pub heir: Option<String>,
    pub batch_id: String,
}

#[derive(Debug, Clone)]
pub struct Accumulator {
    pub version: u32,
    pub updated_at: String, // RFC3339 (iso_now)
    pub total_pending: usize,
    pub pending: Vec<PendingEdge>,
    pub resolved_log: Vec<ResolvedLogEntry>,
}

impl Default for Accumulator {
    fn default() -> Self {
        Self {
            version: 1,
            updated_at: iso_now(),
            total_pending: 0,
            pending: Vec::new(),
            resolved_log: Vec::new(),
        }
    }
}

// ===== Configuration =====

pub struct CrawlerConfig {
    pub hermes_home: PathBuf,
    pub live_roots: Vec<PathBuf>,
    pub profile_roots: Vec<PathBuf>,
    pub archive_root: PathBuf,
    pub accumulator_path: PathBuf,
    pub kpi_db_path: PathBuf,
    pub batch_threshold: usize,
    pub low_load_edge: u32,
    pub min_window_min: u32,
}

impl Default for CrawlerConfig {
    fn default() -> Self {
        let home = std::env::var("SKILL_GRAPH_HOME")
            .or_else(|_| std::env::var("HERMES_HOME"))
            .or_else(|_| std::env::var("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(".hermes"));
        let hermes_home = home.join(".hermes");
        let profile_roots = {
            let profiles_dir = hermes_home.join("profiles");
            profiles_dir
                .read_dir()
                .map(|it| {
                    it.filter_map(|e| e.ok())
                        .filter(|e| e.path().join("skills").exists())
                        .map(|e| e.path().join("skills"))
                        .collect()
                })
                .unwrap_or_default()
        };
        Self {
            live_roots: vec![hermes_home.join("skills")],
            profile_roots,
            archive_root: hermes_home.join("archived-skills"),
            accumulator_path: hermes_home.join("state/skill-link-errors.json"),
            kpi_db_path: hermes_home.join("telemetry/kpi.db"),
            hermes_home,
            batch_threshold: 5,
            low_load_edge: 20,
            min_window_min: 5,
        }
    }
}

impl CrawlerConfig {
    pub fn all_live_roots(&self) -> Vec<PathBuf> {
        let mut roots = self.live_roots.clone();
        roots.extend(self.profile_roots.clone());
        roots
    }
}
