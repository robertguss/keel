#!/usr/bin/env python3
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
README = ROOT / "README.md"
BEGIN = "<!-- BEGIN:KEEL_CLI_TABLE -->"
END = "<!-- END:KEEL_CLI_TABLE -->"


def generated_table() -> str:
    result = subprocess.run(
        ["cargo", "run", "-q", "-p", "keel", "--", "describe", "--format", "md"],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    )
    return result.stdout.strip()


def replace_table(readme: str, table: str) -> str:
    start = readme.index(BEGIN)
    end = readme.index(END, start)
    replacement = f"{BEGIN}\n{table}\n{END}"
    return readme[:start] + replacement + readme[end + len(END):]


def main() -> int:
    check = "--check" in sys.argv
    readme = README.read_text()
    updated = replace_table(readme, generated_table())
    if check:
        if updated != readme:
            print("README.md CLI table is stale; run `just docs-gen`", file=sys.stderr)
            return 1
        return 0
    if updated != readme:
        README.write_text(updated)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
