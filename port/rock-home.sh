# Sourced by run-original.sh and run-rust.sh: a fresh ROCK_HOME from CONF_SRC (ruck's
# packaging/conf for the Rust build, the Rock distribution's conf/ for the original) plus rust/test-conf, Rserve on a free port (never an installed Rock's), and a throwaway
# R home: Rock's Rprofile.R uses $HOME/R/library as its package library, so the cases must not
# see (or change) the real user library. It holds only what the cases need.
if [ -z "$CONF_SRC" ]; then
  ROCK_DIST=${ROCK_DIST:-$(dirname "$0")/../../rock/target/rock-2.3-SNAPSHOT-dist/rock-2.3-SNAPSHOT}
  ROCK_DIST=$(readlink -f "$ROCK_DIST")
  CONF_SRC=$ROCK_DIST/conf
fi
export ROCK_HOME=$(mktemp -d -t rock-home.XXXXXX)
cp -r "$CONF_SRC" "$ROCK_HOME/conf"
cp "${RUCK_TEST_CONF:-$(dirname "$0")/test-conf/application.yml}" "$ROCK_HOME/conf/application.yml"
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
# A local CRAN-like repository (test-conf `r.repos`) with one small package, so installs are
# recorded offline; the package is removed from the library at each start.
if [ ! -f "$RHOME/repo/src/contrib/PACKAGES" ]; then
  P=$(mktemp -d)
  mkdir -p "$P/ruckpkg/R" "$RHOME/repo/src/contrib"
  printf 'Package: ruckpkg\nVersion: 0.1.0\nTitle: Test Package\nDescription: A package for the recorded cases.\nAuthor: Ruck\nMaintainer: Ruck <ruck@example.org>\nLicense: GPL-3\nAggregateMethods: ruckDS,\n  ruck2DS=base::sum\nAssignMethods: ruckAssignDS\nOptions: ruck.opt=TRUE\n' > "$P/ruckpkg/DESCRIPTION"
  echo 'ruckDS <- function(x) x' > "$P/ruckpkg/R/ruck.R"
  echo 'export(ruckDS)' > "$P/ruckpkg/NAMESPACE"
  # plain tar, not R CMD build: no `Packaged` field (it holds the local user name)
  (cd "$RHOME/repo/src/contrib" && tar czf ruckpkg_0.1.0.tar.gz -C "$P" ruckpkg && Rscript -e "tools::write_PACKAGES('.', type = 'source')" > /dev/null)
  rm -rf "$P"
fi
rm -rf "$RHOME/R/library/ruckpkg"
export R_LIBS_USER=$RHOME/R/library
export HOME=$RHOME
# The harness may SIGKILL the server's process group; the daemonized Rserve is not in it. A
# watchdog in its own session, parented to init (the harness may also kill the server's
# descendants), stops this home's Rserve and removes the home once the server
# process ($$, which the caller's `exec` turns into the server) is gone.
(setsid bash -c 'while kill -0 '"$$"' 2>/dev/null; do sleep 2; done
  pkill -f -- "[-]-RS-workdir '"$ROCK_HOME"'/work/R"; rm -rf "'"$ROCK_HOME"'"' > /dev/null 2>&1 < /dev/null &)
