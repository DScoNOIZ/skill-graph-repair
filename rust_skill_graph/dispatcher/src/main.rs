//! skill_graph_dispatcher — hardcode load-aware scheduler for skill graph repair.
//!
//! Reads telemetry.db + kpi.db, builds hourly profile + EMA forecast,
//! predicts idle windows, creates kanban task for model-healer when appropriate.
//!
//! Stdlib-only (zero-deps): hand-rolled JSON (common::json) and
//! FFI-to-system-libsqlite3 (common::sqlite).

use skill_graph_common::{
    epoch_to_civil, epoch_to_rfc3339, epoch_weekday_hour, iso_now, json, parse_rfc3339, unix_now,
    Accumulator, CrawlerConfig, EdgeBucket, SkillGraphError,
};
use skill_graph_common::sqlite::{SqliteDb, SqliteValue};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

const LOW_LOAD_EDGE: u32 = 20;      // calls/hour threshold for "low load"
const MIN_WINDOW_MIN: u32 = 5;      // minimum idle window (minutes) to schedule
const BATCH_THRESHOLD: usize = 5;   // min pending edges to trigger dispatch
const HORIZON_HOURS: i64 = 4;       // forecast horizon
const LOOKBACK_DAYS: i64 = 14;      // days of history for profile
const EMA_ALPHA: f64 = 0.3;         // exponential smoothing alpha

/// Tiny stdlib-only pseudo-random suffix: sub-second nanos since UNIX_EPOCH.
/// Replaces `fastrand` (zero-deps mandate); fine for task-id disambiguation.
fn nanos_suffix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0)
}

fn main() -> Result<(), SkillGraphError> {
    let config = CrawlerConfig::default();

    // Load accumulator
    let acc = load_accumulator(&config.accumulator_path)?;
    if acc.total_pending < BATCH_THRESHOLD {
        println!("dispatcher: pending={} < threshold={}, skipping", acc.total_pending, BATCH_THRESHOLD);
        return Ok(());
    }

    // Load telemetry profile + current level
    let profile = build_hourly_profile(&config.hermes_home.join("telemetry/telemetry.db"))?;
    let current_level = get_current_load_level(&config.hermes_home.join("telemetry/telemetry.db"))?;

    // Predict idle windows
    let windows = predict_idle_windows(&profile, current_level)?;

    // Decide batch
    let decision = decide_batch(acc.total_pending, &windows);
    let Some(batch) = decision else {
        println!("dispatcher: no suitable idle window, pending={}", acc.total_pending);
        return Ok(());
    };

    // Check kpi anomalies (don't interfere with active diagnostics)
    if has_open_anomalies(&config.kpi_db_path)? {
        println!("dispatcher: open anomalies in kpi.db, deferring");
        return Ok(());
    }

    // Create kanban task
    create_kanban_task(&config, &batch, &windows, acc.total_pending)?;

    println!(
        "dispatcher: created batch_id={} size={} window_min={} pending={}",
        batch.batch_id, batch.size, batch.window_min, acc.total_pending
    );

    Ok(())
}

#[derive(Debug)]
struct BatchDecision {
    batch_id: String,
    size: usize,
    window_min: u32,
    start_ts: i64, // epoch seconds
}

// ===== Telemetry Profile =====

fn build_hourly_profile(telemetry_db: &Path) -> Result<HashMap<(u32, u32), f64>, SkillGraphError> {
    let db = SqliteDb::open(telemetry_db)?;
    let cutoff_str = epoch_to_rfc3339(unix_now() - LOOKBACK_DAYS * 86400);

    let mut profile: HashMap<(u32, u32), Vec<u64>> = HashMap::new();

    let rows = db.query(
        "SELECT ts, COUNT(*) as cnt FROM tool_calls
         WHERE ts >= ?1
         GROUP BY substr(ts, 1, 13)",
        &[SqliteValue::Text(cutoff_str)],
    )?;

    for row in rows {
        let ts_str = row.first().map(|v| v.as_str().to_string()).unwrap_or_default();
        let cnt = row.get(1).map(|v| v.as_i64()).unwrap_or(0).max(0) as u64;
        // Parse timestamp like "2026-08-05T03:00:00.000+00:00"
        if let Some((_y, _mo, _da, _h, _mi, _s, secs)) = parse_rfc3339(&ts_str) {
            let (wd, hr) = epoch_weekday_hour(secs); // 0=Mon, 6=Sun
            profile.entry((wd, hr)).or_default().push(cnt);
        }
    }

    // Average
    let mut avg_profile = HashMap::new();
    for ((wd, hr), counts) in profile {
        let sum: u64 = counts.iter().sum();
        avg_profile.insert((wd, hr), sum as f64 / counts.len() as f64);
    }

    Ok(avg_profile)
}

