#!/usr/bin/env bash
set -euo pipefail

exec python3 - "$@" <<'PY'
import argparse
import os
import re
import subprocess
import sys

ZERO_SHA = "0" * 40
URL_RE = re.compile(r"(?:https?|ftp|file)://\S+")
SCISSORS = "# ------------------------ >8 ------------------------"


def run_git(*args: str, check: bool = True) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["git", *args],
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=check,
    )


def has_link(line: str) -> bool:
    return bool(URL_RE.search(line))


def check_lines(source: str, lines: list[str], max_len: int) -> list[str]:
    violations: list[str] = []
    for idx, raw in enumerate(lines, start=1):
        line = raw.rstrip("\r\n")
        if len(line) > max_len and not has_link(line):
            violations.append(f"{source}:{idx} ({len(line)} > {max_len} chars): {line}")
    return violations


def load_msg_file(path: str) -> list[str]:
    out: list[str] = []
    with open(path, "r", encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            stripped = raw.rstrip("\r\n")
            if stripped == SCISSORS:
                break
            if stripped.startswith("#"):
                continue
            out.append(stripped)
    return out


def commit_exists(rev: str) -> bool:
    if not rev or rev == ZERO_SHA:
        return False
    return run_git("cat-file", "-e", f"{rev}^{{commit}}", check=False).returncode == 0


def intro_parent_commit() -> str | None:
    res = run_git(
        "log",
        "--diff-filter=A",
        "--reverse",
        "--format=%H",
        "--",
        "scripts/check-commit-msg.sh",
        check=False,
    )
    if res.returncode != 0:
        return None
    intro = next((line.strip() for line in res.stdout.splitlines() if line.strip()), None)
    if not intro:
        return None
    parent = run_git("rev-parse", "--verify", f"{intro}^", check=False)
    if parent.returncode != 0:
        return None
    return parent.stdout.strip() or None


def resolve_ci_commits() -> list[str]:
    event_name = os.environ.get("GITHUB_EVENT_NAME", "")
    pr_base = os.environ.get("GITHUB_PR_BASE_SHA", "")
    pr_head = os.environ.get("GITHUB_PR_HEAD_SHA", "")
    before = os.environ.get("GITHUB_BEFORE_SHA", "")
    sha = os.environ.get("GITHUB_SHA", "") or "HEAD"

    rev_range: str | None = None
    if event_name == "pull_request" and commit_exists(pr_base) and commit_exists(pr_head):
        rev_range = f"{pr_base}..{pr_head}"
    elif commit_exists(before) and commit_exists(sha):
        rev_range = f"{before}..{sha}"

    if rev_range is None:
        return [run_git("rev-parse", sha).stdout.strip()]

    args = ["rev-list", rev_range]
    baseline = intro_parent_commit()
    if baseline:
        args.extend(["--not", baseline])
    res = run_git(*args)
    return [line.strip() for line in res.stdout.splitlines() if line.strip()]


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Validate commit message line lengths (lines containing URLs are exempt)."
    )
    parser.add_argument("--max-len", type=int, default=100, help="Max allowed line length (default: 100)")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--file", help="Path to a commit message file")
    mode.add_argument("--range", dest="rev_range", help="Git revision range to validate")
    mode.add_argument("--commit", help="Single git commit to validate (default: HEAD)")
    mode.add_argument("--ci", action="store_true", help="Validate commits using GitHub Actions env vars")
    args = parser.parse_args()

    if args.max_len <= 0:
        print(f"error: --max-len must be positive, got {args.max_len}", file=sys.stderr)
        return 2

    if args.file:
        violations = check_lines(args.file, load_msg_file(args.file), args.max_len)
        if violations:
            print("\n".join(violations), file=sys.stderr)
            return 1
        print(f"Commit message check PASS (1 file checked, max {args.max_len} chars excluding links)")
        return 0

    if args.ci:
        commits = resolve_ci_commits()
    elif args.rev_range:
        res = run_git("rev-list", args.rev_range)
        commits = [line.strip() for line in res.stdout.splitlines() if line.strip()]
    else:
        target = args.commit or "HEAD"
        commits = [run_git("rev-parse", target).stdout.strip()]

    violations: list[str] = []
    for sha in commits:
        msg = run_git("log", "-1", "--format=%B", sha).stdout
        violations.extend(check_lines(sha[:7], msg.splitlines(), args.max_len))

    if violations:
        print("Commit message line length violations found:", file=sys.stderr)
        print("\n".join(violations), file=sys.stderr)
        return 1

    print(
        f"Commit message check PASS ({len(commits)} commit(s) checked, "
        f"max {args.max_len} chars excluding links)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
PY
