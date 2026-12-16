"""Writes rust/inputs.jsonl: the HTTP cases recorded against the original Rock.
Stateful cases use `flow` (run in name order, session/command ids captured)."""
import base64, json, pathlib

def auth(u, p="password"):
    return {"Authorization": "Basic " + base64.b64encode(f"{u}:{p}".encode()).decode()}

ADMIN, MANAGER, USER = auth("administrator"), auth("manager"), auth("user")
BAD, UNKNOWN = auth("administrator", "wrong"), auth("nobody", "x")
J, O = {"Accept": "application/json"}, {"Accept": "application/octet-stream"}
RS = {"Content-Type": "application/x-rscript"}
out = []

def case(name, method, path, headers=None, body=None, status=None, capture=None, refs=None):
    c = {"name": name, "method": method, "path": path, "headers": headers or {}}
    if body is not None: c["body"] = body
    if status is not None:
        f = {"expect_status": status}
        if capture: f["capture"] = capture
        if refs: f["response_refs"] = refs
        c["flow"] = f
    out.append(c)

# --- stateless: service, auth, server info (all flows too, so order is fixed)
case("a01-root", "GET", "/", status=200)
case("a02-info", "GET", "/_info", status=200)
case("a03-check", "GET", "/_check", status=204)
case("a04-unknown-route", "GET", "/nothing", ADMIN, status=403)
case("a05-rserver-admin", "GET", "/rserver", ADMIN, status=200)
case("a06-rserver-manager", "GET", "/rserver", MANAGER, status=200)
case("a07-rserver-user-forbidden", "GET", "/rserver", USER, status=403)
case("a08-rserver-noauth", "GET", "/rserver", status=401)
case("a09-rserver-badpass", "GET", "/rserver", BAD, status=401)
case("a10-rserver-unknown-user", "GET", "/rserver", UNKNOWN, status=401)
case("a11-version", "GET", "/rserver/_version", {**ADMIN, **O}, status=200)
case("a12-log", "GET", "/rserver/_log?limit=5", ADMIN, status=200)
case("a12a-log-default", "GET", "/rserver/_log", ADMIN, status=200)
case("a12b-log-zero", "GET", "/rserver/_log?limit=0", ADMIN, status=403)
case("a12c-log-negative", "GET", "/rserver/_log?limit=-1", ADMIN, status=403)
case("a12d-log-nan", "GET", "/rserver/_log?limit=abc", ADMIN, status=400)
case("a12e-log-manager", "GET", "/rserver/_log?limit=2", MANAGER, status=200)
case("a12f-version-json", "GET", "/rserver/_version", {**ADMIN, **J}, status=403)
case("a12g-version-noaccept", "GET", "/rserver/_version", ADMIN, status=200)
case("a12h-start-running", "PUT", "/rserver", MANAGER, status=200)
for i, (path, acc, st) in enumerate([
        ("/rserver", "text/plain", 403), ("/rserver", "application/*+json", 200), ("/rserver", "application/vnd.x+json", 200),
        ("/rserver", "application/*", 200), ("/rserver", "text/html, application/json;q=0.5", 200),
        ("/rserver", "application/json;q=0", 200), ("/rserver/_log?limit=1", "application/json", 403),
        ("/rserver/_log?limit=1", "text/*", 200), ("/rserver/_version", "*/*", 200), ("/rserver/_version", "application/*", 200),
        ("/_check", "text/plain", 204), ("/rserver", "application/xml", 403)]):
    case(f"a12j{i:02d}-accept", "GET", path, {**ADMIN, "Accept": acc}, status=st)
