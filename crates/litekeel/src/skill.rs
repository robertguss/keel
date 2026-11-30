use crate::error::{LitekeelError, Result};
use std::path::Path;

pub const SKILL_MD: &str = r#"---
name: litekeel
description: Blazing-fast, single-binary Rust drop-in for sqlite-utils: ingest CSV/TSV/JSON/JSONL/Parquet into SQLite with schema inference, --alter, --flatten, upserts, FTS5 full-text search, lookup table extraction, atomic table transforms, and analysis (DX + AX).
---

# litekeel — SQLite Swiss-Army CLI Agent Skill

## Identity & Output Contract
- **Zero Python / zero system SQLite required:** Bundled SQLite with FTS5 compiled into one fast Rust binary.
- **Output contract:** Pass `--format agent` (or `json`, `jsonl`, `csv`, `tsv`). `stdout` is strictly data; `stderr` is diagnostics only.
- **Exit codes:** `0` = success · `2` = SQLite, I/O, input parse, or config error.

## High-Leverage Recipes
```bash
# 1. Ingest messy JSONL/CSV/Parquet into SQLite (auto-schema + flatten + PK)
litekeel insert app.db events events.jsonl --pk id --flatten --alter --format agent

# 2. True SQLite UPSERT (updates only provided columns)
litekeel upsert app.db users users_patch.jsonl --pk id --alter --format agent

# 3. Enable FTS5 full-text search with automatic sync triggers + search BM25
litekeel enable-fts app.db articles title body --create-triggers --tokenize porter
litekeel search app.db articles "reformed theology" --limit 10 --format jsonl

# 4. Normalize repeated columns into a lookup table + FK
litekeel extract app.db courses department --table departments --format agent

# 5. Atomic schema refactor (rename/drop/retype/set PK)
litekeel transform app.db users --rename full_name:name --drop legacy_col --type score:REAL

# 6. Inspect, query & optimize
litekeel tables app.db --format agent
litekeel analyze app.db users --format agent
litekeel query app.db "SELECT * FROM users LIMIT 5" --format jsonl
litekeel optimize app.db
```

## Command Matrix
| Command | Purpose |
|---|---|
| `insert` / `upsert` | Fast batched ingest of CSV, TSV, JSON, JSONL, Parquet (or `-` stdin) with `--pk`, `--alter`, `--flatten`, `--replace`, `--ignore` |
| `query` | Read-only SQL query returning `human`, `agent`, `json`, `jsonl`, `csv`, or `tsv` |
| `tables` / `schema` | Inspect tables, row counts, PKs, FTS5 status, and DDL |
| `create-index` | Add B-tree or UNIQUE indexes |
| `enable-fts` / `search` | Configure FTS5 full-text search + sync triggers and run BM25-ranked queries |
| `extract` | Normalize repeated columns into a separate lookup table + FK atomically |
| `transform` | Atomic table rebuild (`--rename`, `--drop`, `--type`, `--pk`, `--not-null`) |
| `analyze` / `optimize` | Per-column stats (nulls/distinct/min/max/top-5) + `FTS5 optimize` + `ANALYZE` + `VACUUM` |
| `skill` | Print or install this `SKILL.md` (`--install <dir>`) |
"#;

pub fn install_skill(dir: &Path) -> Result<String> {
    let target_dir = dir.join("litekeel");
    std::fs::create_dir_all(&target_dir)
        .map_err(|e| LitekeelError::io(e, &target_dir.display().to_string()))?;
    let target_file = target_dir.join("SKILL.md");
    std::fs::write(&target_file, SKILL_MD)
        .map_err(|e| LitekeelError::io(e, &target_file.display().to_string()))?;
    Ok(target_file.display().to_string())
}
