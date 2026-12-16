#!/usr/bin/env python3
r"""Send the same raw requests to two servers (the Java Rock, the Rust build) and compare the
answers: requests no HTTP client library sends as written (`//`, `\\`, no Host, odd methods),
and configurations the recorded cases cannot hold (security.enabled: false).

Usage: raw-check.py JAVA_PORT RUST_PORT REQUESTS_FILE
Each line of REQUESTS_FILE: METHOD TARGET [anon] [nohost] [http10] [host=H] [accept=A]
[hdr=NAME:VALUE]... (admin credentials unless `anon`; `_` is a space in A and VALUE, which take
`\xNN` escapes for raw bytes). Date, Connection and framing headers are ignored, Allow
and Accept (JVM reflection order) compared as sets, timestamps and the Whitelabel date normalized.
"""
import re
import socket
import sys

AUTH = b"Authorization: Basic YWRtaW5pc3RyYXRvcjpwYXNzd29yZA==\r\n"
IGNORED = {"date", "connection", "content-length", "transfer-encoding", "keep-alive"}


def build(line):
    method, target, *flags = line.split(" ")
    opts = dict(f.split("=", 1) for f in flags if "=" in f and not f.startswith("hdr="))
    extra = [f[4:] for f in flags if f.startswith("hdr=")]
    version = "HTTP/1.0" if "http10" in flags else "HTTP/1.1"
    req = f"{method} {target} {version}\r\n".encode("latin-1")
    if "nohost" not in flags:
        req += f"Host: {opts.get('host', 'localhost')}\r\n".encode("latin-1")
    if "anon" not in flags:
        req += AUTH
    if "accept" in opts:
        req += f"Accept: {opts['accept'].replace('_', ' ')}\r\n".encode("latin-1")
    for h in extra:
        req += h.replace("_", " ").encode("latin-1").decode("unicode_escape").encode("latin-1") + b"\r\n"
    return req + b"Connection: close\r\n\r\n"


def send(port, req):
    s = socket.create_connection(("127.0.0.1", port))
    s.settimeout(30)
    s.sendall(req)
    data = b""
    while chunk := s.recv(65536):
        data += chunk
    s.close()
    head, _, body = data.partition(b"\r\n\r\n")
    lines = head.decode("latin-1").split("\r\n")
    headers = {}
    for h in lines[1:]:
        k, _, v = h.partition(":")
        k, v = k.strip().lower(), v.strip()
        if k in IGNORED:
            continue
        if k in ("allow", "accept"):
            v = sorted(x.strip() for x in v.split(","))
        headers[k] = v
    if "chunked" in head.decode("latin-1").lower():
        out, rest = b"", body
        while rest:
            size, _, rest = rest.partition(b"\r\n")
            n = int(size.split(b";")[0] or b"0", 16)
            if n == 0:
                break
            out, rest = out + rest[:n], rest[n + 2:]
        body = out
    body = re.sub(rb'"timestamp":"[^"]*"', b'"timestamp":"T"', body)
    body = re.sub(rb'"freeMemory":[0-9]+', b'"freeMemory":0', body)
    body = re.sub(rb"<div id='created'>[^<]*</div>", b"<div id='created'>D</div>", body)
    return lines[0].split(" ", 2)[1], headers, body


def main():
    java, rust, path = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
    failed = 0
    lines = [l.rstrip("\n") for l in open(path) if l.strip() and not l.startswith("#")]
    for line in lines:
        req = build(line)
        a, b = send(java, req), send(rust, req)
        if a != b:
            failed += 1
            print(f"DIFF {line}\n  java: {a}\n  rust: {b}")
    print(f"{len(lines) - failed}/{len(lines)} same")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
