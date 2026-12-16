//! skill_graph_crawler — hardcode detector/classifier for skill graph edges.
//!
//! Scans ALL SKILL.md files in live roots + profile roots + archive,
//! classifies every related_skills edge into 3 buckets (live/archived/broken),
//! merges into JSON accumulator, writes stats to kpi.db.
//!
//! Stdlib-only (zero-deps): hand-rolled JSON (common::json), YAML frontmatter
//! (yaml.rs), and FFI-to-system-libsqlite3 (common::sqlite).
//! Target: ~250 lines, minimal binary size.

mod yaml;

use skill_graph_common::{
    iso_now, json, walk_skills, Accumulator, ArchiveSkill, ArchivedTarget, BrokenTarget,
    CrawlerConfig, EdgeBucket, EdgeClassification, PendingEdge, ResolvedLogEntry, ScanResult,
    Skill, SkillGraphError,
};
use skill_graph_common::sqlite::{SqliteDb, SqliteValue};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use yaml::YamlValue;

const EXCLUDED_DIRS: &[&str] = &[
    ".git", ".github", ".hub", ".archive", ".venv", "venv", "node_modules",
    "site-packages", "__pycache__", ".tox", ".nox", ".pytest_cache", ".mypy_cache",
    ".ruff_cache", "references", "templates", "assets", "scripts",
];

fn main() -> Result<(), SkillGraphError> {
    let config = CrawlerConfig::default();
    let start = std::time::Instant::now();

    // Build indexes
    let live_index = build_live_index(config.all_live_roots())?;
    let archive_index = build_archive_index(&config.archive_root)?;

    // Repair-priority weights from the feedback loop: how often each target
    // was seen/attempted as broken (skill_transitions ok=0). Empty when the
    // writer hasn't produced telemetry yet.
    let attempts = load_broken_attempts(&config.kpi_db_path);

    // Scan and classify
    let scan = scan_graph(&live_index, &archive_index, config.all_live_roots(), &attempts)?;

    // Merge into accumulator
    let mut acc = load_accumulator(&config.accumulator_path)?;
    merge_accumulator(&mut acc, &scan);
    persist_accumulator(&acc, &config.accumulator_path)?;

    // Write stats to kpi.db
    write_crawler_stats(&config.kpi_db_path, &scan, start.elapsed().as_millis() as u64)?;

    // Compact report (PCOMP style)
    println!(
        "crawler: {} edges, live={} archived={} broken={} acc_total={} duration_ms={}",
        scan.total_edges, scan.live, scan.archived, scan.broken,
        acc.total_pending, start.elapsed().as_millis()
    );

    Ok(())
}

// ===== Live Index =====

fn build_live_index(roots: Vec<PathBuf>) -> Result<HashMap<String, Skill>, SkillGraphError> {
    let mut index = HashMap::new();

    for root in roots {
        if !root.exists() {
            continue;
        }
        for path in walk_skills(&root, EXCLUDED_DIRS) {
            if let Ok(skill) = parse_skill_file(&path) {
                index.insert(skill.name.clone(), skill);
            }
        }
    }
    Ok(index)
}

fn parse_skill_file(path: &Path) -> Result<Skill, SkillGraphError> {
    let content = fs::read_to_string(path)?;
    let (frontmatter, _body) = parse_frontmatter(&content)?;

    let name = frontmatter.get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| path.parent().unwrap().file_name().unwrap().to_string_lossy().to_string());

    let description = frontmatter.get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let category = extract_category(path, &frontmatter);

    // Parse tags (metadata.hermes.tags or top-level tags)
    let tags = parse_tags(&frontmatter);

    // Parse related_skills (metadata.hermes.related_skills or top-level related_skills)
    let related_skills = parse_related_skills(&frontmatter);

    Ok(Skill {
        name,
        description,
        category,
        path: path.to_path_buf(),
        tags,
        related_skills,
        profile: None,
    })
}

fn parse_frontmatter(content: &str) -> Result<(YamlValue, String), SkillGraphError> {
    let content = content.trim_start();
    if !content.starts_with("---") {
        return Ok((YamlValue::Map(HashMap::new()), content.to_string()));
    }
    let parts: Vec<&str> = content.splitn(3, "---").collect();
    if parts.len() < 3 {
        return Ok((YamlValue::Map(HashMap::new()), content.to_string()));
    }
    let fm_str = parts[1].trim();
    let body = parts[2].trim_start().to_string();
    let fm: YamlValue =
        yaml::parse_yaml(fm_str).map_err(|e| SkillGraphError::Frontmatter(e.to_string()))?;
    Ok((fm, body))
}

