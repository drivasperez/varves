#!/usr/bin/env bash
set -euo pipefail

# --------------------------------------------------------------------------- #
# varves-harness.sh
#
# Run the varves binary against monthly git snapshots of a codebase and store
# the per-month JSON results.
# --------------------------------------------------------------------------- #

# -- Defaults ----------------------------------------------------------------

REPO="."
BRANCH="main"
SINCE="2019-01"
UNTIL="$(date +%Y-%m)"
OUTPUT_DIR="./varves-snapshots"
VARVES_BIN="varves"
EXCLUDES=()
PARALLELISM=1

# -- Worktree cleanup tracking ------------------------------------------------

ACTIVE_WORKTREES=()

cleanup_worktrees() {
    for wt in "${ACTIVE_WORKTREES[@]+"${ACTIVE_WORKTREES[@]}"}"; do
        if [[ -d "$wt" ]]; then
            git -C "$REPO" worktree remove "$wt" --force 2>/dev/null || rm -rf "$wt"
        fi
    done
}
trap cleanup_worktrees EXIT

# -- Argument parsing ----------------------------------------------------------

usage() {
    cat >&2 <<'EOF'
Usage: varves-harness.sh [OPTIONS]

Run varves against monthly git snapshots.

Options:
  --repo <path>          Path to git repo (default: .)
  --branch <name>        Branch to walk (default: main)
  --since <YYYY-MM>      Earliest month (default: 2019-01)
  --until <YYYY-MM>      Latest month (default: current month)
  --output-dir <path>    Where to write snapshot JSON (default: ./varves-snapshots)
  --varves-bin <path>    Path to varves binary (default: varves)
  --exclude <glob>       Forwarded to varves (repeatable)
  --parallelism <n>      Concurrent worktrees (default: 1)
  -h, --help             Show this help
EOF
    exit 1
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --repo)        REPO="$2"; shift 2 ;;
        --branch)      BRANCH="$2"; shift 2 ;;
        --since)       SINCE="$2"; shift 2 ;;
        --until)       UNTIL="$2"; shift 2 ;;
        --output-dir)  OUTPUT_DIR="$2"; shift 2 ;;
        --varves-bin)  VARVES_BIN="$2"; shift 2 ;;
        --exclude)     EXCLUDES+=("$2"); shift 2 ;;
        --parallelism) PARALLELISM="$2"; shift 2 ;;
        -h|--help)     usage ;;
        *)             echo "Unknown option: $1" >&2; usage ;;
    esac
done

# -- Dependency checks ---------------------------------------------------------

if ! command -v jq &>/dev/null; then
    echo "error: jq is required but not found on PATH" >&2
    exit 1
fi

if ! command -v "$VARVES_BIN" &>/dev/null && [[ ! -x "$VARVES_BIN" ]]; then
    echo "error: varves binary not found at '$VARVES_BIN'" >&2
    exit 1
fi

REPO="$(cd "$REPO" && pwd)"

if ! git -C "$REPO" rev-parse --is-inside-work-tree &>/dev/null; then
    echo "error: $REPO is not a git repository" >&2
    exit 1
fi

mkdir -p "$OUTPUT_DIR"

# -- Build month list ----------------------------------------------------------

generate_months() {
    local cur="$1"
    local end="$2"
    while [[ "$cur" < "$end" || "$cur" == "$end" ]]; do
        echo "$cur"
        # Advance by one month using portable date arithmetic.
        local y="${cur%%-*}"
        local m="${cur##*-}"
        m="${m#0}"  # strip leading zero
        m=$((m + 1))
        if [[ $m -gt 12 ]]; then
            m=1
            y=$((y + 1))
        fi
        cur="$(printf '%04d-%02d' "$y" "$m")"
    done
}

MONTHS=()
while IFS= read -r month; do
    MONTHS+=("$month")
done < <(generate_months "$SINCE" "$UNTIL")

