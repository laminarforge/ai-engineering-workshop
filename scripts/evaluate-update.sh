#!/bin/sh
set -eu
: "${EVAL_DATASET:?set the path to your reviewed JSONL dataset}"
: "${EVAL_BASELINE:?set the path to the approved baseline report}"
mkdir -p runs
run_dir=$(mktemp -d runs/update.XXXXXX)
cargo run --locked -- eval "$EVAL_DATASET" "${EVAL_PROMPT:-_prompts/candidate.txt}" "$run_dir/report.json" --baseline "$EVAL_BASELINE"
