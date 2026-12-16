# skill-graph-repair

[English version: README.md](./README.md) — English documentation available.

> **Код сгенерирован ИИ под контролем человека.** Проект разработан
> искусственным интеллектом под руководством и проверкой человека.
> Предоставляется «как есть» (AS IS), без каких-либо гарантий. Перед
> использованием прочитайте [DISCLAIMER.md](DISCLAIMER.md).

Нативная реализация системы ремонта Skill-Graph на Rust. Отслеживает целостность связей related_skills в файлах SKILL.md, классифицирует их как live/archived/broken и создает задачи на ремонт при превышении порога ожидающих边缘.

## Pitch

Этот система следит за целостностью графом навыков, сканируя файлы SKILL.md, классифицирует каждую related_skills edge как live/archived/broken и инициирует ремонтные батчи когда pending edges превышают порог. Нулевые внешние зависимости — только стандартная библиотека и система libsqlite3.

## Что делает

Граф навыков связывает каждый SKILL.md через related_skills. Связи ломаются когда навыки переименовываются, архивируются или удаляются. Эта система автоматически обнаруживает сломанные edges, записывает приоритеты ремонта из телеметрии переходов и создает dispatchable задачи для ремонта в периоды простоя.

- **crawler** (`skill_graph_crawler`): обходит все файлы SKILL.md в live roots (`~/.hermes/skills` + skills каждого профиля) и archive root (`~/.hermes/archived-skills`), классифицирует каждую related_skills edge как **live/archived/broken**, сливает в JSON аккумулятор (`~/.hermes/state/skill-link-errors.json`), записывает статистику запуска в `kpi.db`.
- **dispatcher** (`skill_graph_dispatcher`): читает `telemetry.db` + `kpi.db`, строит профиль вызовов weekday×hour + EMA forecast, прогнозирует периоды простоя, и когда pending edges >= `BATCH_THRESHOLD` создает kanban задачу для curator-agent по запуску батча ремонта.

## Архитектура

| Компонент | Назначение |
|-----------|------------|
| `common` | Общие типы: JSON парсер, SQLite FFI, YAML frontmatter, walk_skills |
| `crawler` | Сканирует roots, классифицирует edges, записывает статистику |
| `dispatcher` | Строит профиль нагрузки, прогнозирует простоя, создает kanban задачи |

### ASCII flow

```
┌─────────────────────┐        ┌─────────────────────┐
│   SKILL.md файлы    │  scan  │   skill_graph_crawler│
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

## Особенности

- Нулевых зависимостей Rust binary (только stdlib + система libsqlite3)
- Сканирует live roots (`~/.hermes/skills` + профильные skills) + archive root
- Классифицирует related_skills edges как **live**, **archived** или **broken**
- Persistent accumulator JSON (`skill-link-errors.json`)
- KPI database с daily stats и repair priority
- EMA-based load forecasting для idle window prediction
- Настраиваемые пороги для детектирования low-load и инициирования батчей
- Создание kanban задач или fallback pending-alert

## Porogи / tuning constants

| Constant               | Value | Meaning                                          |
|------------------------|-------|--------------------------------------------------|
| `LOW_LOAD_EDGE`        | 20    | calls/hour below which it's "low load"           |
| `MIN_WINDOW_MIN`       | 5     | min idle window length (min) to schedule          |
| `BATCH_THRESHOLD`      | 5     | min pending edges to trigger a dispatch           |
| `HORIZON_HOURS`        | 4     | forecast horizon (h)                              |
| `LOOKBACK_DAYS`        | 14    | telemetry history used for the profile            |
| `EMA_ALPHA`            | 0.3   | exponential-smoothing alpha                       |

## Требования

- **Rust**: `rustc` версии 1.97 или позднее (в этом репозитории нет pin'а rust-toolchain.txt — используйте последнюю стабильную версию из rustup). В коде нет pin'а версии — любой recent stable Rust build успешно завершается. Если файла rust-toolchain нет, предполагайте Rust stable.
- **Системная библиотека**: `libsqlite3-dev` должна быть установлена; binary связывается с системной libsqlite3.so — bundled C library отсутствует, что держит размер бинарков маленькими.

## Build

```sh
cd rust_skill_graph
cargo build --release
```

[profile.release] задает `opt-level="z"`, `lto=true`, `codegen-units=1`, `panic="abort"`, `strip=true` (корневая workspace). Измеренные размеры бинарков на современном x86-64 Linux с Rust stable:

- `target/release/skill_graph_crawler`   → **~619 KB** (historical: размеры варьируются в зависимости от версии toolchain/libsqlite3; старый README сообщал ~1.65 MB → ~619 KB)
- `target/release/skill_graph_dispatcher`→ **~475 KB** (historical: старый README сообщал ~1.49 MB → ~475 KB)

*Примечание: Сообщаемые размеры — исторические бенчмарки; actual sizes зависят от платформы компиляции и версии системной библиотеки.*

## Configuration

В следующих переменных окружения читается конфиг (с ссылками на файл:строчку):

| Переменная          | Default | Location                              |
|---------------------|---------|---------------------------------------|
| `SKILL_GRAPH_HOME`  | —       | `common/src/lib.rs:370` — новая primary |
| `HERMES_HOME`       | `$HOME/.hermes` | `common/src/lib.rs:370` — fallback |
| `HOME`              | system default | `common/src/lib.rs:372` — fallback |
| `SKILL_GRAPH_HOME` приоритетнее `HERMES_HOME` |

`CrawlerConfig::default()` в `common/src/lib.rs:370-398` разрешает домашний каталог так:

1. `std::env::var("SKILL_GRAPH_HOME")` — если задан, использует этот путь
2. `std::env::var("HERMES_HOME")` — если задан, использует этот путь (exist behavior)
3. `std::env::var("HOME")` — fallback до системного дома
4. `.hermes` — если ни одна env переменная не задана, использует `.hermes` относительно CWD

Все производные пути (live roots, archive root, accumulator, KPI DB) вычисляются относительно этого домашнего каталога.

## Использование

```sh
# Запуск crawler
skill_graph_crawler

