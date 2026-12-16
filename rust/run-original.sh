#!/bin/bash
# Start the original Java Rock on port $1, isolated from any installed Rock:
# fresh ROCK_HOME, Rserve on a free port. Used by `rust-anything app record/replay`.
set -e
PORT=${1:?port}
ROCK_DIST=${ROCK_DIST:-$(dirname "$0")/../../rock/target/rock-2.3-SNAPSHOT-dist/rock-2.3-SNAPSHOT}
ROCK_DIST=$(readlink -f "$ROCK_DIST")
export ROCK_HOME=$(mktemp -d -t rock-home.XXXXXX)
cp -r "$ROCK_DIST/conf" "$ROCK_HOME/"
cp "$(dirname "$0")/test-conf/application.yml" "$ROCK_HOME/conf/"
RPORT=$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')
sed -i "s/^port .*/port $RPORT/" "$ROCK_HOME/conf/Rserv.conf"
# Fixed throwaway R home: Rock's Rprofile.R uses $HOME/R/library as its package library, so the
# recording must not see (or change) the real user library. Holds only what the cases need.
export R_LIBS_USER=${R_LIBS_USER:-$(Rscript -e 'cat(.libPaths()[1])')}  # where Rserve is installed
RHOME=${RUCK_R_HOME:-/tmp/ruck-rock}
if [ ! -d "$RHOME/R/library/jsonlite" ]; then
  mkdir -p "$RHOME/R/library"
  for p in jsonlite dsBase; do cp -r "$(Rscript -e "cat(find.package('$p'))")" "$RHOME/R/library/"; done
fi
export HOME=$RHOME
exec "$ROCK_DIST/bin/rock" --server.port="$PORT"
