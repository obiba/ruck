# Sourced by run-original.sh and run-rust.sh: a fresh ROCK_HOME from the Rock distribution's
# conf/ plus rust/test-conf, Rserve on a free port (never an installed Rock's), and a throwaway
# R home: Rock's Rprofile.R uses $HOME/R/library as its package library, so the cases must not
# see (or change) the real user library. It holds only what the cases need.
ROCK_DIST=${ROCK_DIST:-$(dirname "$0")/../../rock/target/rock-2.3-SNAPSHOT-dist/rock-2.3-SNAPSHOT}
ROCK_DIST=$(readlink -f "$ROCK_DIST")
export ROCK_HOME=$(mktemp -d -t rock-home.XXXXXX)
cp -r "$ROCK_DIST/conf" "$ROCK_HOME/"
cp "$(dirname "$0")/test-conf/application.yml" "$ROCK_HOME/conf/"
RPORT=$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')
sed -i "s/^port .*/port $RPORT/" "$ROCK_HOME/conf/Rserv.conf"
# Rserve too: its path is written to the Rserve log, which the cases record.
RHOME=${RUCK_R_HOME:-/tmp/ruck-rock}
if [ ! -d "$RHOME/R/library/Rserve" ]; then
  mkdir -p "$RHOME/R/library"
  for p in jsonlite dsBase Rserve; do
    [ -d "$RHOME/R/library/$p" ] || cp -r "$(Rscript -e "cat(find.package('$p'))")" "$RHOME/R/library/"
  done
fi
export R_LIBS_USER=$RHOME/R/library
export HOME=$RHOME
# The harness may SIGKILL the server's process group; the daemonized Rserve is not in it. A
# watchdog in its own session, parented to init (the harness may also kill the server's
# descendants), stops this home's Rserve and removes the home once the server
# process ($$, which the caller's `exec` turns into the server) is gone.
(setsid bash -c 'while kill -0 '"$$"' 2>/dev/null; do sleep 2; done
  pkill -f -- "[-]-RS-workdir '"$ROCK_HOME"'/work/R"; rm -rf "'"$ROCK_HOME"'"' > /dev/null 2>&1 < /dev/null &)