fn get_current_load_level(telemetry_db: &Path) -> Result<f64, SkillGraphError> {
    let db = SqliteDb::open(telemetry_db)?;
    let cutoff_str = epoch_to_rfc3339(unix_now() - 6 * 3600);

    let rows = db.query(
        "SELECT COUNT(*) FROM tool_calls WHERE ts >= ?1 GROUP BY substr(ts, 1, 13) ORDER BY ts DESC",
        &[SqliteValue::Text(cutoff_str)],
    )?;
    let hourly_counts: Vec<u64> = rows
        .iter()
        .map(|r| r.first().map(|v| v.as_i64()).unwrap_or(0).max(0) as u64)
        .collect();

    if hourly_counts.is_empty() {
        return Ok(0.0);
    }

    // EMA
    let mut level = hourly_counts[0] as f64;
    for &cnt in &hourly_counts[1..] {
        level = EMA_ALPHA * cnt as f64 + (1.0 - EMA_ALPHA) * level;
    }
    Ok(level)
}

// ===== Idle Window Prediction =====

fn predict_idle_windows(
    profile: &HashMap<(u32, u32), f64>,
    current_level: f64,
) -> Result<Vec<IdleWindow>, SkillGraphError> {
    let mut windows: Vec<IdleWindow> = Vec::new();
    let now_secs = unix_now();
    let avg_profile_level = profile.values().sum::<f64>() / profile.len().max(1) as f64;

    for i in 1..=HORIZON_HOURS {
        let future_secs = now_secs + i * 3600;
        let (wd, hr) = epoch_weekday_hour(future_secs);
        let seasonal = profile.get(&(wd, hr)).copied().unwrap_or(0.0);
        let expected = seasonal * (current_level / avg_profile_level.max(1.0));

        if expected < LOW_LOAD_EDGE as f64 {
            // Check if adjacent to existing window
            if let Some(last) = windows.last_mut() {
                let diff_min = (future_secs - last.end_secs).abs() / 60;
                if diff_min <= 60 {
                    last.end_secs = future_secs;
                    continue;
                }
            }
            windows.push(IdleWindow {
                start_secs: future_secs,
                end_secs: future_secs + 3600,
                expected_calls: expected as u32,
            });
        }
    }

    // Merge adjacent, filter short
    let mut merged: Vec<IdleWindow> = Vec::new();
    for w in windows {
        if let Some(last) = merged.last_mut() {
            let diff_min = (w.start_secs - last.end_secs).abs() / 60;
            if diff_min <= 60 {
                last.end_secs = w.end_secs;
                continue;
            }
        }
        let duration = (w.end_secs - w.start_secs) / 60;
        if duration >= MIN_WINDOW_MIN as i64 {
            merged.push(w);
        }
    }

    Ok(merged)
}

#[derive(Debug)]
struct IdleWindow {
    start_secs: i64, // epoch seconds
    end_secs: i64,
    expected_calls: u32,
}

fn decide_batch(pending: usize, windows: &[IdleWindow]) -> Option<BatchDecision> {
    if windows.is_empty() {
        // Check current load directly
        return None;
    }

    // Use the longest window
    let best = windows.iter().max_by_key(|w| (w.end_secs - w.start_secs) / 60)?;
    let duration_min = ((best.end_secs - best.start_secs) / 60) as u32;

    let size = if duration_min >= 120 {
        20.max(pending.min(50))
    } else if duration_min >= 30 {
        5.max(pending.min(20))
    } else {
        2.max(pending.min(5))
    };

    let (y, mo, da, h, mi, _s) = epoch_to_civil(unix_now());
    Some(BatchDecision {
        batch_id: format!("sg-{y:04}{mo:02}{da:02}-{h:02}{mi:02}-{}", 1000 + nanos_suffix() % 9000),
        size: size.min(pending),
        window_min: duration_min,
        start_ts: best.start_secs,
    })
}

fn has_open_anomalies(kpi_db: &Path) -> Result<bool, SkillGraphError> {
    let db = SqliteDb::open(kpi_db)?;
    let count = db
        .query("SELECT COUNT(*) FROM anomalies WHERE resolved = 0", &[])?
        .first()
        .and_then(|r| r.first())
        .map(|v| v.as_i64())
        .unwrap_or(0);
    Ok(count > 0)
}

// ===== Kanban Task Creation =====

