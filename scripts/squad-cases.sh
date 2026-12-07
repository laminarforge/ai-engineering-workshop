#!/bin/sh
# Convert human-annotated SQuAD 1.1 development answers to evaluation JSONL.
set -eu
count=${1:-200}
case "$count" in ''|*[!0-9]*) echo "expected a positive case count" >&2; exit 2;; esac
[ "$count" -gt 0 ] || exit 2
source_file=$(mktemp)
trap 'rm -f "$source_file"' EXIT
curl --fail --silent --show-error --location https://rajpurkar.github.io/SQuAD-explorer/dataset/dev-v1.1.json -o "$source_file"
expected=95aa6a52d5d6a735563366753ca50492a658031da74f301ac5238b03966972c9
printf '%s  %s\n' "$expected" "$source_file" | shasum -a 256 -c - >&2
jq -c --argjson n "$count" 'limit($n; .data[].paragraphs[] | .context as $context | .qas[] | {id,question,context:$context,reference:([.answers[].text] | unique | join(" / ")),reviewer:"SQuAD v1.1 human annotators"})' "$source_file"
