#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p build
export CARGO_TARGET_DIR="$PWD/build/cargo"
fixture="$PWD/build/cases.bin"
cargo run --manifest-path tests/oracle/Cargo.toml --locked -j2 -- "$fixture"
echo "f02465fc3d9f45901695454239bb22b06594a7532d59317de67d0924ea61df4b  $fixture" | sha256sum --check -
echo "8fd3fa7d5d94c03cd8c8d4437093953e75578351afc53614216b4119b8aefc6c  $PWD/build/duplex.bin" | sha256sum --check -
bazel build --jobs=6 //...
bazel run --jobs=6 //tests/tungstenite_test -- "$fixture" "$PWD/build/duplex.bin"
bazel-bin/tests/upgrade_test/upgrade_test
cargo build --manifest-path tests/oracle/Cargo.toml --locked --bin interop -j2
timeout 80 "$CARGO_TARGET_DIR/debug/interop" "$PWD/bazel-bin/tests/loopback/loopback"