many = ", ".join(f"application/x{i}" for i in range(51))
for i, (path, acc, st) in enumerate([
        ("/rserver", "application", 403), ("/rserver", "*/json", 403), ("/rserver", "application/json;q=2", 403),
        ("/rserver", "application/json;charset=foo", 403), ("/rserver", many, 403),
        ("/rserver", "application/json;foo=bar;q=0.5", 200), ("/rserver", "application/vnd.x+json;v=1", 200),
        ("/rserver", "application/json;charset=UTF-8", 200), ("/rserver", "application/json;charset=ISO-8859-1", 403),
        ("/_info", "application/json;charset=ISO-8859-1", 200), ("/_info", "application/json;charset=UTF-8", 200),
        ("/rserver/_log?limit=1", "text/*;q=0.5", 200), ("/rserver/_log?limit=1", "*/*", 200),
        ("/rserver/_log?limit=1", "text/plain;charset=ISO-8859-1", 200),
        ("/rserver", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8", 200),
        ("/rserver/_version", "application", 403), ("/_info", "application", 403)]):
    case(f"a12k{i:02d}-accept", "GET", path, {**ADMIN, "Accept": acc}, status=st)
LOG = "/rserver/_log?"
for i, (path, hdr, st) in enumerate([
        # Error JSON is negotiated too (review wave 3, finding 1).
        (LOG + "limit=abc", {"Accept": "text/plain"}, 403), (LOG + "limit=abc", {"Accept": "text/*"}, 403),
        (LOG + "limit=abc", {"Accept": "text/plain, application/json;q=0.1"}, 400),
        # Repeated values: the first, else all comma-joined (finding 3).
        (LOG + "limit=&limit=2", {}, 400), (LOG + "limit=&limit=", {}, 400), (LOG + "limit=x&limit=1", {}, 400),
        (LOG + "limit=0x&limit=1", {}, 400), (LOG + "limit=%20&limit=2", {}, 400), (LOG + "limit=1&limit=x", {}, 200),
        (LOG + "limit=2&limit=", {}, 200),
        # Jetty's query decoding (finding 4), Java's array limit (finding 5).
        (LOG + "x=%zz&limit=2", {}, 400), (LOG + "limit=%zz", {}, 400), (LOG + "limit=%", {}, 400),
        (LOG + "limit=%u0031", {}, 400), (LOG + "limit=2147483647", {}, 403), ("/rserver?x=%zz", {}, 200),
        # Accept bytes read as ISO-8859-1 (finding 6).
        ("/rserver", {"Accept": "application/xml\u00e9"}, 403), ("/_info", {"Accept": "application/json\u00e9"}, 403)]):
    case(f"a12l{i:02d}-review", "GET", path, {**ADMIN, **hdr}, status=st)
for i, (q, st) in enumerate([("limit=", 200), ("limit=%203%20", 200), ("limit=%2B2", 200), ("limit=0x2", 200),
        ("limit=%232", 200), ("limit=99999999999", 400), ("limit=%D9%A3", 200), ("limit=2.0", 400),
        ("limit=1&limit=2", 200), ("LIMIT=1", 200), ("limit=-0x1", 403), ("limit=0x", 400)]):
    case(f"a12i{i:02d}-log-limit", "GET", "/rserver/_log?" + q, ADMIN, status=st)
case("a13-packages-json", "GET", "/rserver/packages", {**ADMIN, **J}, status=200)
case("a14-packages-raw", "GET", "/rserver/packages", {**ADMIN, **O}, status=200)
case("a15-package-json", "GET", "/rserver/package/jsonlite", {**ADMIN, **J}, status=200)
case("a16-package-raw", "GET", "/rserver/package/jsonlite", {**ADMIN, **O}, status=200)
case("a17-package-missing", "GET", "/rserver/package/notapkg", {**ADMIN, **J}, status=404)
case("a18-datashield-json", "GET", "/rserver/packages/_datashield", {**ADMIN, **J}, status=200)
case("a19-wrong-method", "PATCH", "/rserver", ADMIN, status=403)
case("a20-sessions-empty", "GET", "/r/sessions", ADMIN, status=200)
case("a21-sessions-user", "GET", "/r/sessions", USER, status=200)
# --- authentication on permitAll routes (a failing Authorization header is a 401 anywhere)
case("a22-info-badpass", "GET", "/_info", BAD, status=401)
case("a23-info-unknown-user", "GET", "/", UNKNOWN, status=401)
case("a24-info-user-case", "GET", "/_info", auth("ADMINISTRATOR"), status=200)
case("a25-info-basic-empty", "GET", "/_info", {"Authorization": "Basic"}, status=401)
case("a26-info-basic-undecodable", "GET", "/_info", {"Authorization": "Basic !!!"}, status=401)
case("a27-info-basic-no-colon", "GET", "/_info", {"Authorization": "Basic YWRtaW4="}, status=401)
case("a28-info-bearer-ignored", "GET", "/_info", {"Authorization": "Bearer abc"}, status=200)
case("a29-info-empty-password", "GET", "/_info", auth("administrator", ""), status=401)
for u in ("bcrypt", "pbkdf2", "scrypt"):
    case(f"a30-info-{u}", "GET", "/_info", auth(u), status=200)
    case(f"a31-info-{u}-wrong", "GET", "/_info", auth(u, "passworD"), status=401)
# --- review findings: Basic header edge cases and content negotiation on Rust-served routes
TOKEN = base64.b64encode(b"administrator:password").decode()
BAD_TOKEN = base64.b64encode(b"bad:bad").decode()
case("a34-basic-tab", "GET", "/_info", {"Authorization": "Basic\t" + BAD_TOKEN}, status=401)
case("a35-basic-glued", "GET", "/_info", {"Authorization": "BasicX" + TOKEN}, status=200)
case("a36-basic-two-spaces", "GET", "/_info", {"Authorization": "Basic  " + TOKEN}, status=401)
case("a37-basic-no-padding", "GET", "/_info", {"Authorization": "Basic " + base64.b64encode(b"user:password").decode().rstrip("=")}, status=200)
case("a38-basic-non-ascii", "GET", "/_info", {"Authorization": "Basic \u00e9\u00e9"}, status=401)
case("a39-basic-lowercase-scheme", "GET", "/_info", {"Authorization": "basic " + TOKEN}, status=200)
case("a40-accept-text-anonymous", "GET", "/_info", {"Accept": "text/plain"}, status=401)
case("a41-accept-xml-admin", "GET", "/_info", {**ADMIN, "Accept": "application/xml"}, status=403)
case("a42-accept-text-admin", "GET", "/", {**ADMIN, "Accept": "text/plain"}, status=403)
case("a43-accept-mixed", "GET", "/_info", {"Accept": "text/html, application/json;q=0.9"}, status=200)
case("a44-accept-wildcard-app", "GET", "/", {"Accept": "application/*"}, status=200)
case("a32-rserver-pbkdf2-manager", "GET", "/rserver", auth("pbkdf2"), status=200)
case("a33-rserver-bcrypt-user", "GET", "/rserver", auth("bcrypt"), status=403)

# --- one admin session, through every session route
S = "/r/session/{{sid}}"
case("b01-create", "POST", "/r/sessions", ADMIN, status=201, capture={"sid": "/id"})
case("b02-get", "GET", S, ADMIN, status=200, refs={"/id": "sid"})
case("b03-list", "GET", "/r/sessions", ADMIN, status=200, refs={"/0/id": "sid"})
case("b04-list-subject", "GET", "/r/sessions?subject=administrator", ADMIN, status=200, refs={"/0/id": "sid"})
case("b05-eval-json", "POST", S + "/_eval", {**ADMIN, **RS, **J}, "1+1", status=200)
case("b06-eval-json-list", "POST", S + "/_eval", {**ADMIN, **RS, **J},
     "list(a=1L, b='é ü 😀', c=c(TRUE,NA), d=NULL, e=3.14)", status=200)
case("b07-eval-raw", "POST", S + "/_eval", {**ADMIN, **RS, **O}, "c(1.5, NA, -2)", status=200)
case("b08-eval-error", "POST", S + "/_eval", {**ADMIN, **RS, **J}, 'stop("boom")', status=400)
case("b09-eval-syntax", "POST", S + "/_eval", {**ADMIN, **RS, **J}, "1 +", status=500)
case("b10-assign-script", "POST", S + "/_assign?s=x", {**ADMIN, **RS}, "1:3", status=200)
case("b11-read-assigned", "POST", S + "/_eval", {**ADMIN, **RS, **J}, "x", status=200)
case("b12-assign-rdata", "POST", S + "/_assign?s=y",
     {**ADMIN, "Content-Type": "application/x-rdata"},
     # serialize(c(a=1), NULL) base64, as rockr sends it
     "WAoAAAADAAQGAgADBQAAAAAFVVRGLTgAAAIOAAAAAT/wAAAAAAAAAAAEAgAAAAEABAAJAAAABW5hbWVzAAAAEAAAAAEABAAJAAAAAWEAAAD+",
     status=200)
case("b13-read-rdata", "POST", S + "/_eval", {**ADMIN, **RS, **J}, "y", status=200)
case("b14-assign-missing-symbol", "POST", S + "/_assign", {**ADMIN, **RS}, "1", status=403)
case("b15-eval-async", "POST", S + "/_eval?async=true", {**ADMIN, **RS, **J}, "Sys.sleep(1); 42",
     status=201, capture={"cid": "/id"}, refs={"/sessionId": "sid"})
case("b16-command-get", "GET", S + "/command/{{cid}}", ADMIN, status=200, refs={"/id": "cid", "/sessionId": "sid"})
case("b17-command-result", "GET", S + "/command/{{cid}}/result?wait=true&rm=false", {**ADMIN, **J}, status=200)
case("b18-commands", "GET", S + "/commands", ADMIN, status=200, refs={"/0/id": "cid"})
case("b19-command-delete", "DELETE", S + "/command/{{cid}}", ADMIN, status=204)
case("b20-command-missing", "GET", S + "/command/999", ADMIN, status=404)
case("b21-upload", "POST", S + "/_upload?path=hello.txt",
     {**ADMIN, "Content-Type": "multipart/form-data; boundary=XyZ"},
     '--XyZ\r\nContent-Disposition: form-data; name="file"; filename="hello.txt"\r\n'
     'Content-Type: text/plain\r\n\r\nhéllo rock\n\r\n--XyZ--\r\n', status=200)
case("b22-upload-exists", "POST", S + "/_upload?path=hello.txt",
     {**ADMIN, "Content-Type": "multipart/form-data; boundary=XyZ"},
     '--XyZ\r\nContent-Disposition: form-data; name="file"; filename="hello.txt"\r\n'
     'Content-Type: text/plain\r\n\r\nagain\n\r\n--XyZ--\r\n', status=400)
case("b23-read-upload", "POST", S + "/_eval", {**ADMIN, **RS, **J}, "readLines('hello.txt')", status=200)
case("b24-download", "GET", S + "/_download?path=hello.txt", ADMIN, status=200)
case("b25-download-missing", "GET", S + "/_download?path=nope.txt", ADMIN, status=400)
case("b26-manager-cannot-eval", "POST", S + "/_eval", {**MANAGER, **RS, **J}, "1", status=403)
case("b27-user-other-session", "GET", S, USER, status=403)
case("b28-delete", "DELETE", S, ADMIN, status=204)
case("b29-get-deleted", "GET", S, ADMIN, status=404)
case("b30-session-unknown", "GET", "/r/session/nope", ADMIN, status=404)

# --- user-owned session
U = "/r/session/{{usid}}"
case("c01-user-create", "POST", "/r/sessions", USER, status=201, capture={"usid": "/id"})
case("c02-user-eval", "POST", U + "/_eval", {**USER, **RS, **J}, "R.version$language", status=200)
case("c03-user-list", "GET", "/r/sessions", USER, status=200, refs={"/0/id": "usid"})
case("c04-manager-list", "GET", "/r/sessions", MANAGER, status=200, refs={"/0/id": "usid"})
case("c05-delete-all", "DELETE", "/r/sessions", ADMIN, status=204)
case("c06-user-gone", "GET", U, USER, status=404)

# --- server stop/start last: they change the server's state
case("a91-stop", "DELETE", "/rserver", ADMIN, status=200)
case("a92-status-stopped", "GET", "/rserver", ADMIN, status=200)
case("a93-check-stopped", "GET", "/_check", status=503)
case("a93a-version-stopped", "GET", "/rserver/_version", {**ADMIN, **O}, status=403)
case("a93a1-version-stopped-noaccept", "GET", "/rserver/_version", ADMIN, status=500)
case("a93a2-version-stopped-any", "GET", "/rserver/_version", {**ADMIN, "Accept": "*/*"}, status=500)
case("a93b-log-stopped", "GET", "/rserver/_log?limit=3", ADMIN, status=200)
case("a93c-stop-again", "DELETE", "/rserver", MANAGER, status=200)
case("a94-start", "PUT", "/rserver", ADMIN, status=200)
case("a95-status-started", "GET", "/rserver", ADMIN, status=200)
case("a96-check-started", "GET", "/_check", status=204)
case("a97-version-started", "GET", "/rserver/_version", {**ADMIN, **O}, status=200)

pathlib.Path(__file__).with_name("inputs.jsonl").write_text("".join(json.dumps(c, ensure_ascii=False) + "\n" for c in out))
print(len(out), "cases")