# Вывод формата (PCOMP style):
# crawler: N edges, live=X archived=Y broken=Z acc_total=W duration_ms=M

# Запуск dispatcher
skill_graph_dispatcher

# Создает kanban задачу когда pending edges >= BATCH_THRESHOLD (5)
```

## Install

```sh
cd rust_skill_graph
cargo build --release

# Copy binaries to HERMES bin dir
cp target/release/skill_graph_crawler    ~/.hermes/bin/
cp target/release/skill_graph_dispatcher ~/.hermes/bin/

# Cron wrappers live at ~/.hermes/scripts/skill-graph-*.sh
# и вызывают ~/.hermes/bin/skill_graph_* напрямую (изменений пути не требуется).
```

## Cron example (generic)

```sh
# Запуск crawler каждый час
0 * * * * ~/.hermes/bin/skill_graph_crawler >> ~/.hermes/logs/skill-graph-crawler.log 2>&1

# Запуск dispatcher каждые 2 часа
0 */2 * * * ~/.hermes/bin/skill_graph_dispatcher >> ~/.hermes/logs/skill-graph-dispatcher.log 2>&1
```

## Структура проекта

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
    │       ├── json.rs     ← минимальный zero-deps JSON value/parser/serializer
    │       ├── lib.rs      ← типы, CrawlerConfig, walk_skills, classification
    │       └── sqlite.rs     ← zero-deps FFI wrapper вокруг system libsqlite3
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

## Ограничения

- Zero-deps only; no `serde`, no `serde_json`, no `serde_yaml`, no `fastrand` — larger code footprint чем crate-based alternatives
- YAML parser обрабатывает только подмножество frontmatter SKILL.md; нестандартные конструкции YAML могут silently игнорироваться
- Category-edge resolution (на основе имени директории) best-effort; qualified names вида `cat/skill` требуют чтобы target skill имел соответствующее поле `category`
- Нет веб- или удаленного подключения; все данные должны находиться локально под HERMES_HOME
- Dispatcher требует предварительно заполненных `telemetry.db` и `kpi.db` для полезных forecast'ов; поведение при cold-start использует значения по умолчанию
- Размеры бинарков зависят от платформы; figurs ~619 KB / ~475 KB — исторические benchmarks, а не гарантии

## Лицензия

MIT · см. также [DISCLAIMER.md](DISCLAIMER.md) — код сгенерирован ИИ под
контролем человека, предоставляется «как есть», без гарантий.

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