#!/usr/bin/env bash
# Security audit for Oxidize's dependency tree.
#
# Runs `cargo audit` against the committed Cargo.lock and fails on any
# *vulnerability* (RUSTSEC advisory with a patch) or any *unsound* crate.
# Unmaintained/unsound-only warnings are reported but do not fail the build,
# with one documented exception (see audit.toml).
#
# Usage:
#   ./scripts/audit.sh              # audit the workspace
#   ./scripts/audit.sh --strict     # fail on warnings too (unmaintained etc.)
#   ./scripts/audit.sh --install    # install cargo-audit first if missing
#
# Exit codes: 0 = clean, 1 = vulnerabilities found, 2 = tool missing.
set -euo pipefail

cd "$(dirname "$0")/.."

STRICT=0
for arg in "$@"; do
  case "$arg" in
    --strict) STRICT=1 ;;
    --install)
      if ! command -v cargo-audit >/dev/null 2>&1; then
        echo "Installing cargo-audit…"
        cargo install cargo-audit --locked
      fi
      ;;
    -h|--help)
      grep '^#' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "unknown argument: $arg" >&2
      exit 64
      ;;
  esac
done

if ! command -v cargo-audit >/dev/null 2>&1; then
  echo "error: cargo-audit is not installed." >&2
  echo "       run: ./scripts/audit.sh --install   (or: cargo install cargo-audit --locked)" >&2
  exit 2
fi

echo "==> cargo-audit $(cargo-audit --version 2>/dev/null | awk '{print $2}')"

# `cargo audit` already fails (non-zero) on any vulnerability — those can't be
# downgraded. `--deny` only controls the *warning* classes:
#   warnings | unmaintained | unsound | yanked
# So strict mode promotes every warning class to an error; default mode leaves
# them as warnings (the one documented exception lives in audit.toml).
DENY=()
if [ "$STRICT" -eq 1 ]; then
  DENY=(--deny warnings --deny unmaintained --deny unsound --deny yanked)
fi

set +e
cargo audit "${DENY[@]}" 2>&1 | tee /tmp/oxidize-audit.log
STATUS=${PIPESTATUS[0]}
set -e

if [ "$STATUS" -ne 0 ]; then
  echo "" >&2
  if grep -qiE "^error|vulnerabilit" /tmp/oxidize-audit.log; then
    echo "FAIL: cargo-audit found a vulnerability (or the run itself errored)." >&2
  else
    echo "FAIL: cargo-audit reported problems (see above)." >&2
  fi
  exit 1
fi

echo ""
echo "OK: no known vulnerabilities."