fn extract_category(path: &Path, _fm: &YamlValue) -> Option<String> {
    // Category is the first directory under skills root
    for ancestor in path.ancestors() {
        if let Some(parent) = ancestor.parent() {
            if parent.file_name().and_then(|s| s.to_str()) == Some("skills") {
                return ancestor.file_name().and_then(|s| s.to_str()).map(|s| s.to_string());
            }
        }
    }
    None
}

fn parse_tags(fm: &YamlValue) -> Vec<String> {
    // Check metadata.hermes.tags first
    if let Some(meta) = fm.get("metadata") {
        if let Some(hermes) = meta.get("hermes") {
            if let Some(tags) = hermes.get("tags") {
                return parse_yaml_tags(tags);
            }
        }
    }
    // Fallback to top-level tags
    if let Some(tags) = fm.get("tags") {
        return parse_yaml_tags(tags);
    }
    Vec::new()
}

fn parse_yaml_tags(value: &YamlValue) -> Vec<String> {
    match value {
        YamlValue::Seq(seq) => {
            seq.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        }
        YamlValue::Str(s) => {
            let s = s.trim();
            if s.starts_with('[') && s.ends_with(']') {
                s[1..s.len()-1].split(',').map(|t| t.trim().trim_matches('"').trim_matches('\'').to_string()).filter(|s| !s.is_empty()).collect()
            } else {
                s.split(',').map(|t| t.trim().trim_matches('"').trim_matches('\'').to_string()).filter(|s| !s.is_empty()).collect()
            }
        }
        _ => Vec::new(),
    }
}

fn parse_related_skills(fm: &YamlValue) -> Vec<String> {
    // Check metadata.hermes.related_skills first
    if let Some(meta) = fm.get("metadata") {
        if let Some(hermes) = meta.get("hermes") {
            if let Some(rel) = hermes.get("related_skills") {
                return parse_yaml_tags(rel);
            }
        }
    }
    // Fallback to top-level related_skills
    if let Some(rel) = fm.get("related_skills") {
        return parse_yaml_tags(rel);
    }
    Vec::new()
}

// ===== Archive Index =====

fn build_archive_index(root: &Path) -> Result<HashMap<String, ArchiveSkill>, SkillGraphError> {
    let mut index = HashMap::new();

    if !root.exists() {
        return Ok(index);
    }

    for path in walk_skills(root, &[]) {
        // Extract archive_date from parent directory name (archive-YYYYMMDD)
        let archive_date = path
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("archive-"))
            .unwrap_or("unknown")
            .to_string();

        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok((fm, _)) = parse_frontmatter(&content) {
                if let Some(name) = fm.get("name").and_then(|v| v.as_str()) {
                    index.insert(name.to_string(), ArchiveSkill {
                        name: name.to_string(),
                        archive_path: path.clone(),
                        archive_date,
                    });
                }
            }
        }
    }
    Ok(index)
}

// ===== Classification =====

