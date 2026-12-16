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


# --- wave 4: session routes in depth (one admin session D, one user session E)
D, E = "/r/session/{{dsid}}", "/r/session/{{esid}}"
X = {**ADMIN, **RS}
BOSS = auth("boss")
def part(disp, content="abc", ctype=None):
    return "--B\r\nContent-Disposition: " + disp + ("\r\nContent-Type: " + ctype if ctype else "") + "\r\n\r\n" + content + "\r\n"
END = "--B--\r\n"
F = lambda fn: part(f'form-data; name="file"; filename="{fn}"', "abc", "text/plain")
def mp(name="file", filename="f.txt", content="abc\n", ctype="text/plain"):
    disp = f'form-data; name="{name}"' + (f'; filename="{filename}"' if filename is not None else "")
    return ("--B\r\nContent-Disposition: " + disp + "\r\nContent-Type: " + ctype + "\r\n\r\n" + content + "\r\n--B--\r\n")
MP = {**ADMIN, "Content-Type": "multipart/form-data; boundary=B"}
for i, (m, path, h, body, st, cap) in enumerate([
    ("POST", "/r/sessions", MANAGER, None, 403, None),
    ("POST", "/r/sessions", ADMIN, None, 201, {"dsid": "/id"}),
    ("GET", "/rserver", ADMIN, None, 200, None),
    ("GET", D, {**ADMIN, "Accept": "text/plain"}, None, 403, None),
    ("GET", D + "/", ADMIN, None, 403, None),
    ("GET", "/r/sessions/", ADMIN, None, 403, None),
    ("GET", "/r/sessions?subject=user", ADMIN, None, 200, None),
    ("GET", "/r/sessions?subject=administrator", USER, None, 200, None),
    ("GET", "/r/session/nope/_eval", ADMIN, None, 403, None),
    ("POST", "/r/session/nope/_eval", {**X, **J}, "1", 404, None),
    ("POST", "/r/session/no%20pe/commands", ADMIN, None, 403, None),
    ("GET", "/r/session/no%20pe/commands", ADMIN, None, 404, None),
    ("POST", D + "/_eval", X, "1+1", 200, None),
    ("POST", D + "/_eval", {**X, "Accept": "*/*"}, "1+1", 200, None),
    ("POST", D + "/_eval", {**X, "Accept": "application/*"}, "1+1", 200, None),
    ("POST", D + "/_eval", {**X, "Accept": "text/plain"}, "1+1", 403, None),
    ("POST", D + "/_eval", {**X, "Accept": "application/json, application/octet-stream;q=0.5"}, "1+1", 200, None),
    ("POST", D + "/_eval", {**ADMIN, **J, "Content-Type": "text/plain"}, "1+1", 403, None),
    ("POST", D + "/_eval", {**ADMIN, **J}, "1+1", 403, None),
    ("POST", D + "/_eval", {**ADMIN, **J, "Content-Type": "application/x-rscript; charset=ISO-8859-1"}, "'é'", 200, None),
    ("POST", D + "/_eval", {**ADMIN, **J, "Content-Type": "application/x-rscript; charset=bogus"}, "1", 403, None),
    ("POST", D + "/_eval", {**X, **J}, "", 403, None),
    ("POST", D + "/_eval", {**X, **J}, "'{}'", 200, None),
    ("POST", D + "/_eval", {**X, **J}, "list()", 200, None),
    ("POST", D + "/_eval", {**X, **J}, "NULL", 200, None),
    ("POST", D + "/_eval", {**X, **J}, "function(x) x", 200, None),
    ("POST", D + "/_eval", {**X, **O}, "stop('raw boom')", 403, None),
    ("POST", D + "/_eval?async=yes", {**X, **O}, "Sys.sleep(0.5); 6*7", 201, {"c1": "/id"}),
    ("GET", D + "/command/{{c1}}/result?wait=1", ADMIN, None, 200, None),
    ("GET", D + "/command/{{c1}}", ADMIN, None, 404, None),
    ("POST", D + "/_eval?async=x", {**X, **J}, "1", 400, None),
    ("POST", D + "/_eval?async=x&async=true", {**X, **J}, "1", 400, None),
    ("POST", D + "/_eval?async=&async=true", {**X, **J}, "1", 400, None),
    ("POST", D + "/_eval?async=%20", {**X, **J}, "1", 400, None),
    ("POST", D + "/_eval", {**X, **J}, ".info", 200, None),
    ("POST", D + "/_eval?async=TRUE&async=x", {**X, **J}, "Sys.sleep(0.5); stop('async boom')", 201, {"c2": "/id"}),
    ("GET", D + "/command/{{c2}}/result?wait=on&rm=off", {**ADMIN, **J}, None, 204, None),
    ("GET", D + "/command/{{c2}}", ADMIN, None, 200, None),
    ("GET", D + "/command/{{c2}}/result", {**ADMIN, "Content-Type": "text/plain"}, None, 403, None),
    ("GET", D + "/command/{{c2}}/result?rm=0", {**ADMIN, "Accept": "text/plain"}, None, 204, None),
    ("POST", D + "/_eval?async=true", {**X, **J}, "Sys.sleep(2); 1", 201, {"c3": "/id"}),
    ("GET", D + "/command/{{c3}}/result", ADMIN, None, 204, None),
    ("GET", D, ADMIN, None, 200, None),
    ("GET", D + "/commands", ADMIN, None, 200, None),
    ("GET", D + "/command/{{c3}}/result?wait=true", {**ADMIN, **J}, None, 200, None),
    ("POST", D + "/_assign?s=v&async=true", X, "{Sys.sleep(0.5); 1:3}", 201, {"c4": "/id"}),
    ("GET", D + "/command/{{c4}}/result?wait=true", ADMIN, None, 204, None),
    ("POST", D + "/_assign?s=v&async=true", {**X, "Accept": "text/plain"}, "1:3", 403, None),
    ("GET", D + "/command/5/result?wait=true&rm=false", ADMIN, None, 204, None),
    ("GET", D + "/commands", ADMIN, None, 200, None),
    ("DELETE", D + "/command/99", ADMIN, None, 404, None),
    ("POST", D + "/_assign?s=", X, "1", 400, None),
    ("POST", D + "/_assign?s=a&s=b", X, "1", 200, None),
    ("POST", D + "/_eval", {**X, **J}, "exists('a,b')", 200, None),
    ("POST", D + "/_assign?s=q'", X, "1", 500, None),
    ("POST", D + "/_assign?s=w", {**X, "Content-Type": "application/x-rdata"}, "@@@", 400, None),
    ("POST", D + "/_assign?s=w", {**X, "Content-Type": "application/x-rdata"}, "QQ", 400, None),
    ("POST", D + "/_assign?s=w", {**X, "Content-Type": "application/x-rdata"}, "Q", 400, None),
    ("POST", D + "/_assign?s=w", {**X, "Content-Type": "application/x-rdata"}, "QQ=x", 400, None),
    ("POST", D + "/_assign?s=w&async=true", {**X, "Content-Type": "application/x-rdata", "Accept": "text/plain"}, "QUJD", 403, None),
    ("GET", D + "/command/6/result?wait=true&rm=false", ADMIN, None, 204, None),
    ("GET", D + "/command/6", ADMIN, None, 200, None),
    ("POST", D + "/_assign?s=k", {**ADMIN, "Content-Type": "application/x-rdata; charset=UTF-8"}, "QU\r\nJD\n", 400, None),
    ("POST", "/r/session/nope/_assign?s=k", {**ADMIN, "Content-Type": "application/x-rdata"}, "@@", 400, None),
    ("POST", "/r/session/nope/_assign?async=x", {**ADMIN, "Content-Type": "application/x-rdata"}, "QUJD", 403, None),
    ("POST", D + "/_assign?s=w", {**X, "Content-Type": "text/plain"}, "1", 403, None),
    ("POST", D + "/_upload", MP, mp(), 200, None),
    ("POST", D + "/_upload", MP, part('form-data; name="path"', "fromform.txt") + F("f1.txt") + END, 200, None),
    ("POST", D + "/_upload?path=q.txt", MP, part('form-data; name="path"', "fromform2.txt") + F("f2.txt") + END, 200, None),
    ("POST", D + "/_upload", MP, F("C:\\\\dir\\\\ie.txt") + END, 200, None),
    ("POST", D + "/_upload", MP, part("form-data; name=\"file\"; filename*=UTF-8''%C3%A9t%C3%A9.txt", "abc", "text/plain") + END, 200, None),
    ("POST", D + "/_upload", MP, part('form-data; name="file"; filename="q\\"uote.txt"', "abc", "text/plain") + END, 200, None),
    ("POST", D + "/_upload", MP, part('attachment; name=file; filename=bare.txt', "abc", "text/plain") + END, 200, None),
    ("POST", D + "/_upload", MP, F("first.txt") + F("second.txt") + END, 200, None),
    ("POST", D + "/_upload", MP, part('form-data; name="FILE"; filename="upper.txt"', "abc", "text/plain") + END, 403, None),
    ("POST", D + "/_upload", MP, F("noend.txt"), 403, None),
    ("POST", D + "/_upload", {**ADMIN, "Content-Type": "multipart/form-data"}, F("nob.txt") + END, 403, None),
    ("POST", D + "/_upload", {**ADMIN, "Content-Type": "multipart/mixed; boundary=B"}, F("mixed.txt") + END, 403, None),
    ("POST", D + "/_upload", MP, part('form-data; name="temp"', "true") + F("intemp.txt") + END, 200, None),
    ("POST", "/r/session/nope/_upload?temp=x", MP, F("z.txt") + END, 400, None),
    ("POST", "/r/session/nope/_upload?temp=x", MP, "garbage", 403, None),
    ("GET", D, {**ADMIN, "Content-Type": "multipart/form-data; boundary=B"}, "garbage", 403, None),
    ("GET", D + "?x=%zz", ADMIN, None, 200, None),
    ("GET", "/r/sessions?subject=%zz", ADMIN, None, 400, None),
    ("GET", D + "/command/zz/result?wait=x", ADMIN, None, 400, None),
    ("POST", D + "/_upload", MP, mp(), 400, None),
    ("POST", D + "/_upload?overwrite=true", MP, mp(content="new"), 200, None),
    ("POST", D + "/_upload?path=sub/dir/g.csv", MP, mp(), 200, None),
    ("POST", D + "/_upload?path=sub", MP, mp(), 400, None),
    ("POST", D + "/_upload?path=../x.txt", MP, mp(), 400, None),
    ("POST", D + "/_upload?path=%252e%252e/y.txt", MP, mp(), 400, None),
    ("POST", D + "/_upload?path=%25zz", MP, mp(), 400, None),
    ("POST", D + "/_upload?path=a%2Bb+c.txt", MP, mp(), 200, None),
    ("POST", D + "/_upload?path=t.txt&temp=true", MP, mp(content="tmp"), 200, None),
    ("POST", D + "/_upload?path=/abs.txt", MP, mp(), 200, None),
    ("POST", D + "/_upload?path=nodir/../../escape.txt", MP, mp(), 400, None),
    ("POST", D + "/_upload?path=nodir/../f.txt", MP, mp(content="clobbered"), 400, None),
    ("POST", D + "/_upload?path=m/b/../c/x.txt", MP, mp(), 500, None),
    ("POST", D + "/_upload?path=w1252.txt", {**ADMIN, "Content-Type": "multipart/form-data; boundary=B; charset=windows-1252"}, mp(), 200, None),
    ("GET", D + "/command/1/result", {**ADMIN, "Content-Type": "application/octet-stream; charset=UTF-16"}, None, 404, None),
    ("POST", D + "/_upload", MP, mp(name="other"), 403, None),
    ("POST", D + "/_upload", MP, mp(filename=None), 403, None),
    ("POST", D + "/_upload", MP, mp(filename="d/n.txt"), 200, None),
    ("POST", D + "/_upload", MP, mp(filename=""), 400, None),
    ("POST", D + "/_upload", {**ADMIN, "Content-Type": "text/plain"}, "x", 403, None),
    ("POST", D + "/_upload", MP, "garbage", 403, None),
    ("POST", D + "/_upload?temp=maybe", MP, mp(), 400, None),
    ("POST", D + "/_eval", {**X, **J}, "list.files(recursive=TRUE, all.files=TRUE)", 200, None),
    ("POST", D + "/_eval", {**X, **J}, "readLines(file.path(tempdir(), 't.txt'))", 200, None),
    ("GET", D + "/_download?path=f.txt", ADMIN, None, 200, None),
    ("GET", D + "/_download?path=sub/dir/g.csv", ADMIN, None, 200, None),
    ("GET", D + "/_download?path=a%2Bb+c.txt", ADMIN, None, 200, None),
    ("GET", D + "/_download?path=t.txt&temp=true", ADMIN, None, 200, None),
    ("GET", D + "/_download", ADMIN, None, 403, None),
    ("GET", D + "/_download?path=sub", ADMIN, None, 400, None),
    ("GET", D + "/_download?path=../../../conf/application.yml", ADMIN, None, 400, None),
    ("GET", D + "/_download?path=%25zz", ADMIN, None, 400, None),
    ("GET", D + "/_download?path=abs.txt", ADMIN, None, 200, None),
    *[c for n in ["x.json", "x.R", "X.TXT", "noext", "a.tar.gz", "p.html", "q.pdf", "%C3%A9.txt", "r.txt%23frag", "dot."]
      for c in [("POST", D + "/_upload?path=" + n, MP, mp(), 200, None), ("GET", D + "/_download?path=" + n, ADMIN, None, 200, None)]],
    ("POST", D + "/_eval", {**X, **J}, "quit()", 500, None),
    ("POST", D + "/_eval", {**X, **J}, "1", 500, None),
    ("POST", D + "/_upload?path=t2.txt&temp=true", MP, mp(), 500, None),
    ("GET", D + "/commands", ADMIN, None, 200, None),
    ("DELETE", D, ADMIN, None, 204, None),
    ("POST", "/r/sessions", USER, None, 201, {"esid": "/id"}),
    ("GET", E, ADMIN, None, 403, None),
    ("GET", E, BOSS, None, 200, None),
    ("DELETE", E, ADMIN, None, 403, None),
    ("POST", E + "/_eval", {**X, **J}, "1", 200, None),
    ("GET", E + "/commands", USER, None, 200, None),
    ("GET", D, USER, None, 404, None),
    ("DELETE", "/r/sessions", USER, None, 204, None),
    ("GET", E, USER, None, 200, None),
    ("POST", "/r/sessions", USER, None, 201, {"fsid": "/id"}),
    ("DELETE", "/r/session/{{fsid}}", BOSS, None, 204, None),
    ("DELETE", E, USER, None, 204, None),
]):
    case(f"d{i:03d}-session", m, path, h, body, status=st, capture=cap)

