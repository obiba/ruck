#!/bin/bash
# Start the Rust front door on port $1 with the same configuration the recorded Rock reads:
# a fresh ROCK_HOME copied from the Rock distribution's conf/. Used by `rust-anything app replay`.
set -e
PORT=${1:?port}
ROCK_DIST=${ROCK_DIST:-$(dirname "$0")/../../rock/target/rock-2.3-SNAPSHOT-dist/rock-2.3-SNAPSHOT}
export ROCK_HOME=$(mktemp -d -t ruck-home.XXXXXX)
cp -r "$(readlink -f "$ROCK_DIST")/conf" "$ROCK_HOME/"
cp "$(dirname "$0")/test-conf/application.yml" "$ROCK_HOME/conf/"
export PORT
exec "$(dirname "$0")/app/target/release/rock" --server.port="$PORT"