fn scan_graph(
    live_index: &HashMap<String, Skill>,
    archive_index: &HashMap<String, ArchiveSkill>,
    live_roots: Vec<PathBuf>,
    attempts: &HashMap<String, u64>,
) -> Result<ScanResult, SkillGraphError> {
    let mut by_source: HashMap<String, Vec<EdgeClassification>> = HashMap::new();
    let mut broken_map: HashMap<String, Vec<String>> = HashMap::new(); // target -> sources
    let mut archived_map: HashMap<String, (Vec<String>, PathBuf, String)> = HashMap::new(); // target -> (sources, archive_path, archive_date)

    let mut total_edges = 0;
    let mut live = 0;
    let mut archived = 0;
    let mut broken = 0;

    // Build category set (for category-edge detection like resolver)
    let mut categories: HashSet<String> = HashSet::new();
    for skill in live_index.values() {
        if let Some(cat) = &skill.category {
            categories.insert(cat.clone());
        }
    }
    // Also scan directory names under live roots for category edges
    for root in live_roots {
        if root.exists() {
            for entry in fs::read_dir(root)? {
                let entry = entry?;
                if entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                    if let Some(name) = entry.file_name().to_str() {
                        if !EXCLUDED_DIRS.contains(&name) && name != "_org" {
                            categories.insert(name.to_string());
                        }
                    }
                }
            }
        }
    }

    // Also need directory-name index (for resolver's dir-name strategy)
    let mut by_dir: HashMap<String, String> = HashMap::new(); // dir_name -> skill_name
    for skill in live_index.values() {
        if let Some(parent) = skill.path.parent() {
            if let Some(dir_name) = parent.file_name().and_then(|s| s.to_str()) {
                by_dir.insert(dir_name.to_string(), skill.name.clone());
            }
        }
    }

    for (source_name, skill) in live_index {
        for target in &skill.related_skills {
            total_edges += 1;

            // Resolve exactly like _resolve_related_skills in skills_tool.py:
            // 1. exact frontmatter name
            let mut hit = live_index.get(target);
            let mut resolved_name = target.clone();
            let mut bucket = EdgeBucket::Broken;
            let mut category = None;
            let mut archive_path = None;
            let mut archive_date = None;

            if hit.is_none() {
                // 2/3. exact directory name, or category-qualified "cat/skill"
                hit = by_dir.get(target).and_then(|n| live_index.get(n));
                if hit.is_none() && target.contains('/') {
                    let (cat, leaf) = target.split_once('/').unwrap();
                    if let Some(leaf_hit) = live_index.get(leaf) {
                        if leaf_hit.category.as_deref() == Some(cat) {
                            hit = Some(leaf_hit);
                            resolved_name = leaf.to_string();
                        }
                    }
                }
            }

            if let Some(hit_skill) = hit {
                bucket = EdgeBucket::Live;
                live += 1;
                category = hit_skill.category.clone();
            } else if categories.contains(target) {
                // 4. top-level category -> category edge
                bucket = EdgeBucket::Live;
                live += 1;
                category = Some(target.clone());
            } else if let Some(arch) = archive_index.get(target) {
                // Archived!
                bucket = EdgeBucket::Archived;
                archived += 1;
                archive_path = Some(arch.archive_path.clone());
                archive_date = Some(arch.archive_date.clone());
                archived_map.entry(target.clone())
                    .or_insert_with(|| (Vec::new(), arch.archive_path.clone(), arch.archive_date.clone()))
                    .0.push(source_name.clone());
            } else {
                // 5. no match -> broken
                bucket = EdgeBucket::Broken;
                broken += 1;
                broken_map.entry(target.clone())
                    .or_default()
                    .push(source_name.clone());
            }

            let edge = EdgeClassification {
                source_skill: source_name.clone(),
                target: resolved_name,
                bucket,
                category,
                archive_path,
                archive_date,
                // Repair priority weight: how often agents saw/tried this
                // target as broken (from skill_transitions ok=0).
                attempts: if bucket == EdgeBucket::Broken {
                    attempts.get(target).copied().unwrap_or(0) as u32
                } else {
                    0
                },
            };
            by_source.entry(source_name.clone()).or_default().push(edge);
        }
    }

    let now = iso_now();
    let broken_targets = broken_map.into_iter().map(|(target, sources)| BrokenTarget {
        target: target.clone(),
        sources,
        first_seen: now.clone(),
        last_seen: now.clone(),
        attempts: attempts.get(&target).copied().unwrap_or(0) as u32,
    }).collect();
    let archived_targets = archived_map.into_iter().map(|(target, (sources, archive_path, archive_date))| ArchivedTarget {
        target, sources, archive_path, archive_date, first_seen: now.clone(), last_seen: now.clone(),
    }).collect();

    Ok(ScanResult {
        total_edges, live, archived, broken,
        by_source, broken_targets, archived_targets,
    })
}

// ===== Accumulator =====

fn load_accumulator(path: &Path) -> Result<Accumulator, SkillGraphError> {
    if !path.exists() {
        return Ok(Accumulator::default());
    }
    let content = fs::read_to_string(path)?;
    if content.trim().is_empty() {
        return Ok(Accumulator::default());
    }
    json::json_parse_accumulator(&content)
}

