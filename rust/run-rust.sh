#!/bin/bash
# Start the Rust front door on port $1 with the same setup as the recorded Rock (see
# rock-home.sh). Used by `rust-anything app replay --build`.
set -e
PORT=${1:?port}
. "$(dirname "$0")/rock-home.sh"
export PORT
exec "$(dirname "$0")/app/target/release/rock" --server.port="$PORT"
