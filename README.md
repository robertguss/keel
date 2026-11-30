# ⚓ Keel Data Stack

[![CI](https://github.com/robertguss/keel-stack/actions/workflows/ci.yml/badge.svg)](https://github.com/robertguss/keel-stack/actions/workflows/ci.yml)
[![Docs](https://img.shields.io/badge/docs-keel.robertguss.com-38bdf8.svg)](https://keel.robertguss.com/)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Sponsor](https://img.shields.io/badge/sponsor-robertguss.com-f59e0b.svg)](https://robertguss.com/sponsors)

**Keel is one fast Rust binary for modern data work: contracts, SQL trust & adversarial fuzzing, schema graphs, zero-PII production twins, universal SQL querying, spreadsheets, migrations, SQLite search, pipelines, and pure-Rust ML — designed for both people (DX) and AI agents (AX).**

Documentation & live interactive demos: **[keel.robertguss.com](https://keel.robertguss.com/)**

```bash
keel init sqlite:///app.db --format agent
keel inspect --format agent
keel check --format agent
keel audit queries/analysis.sql --format agent
keel twin --out twin.db --rows 200 --receipt twin.keel.html --format agent
keel fuzz queries/analysis.sql --format agent
keel pr-gate --base main --fuzz-changed --verify-graph --format agent
```

Legacy binary names (`datakeel`, `statkeel`, `auditkeel`, `mapkeel`, etc.) remain supported as multi-call `argv[0]` symlinks via `keel shims install`.

## Why Keel

- **One binary, one contract:** 18 engines plus unified hub workflows (`init`, `inspect`, `diff`, `check`, `twin`, `fuzz`, `query`, `train`, `explore`, `report`, `pr-gate`) under identical exit codes, error envelopes, and flags.
- **Shared `.keel/` project graph:** initialize once with `keel init`; subsequent commands hydrate database URLs, schema catalogs, inferred normalized FKs, primary keys, domain rules, and PII masking rules automatically.
- **Human and agent modes:** rich terminal output interactively; compact zero-ANSI JSON with `--format agent`, dot-path `--fields`, and token-bounded `--max-tokens`.
- **Live CLI discovery:** `keel describe <verb> --format agent` emits exact subcommands, flags, defaults, and env vars straight from Clap.
- **Local-first and zero-Python:** native Rust implementations replacing JVM (`SchemaSpy`), Common Lisp (`pgloader`), and Python ETL/ML containers.

## Quick Install

```bash
# Prebuilt release binary + legacy shims (macOS & Linux x86_64/arm64)
curl -fsSL https://raw.githubusercontent.com/robertguss/keel-stack/main/scripts/install.sh | bash

# Or install via Cargo from source
git clone https://github.com/robertguss/keel-stack
cd keel-stack
./scripts/install.sh --method local

# Verify binary, engines, packs, and shims
keel doctor

# Install the compact AI agent router skill & shell completions
keel skill --install .agents/skills
keel completions zsh > _keel
```

A Homebrew formula template is also maintained in [packaging/homebrew/keel.rb](packaging/homebrew/keel.rb).

The first-party Canvas Data 2 pack is enabled by default as `keel pack canvas` (legacy shim `dapkeel`). Build a lean core-only binary with `cargo build --release -p keel --no-default-features`.

## Unified Hub Commands

| Command | Purpose |
|---|---|
| `keel init [DB_URL]` | Initialize `.keel/keel.toml`, deterministic `.keel/graph.json`, and `.keel/mask.toml` |
| `keel graph <show\|refresh\|verify>` | Inspect, refresh, or drift-verify the project data graph |
| `keel inspect [TARGET]` | Polymorphically inspect project graphs, DBs, SQL, Excel/ODS, contracts, LightGBM models, `.keel.html` receipts, and datasets |
| `keel diff <A> <B>` | Polymorphically diff SQL queries, schemas, spreadsheets, contracts, drift baselines, and datasets |
| `keel check [PATH]` | Fast in-process offline gate across contracts, graph-grounded SQL, feature specs, and pipelines |
| `keel audit <FILE.sql\|--query>` | Unified SQLite + PostgreSQL proof-carrying SQL auditor with `.keel/` hydration |
| `keel twin [SOURCE] --out <TWIN.db>` | Create or verify zero-PII, edge-case-preserving production twins and `--around <table>.<col>=<val>` N-hop bug-repro DBs |
| `keel fuzz <FILE.sql\|--query>` | Adversarially fuzz SQL queries in an isolated sandbox for NULL collapse, join fanout, zero-division, and case/whitespace drift |
| `keel report --out <FILE.keel.html>` | Generate a self-contained offline `.keel.html` project quality & trust dossier |
| `keel pr-gate [--base main]` | Single-command CI / PR quality gate with git diff detection, `--verify-graph`, `--fuzz-changed`, and Markdown PR comments |
| `keel query [SOURCE] <SQL>` | Federated read-only SQL across CSV, TSV, JSONL, Parquet, Excel/ODS, SQLite, and PostgreSQL with `--out` export |
| `keel train <DATA> --target <COL>` | Pure-Rust leaf-wise GBDT trainer (binary & regression) exporting LightGBM v4 `.txt` directly scorable by `keel score` with exact TreeSHAP |
| `keel explore [SOURCE]` | Interactive terminal explorer (`tables`, `schema`, `head`, `stats`, SQL) or structured snapshot in `--format agent` |
| `keel describe [verb]` | Live Clap command tree introspection (`--format agent\|json\|md\|human`) |
| `keel skill [--install DIR]` | Print or install the compact unified agent router `SKILL.md` |
| `keel shims <install\|status\|uninstall>` | Manage multi-call legacy binary symlinks (`datakeel`, `statkeel`, etc.) |
| `keel completions <shell>` | Generate `bash`, `zsh`, `fish`, or `powershell` completion scripts |
| `keel doctor` | Report binary path, enabled packs, core engines, and shim health |
| `keel pack <list\|info\|canvas>` | List, inspect, or dispatch first-party packs |

## Architecture Overview

```mermaid
flowchart LR
    subgraph Sources
        API["SaaS REST APIs"]
        FILES["CSV / JSONL / Parquet / Excel"]
        LEGACY["SQLite / MySQL"]
        PACKS["First-party packs"]
    end

    subgraph Hub["Unified Keel Hub (.keel/graph.json)"]
        HUB_INIT["init / graph / inspect / diff / check"]
        HUB_TRUST["audit / fuzz / twin / report / pr-gate"]
        HUB_WORK["query / train / explore"]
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

    subgraph ML["ML Features, Training, Scoring, Drift, Eval & NLP"]
        FTK["fea"]
        SCK["score"]
        DRK["drift"]
        EVK["eval"]
        TXK["text"]
    end

    RK["run (parallel DAG runner)"]

    API --> FK --> DTK --> LK --> PG
    FILES --> SHK --> DTK
    SHK --> LTK --> SQ
    LEGACY --> PGK --> PG
    PACKS --> PC --> PG
    PG --> HUB_INIT
    SQ --> HUB_INIT
    HUB_INIT --> HUB_TRUST
    FILES --> HUB_WORK
    PG --> MK & STK & MSK & ADK
    SQ --> MK & STK & MSK & ADK
    PG --> FTK --> SCK --> DRK & EVK
    FILES --> TXK
    SQK -.-> PG
    RK -.-> Ingest & Quality & ML
```

## Core Engine Reference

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

1. **Formats:** `--format auto|human|agent|json|md` with compact zero-ANSI JSON for `--format agent`.
2. **Projection:** `--fields customer_id,billing.total` projects top-level or nested JSON fields; `--max-tokens` bounds large payloads while preserving valid JSON.
3. **Stream separation:** stdout is payload data; diagnostics and progress stay on stderr.
4. **Exit codes:** `0` success, `1` quality/audit/drift/fuzz failure, `2` operational/configuration/usage error.
5. **Automation-safe:** no interactive confirmation prompts (`[y/N]`); `keel explore` switches automatically to a structured snapshot when piped or called with `--format agent`.
6. **Agent skill:** `keel skill --install .agents/skills` installs one compact router skill; agents call `keel describe <verb> --format agent` on demand.

## Universal Playbooks

### 1. Project graph, SQL trust, adversarial fuzzing, and PR gate

```bash
keel init "$DATABASE_URL" --format agent
keel check --format agent
keel audit queries/revenue.sql --format agent
keel fuzz queries/revenue.sql --receipt fuzz.keel.html --format agent
keel pr-gate --base main --verify-graph --fuzz-changed --github-comment pr.md --report pr.keel.html --format agent
```

### 2. Zero-PII production twins and bug-repro databases

```bash
# Edge-case-preserving stratified twin with zero-leak receipt
keel twin --out twin.db --rows 250 --receipt twin.keel.html --format agent

# Surgical 2-hop bug-repro DB around a single customer (follows declared + implicit FKs)
keel twin --around customers.id=42 --hops 2 --peers 5 --out repro.db --format agent

# Inspect any .keel.html receipt programmatically
keel inspect twin.keel.html --format agent
```

### 3. Federated SQL across CSV, Parquet, Excel, and databases

```bash
keel query \
  --source customers=customers.csv \
  --source orders=orders.parquet \
  --source tiers=pricing.xlsx#Tiers \
  "SELECT c.name, SUM(o.amount) AS gross FROM customers c JOIN orders o ON c.id = o.customer_id GROUP BY 1 ORDER BY gross DESC" \
  --out summary.csv --format agent
```

### 4. Pure-Rust tabular ML lifecycle (train → score + TreeSHAP → eval → drift)

```bash
keel train churn.csv --target churned --drop id --out churn_lgbm.txt --receipt model_card.keel.html --format agent
keel score score churn_lgbm.txt live_batch.csv --id-col id --shap --out scored.jsonl --format agent
keel eval binary scored.jsonl --y churned --p score --format agent
keel drift check baseline.json live_batch.csv --format agent
```

## Migrating from the 18 Standalone Repositories

The 18 standalone Keel repositories (`datakeel`, `sqlkeel`, `loadkeel`, `fetchkeel`, `runkeel`, `dapkeel`, `statkeel`, `mapkeel`, `pgkeel`, `litekeel`, `maskkeel`, `sheetkeel`, `auditkeel`, `scorekeel`, `driftkeel`, `evalkeel`, `textkeel`, `feakeel`) have been consolidated into this Cargo workspace monorepo under `crates/*` and `packs/keel-canvas`.

- **New usage:** replace `<tool> ...` with `keel <verb> ...` (for example `statkeel profile ...` → `keel stat profile ...`, `dapkeel list` → `keel pack canvas list`).
- **Drop-in compatibility:** run `keel shims install` so existing scripts invoking `datakeel`, `statkeel`, `auditkeel`, etc. continue working transparently via `argv[0]` dispatch.

## Development

```bash
just fmt
just clippy
just check-lean
just test
just coverage
just docs-gen
just docs-check
just check
```

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
