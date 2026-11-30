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
- `keel pack list` and `keel pack canvas ...` — use first-party packs.

Global agent workflow:

```bash
keel --format agent describe
keel --format agent --fields name,version describe
keel --format agent --max-tokens 200 map sqlite:///app.db
```

`--fields` accepts comma-separated top-level or dot-separated nested JSON fields. `--max-tokens` truncates large JSON payloads while preserving valid JSON. Both may appear before or after the engine verb.

Legacy binary names such as `statkeel`, `auditkeel`, and `dapkeel` can be symlinks to `keel`; dispatch is selected from `argv[0]`.
