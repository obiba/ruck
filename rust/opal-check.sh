#!/bin/bash
# Opal self-registration, Java Rock against the Rust build: a fake Opal that refuses each
# client's first POST (500) and accepts the rest; each server runs ~20 s, then gets SIGTERM.
# The requests Opal received (method, path, X-App-Auth, Content-Type, body) must be the same.
# Under the front door, the fallback Java original (OkHttp) registers too: only the requests
# of the server under test count (OkHttp's for Java, the others for Rust).
set -e
cd "$(dirname "$0")"
OUT=$(mktemp -d)
free() { python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])'; }
run() { # $1: label, $2: run script
  local OPAL=$(free) PORT=$(free)
  python3 - "$OPAL" "$OUT/$1.log" <<'PY' &
import sys, http.server
n = {}
class H(http.server.BaseHTTPRequestHandler):
    def handle_one(self):
        ua = 'okhttp' if (self.headers.get('User-Agent') or '').startswith('okhttp') else 'rust'
        body = self.rfile.read(int(self.headers.get('Content-Length') or 0)).decode()
        with open(sys.argv[2], 'a') as f:
            f.write(f"{ua} {self.command} {self.path} auth={self.headers.get('X-App-Auth')} ct={self.headers.get('Content-Type')} {body}\n")
        n[ua] = n.get(ua, 0) + (self.command == 'POST')
        self.send_response(500 if self.command == 'POST' and n[ua] == 1 else 200)
        self.send_header('Content-Length', '0'); self.end_headers()
    do_POST = do_DELETE = handle_one
    def log_message(self, *a): pass
http.server.HTTPServer(('127.0.0.1', int(sys.argv[1])), H).serve_forever()
PY
  local FAKE=$!
  sed -e "s|^#opal:|opal:|; s|^#  server: http://localhost:8080|  server: http://127.0.0.1:$OPAL|; s|^#  token: changeit|  token: changeit|; s|^#  server: http://localhost:8085|  server: http://ruck.example:8085|" test-conf/application.yml > "$OUT/$1.yml"
  RUCK_TEST_CONF="$OUT/$1.yml" "$2" "$PORT" > "$OUT/$1.out" 2>&1 &
  local SRV=$!
  sleep 22
  kill -TERM $SRV; wait $SRV || true
  kill $FAKE
}
run java ./run-original.sh
run rust ./run-rust.sh
grep '^okhttp ' "$OUT/java.log" | cut -d' ' -f2- > "$OUT/java.req"
grep '^rust ' "$OUT/rust.log" | cut -d' ' -f2- > "$OUT/rust.req"
echo "== Java"; cat "$OUT/java.req"; echo "== Rust"; cat "$OUT/rust.req"
diff "$OUT/java.req" "$OUT/rust.req" && echo "same requests"