TOTAL=${#MONTHS[@]}
if [[ $TOTAL -eq 0 ]]; then
    echo "error: no months in range $SINCE .. $UNTIL" >&2
    exit 1
fi

# -- Build exclude flags -------------------------------------------------------

EXCLUDE_FLAGS=()
for glob in "${EXCLUDES[@]+"${EXCLUDES[@]}"}"; do
    EXCLUDE_FLAGS+=("--exclude" "$glob")
done

# -- Resolve commits -----------------------------------------------------------

echo "Resolving commits for $TOTAL months on $BRANCH..." >&2

# Use parallel arrays instead of associative arrays (bash 3 compat).
RESOLVED_MONTHS=()
RESOLVED_COMMITS=()

for month in "${MONTHS[@]}"; do
    # Find the last commit before mid-month on the target branch.
    commit=$(git -C "$REPO" log --first-parent "$BRANCH" \
        --format='%H' \
        --before="${month}-15T00:00:00" \
        -1 2>/dev/null || true)

    if [[ -z "$commit" ]]; then
        echo "warning: no commit found for $month on $BRANCH, skipping" >&2
        continue
    fi

    # Skip if this is the same commit as the previous month (no new activity).
    prev_len=${#RESOLVED_COMMITS[@]}
    if [[ $prev_len -gt 0 && "${RESOLVED_COMMITS[$((prev_len - 1))]}" == "$commit" ]]; then
        echo "warning: $month resolves to same commit as previous month, skipping" >&2
        continue
    fi

    RESOLVED_MONTHS+=("$month")
    RESOLVED_COMMITS+=("$commit")
done

RESOLVED=${#RESOLVED_MONTHS[@]}
echo "Found commits for $RESOLVED / $TOTAL months" >&2

if [[ $RESOLVED -eq 0 ]]; then
    echo "Nothing to do." >&2
    exit 0
fi

# -- Process each snapshot -----------------------------------------------------

process_snapshot() {
    local idx="$1"
    local month="$2"
    local commit="$3"
    local outfile="$OUTPUT_DIR/${month}.json"
    local short="${commit:0:7}"
    local start_time

    # Idempotent: skip if output already exists.
    if [[ -f "$outfile" ]]; then
        echo "[$idx/$RESOLVED] $month ($short) — already exists, skipping" >&2
        return 0
    fi

    # Create a temporary worktree.
    local wtdir
    wtdir="$(mktemp -d "${TMPDIR:-/tmp}/varves-wt-XXXXXX")"
    rm -rf "$wtdir"  # git worktree add needs a non-existent path
    git -C "$REPO" worktree add "$wtdir" "$commit" --detach --quiet 2>/dev/null
    ACTIVE_WORKTREES+=("$wtdir")

    start_time=$(date +%s)

    # Run varves.
    local raw_json
    local exit_code=0
    raw_json=$("$VARVES_BIN" --json ${EXCLUDE_FLAGS[@]+"${EXCLUDE_FLAGS[@]}"} "$wtdir" 2>/dev/null) || exit_code=$?

    local end_time
    end_time=$(date +%s)
    local elapsed=$((end_time - start_time))

    if [[ $exit_code -ne 0 ]]; then
        # Write a stub error file.
        jq -n \
            --arg month "$month" \
            --arg commit "$commit" \
            --arg error "varves exited with code $exit_code" \
            '{month: $month, commit: $commit, error: $error}' \
            > "$outfile"
        echo "[$idx/$RESOLVED] $month ($short) — ERROR (exit code $exit_code)" >&2
    else
        # Augment JSON with commit and month fields.
        local file_count
        file_count=$(echo "$raw_json" | jq '.file_count // 0')
        echo "$raw_json" | jq \
            --arg commit "$commit" \
            --arg month "$month" \
            '. + {commit: $commit, month: $month}' \
            > "$outfile"
        echo "[$idx/$RESOLVED] $month ($short) — ${file_count} files, ${elapsed}s" >&2
    fi

    # Clean up worktree.
    git -C "$REPO" worktree remove "$wtdir" --force 2>/dev/null || rm -rf "$wtdir"
}

# -- Execute -------------------------------------------------------------------

if [[ $PARALLELISM -le 1 ]]; then
    # Sequential execution.
    for ((i = 0; i < RESOLVED; i++)); do
        process_snapshot "$((i + 1))" "${RESOLVED_MONTHS[$i]}" "${RESOLVED_COMMITS[$i]}"
    done
else
    # Parallel execution using a job-slot approach.
    # We use a FIFO as a semaphore to limit concurrency.
    FIFO="$(mktemp -u)"
    mkfifo "$FIFO"
    exec 3<>"$FIFO"
    rm "$FIFO"

    # Pre-fill the semaphore with N tokens.
    for ((j = 0; j < PARALLELISM; j++)); do
        echo >&3
    done

    for ((i = 0; i < RESOLVED; i++)); do
        # Wait for a slot.
        read -r <&3
        (
            process_snapshot "$((i + 1))" "${RESOLVED_MONTHS[$i]}" "${RESOLVED_COMMITS[$i]}"
            # Release slot.
            echo >&3
        ) &
    done

    # Wait for all background jobs.
    wait
    exec 3>&-
fi

echo "" >&2
echo "Done. $RESOLVED snapshots written to $OUTPUT_DIR/" >&2
