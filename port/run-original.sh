#!/bin/bash
# Start the original Java Rock on port $1, isolated from any installed Rock (see rock-home.sh).
# Used by `rust-anything app record/replay`.
set -e
PORT=${1:?port}
. "$(dirname "$0")/rock-home.sh"
exec "$ROCK_DIST/bin/rock" --server.port="$PORT"
