---
name: keel
description: Unified Keel data-stack router for validation, SQL trust, privacy, migration, spreadsheets, ML, and first-party packs.
---

# keel

Use `keel <verb> ...` for the unified data-stack CLI. Prefer `--format agent` whenever output is consumed programmatically.

Core verbs: `data`, `sql`, `load`, `fetch`, `run`, `stat`, `map`, `pg`, `lite`, `mask`, `sheet`, `audit`, `score`, `drift`, `eval`, `text`, `fea`.

Useful hub commands:

- `keel describe` — inspect the live CLI tree.
- `keel describe <verb> --format agent` — discover exact subcommands, flags, defaults, and env vars on demand.
- `keel doctor --format agent` — inspect binary, packs, engines, and shims.
- `keel shims install` — install legacy multi-call binary names.
- `keel completions <bash|zsh|fish|powershell>` — generate shell completion scripts.
- `keel pack list`, `keel pack info <name>`, and `keel pack canvas ...` — use first-party packs.
- `keel init <DB_URL>` — initialize `.keel/keel.toml`, `.keel/graph.json`, and `.keel/mask.toml` for a project.
- `keel graph show|refresh|verify` — inspect or maintain the deterministic project graph.
- `keel inspect [TARGET]` — polymorphically inspect the project graph, SQL, databases, spreadsheets, contracts, models, receipts, and datasets.
- `keel diff <A> <B>` — polymorphically diff queries, schemas, spreadsheets, contracts, drift baselines, and datasets.
- `keel check [PATH]` — run the fast offline project gate over contracts, SQL, feature specs, and pipelines.
- `keel audit <FILE.sql|--query SQL>` — audit SQLite or PostgreSQL SQL with automatic `.keel` database, rules, and graph hydration.
- `keel twin [SOURCE] --out <TWIN.db>` — create zero-PII, edge-case-preserving production twins or surgical `--around <table>.<col>=<val>` N-hop bug-repro databases with zero-leak verification and `.keel.html` receipts.
- `keel fuzz <FILE.sql|--query SQL>` — adversarially fuzz SQL queries in an isolated sandbox for NULL collapse, 1:N join fanout, division by zero, empty tables, and case/whitespace drift.
- `keel report --out <FILE.keel.html>` — generate a unified self-contained offline `.keel.html` project dossier combining graph, checks, audits, fuzz runs, and embedded receipts.
- `keel pr-gate [--base main] [--fuzz-changed] [--verify-graph]` — run the single-command CI / PR quality gate with Markdown PR comments and `.keel.html` CI artifacts.
- `keel query [SOURCE] <SQL> [--source alias=path]` — run universal read-only SQL across CSV, TSV, JSONL, Parquet, Excel/ODS, SQLite, and PostgreSQL, with `--out` export.
- `keel train <DATA> --target <COL> --out <MODEL.txt>` — train a pure-Rust LightGBM v4 GBDT model (binary or regression) directly scorable by `keel score` with exact TreeSHAP.
- `keel explore [SOURCE]` — interactively browse tables, schemas, column stats, and SQL in a TTY, or emit a structured snapshot in `--format agent`.

Global agent workflow:

```bash
keel init sqlite:///app.db --format agent
keel inspect --format agent
keel check --format agent
keel audit queries/analysis.sql --format agent
keel diff queries/v1.sql queries/v2.sql --format agent
keel --format agent --fields name,version describe
keel --format agent --max-tokens 200 map sqlite:///app.db
```

`--fields` accepts comma-separated top-level or dot-separated nested JSON fields. `--max-tokens` truncates large JSON payloads while preserving valid JSON. Both may appear before or after the engine verb.

Legacy binary names such as `statkeel`, `auditkeel`, and `dapkeel` can be symlinks to `keel`; dispatch is selected from `argv[0]`.