fn merge_accumulator(acc: &mut Accumulator, scan: &ScanResult) {
    let now = iso_now();

    // Build map of current pending edges by (target, bucket)
    let mut current_keys = HashSet::new();
    for bt in &scan.broken_targets {
        current_keys.insert((bt.target.clone(), EdgeBucket::Broken));
    }
    for at in &scan.archived_targets {
        current_keys.insert((at.target.clone(), EdgeBucket::Archived));
    }

    // Update existing pending: refresh last_seen, merge sources
    for pending in &mut acc.pending {
        let key = (pending.target.clone(), pending.bucket);
        if current_keys.contains(&key) {
            // Find the scan entry to merge sources
            if pending.bucket == EdgeBucket::Broken {
                if let Some(bt) = scan.broken_targets.iter().find(|b| b.target == pending.target) {
                    // Merge sources
                    for s in &bt.sources {
                        if !pending.sources.contains(s) {
                            pending.sources.push(s.clone());
                        }
                    }
                    pending.last_seen = now.clone();
                    pending.attempts = bt.attempts;
                }
            } else if pending.bucket == EdgeBucket::Archived {
                if let Some(at) = scan.archived_targets.iter().find(|a| a.target == pending.target) {
                    for s in &at.sources {
                        if !pending.sources.contains(s) {
                            pending.sources.push(s.clone());
                        }
                    }
                    pending.last_seen = now.clone();
                }
            }
        }
    }

    // Add new pending from scan
    for bt in &scan.broken_targets {
        if !acc.pending.iter().any(|p| p.target == bt.target && p.bucket == EdgeBucket::Broken) {
            acc.pending.push(PendingEdge {
                target: bt.target.clone(),
                bucket: EdgeBucket::Broken,
                sources: bt.sources.clone(),
                first_seen: now.clone(),
                last_seen: now.clone(),
                archive_path: None,
                archive_date: None,
                hint: None,
                attempts: bt.attempts,
            });
        }
    }
    for at in &scan.archived_targets {
        if !acc.pending.iter().any(|p| p.target == at.target && p.bucket == EdgeBucket::Archived) {
            acc.pending.push(PendingEdge {
                target: at.target.clone(),
                bucket: EdgeBucket::Archived,
                sources: at.sources.clone(),
                first_seen: now.clone(),
                last_seen: now.clone(),
                archive_path: Some(at.archive_path.clone()),
                archive_date: Some(at.archive_date.clone()),
                hint: None,
                attempts: 0,
            });
        }
    }

    // Mark auto-resolved (edges that were in pending but not in current scan)
    // We don't remove them, just add to resolved_log with action "auto_resolved"
    let current_pending_keys: HashSet<_> = acc.pending.iter()
        .filter(|p| current_keys.contains(&(p.target.clone(), p.bucket)))
        .map(|p| (p.target.clone(), p.bucket))
        .collect();

    let mut to_resolve = Vec::new();
    for p in &acc.pending {
        let key = (p.target.clone(), p.bucket);
        if !current_pending_keys.contains(&key) {
            to_resolve.push(p.clone());
        }
    }

    for p in to_resolve {
        acc.resolved_log.push(ResolvedLogEntry {
            target: p.target.clone(),
            sources: p.sources.clone(),
            bucket: p.bucket,
            resolved_at: now.clone(),
            action: "auto_resolved".to_string(),
            heir: None,
            batch_id: "auto".to_string(),
        });
    }

    // Filter pending to only those still in scan
    acc.pending.retain(|p| current_keys.contains(&(p.target.clone(), p.bucket)));
    acc.total_pending = acc.pending.len();
    acc.updated_at = now;
}

fn persist_accumulator(acc: &Accumulator, path: &Path) -> Result<(), SkillGraphError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = path.with_extension("tmp");
    let json = json::json_write_accumulator(acc);
    fs::write(&tmp_path, json)?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}

// ===== KPI DB =====

/// Read repair-priority weights from the feedback loop: how often each
/// target was seen/attempted as broken. Query mirrors the resolver writer
/// semantics: ok=0 rows (attempt, broken_seen, edit_warning) grouped by
/// target. Best-effort: any DB/schema problem yields an empty map (crawler
/// still runs — broken edges just get weight 0).
fn load_broken_attempts(db_path: &Path) -> HashMap<String, u64> {
    let mut out = HashMap::new();
    let Ok(db) = SqliteDb::open(db_path) else {
        return out;
    };
    // Migrated schema has kind/ok; a legacy crawler-created table does not.
    let has_kind = match db.query(
        "SELECT COUNT(*) FROM pragma_table_info('skill_transitions') WHERE name = 'kind'",
        &[],
    ) {
        Ok(rows) => rows
            .first()
            .and_then(|r| r.first())
            .map(|v| v.as_i64())
            .unwrap_or(0)
            > 0,
        Err(_) => false,
    };
    if !has_kind {
        return out;
    }
    let sql = "SELECT to_skill, SUM(count) FROM skill_transitions
               WHERE ok = 0 AND kind IN ('attempt', 'broken_seen', 'edit_warning')
               GROUP BY to_skill";
    if let Ok(rows) = db.query(sql, &[]) {
        for row in rows {
            if row.len() >= 2 {
                let target = row[0].as_str().to_string();
                out.insert(target, row[1].as_i64().max(0) as u64);
            }
        }
    }
    out
}