fn create_kanban_task(
    config: &CrawlerConfig,
    batch: &BatchDecision,
    windows: &[IdleWindow],
    total_pending: usize,
) -> Result<(), SkillGraphError> {
    // Build pending summary for the task body
    let acc = load_accumulator(&config.accumulator_path)?;
    let broken_count = acc.pending.iter().filter(|p| p.bucket == EdgeBucket::Broken).count();
    let archived_count = acc.pending.iter().filter(|p| p.bucket == EdgeBucket::Archived).count();

    let window_desc = if windows.is_empty() {
        "current low load".to_string()
    } else {
        let w = &windows[0];
        format!("~{} min (predicted)", (w.end_secs - w.start_secs) / 60)
    };

    // Repair priority (frequency x brokenness): broken targets first, sorted
    // by how often agents saw/tried them (attempts from skill_transitions).
    let mut broken = acc
        .pending
        .iter()
        .filter(|p| p.bucket == EdgeBucket::Broken)
        .collect::<Vec<_>>();
    broken.sort_by(|a, b| b.attempts.cmp(&a.attempts).then_with(|| a.target.cmp(&b.target)));
    let priority_lines: Vec<String> = broken
        .iter()
        .take(10)
        .map(|p| format!("- {} (attempts: {})", p.target, p.attempts))
        .collect();
    let priority_section = if priority_lines.is_empty() {
        "(no broken targets with telemetry)".to_string()
    } else {
        format!(
            "Repair priority (attempts = how often agents hit the broken edge):\n{}",
            priority_lines.join("\n")
        )
    };

    let body = format!(
        r#"SKILL-GRAPH REPAIR BATCH (id: {})
Window: {} (predicted). Batch: {} edges (priority: broken, then archived).
Accumulator: ~/.hermes/state/skill-link-errors.json
Total pending: {} (broken: {}, archived: {})

{}

Rules:
1. Analyze each edge (skill_view sources, search catalog).
2. bucket=broken: replace with heir / restore from archive (if unique knowledge) / drop edge (if stale/duplicate). [missing] — cannot be left.
3. bucket=archived: has heir -> rewrite to heir; no heir -> restore from ~/.hermes/archived-skills/; stale -> drop edge.
4. After fix, update related_skills in source SKILL.md (ONLY model-healer may edit).
5. Return outcome in statistics: kanban_comment + kpi.db skill_repairs table.
"#,
        batch.batch_id,
        window_desc,
        batch.size,
        total_pending,
        broken_count,
        archived_count,
        priority_section
    );

    // Try to use `hermes kanban create` CLI, fallback to direct sqlite
    let kanban_db = config.hermes_home.join("kanban/boards/research-institute/kanban.db");
    if kanban_db.exists() {
        create_task_via_sqlite(&kanban_db, &batch.batch_id, &body)?;
    } else {
        // Fallback: create pending-alerts JSON for main agent to pick up
        create_pending_alert(&config.hermes_home, &batch.batch_id, &body)?;
    }

    Ok(())
}

fn create_task_via_sqlite(
    kanban_db: &Path,
    batch_id: &str,
    body: &str,
) -> Result<(), SkillGraphError> {
    let db = SqliteDb::open(kanban_db)?;
    let now = unix_now();
    let task_id = format!("sg-{}", 100000 + nanos_suffix() % 900000);

    db.execute_params(
        "INSERT INTO tasks (id, title, body, assignee, status, priority, created_by, created_at, workspace_kind)
         VALUES (?1, ?2, ?3, 'curator-agent', 'ready', 50, 'dispatcher', ?4, 'scratch')",
        &[
            SqliteValue::Text(task_id),
            SqliteValue::Text(format!("Skill-Graph Repair: {batch_id}")),
            SqliteValue::Text(body.to_string()),
            SqliteValue::Int(now),
        ],
    )?;

    Ok(())
}

fn create_pending_alert(
    hermes_home: &Path,
    batch_id: &str,
    body: &str,
) -> Result<(), SkillGraphError> {
    let alert_dir = hermes_home.join("state/pending-alerts");
    fs::create_dir_all(&alert_dir)?;
    let alert_file = alert_dir.join(format!("skill-graph-{batch_id}.json"));

    let alert = json::JsonValue::Obj(vec![
        (
            "type".to_string(),
            json::JsonValue::Str("skill_graph_repair".to_string()),
        ),
        ("batch_id".to_string(), json::JsonValue::Str(batch_id.to_string())),
        (
            "title".to_string(),
            json::JsonValue::Str(format!("Skill-Graph Repair: {batch_id}")),
        ),
        ("body".to_string(), json::JsonValue::Str(body.to_string())),
        (
            "assignee".to_string(),
            json::JsonValue::Str("curator-agent".to_string()),
        ),
        ("created_at".to_string(), json::JsonValue::Str(iso_now())),
    ]);

    let tmp = alert_file.with_extension("tmp");
    fs::write(&tmp, alert.pretty())?;
    fs::rename(&tmp, alert_file)?;

    Ok(())
}

// ===== Accumulator (reuse from common) =====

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