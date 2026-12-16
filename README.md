# skill-graph-repair

[Русская версия: README.ru.md](./README.ru.md) — Russian version available.

> **AI-generated code under human control.** This project was developed by
> artificial intelligence under human direction and review. It is provided
> "AS IS", without warranty of any kind. Read [DISCLAIMER.md](DISCLAIMER.md)
> before use.

Native Rust implementation of the Skill-Graph repair system. Detects and schedules
automatic repair of broken `related_skills` edges across `SKILL.md` files in live roots
and archived roots, with idle-window-aware dispatch.

## Pitch

This system monitors skill graph integrity by scanning `SKILL.md` files, classifying
every `related_skills` edge as live/archived/broken, and triggering repair batches
when pending edges exceed a threshold. Zero external dependencies — only stdlib and
the system `libsqlite3` library.

## What it does

The skill graph links every `SKILL.md` via `related_skills`. Links break when skills
are renamed, archived, or deleted. This system detects broken edges, records repair
priorities from transition telemetry, and creates dispatchable repair tasks during
idle windows.

- **crawler** (`skill_graph_crawler`): walks all `SKILL.md` files in live roots
  (`~/.hermes/skills` + each profile's `skills/`) and archive root
  (`~/.hermes/archived-skills`), classifies every `related_skills` edge into
  **live/archived/broken**, merges into the JSON accumulator
  (`~/.hermes/state/skill-link-errors.json`), writes per-run stats to `kpi.db`.
- **dispatcher** (`skill_graph_dispatcher`): reads `telemetry.db` + `kpi.db`, builds a
  weekday×hour call profile + EMA forecast, predicts idle windows, and when pending
  edges ≥ `BATCH_THRESHOLD` creates a kanban task for the curator-agent to run a repair batch.

## Architecture

| Component      | Purpose                                                              |
|----------------|----------------------------------------------------------------------|
| `common`       | Shared types: JSON parser, SQLite FFI, YAML frontmatter, skill walking |
| `crawler`      | Scans roots, classifies edges, writes accumulator + KPI stats          |
| `dispatcher`   | Builds load profile, forecasts idle windows, creates kanban tasks        |

### ASCII flow

```
┌─────────────────────┐        ┌─────────────────────┐
│   SKILL.md files    │  scan  │   skill_graph_crawler│
│  (live + archive)   ├────────→│  classify edges      │
└─────────────────────┘        └─────────────────────┘
                                           │
                                           ▼
                                      ┌─────────────────────┐
                                      │  skill-link-errors.json│
                                      │      kpi.db           │
                                      └─────────────────────┘
                                           │
                                           ▼
                                      ┌─────────────────────┐
                                      │ skill_graph_dispatcher│
                                      │  telemetry.db + kpi.db│
                                      │  idle windows + EMA   │
                                      └─────────────────────┘
                                           │
                                           ▼
                              ┌───────────────────────┐
                              │ kanban task / alert   │
                              └───────────────────────┘
```

## Features

- Zero-dependencies Rust binary (stdlib only + system libsqlite3)
- Crawl live roots (`~/.hermes/skills` + profile skills) + archive root
- Classify `related_skills` edges as **live**, **archived**, or **broken**
- Accumulator JSON with persistent state (`skill-link-errors.json`)
- KPI database with daily stats and repair priority
- EMA-based load forecasting for idle window prediction
- Configurable thresholds for low-load detection and batch triggering
- Kanban task creation or pending-alert fallback

## Thresholds / tuning constants

| Constant               | Value | Meaning                                          |
|------------------------|-------|--------------------------------------------------|
| `LOW_LOAD_EDGE`        | 20    | calls/hour below which it's "low load"           |
| `MIN_WINDOW_MIN`       | 5     | min idle window length (min) to schedule          |
| `BATCH_THRESHOLD`      | 5     | min pending edges to trigger a dispatch           |
| `HORIZON_HOURS`        | 4     | forecast horizon (h)                              |
| `LOOKBACK_DAYS`        | 14    | telemetry history used for the profile            |
| `EMA_ALPHA`            | 0.3   | exponential-smoothing alpha                       |

## Prerequisites

- **Rust**: `rustc` 1.97 or later (not pinned in this repo; use latest stable from
  `rustup`). The codebase contains no `rust-toolchain.txt` pin — any recent stable
  Rust build succeeds. If no `rust-toolchain` file is present, assume Rust stable.
- **System library**: `libsqlite3-dev` must be installed; the binary links
  against the system `libsqlite3.so` — no bundled C library, which keeps binary
  sizes small.

## Build

```sh
cd rust_skill_graph
cargo build --release
```

`[profile.release]` enforces `opt-level="z"`, `lto=true`, `codegen-units=1`,
`panic="abort"`, `strip=true` (workspace root). Measured binary sizes on
modern x86-64 Linux with Rust stable:

- `target/release/skill_graph_crawler`   → **~619 KB** (historical: sizes vary
  with toolchain/libsqlite3 version; the old README reported ~1.65 MB → ~619 MB)
- `target/release/skill_graph_dispatcher`→ **~475 KB** (historical: old
  README reported ~1.49 MB → ~475 KB)

*Note: Reported sizes are historical benchmarks; actual sizes depend on the
compiled platform and system library versions.*

## Configuration

The following environment variables are read in the code (with file:line references):

| Variable          | Default | Location                              |
|-------------------|---------|---------------------------------------|
| `SKILL_GRAPH_HOME`| —       | `common/src/lib.rs:370` — new primary     |
| `HERMES_HOME`     | `$HOME/.hermes` | `common/src/lib.rs:370` — fallback |
| `HOME`            | system default | `common/src/lib.rs:372` — fallback |
| `SKILL_GRAPH_HOME` takes priority over `HERMES_HOME` |

The `CrawlerConfig::default()` in `common/src/lib.rs:370-398` resolves the home
directory as:

1. `std::env::var("SKILL_GRAPH_HOME")` — if set, uses this path
2. `std::env::var("HERMES_HOME")` — if set, uses this path (existing behaviour)
3. `std::env::var("HOME")` — falls back to system home
4. `.hermes` — if neither env var is set, uses `.hermes` relative to CWD

All derived paths (live roots, archive root, accumulator, KPI DB) are then
computed relative to this home directory.

## Usage

```sh
# Run the crawler
skill_graph_crawler

# Output format (PCOMP style):
# crawler: N edges, live=X archived=Y broken=Z acc_total=W duration_ms=M

# Run the dispatcher
skill_graph_dispatcher

# Creates a kanban task when pending edges >= BATCH_THRESHOLD (5)
```

## Install

```sh
cd rust_skill_graph
cargo build --release

# Copy binaries to HERMES bin dir
cp target/release/skill_graph_crawler    ~/.hermes/bin/
cp target/release/skill_graph_dispatcher ~/.hermes/bin/

# Cron wrappers live at ~/.hermes/scripts/skill-graph-*.sh
# and call ~/.hermes/bin/skill_graph_* directly (no path changes required).
```

## Cron example (generic)

```sh
# Run crawler every hour
0 * * * * ~/.hermes/bin/skill_graph_crawler >> ~/.hermes/logs/skill-graph-crawler.log 2>&1

# Run dispatcher every 2 hours
0 */2 * * * ~/.hermes/bin/skill_graph_dispatcher >> ~/.hermes/logs/skill-graph-dispatcher.log 2>&1
```

## Project structure tree

```
skill-graph-repair/
├── .gitignore
├── LICENSE
├── README.md
├── README.ru.md
└── rust_skill_graph/
    ├── Cargo.lock
    ├── Cargo.toml (workspace root)
    ├── common/
    │   ├── Cargo.toml
    │   └── src/
    │       ├── json.rs     ← minimal zero-deps JSON value/parser/serializer
    │       ├── lib.rs      ← types, CrawlerConfig, walk_skills, classification
    │       └── sqlite.rs     ← zero-deps FFI wrapper around system libsqlite3
    ├── crawler/
    │   ├── Cargo.toml
    │   └── src/
    │       ├── main.rs     ← entry: build indexes, scan, classify, merge, stats
    │       └── yaml.rs      ← mini YAML frontmatter parser
    └── dispatcher/
        ├── Cargo.toml
        └── src/
            └── main.rs     ← entry: load profile, EMA forecast, idle windows,
                               create kanban task
```

## Limitations

- Zero-deps only; no `serde`, no `serde_json`, no `serde_yaml`, no `fastrand`
  — larger code footprint than crate-based alternatives
- YAML parser handles the SKILL.md frontmatter subset only; non-standard YAML
  constructs may be silently ignored
- Category-edge resolution (directory-name-based) is best-effort; qualified names
  like `cat/skill` require the target skill to have a matching `category` field
- No web or remote connectivity; all data must reside locally under `HERMES_HOME`
- Dispatcher requires pre-populated `telemetry.db` and `kpi.db` for meaningful
  forecasts; cold-start behaviour uses defaults
- Binary sizes are platform-dependent; the ~619 KB / ~475 KB figures are historical
  benchmarks, not guarantees

## License

MIT · see also [DISCLAIMER.md](DISCLAIMER.md) — AI-generated code under human
control, provided "AS IS", without warranty of any kind.

Copyright (c) 2026 DScoNOIZ

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.