/// Sort broken targets by repair priority: transition frequency (attempts)
/// first, then how many sources point at the target, then lexicographic for
/// determinism. This is the "frequency x brokenness" impact model.
fn sorted_by_priority<'a>(targets: &'a [BrokenTarget]) -> Vec<&'a BrokenTarget> {
    let mut v: Vec<&BrokenTarget> = targets.iter().collect();
    v.sort_by(|a, b| {
        b.attempts
            .cmp(&a.attempts)
            .then_with(|| b.sources.len().cmp(&a.sources.len()))
            .then_with(|| a.target.cmp(&b.target))
    });
    v
}

fn write_crawler_stats(db_path: &Path, scan: &ScanResult, duration_ms: u64) -> Result<(), SkillGraphError> {
    let db = SqliteDb::open(db_path)?;
    let now = iso_now();
    let date = iso_now()[..10].to_string();

    // Create tables if not exist
    db.execute(
        "CREATE TABLE IF NOT EXISTS skill_crawler_runs (
            run_ts TEXT NOT NULL,
            total_edges INTEGER,
            live INTEGER,
            archived INTEGER,
            broken INTEGER,
            pending INTEGER,
            duration_ms INTEGER
        )",
    )?;

    db.execute(
        "CREATE TABLE IF NOT EXISTS skill_graph_daily (
            date TEXT PRIMARY KEY,
            total_edges INTEGER,
            live INTEGER,
            archived INTEGER,
            broken INTEGER,
            broken_priority TEXT,
            transitions_total INTEGER DEFAULT 0
        )",
    )?;

    // Idempotent migration for existing databases created before the
    // feedback loop: add the repair-priority field (JSON) and the
    // follow-transition counter when missing.
    let daily_cols: Vec<String> = db
        .query("SELECT name FROM pragma_table_info('skill_graph_daily')", &[])?
        .iter()
        .map(|row| row.first().map(|v| v.as_str().to_string()).unwrap_or_default())
        .collect();
    if !daily_cols.iter().any(|c| c == "broken_priority") {
        db.execute("ALTER TABLE skill_graph_daily ADD COLUMN broken_priority TEXT")?;
    }
    if !daily_cols.iter().any(|c| c == "transitions_total") {
        db.execute(
            "ALTER TABLE skill_graph_daily ADD COLUMN transitions_total INTEGER DEFAULT 0",
        )?;
    }

    db.execute(
        "CREATE TABLE IF NOT EXISTS skill_repairs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts TEXT NOT NULL,
            target TEXT NOT NULL,
            source TEXT,
            bucket TEXT,
            action TEXT,
            heir TEXT,
            batch_id TEXT
        )",
    )?;

    db.execute(
        "CREATE TABLE IF NOT EXISTS skill_usage_daily (
            date TEXT NOT NULL,
            skill TEXT NOT NULL,
            use_count INTEGER,
            view_count INTEGER,
            patch_count INTEGER,
            state TEXT,
            PRIMARY KEY (date, skill)
        )",
    )?;

    db.execute(
        "CREATE TABLE IF NOT EXISTS skill_transitions (
            date TEXT NOT NULL,
            from_skill TEXT,
            to_skill TEXT,
            count INTEGER DEFAULT 0,
            PRIMARY KEY (date, from_skill, to_skill)
        )",
    )?;

    // Insert crawler run
    db.execute_params(
        "INSERT INTO skill_crawler_runs (run_ts, total_edges, live, archived, broken, pending, duration_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        &[
            SqliteValue::Text(now),
            SqliteValue::Int(scan.total_edges as i64),
            SqliteValue::Int(scan.live as i64),
            SqliteValue::Int(scan.archived as i64),
            SqliteValue::Int(scan.broken as i64),
            SqliteValue::Int((scan.broken + scan.archived) as i64),
            SqliteValue::Int(duration_ms as i64),
        ],
    )?;

    // Upsert daily
    // Repair priority (frequency x brokenness): broken targets sorted by
    // how often agents saw/tried them (attempts DESC), serialized as JSON.
    let priority: Vec<&BrokenTarget> = sorted_by_priority(&scan.broken_targets);
    let priority_json = json::broken_priority_json(&priority);

    // Follow-transition volume (heat) for trend analysis; 0 when the writer
    // hasn't migrated the schema yet (query then errors — tolerated).
    let transitions_total: i64 = match db.query(
        "SELECT COALESCE(SUM(count), 0) FROM skill_transitions
         WHERE ok = 1 AND kind = 'follow'",
        &[],
    ) {
        Ok(rows) => rows
            .first()
            .and_then(|r| r.first())
            .map(|v| v.as_i64())
            .unwrap_or(0),
        Err(_) => 0,
    };

    db.execute_params(
        "INSERT INTO skill_graph_daily (date, total_edges, live, archived, broken, broken_priority, transitions_total)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(date) DO UPDATE SET
            total_edges = excluded.total_edges,
            live = excluded.live,
            archived = excluded.archived,
            broken = excluded.broken,
            broken_priority = excluded.broken_priority,
            transitions_total = excluded.transitions_total",
        &[
            SqliteValue::Text(date),
            SqliteValue::Int(scan.total_edges as i64),
            SqliteValue::Int(scan.live as i64),
            SqliteValue::Int(scan.archived as i64),
            SqliteValue::Int(scan.broken as i64),
            SqliteValue::Text(priority_json),
            SqliteValue::Int(transitions_total),
        ],
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dbg_parse_all_live_skills() {
        // with the mini-YAML parser (a failed file is silently skipped by
        // build_live_index, dropping its edges). Passes vacuously when
        // HERMES_HOME points at a profile with no skills tree.
        let config = CrawlerConfig::default();
        let mut failed: Vec<(String, String)> = Vec::new();
        for root in config.all_live_roots() {
            if !root.exists() {
                continue;
            }
            for path in walk_skills(&root, EXCLUDED_DIRS) {
                if let Err(e) = parse_skill_file(&path) {
                    failed.push((path.display().to_string(), e.to_string()));
                }
            }
        }
        assert!(
            failed.is_empty(),
            "{} skill file(s) failed to parse:\n{}",
            failed.len(),
            failed
                .iter()
                .map(|(p, e)| format!("  {p}: {e}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    #[test]
    fn dbg_dump_index() {
        // TEMP: print index in serde_probe format for diffing.
        let config = CrawlerConfig::default();
        let index = build_live_index(config.all_live_roots()).unwrap();
        let mut names: Vec<&String> = index.keys().collect();
        names.sort();
        let total: usize = index.values().map(|s| s.related_skills.len()).sum();
        println!("TOTAL_EDGES {}  INDEX_SIZE {}", total, index.len());
        for n in names {
            let s = &index[n];
            let mut rel = s.related_skills.clone();
            rel.sort();
            println!("{}\t{}", n, rel.join(","));
        }
    }

    #[test]
    fn dbg_check_missing_skills() {
        // Targeted check on the 4 skills serde finds but we don't
        let config = CrawlerConfig::default();
        let index = build_live_index(config.all_live_roots()).unwrap();
        
        let targets = [
            "dependency-usage-audit",
            "feature-design-from-codebase", 
            "google-workspace",
            "third-party-codebase-analysis",
        ];
        for t in targets {
            if let Some(s) = index.get(t) {
                println!("FOUND {}: {:?}", t, s.related_skills);
            } else {
                println!("MISSING {} (not in index)", t);
            }
        }
    }

    #[test]
    fn dbg_trace_main_skill_yaml() {
        // Debug main skill file YAML parsing for related_skills
        use crate::yaml::{parse_yaml, YamlValue};
        
        let fm = r#"metadata:
  hermes:
    tags: [audit, migration, dependency, inventory, framework-surface, planning]
    category: software-development
    related_skills: [codebase-inspection, third-party-codebase-analysis, software-development-workflows]"#;
        let v = parse_yaml(fm).unwrap();
        println!("PARSED:\n{:?}", v);
        
        // replicate parse_related_skills logic
        fn parse_yaml_tags(value: &YamlValue) -> Vec<String> {
            match value {
                YamlValue::Seq(seq) => seq
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect(),
                YamlValue::Str(s) => {
                    let s = s.trim();
                    if s.starts_with('[') && s.ends_with(']') {
                        s[1..s.len() - 1]
                            .split(',')
                            .map(|t| t.trim().trim_matches('\"').trim_matches('\'').to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    } else {
                        s.split(',')
                            .map(|t| t.trim().trim_matches('\"').trim_matches('\'').to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    }
                }
                _ => Vec::new(),
            }
        }
        
        if let Some(meta) = v.get("metadata") {
            println!("metadata: {:?}", meta);
            if let Some(hermes) = meta.get("hermes") {
                println!("hermes: {:?}", hermes);
                if let Some(rel) = hermes.get("related_skills") {
                    println!("related_skills: {:?}", rel);
                    let parsed = parse_yaml_tags(rel);
                    println!("PARSED TAGS: {:?}", parsed);
                }
            }
        }
    }

    #[test]
    fn dbg_parse_full_main_frontmatter() {
        // Test parsing the exact frontmatter of dependency-usage-audit
        use crate::yaml::parse_yaml;
        
        let fm = r#"name: dependency-usage-audit
description: >-
  Systematic inventory of every usage of a specific library, framework, or
  dependency across a codebase. Use when planning a migration, assessing
  replacement cost, or answering "what do we use from library X". Produces
  a structured report with route maps, line-level references, feature
  inventory (used vs unused), risk assessment, and a per-feature replacement
  mapping table.
version: 1.0.0
author: Hermes Agent
license: MIT
platforms: [linux, macos, windows]
metadata:
  hermes:
    tags: [audit, migration, dependency, inventory, framework-surface, planning]
    category: software-development
    related_skills: [codebase-inspection, third-party-codebase-analysis, software-development-workflows]
prerequisites: []"#;
        let v = parse_yaml(fm).unwrap();
        println!("PARSED:\n{:?}", v);
        
        if let Some(meta) = v.get("metadata") {
            println!("metadata: {:?}", meta);
            if let Some(hermes) = meta.get("hermes") {
                println!("hermes: {:?}", hermes);
                if let Some(rel) = hermes.get("related_skills") {
                    println!("related_skills: {:?}", rel);
                }
            }
        }
    }

    fn broken(target: &str, attempts: u32, sources: usize) -> BrokenTarget {
        BrokenTarget {
            target: target.to_string(),
            sources: (0..sources).map(|i| format!("src-{i}")).collect(),
            first_seen: iso_now(),
            last_seen: iso_now(),
            attempts,
        }
    }

    #[test]
    fn priority_prefers_attempts_over_source_count() {
        let targets = vec![
            broken("seen-once-by-five", 1, 5),
            broken("seen-five-times", 5, 1),
        ];
        let sorted = sorted_by_priority(&targets);
        assert_eq!(sorted[0].target, "seen-five-times");
    }

    #[test]
    fn priority_tie_broken_by_lexicographic() {
        let targets = vec![broken("beta", 4, 1), broken("alpha", 4, 1)];
        let sorted = sorted_by_priority(&targets);
        assert_eq!(sorted[0].target, "alpha");
    }

    #[test]
    fn load_broken_attempts_reads_ok_zero_rows() {
        let path = std::env::temp_dir().join(format!("st_test_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let db = SqliteDb::open(&path).unwrap();
            db.execute(
                "CREATE TABLE skill_transitions (date TEXT, from_skill TEXT, to_skill TEXT,
                 kind TEXT, ok INTEGER, count INTEGER)",
            )
            .unwrap();
            db.execute(
                "INSERT INTO skill_transitions VALUES
                 ('2026-08-05','a','ghost-x','broken_seen',0,3),
                 ('2026-08-05','b','ghost-x','attempt',0,2),
                 ('2026-08-05','a','good','follow',1,9)",
            )
            .unwrap();
        }

        let attempts = load_broken_attempts(&path);
        assert_eq!(attempts.get("ghost-x"), Some(&5)); // 3 + 2
        assert_eq!(attempts.contains_key("good"), false);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn load_broken_attempts_empty_on_legacy_schema() {
        let path = std::env::temp_dir().join(format!("st_legacy_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let db = SqliteDb::open(&path).unwrap();
            db.execute(
                "CREATE TABLE skill_transitions (date TEXT, from_skill TEXT, to_skill TEXT, count INTEGER)",
            )
            .unwrap();
        }

        let attempts = load_broken_attempts(&path);
        assert!(attempts.is_empty());
        let _ = std::fs::remove_file(&path);
    }
}