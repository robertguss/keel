# AGENTS.md — Keel Tool Selection

Use the unified `keel` binary. Always pass `--format agent` (or `--format json`) when calling Keel programmatically.

Start with progressive discovery instead of memorizing flags:

```bash
keel describe --format agent
keel describe <verb> --format agent
keel describe <verb> <subcommand> --format agent
```

Use `--fields` to project JSON output and `--max-tokens` to bound large payloads. Both may appear before or after the engine verb.

| Task | Command |
|---|---|
| Initialize or inspect a project graph and hydrate `.keel` context automatically | `keel init`, `keel graph`, `keel inspect` |
| Run the fast offline project quality gate | `keel check` |
| Polymorphically diff SQL queries, schemas, contracts, spreadsheets, drift baselines, and datasets | `keel diff` |
| Create or verify zero-PII production twins and `--around` N-hop bug-repro databases | `keel twin` (`create`, `verify`) |
| Adversarially fuzz SQL queries for NULL collapse, fanout inflation, div-by-zero, and drift | `keel fuzz` |
| Generate a unified self-contained offline `.keel.html` quality and trust dossier | `keel report` |
| Run the single-command CI and pull request quality gate with PR comments and receipts | `keel pr-gate` |
| Run universal read-only SQL across CSV, JSONL, Parquet, Excel/ODS, SQLite, and PostgreSQL | `keel query` |
| Train pure-Rust LightGBM v4 GBDT models (binary/regression) directly scorable by `keel score` | `keel train` |
| Interactively explore datasets and databases or emit structured column/sample snapshots | `keel explore` |
| Validate files or tables against ODCS/TOML contracts, infer contracts, split bad rows, diff contracts, or generate schemas | `keel data` (`infer`, `check`, `diff`, `codegen`, `lint`) |
| Lint SQL offline for semantic bugs, schema grounding, migration lock safety, or column blast radius | `keel sql` (`check`, `lineage`, `rules`, `schema`) |
| Bulk-load JSONL/CSV/Parquet into PostgreSQL with `COPY` and atomic upserts | `keel load` (`load`, `flatten`) |
| Extract paginated SaaS REST APIs into JSONL with incremental watermarks | `keel fetch` (`run`, `get`, `state`) |
| Orchestrate multi-step pipelines with parallel waves, retries, resume, and audit logs | `keel run` (`run`, `plan`, `history`) |
| Profile ecommerce/SaaS data, check join cardinality, audit SQL, or compare query results | `keel stat` (`profile`, `join`, `audit`, `compare`) |
| Orient on unfamiliar Postgres/SQLite databases, generate ER documentation, discover implicit joins, or diff schemas | `keel map` (`map`, `edges`, `diff`, `init-contracts`) |
| Migrate SQLite, MySQL/MariaDB, or folders of files into PostgreSQL | `keel pg` (`plan`, `migrate`, `verify`) |
| Ingest files into SQLite, transform schemas, analyze tables, or build FTS5 search | `keel lite` (`insert`, `upsert`, `enable-fts`, `search`, `extract`, `transform`, `analyze`, `optimize`) |
| Deterministically mask customer, billing, or other PII data while preserving joins | `keel mask` (`scan`, `mask`, `verify`) |
| Inspect, normalize, export, pack, or diff Excel/ODS workbooks | `keel sheet` (`inspect`, `export`, `pack`, `diff`) |
| Audit SQL analyses with row waterfalls, join probes, grain checks, live diffs, and receipts | `keel audit` (`run`, `check`, `diff`) |
| Score LightGBM models with exact TreeSHAP or run a scoring sidecar | `keel score` (`inspect`, `score`, `serve`, `bench`) |
| Gate production feature, prediction, or concept drift | `keel drift` (`snapshot`, `check`) |
| Evaluate binary or regression/conformal predictions, calibration, capacity, and subgroup fairness | `keel eval` (`binary`, `regress`) |
| Train and run a local zero-PII text classifier with attributions | `keel text` (`train`, `classify`, `export-browser`) |
| Compile leak-free point-in-time feature panels and lint temporal leakage | `keel fea` (`init`, `validate`, `compile`, `run`) |
| Sync Instructure Canvas Data 2 through the first-party pack | `keel pack canvas` (legacy shim `dapkeel`) |

Examples use universal SaaS entities such as `customers`, `orders`, `billing`, and `churn`; adapt table and column names to the target system.
