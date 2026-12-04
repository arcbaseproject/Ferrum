#!/usr/bin/env sh
# Build Ferrum in release mode and launch it. Extra args are passed to the binary.
set -eu
cd "$(dirname "$0")"
cargo build --release -p ferrum
exec ./target/release/ferrum "$@"
