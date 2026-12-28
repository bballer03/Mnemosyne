#!/usr/bin/env bash
# Runs Claude Code again and again, one fresh session per step, until the
# parity work is done, needs you, or stops making progress.
#
#   bash docs/parity/parity-loop.sh            run until done
#   MAX_RUNS=1 bash docs/parity/parity-loop.sh try a single step
#   touch .parity/STOP                         stop after the current step
#
# Optional: MAX_RUNS, BUDGET_USD (per step), MAX_HOURS (per step)
#
# Models: Sonnet does the specs and the UI and query work. Opus does the setup, the
# parser and engine (phases 0 and 1), the reviews, and anything marked HARD.
# To choose yourself: MODEL=sonnet EFFORT=medium bash docs/parity/parity-loop.sh
set -uo pipefail

MAX_RUNS="${MAX_RUNS:-200}"
MAX_HOURS="${MAX_HOURS:-4}"
MAX_STALLS=3      # steps in a row that commit nothing
MAX_ERRORS=5      # failed steps in a row
RETRY_WAIT="${RETRY_WAIT:-900}"
BUDGET_USD="${BUDGET_USD:-20}"  # estimated, stops a step that runs away

cd "$(git rev-parse --show-toplevel)" || exit 1
P=docs/parity
WORK=.parity
mkdir -p "$WORK/logs"
# shellcheck disable=SC1091
[[ -f "$WORK/env" ]] && source "$WORK/env"
grep -qxF "/$WORK/" .git/info/exclude 2>/dev/null || echo "/$WORK/" >> .git/info/exclude

say() { echo "[$(date '+%F %T')] $*" | tee -a "$WORK/loop.log"; }
die() { say "STOP: $*"; exit 1; }

exec 9>"$WORK/lock"
flock -n 9 || die "another loop is already running"

for tool in claude jq git flock timeout; do
  command -v "$tool" >/dev/null || die "$tool is not installed"
done
for file in AUTOPILOT.md PROMPTS.md ledger.csv; do
  [[ -f "$P/$file" ]] || die "$P/$file is missing"
done
[[ -x ../mat-app/ParseHeapDump.sh ]] || die "../mat-app/ParseHeapDump.sh is missing. Unpack the MAT release there"
[[ -d ../mat ]] || die "../mat is missing. Run: git clone https://github.com/eclipse-mat/mat ../mat"

rm -f "$WORK/STOP"

if [[ "$(git branch --show-current)" != "parity/auto" ]]; then
  [[ -z "$(git status --porcelain --untracked-files=no)" ]] || die "commit or stash your changes first"
  git switch parity/auto 2>/dev/null || git switch --no-track -c parity/auto origin/main || die "cannot switch to parity/auto"
fi

args=(--permission-mode auto --permission-prompts none --output-format json --add-dir ../mat ../mat-app)
args+=(--max-budget-usd "$BUDGET_USD")
args+=(--disallowedTools
  "Bash(cargo publish *)" "Bash(npm publish *)" "Bash(bun publish *)"
  "Bash(gh release *)" "Bash(gh pr merge *)" "Bash(git tag *)"
  "Bash(git push --tags *)" "Bash(git push --force *)" "Bash(git push -f *)"
  "Bash(git push origin main *)")

# Wait for a usage limit to reset instead of failing the step.
export CLAUDE_CODE_RETRY_WATCHDOG=1

state() { head -n1 "$P/NOW.md" 2>/dev/null | tr -d '\r' | sed -n 's/^STATE: *\([A-Z]*\).*/\1/p'; }

pick_model() {
  local next
  next="$(sed -n '2s/^NEXT: *//p' "$P/NOW.md" 2>/dev/null | tr -d '\r')"
  model=opus
  if [[ "$next" =~ ^(SPEC|BUILD)\ phase=[2-6] || "$next" =~ ^SPEC ]] && [[ "$next" != *HARD* ]] && ((stalls == 0 && errors == 0)); then
    model=sonnet
  fi
  model="${MODEL:-$model}"
}

stalls=0
errors=0
for ((run = 1; run <= MAX_RUNS; run++)); do
  [[ -f "$WORK/STOP" ]] && { say "stopped on request"; exit 0; }
  case "$(state)" in
    DONE)    say "all phases are done"; exit 0 ;;
    WAITING) say "waiting for you. Answer $P/QUESTIONS.md, set the first line of $P/NOW.md to STATE: RUN, start again"; exit 0 ;;
  esac

  before="$(git rev-parse HEAD)"
  log="$WORK/logs/$(date +%Y%m%d-%H%M%S)-run$run.json"
  pick_model
  say "run $run started, $model at ${EFFORT:-medium} effort"
  timeout --signal=INT --kill-after=120 "${MAX_HOURS}h" \
    claude -p "$(cat "$P/AUTOPILOT.md")" --model "$model" --effort "${EFFORT:-medium}" "${args[@]}" \
    >"$log" 2>"${log%.json}.err" </dev/null 9>&-
  code=$?

  if [[ $code -ne 0 ]] || [[ "$(jq -r '.is_error // false' "$log" 2>/dev/null)" != "false" ]]; then
    errors=$((errors + 1))
    say "run $run failed (exit $code): $(jq -r '.result // empty' "$log" 2>/dev/null | head -c 300) see $log"
    ((errors >= MAX_ERRORS)) && die "$errors failures in a row"
    if [[ "$(jq -r '.subtype // empty' "$log" 2>/dev/null)" == error_max_budget_usd ]]; then
      say "this step reached its budget, the next one carries on"
    elif [[ "$(git rev-parse HEAD)" == "$before" ]]; then
      say "trying again in ${RETRY_WAIT}s"
      sleep "$RETRY_WAIT"
    fi
    continue
  fi
  errors=0

  jq -r '.result // empty' "$log" | tail -n 8 | tee -a "$WORK/loop.log"
  say "run $run finished, estimated cost \$$(jq -r '.total_cost_usd // 0' "$log")"

  if [[ "$(git rev-parse HEAD)" == "$before" ]]; then
    stalls=$((stalls + 1))
    ((stalls >= MAX_STALLS)) && die "$stalls runs without a commit. Read $log"
  else
    stalls=0
  fi
done
say "reached MAX_RUNS=$MAX_RUNS"