# --- wave 5: packages (the local repository of rock-home.sh holds `ruckpkg`), DataSHIELD
PK, PKS, DS = "/rserver/package", "/rserver/packages", "/rserver/packages/_datashield"
for i, (m, path, h, st) in enumerate([
    ("GET", PKS, ADMIN, 200),
    ("GET", PKS, {**ADMIN, "Accept": "*/*"}, 200),
    ("GET", PKS, {**ADMIN, "Accept": "text/plain"}, 403),
    ("GET", PKS, {**ADMIN, "Accept": "application/*"}, 200),
    ("GET", PKS, USER, 403),
    ("GET", PKS, {**MANAGER, **J}, 200),
    ("GET", PK + "/ruckpkg", {**ADMIN, **J}, 404),
    ("POST", PKS + "?name=ruckpkg", ADMIN, 201),
    ("GET", PK + "/ruckpkg", {**ADMIN, **J}, 200),
    ("GET", PK + "/ruckpkg", ADMIN, 200),
    ("GET", DS, {**ADMIN, **J}, 200),
    ("GET", DS, {**ADMIN, **O}, 200),
    ("GET", DS, ADMIN, 200),
    ("GET", DS, {**ADMIN, "Accept": "text/plain"}, 403),
    ("GET", PKS, {**ADMIN, **J}, 200),
    ("PUT", PKS, ADMIN, 200),
    ("PUT", PKS, {**MANAGER, **J}, 200),
    ("DELETE", PK + "/ruckpkg", ADMIN, 204),
    ("GET", PK + "/ruckpkg", {**ADMIN, **J}, 404),
    ("POST", PKS + "?name=ruckpkg&manager=", MANAGER, 201),
    ("DELETE", PKS + "?name=ruckpkg,notapkg", ADMIN, 204),
    ("GET", PK + "/ruckpkg", {**ADMIN, **J}, 404),
    ("POST", PKS + "?name=ruckpkg&manager=CRAN", ADMIN, 201),
    ("DELETE", PKS + "?name=notapkg&name=ruckpkg", ADMIN, 204),
    ("GET", PK + "/ruckpkg", {**ADMIN, **J}, 404),
    ("POST", PKS, ADMIN, 403),
    ("POST", PKS + "?name=", ADMIN, 400),
    ("POST", PKS + "?name=bad%27name", ADMIN, 400),
    ("POST", PKS + "?name=bad%27name", {**ADMIN, **J}, 400),
    ("POST", PKS + "?name=a%5C", ADMIN, 500),
    ("POST", PKS + "?name=a&name=b", ADMIN, 400),
    ("POST", PKS + "?name=notapkg", ADMIN, 201),
    ("POST", PKS + "?name=a+b&manager=other", ADMIN, 201),
    ("POST", PKS + "?name=%C3%A9%25%3F%23%7B%7D%22%5E%60%7C%3C%3E%5B%5D%3B%3A%40%26%3D%2B%24%2C-_.%21%7E*%27%28%29&manager=x", ADMIN, 201),
    ("POST", PKS + "?name=x/y&manager=nope", ADMIN, 201),
    ("POST", PKS + "?name=%01%7F%C2%A0%E2%80%80%F0%9F%98%80&manager=nope", ADMIN, 201),
    ("POST", PKS + "?name=bad%27&manager=gh", ADMIN, 400),
    ("POST", PKS + "?name=a/&manager=github", ADMIN, 403),
    ("POST", PKS + "?name=/b&manager=GitHub", ADMIN, 400),
    ("POST", PKS + "?name=a/b%27&manager=gh", ADMIN, 400),
    ("POST", PKS + "?name=a%27/b&manager=gh&ref=dev", ADMIN, 400),
    ("POST", PKS + "?name=x%27&manager=bioc", ADMIN, 400),
    ("POST", PKS + "?name=x%27&manager=Bioconductor", ADMIN, 400),
    ("POST", PKS + "?name=%zz", ADMIN, 400),
    ("POST", PKS + "?name=ok", USER, 403),
    ("DELETE", PKS, ADMIN, 403),
    ("DELETE", PKS + "?name=", ADMIN, 204),
    ("DELETE", PKS + "?name=bad%27name", ADMIN, 204),
    ("DELETE", PK + "/bad%27name", ADMIN, 204),
    ("GET", PK + "/bad%27name", {**ADMIN, **J}, 500),
    ("GET", PK + "/notapkg", {**ADMIN, **O}, 200),
    ("GET", PK + "/notapkg", ADMIN, 404),
    ("GET", PK + "/notapkg", {**ADMIN, "Accept": "text/plain"}, 403),
    ("GET", PK + "/jsonlite", {**ADMIN, "Accept": "*/*"}, 200),
    ("GET", PK + "/Rserve", {**ADMIN, **J}, 200),
    ("GET", PK + "/data.table", {**ADMIN, **J}, 404),
    ("GET", PK + "/R.utils", {**ADMIN, **O}, 200),
    ("GET", PK + "/a.png", {**ADMIN, **J}, 404),
    ("GET", PK + "/a.HTML", {**ADMIN, **J}, 404),
    ("GET", PK + "/a.exe", {**ADMIN, **J}, 404),
    ("GET", PK + "/a.yml", {**ADMIN, "Accept": "text/plain"}, 403),
    ("GET", "/r/session/nope.json", {**ADMIN, **J}, 404),
    ("GET", "/r/session/nope.exe", {**ADMIN, **J}, 404),
    ("GET", "/r/session/nope.exe", ADMIN, 404),
    ("DELETE", "/r/session/nope.zip", USER, 404),
    ("POST", PKS + "?name=%2F%2Fb&manager=nope", ADMIN, 201),
    ("POST", PKS + "?name=e%CC%81%E2%84%AB&manager=nope", ADMIN, 201),
    ("GET", PK + "/data.table", {}, 401),
    ("GET", "/r/session/x.exe", J, 401),
]):
    case(f"e{i:03d}-packages", m, path, h, status=st)

