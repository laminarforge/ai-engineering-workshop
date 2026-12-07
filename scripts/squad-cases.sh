#!/bin/sh
# Convert human-annotated SQuAD 1.1 development answers to workshop JSONL.
set -eu
count=${1:-200}
case "$count" in ''|*[!0-9]*) echo "expected a positive case count" >&2; exit 2;; esac
[ "$count" -gt 0 ] || exit 2
source_file=$(mktemp)
trap 'rm -f "$source_file"' EXIT
curl --fail --silent --show-error --location https://rajpurkar.github.io/SQuAD-explorer/dataset/dev-v1.1.json -o "$source_file"
jq -c --argjson n "$count" 'limit($n; .data[].paragraphs[] | .context as $context | .qas[] | {id,question,context:$context,reference:([.answers[].text] | unique | join(" / ")),reviewer:"SQuAD v1.1 human annotators"})' "$source_file"
