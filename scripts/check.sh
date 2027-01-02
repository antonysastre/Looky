#!/bin/sh
set -e
cd "$(dirname "$0")/../src-tauri"
cargo clippy --all-targets -- -D warnings
cargo audit
