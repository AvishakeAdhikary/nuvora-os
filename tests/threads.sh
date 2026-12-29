#!/bin/bash
# Looks for mistakes between threads. Such tests find mistakes; they cannot prove that there are none.
#   1. loom runs the locks of core/common/src/sync.rs in every possible order.
#   2. ThreadSanitizer watches every access to memory while the tests of the services run. Needs `clang`, and a nightly
#      Rust with its sources, which this script gets through rustup. Nothing of it ends up in the image.
set -euo pipefail
cd "$(dirname "$0")/../core"
NIGHTLY=nightly-2026-12-15
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$PWD/target-threads} CARGO_INCREMENTAL=0
cargo test -q -p common --features loom --release sync:: -- --test-threads=2
rustup toolchain install -q "$NIGHTLY" --profile minimal --component rust-src
host=$(rustc -vV | sed -n 's/^host: //p')
# The database is C and has to be watched as well.
export CC=clang CFLAGS="-fsanitize=thread -g" RUSTFLAGS="-Zsanitizer=thread" CARGO_PROFILE_DEV_DEBUG=line-tables-only
export TSAN_OPTIONS="halt_on_error=1 second_deadlock_stack=1 suppressions=$PWD/../tests/threads.supp"
cargo "+$NIGHTLY" test -q -Zbuild-std --target "$host" -p common -p nuvora-helper -p nuvorad -p nuvora-voice -p nuvora-panel --bins --lib -- --test-threads=4
