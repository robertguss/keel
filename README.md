# ⚓ Keel Data Stack

[![CI](https://github.com/robertguss/keel-stack/actions/workflows/ci.yml/badge.svg)](https://github.com/robertguss/keel-stack/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

**Keel is one fast Rust binary for modern data work: contracts, validation, SQL trust, schema intelligence, privacy masking, spreadsheets, migrations, SQLite search, pipelines, and production ML quality — designed for both people and AI agents.**

Use the unified CLI:

```bash
keel <verb> ...
keel describe
keel doctor
```

Legacy binary names remain available as multi-call shims. `keel shims install` creates `datakeel`, `statkeel`, `auditkeel`, and the other familiar names as symlinks to the same binary.

## Why Keel

- **One binary, one contract:** consistent exit codes, errors, flags, and machine-readable output.
- **Human and agent modes:** rich terminal output interactively; zero-ANSI structured output with `--format agent`.
- **Projection built in:** use `--fields` and `--max-tokens` before or after the engine verb.
- **Live CLI discovery:** `keel describe <verb> --format agent` exposes subcommands, flags, defaults, env vars, and exit codes from the real Clap tree.
- **Local-first and zero-Python:** native Rust implementations without JVM, Common Lisp, or Python ETL dependencies.

## Quick Start

```bash
cargo build --release -p keel

keel doctor
keel describe
keel skill --install .agents/skills
keel shims install
keel completions zsh > _keel
```

Agent-oriented discovery and bounded output:

```bash
keel --format agent describe
keel describe stat --format agent
keel --format agent --fields name,version describe
keel --format agent --max-tokens 200 map sqlite:///app.db
```

The first-party Canvas Data 2 pack is available as `keel pack canvas` (legacy shim `dapkeel`) when the default `pack-canvas` feature is enabled.

### Project graph workflow

Initialize a project once, then use polymorphic commands without repeating database, rules, schema, key, or masking configuration:

```bash
keel init sqlite:///app.db --format agent
keel inspect --format agent
keel check --format agent
keel audit queries/analysis.sql --format agent
keel diff queries/v1.sql queries/v2.sql --format agent
keel twin --out twin.db --rows 200 --receipt twin.keel.html --format agent
keel twin --around customers.id=42 --hops 2 --peers 5 --out repro.db --format agent
keel fuzz queries/analysis.sql --receipt fuzz.keel.html --format agent
keel report --out dossier.keel.html --audit queries/analysis.sql --fuzz queries/analysis.sql --format agent
keel pr-gate --base main --fuzz-changed --verify-graph --github-comment pr.md --report pr.keel.html --format agent
keel query --source c=customers.csv --source o=orders.parquet "SELECT c.name, SUM(o.amount) FROM c JOIN o ON c.id=o.customer_id GROUP BY 1" --format agent
keel train churn.csv --target churned --drop id --out model.txt --receipt model.keel.html --format agent
keel explore customers.csv --format agent
keel graph verify --format agent
keel pack info canvas --format agent
```

`keel init` writes `.keel/keel.toml`, `.keel/graph.json`, and `.keel/mask.toml`. Subsequent `keel inspect`, `keel check`, `keel diff`, `keel audit`, `keel twin`, and `keel mask` invocations hydrate that project context automatically.

## Architecture Overview

```mermaid
flowchart LR
    subgraph Sources
        API["SaaS REST APIs"]
        FILES["CSV / JSONL / Parquet / Excel"]
        LEGACY["SQLite / MySQL"]
        PACKS["First-party packs"]
    end

    subgraph Ingest["Ingest, Spreadsheets & Migrate"]
        FK["fetch"]
        SHK["sheet"]
        LK["load"]
        PGK["pg"]
        LTK["lite"]
        PC["pack canvas"]
    end

    subgraph Storage["Databases"]
        PG[("PostgreSQL")]
        SQ[("SQLite + FTS5")]
    end

    subgraph Quality["Contracts, Lineage, Trust & Privacy"]
        DTK["data"]
        SQK["sql"]
        ADK["audit"]
        MK["map"]
        STK["stat"]
        MSK["mask"]
    end

    subgraph ML["ML Features, Scoring, Drift, Eval & NLP"]
        FTK["fea"]
        SCK["score"]
        DRK["drift"]
        EVK["eval"]
        TXK["text"]
    end

    RK["run (parallel DAG runner)"]

    API --> FK --> DTK --> LK --> PG
    FILES --> SHK
    SHK --> DTK
    SHK --> LTK
    SHK --> MSK
    LTK --> SQ
    LEGACY --> PGK --> PG
    PACKS --> PC --> PG
    PG --> MK
    PG --> STK
    PG --> MSK
    PG --> ADK
    PG --> FTK --> ADK
    FTK --> SCK --> DRK
    SCK --> EVK
    FILES --> TXK
    SQ --> MK
    SQ --> STK
    SQ --> MSK
    SQK -.-> PG
    RK -.-> Ingest
    RK -.-> Quality
    RK -.-> ML
```

## CLI Reference

This table is generated from the live Clap command tree. Do not edit it by hand; run `just docs-gen`.

<!-- BEGIN:KEEL_CLI_TABLE -->
| verb | legacy shim | role | subcommands |
|---|---|---|---|
| `data` | `datakeel` | ODCS contracts, validation, quarantine, diff, codegen | infer, check, diff, codegen, lint |
| `sql` | `sqlkeel` | offline SQL semantic lint, lineage, schema grounding | check, lineage, rules, schema |
| `load` | `loadkeel` | bulk-load files into PostgreSQL with COPY upserts | load, flatten |
| `fetch` | `fetchkeel` | paginated REST extraction to JSONL with watermarks | run, get, state |
| `run` | `runkeel` | parallel pipeline waves, retries, resume, audit logs | run, plan, history |
| `stat` | `statkeel` | data profiles, join health, SQL trust audits, comparison | profile, join, audit, compare |
| `map` | `mapkeel` | schema maps, ER docs, implicit joins, schema diffs | map, diff, edges, init-contracts |
| `pg` | `pgkeel` | SQLite, MySQL, and file migration into PostgreSQL | plan, migrate, verify |
| `lite` | `litekeel` | SQLite ingest, transforms, analysis, FTS5 search | insert, upsert, query, tables, schema, create-index, enable-fts, search, extract, transform, analyze, optimize |
| `mask` | `maskkeel` | deterministic PII masking with verification receipts | scan, mask, verify |
| `sheet` | `sheetkeel` | spreadsheet inspection, normalization, export, diff | inspect, export, pack, diff |
| `audit` | `auditkeel` | proof-carrying SQL analysis audits and receipts | run, check, diff |
| `score` | `scorekeel` | LightGBM scoring with exact TreeSHAP attribution | inspect, score, serve, bench |
| `drift` | `driftkeel` | ML feature, prediction, and concept drift gates | snapshot, check |
| `eval` | `evalkeel` | ML evaluation, calibration, coverage, fairness cards | binary, regress |
| `text` | `textkeel` | local zero-PII text classification and attribution | train, classify, export-browser |
| `fea` | `feakeel` | point-in-time feature compilation and leakage lint | init, validate, compile, run |

First-party packs: `keel pack canvas` (legacy shim `dapkeel`).
<!-- END:KEEL_CLI_TABLE -->

## Shared DX + AX Contract

1. **Formats:** `--format auto|human|agent|json|md` with structured machine output for agents.
2. **Projection:** `--fields customer_id,billing.total` selects top-level or nested JSON fields; `--max-tokens` bounds large payloads while preserving valid JSON.
3. **Stream separation:** stdout is payload data; diagnostics and progress stay on stderr.
4. **Exit codes:** `0` success, `1` quality/check failure, `2` operational/configuration/usage error.
5. **No interactive prompts:** every command is safe for CI and automation.
6. **Agent skill:** `keel skill` installs one compact router skill; use `keel describe <verb>` for detailed on-demand schemas.

## Universal Playbooks

### Validate a SaaS orders feed before loading it

```bash
keel data infer orders.jsonl --contract-format odcs -o orders.datacontract.yaml
keel --format agent data check orders.datacontract.yaml orders.jsonl
keel sql check sql/orders_daily.sql --format agent
keel load load orders.jsonl "$DATABASE_URL" --table staging.orders
```

### Orient on a production database and audit AI-written SQL

```bash
keel map map "$DATABASE_URL" --format agent
keel stat profile "${DATABASE_URL}#public.orders" --format agent
keel audit check --sql 'SELECT customer_id, sum(total) FROM orders GROUP BY customer_id' --format agent
keel stat audit analysis.sql --db "$DATABASE_URL" --assert 'final_rows <= base_rows'
```

### Build a local customer search and reporting workbench

```bash
keel sheet inspect billing-export.xlsx --format agent
keel sheet export billing-export.xlsx --out billing.csv
keel lite insert analytics.db billing billing.csv --pk invoice_id --alter
keel lite enable-fts analytics.db billing customer_email memo --create-triggers
keel lite search analytics.db billing 'refund invoice' --format agent
```

### Run the churn ML quality lifecycle

```bash
keel fea validate churn-features.toml --format agent
keel fea compile churn-features.toml --mode train --out churn-panel.sql
keel drift check churn-baseline.json production-batch.jsonl --format agent
keel score inspect churn-lgbm.txt --format agent
keel eval binary churn-predictions.csv --y churned --p churn_probability --format agent
```

### Use the Canvas first-party pack

```bash
keel pack list
keel pack canvas list --format agent
keel pack canvas schema --to-contract odcs --format agent
```

## Development

```bash
just fmt
just clippy
just test
just docs-gen
just docs-check
just check
```

`just check` runs formatting, Clippy, tests, and the README CLI-table drift check.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