# --- wave 6: what Jetty, Spring Security's firewall and Spring MVC answer before a controller.
# Only answers whose headers do not depend on the JVM's reflection order (several methods in
# `Allow`): those are compared as sets by `rust/raw-check.py`, with what the recorder cannot send.
for i, (m, path, h, st) in enumerate([
    ("HEAD", "/", {}, 200),
    ("HEAD", "/rserver", ADMIN, 200),
    ("HEAD", "/rserver/package/zzz", ADMIN, 404),
    ("HEAD", "/nothing", ADMIN, 403),
    ("HEAD", "/r/session/x/_eval", ADMIN, 403),
    ("OPTIONS", "/", {}, 200),
    ("OPTIONS", "/_check", {}, 200),
    ("OPTIONS", "/r/session/x/_eval", ADMIN, 200),
    ("OPTIONS", "/rserver/_version", ADMIN, 200),
    ("OPTIONS", "/rserver", {}, 401),
    ("OPTIONS", "/nothing", ADMIN, 403),
    ("OPTIONS", "/rserver/xyz", ADMIN, 403),
    ("PATCH", "/", {}, 401),
    ("POST", "/_check", {}, 401),
    ("POST", "/", ADMIN, 403),
    ("DELETE", "/rserver/_log", ADMIN, 403),
    ("PATCH", "/r/session/x/_assign", USER, 403),
    ("PUT", "/_info", {**ADMIN, **J}, 403),
    ("POST", "/rserver/xyz", ADMIN, 403),
    ("GET", "/rserver/", ADMIN, 403),
    ("GET", "/r/sessions/", {}, 401),
    ("GET", "/rserver/package/", ADMIN, 403),
    ("GET", "/nothing", {**ADMIN, **J}, 403),
    ("GET", "/nothing", {**ADMIN, "Accept": "text/plain"}, 403),
    ("GET", "/rserver;x=1", ADMIN, 401),
    ("GET", "/rserver/_log;x", ADMIN, 401),
    ("GET", PK + "/a%2Eexe", ADMIN, 401),
    ("GET", PK + "/a%3Bb", ADMIN, 401),
    ("GET", PK + "/a.b;x=1", ADMIN, 401),
    ("GET", PK + "/%E2%80%A8", ADMIN, 401),
    ("GET", PK + "/%C2%85", {**ADMIN, **J}, 404),
    ("GET", PK + "/a%7Bb", {**ADMIN, **J}, 404),
    ("GET", "/rserver%2F_log", ADMIN, 400),
    ("GET", PK + "/a%25b", ADMIN, 400),
    ("GET", PK + "/a%5Cb", ADMIN, 400),
    ("GET", PK + "/a%09b", ADMIN, 400),
    ("GET", PK + "/%2e", ADMIN, 400),
    ("GET", PK + "/a%C3b?x=1", ADMIN, 400),
    ("GET", PK + "/a%00b", ADMIN, 400),
    ("GET", "/x/..;/y", ADMIN, 400),
    ("TRACE", "/", {}, 401),
]):
    case(f"f{i:03d}-dispatch", m, path, h, status=st)

# --- server stop/start last: they change the server's state
case("a90-session-before-stop", "POST", "/r/sessions", ADMIN, status=201, capture={"zsid": "/id"})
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
case("a98-session-after-restart", "GET", "/r/session/{{zsid}}", ADMIN, status=404)
case("a97-version-started", "GET", "/rserver/_version", {**ADMIN, **O}, status=200)

pathlib.Path(__file__).with_name("inputs.jsonl").write_text("".join(json.dumps(c, ensure_ascii=False) + "\n" for c in out))
print(len(out), "cases")
