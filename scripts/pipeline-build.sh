#!/bin/sh
set -eu
: "${BUILD_JOB_ID:?}" "${BUILD_REPOSITORY:?}" "${BUILD_TOOLCHAIN:?}"
: "${BUILD_COMMIT_SHA:?}" "${BUILD_CACHE_DIR:?}" "${BUILD_OUTPUT_DIR:?}"
[ "${BUILD_TARGET:?}" = operations-assistant ] && [ "${BUILD_PROFILE:?}" = release ] || exit 2
[ "$(git rev-parse HEAD)" = "$BUILD_COMMIT_SHA" ] || exit 2
[ -d "$BUILD_OUTPUT_DIR" ] || exit 2
cargo_bin=${OPERATIONS_CARGO:-cargo}
export CARGO_TARGET_DIR="$BUILD_CACHE_DIR/target"
"$cargo_bin" build --release --locked --bin operations-assistant
binary="$BUILD_OUTPUT_DIR/operations-assistant"
install -m 700 "$CARGO_TARGET_DIR/release/operations-assistant" "$binary"
"$binary" --help
"$binary" --db :memory: review
TMPDIR="$BUILD_OUTPUT_DIR" sh scripts/check-listeners.sh "$binary"
digest=$(shasum -a 256 "$binary" | awk '{print $1}')
version=$("$binary" --version | awk '{print $2}')
jq -n --arg path "$binary" --arg digest "$digest" --arg version "$version" \
  '{schema_version:1,job_id:env.BUILD_JOB_ID,repository:env.BUILD_REPOSITORY,
    commit_sha:env.BUILD_COMMIT_SHA,build_profile:env.BUILD_PROFILE,toolchain:env.BUILD_TOOLCHAIN,
    artifacts:[{kind:"compiled-binary",target:"operations-assistant",path:$path,sha256:$digest,
                app_identifier:null,version:$version,build:null}]}' > "$BUILD_OUTPUT_DIR/build-receipt.json.tmp"
mv "$BUILD_OUTPUT_DIR/build-receipt.json.tmp" "$BUILD_OUTPUT_DIR/build-receipt.json"
