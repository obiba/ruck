# Rserve QAP1: the subset Rock uses

Scope: the parts of the Rserve QAP1 client that Rock actually uses, enough to replace
`net.rforge:REngine/Rserve` in Rust.

Source aliases (pinned so line numbers stay valid):
- **ROCK** = `../rock/src/main/java/org/obiba/rock/` (github.com/obiba/rock)
- **RSRV** = `github.com/s-u/Rserve@b94ab39` (`src/Rsrv.h`, `src/Rserv.c`, `src/qap_encode.c`, `src/qap_decode.c`, `R/conn.R`)
- **JCL** = `github.com/s-u/REngine@4455acb`, Java Rserve client under `Rserve/` (`RConnection.java`, `RFileInputStream.java`, `RFileOutputStream.java`, `RserveException.java`, `protocol/RTalk.java`, `protocol/RPacket.java`, `protocol/REXPFactory.java`)
- **JRE** = the same REngine commit, top level (`REXP.java`, `RList.java`, `REXPGenericVector.java`, …)
- **DEV** = https://www.rforge.net/Rserve/dev.html

Rock pins `net.rforge:Rserve` and `REngine` at **0.6-8.1** (`rock/pom.xml:37,441-452`), released 2013-06-17 on
Maven Central. I diffed the 0.6-8.1 `-sources.jar` against JCL master. Every byte sent on the wire is the same;
the only differences are additions (OCAP/OOB, `RConnection(Socket)`). There is one difference in behaviour that
Rock depends on, `REXPGenericVector.asNativeJavaObject` (see T10). The line numbers below are from master.

## 1. What Rock uses

### 1.1 Client calls

| Call | Where (ROCK) | Wire |
|---|---|---|
| `new RConnection("127.0.0.1", port)` | `service/RSessionService.java:119`, `service/RServerService.java:297` | TCP connect, then read the 32-byte ID string |
| `needLogin()` | `RSessionService.java:121` (login commented out), `RServerService.java:299` | none (reads the parsed ID flags) |
| `login(user, pwd)` | `RServerService.java:305`, using the first entry of `pwdfile` when Rserv.conf has `auth required` | `CMD_login` |
| `setStringEncoding(enc)` | `RSessionService.java:126` (only if non-empty), `RServerService.java:310` (always) | `CMD_setEncoding` |
| `eval(String)` | `r/AbstractROperation.java:110` (always as `"try(" + cmd + ")"`), `RSessionService.java:130,133` (raw, no `try`) | `CMD_eval` with DT_STRING |
| `assign(String, String)` | `AbstractROperation.java:51`, called from `r/StringAssignROperation.java:29` | `CMD_setSEXP` with DT_STRING + DT_STRING |
| `assign(String, REXP)` with `REXPRaw` | `AbstractROperation.java:76`, called from `r/DataAssignROperation.java:34` | `CMD_setSEXP` with DT_STRING + DT_SEXP(XT_RAW) |
| `assign(String, byte[])` | `AbstractROperation.java:60`: **dead code**, `assign(sym, byte[], bool)` has no caller | (would be the same as above, `REngine.java:144`) |
| `createFile(fn)` + `write` + `close` | `AbstractROperation.java:145` (writeFile), used by `FileWriteROperation:30`, `DataSHIELDPackagesROperation:32` | `CMD_createFile`, n × `CMD_writeFile`, `CMD_closeFile` |
| `openFile(fn)` + `read` + `close` | `AbstractROperation.java:177` (readFile), used by `FileReadROperation:30`, `FolderReadROperation:48` | `CMD_openFile`, n × `CMD_readFile`, `CMD_closeFile` |
| `isConnected()` | `AbstractROperation.java:39`, `domain/RServeSession.java:209` | none (a local flag, JCL `RConnection.java:538`) |
| `close()` | `RServerService.java:126,210`, `RServeSession.java:187` | none (closes the socket, JCL `RConnection.java:235-242`) |
| `shutdown()` | `RServerService.java:222,249` | `CMD_shutdown` |

Not used anywhere in ROCK: `voidEval`, `parseAndEval`, `serverShutdown`, `serverEval`, `detach`/`attach`,
`removeFile`, `setSendBufferSize`, `assign(String, REXP)` with anything other than `REXPRaw`.

### 1.2 REXP types and accessors

| Accessor | Where (ROCK) | Wire type needed |
|---|---|---|
| `inherits("try-error")` | `AbstractROperation.java:115` | attributes (`class`) on any type, normally XT_ARRAY_STR |
| `isRaw()`, cast to `REXPRaw`, `asBytes()` | `r/AbstractROperationWithResult.java:48,55`; `rest/RSessionController.java:364,414`; `rest/RServerController.java:106`; `rest/RServerPackageController.java:34`; `service/RPackagesService.java:87,183` | XT_RAW (every `serialize({..}, NULL)` result) |
| `asString()` (= `asStrings()[0]`) | `RServeSession.java:215,233`; `RServerService.java:270,377`; `RSessionController.java:378`; `RPackagesService.java:189` | XT_ARRAY_STR |
| `asStrings()` | `FolderReadROperation.java:44-45`; `REvaluationRuntimeException.java:44`; `RPackagesService.java:78`; `RStringMatrix.java:41-43` | XT_ARRAY_STR, including NA (null in Java) |
| `getAttribute("dimnames")` → `asList()` → `at(0/1)`, `isNull()`, `asStrings()` | `domain/RStringMatrix.java:37-43` | a character matrix: XT_ARRAY_STR with attribute `dim` and `dimnames` (XT_VECTOR of 2 × STR-or-NULL) |
| `isLogical()` | `RPackagesService.java:64` (`packageDescription()` returns `NA` when the package is missing) | XT_ARRAY_BOOL |
| `asNativeJavaObject()` on a named list | `RPackagesService.java:65-67` (`packageDescription` result) | XT_VECTOR with a `names` attribute, items XT_ARRAY_STR |
| `asList()`, `keys()`, `at(key)`, `asInteger()`, `asNativeJavaObject()` | `service/RServerInfoService.java:50-57` (`system.info()` → `list(cores=, freeMemory=)`) | XT_VECTOR + names; XT_ARRAY_INT (or XT_ARRAY_DOUBLE when the R literal is `-1`) |
| exceptions `RserveException`, `REngineException`, `REXPMismatchException` | `AbstractROperation.java:52,62,77,111`; `rest/RSessionAdvice.java:76-87` (RserveException → HTTP 500) | |

Decoder must handle: XT_NULL, XT_ARRAY_INT, XT_ARRAY_DOUBLE, XT_ARRAY_STR, XT_ARRAY_BOOL, XT_RAW, XT_VECTOR,
XT_LIST_TAG (attribute pairlists) and XT_SYMNAME (the tags). Every other type, for example the `condition`
attribute of a try-error, which contains an XT_LANG_* call, can be **skipped by its length**.
Encoder must handle: XT_RAW only (no attributes).

### 1.3 Connection lifecycle and spawning
- **One connection per operation** for server-level calls: `RServerService.execute()` opens a connection, runs
  `getwd()`, runs the operation, closes, then deletes the R work dir locally (`RServerService.java:118-134`).
  The liveness probe does the same every 10 s (`:157-163,200-215`).
- **One long-lived connection per R session**: `RSessionService.java:73,115-138` → `RServeSession.java:64-77`.
  Right after connecting it evaluates `RAppArmor::aa_change_profile(..)` (optional) and `.info <- jsonlite::fromJSON(..)`
  **without** `try()`, so an R error there comes back as RESP_ERR (T7).
- The host is always `127.0.0.1` (`RSessionService.java:142-143`, `RServerService.java:297`). The port is the `port`
  key in Rserv.conf, default 6311 (`Resources.java:29,74-80`); the shipped conf sets `port 7311` (`src/dist/conf/Rserv.conf`).
- Encoding is the `encoding` key in Rserv.conf, default `"native"` (`Resources.java:31,81-83`); the shipped conf sets `encoding utf8`.
  The server also applies that key itself at startup (RSRV `Rserv.c:1564-1567`), so `setStringEncoding` repeats it.
- Spawn (`RServerService.java:315-338`): `[r.exec, "-e", "library(Rserve) ; Rserve(args='--vanilla --RS-workdir <home>/work/R --RS-conf <home>/conf/Rserv.conf')"]`,
  cwd `<home>/work/R`, stdout+stderr appended to `<home>/logs/Rserve.log`. `r.exec` defaults to `/usr/bin/R` (`src/dist/conf/application.yml:22-23`).
  `Rserve()` runs `R CMD <pkg>/libs/Rserve <args>` (RSRV `R/conn.R:23-28`), which daemonizes, so Rock
  waits for exit code 0 (`RServerService.java:229-231`). Before starting, Rock sends `shutdown()` to any old instance (`:221-225`).
- Rserve runs each connection in a forked child with its own working directory `<workdir>/conn<pid>` (RSRV `Rserv.c:2715-2730`),
  so R state does not survive a connection.
- Shipped Rserv.conf: `remote disable`, `port 7311`, `encoding utf8`, auth commented out, `source ../../conf/Rprofile.R`.

## 2. Protocol (primary sources)

### 2.1 Handshake
- The server sends **32 bytes** as soon as the client connects: `Rsrv` + 4-char version + `QAP1` + five 4-byte attributes
  (RSRV `Rsrv.h:38-63`; DEV "ID string"). The current server sends `"Rsrv0103QAP1\r\n\r\n--------------\r\n"` (RSRV `Rserv.c:973`).
- When auth is required, the server overwrites the attributes: `ARuc` at 16, `K` + 2 salt chars + space at 20, and `ARpt` at 24 if
  `plaintext enable`. Without crypt support it writes only `ARpt` at 16 (RSRV `Rserv.c:3985-4000`).
- Java client checks (JCL `RConnection.java:149-205`): it does one `read()` of 32 bytes and fails if it got fewer;
  the bytes must start with `Rsrv`; it parses the version as an int and rejects anything >103; bytes 8-12 must be `QAP1`;
  it scans the 4-byte attributes 12..32: `ARpt` → auth plain, only if no other method was seen; `ARuc` → auth crypt; `K??` → salt.
  `needLogin()` returns `authReq` (`:543`).
- The `RsOC` (OCAP) handshake (`:157-172`) is not used by Rock. Reject it.

### 2.2 Message header (16 bytes, little-endian)
`[0] int cmd | [4] int len (low 32 bits) | [8] int msg_id (was "data offset") | [12] int len high 32 bits`
(RSRV `Rsrv.h:66-88`; DEV "QAP1 message oriented protocol"). Every int and double is little-endian (Intel byte order) (`Rsrv.h:68-72`).
- Request: the Java client always writes `msg_id=0` and `res=0` (JCL `RTalk.java:257-260`).
- Response: `cmd = RESP_OK (0x10001)` or `RESP_ERR (0x10002)`, with the status in bits 24-30: `CMD_STAT(x) = (x>>24)&127`
  (RSRV `Rsrv.h:109-116`). The server fills `res` with `len>>32` on 64-bit builds (RSRV `Rserv.c:916-928`).
- Java treats a response as OK when `(cmd&15)==1` and reads the status as `(cmd>>24)&127` (JCL `RPacket.java:32,40`). It reads only
  the low 32-bit `len` (JCL `RTalk.java:219-232`), so responses ≥2 GiB break (T6).

### 2.3 Parameters (DT_*) in the payload
Each parameter has a 4-byte header: `byte type | 24-bit LE length`. If `type & DT_LARGE(0x40)` is set, the header is 8 bytes and
the length is 56 bits: the low 24 bits in bytes 1-3, the next 32 bits in bytes 4-7 (RSRV `Rsrv.h:91-105,280`; server parser
`Rserv.c:4141-4150`). Java sets DT_LARGE only when `len > 0xfffff0`, and then writes 32 bits only (JCL `RTalk.java:128-140`).
Used types: `DT_INT=1`, `DT_STRING=4`, `DT_BYTESTREAM=5`, `DT_SEXP=10` (RSRV `Rsrv.h:270-275`).
- **DT_STRING**: UTF-8 bytes, then a NUL, then zero padding to a multiple of 4. If the length is already a multiple of 4 after
  the NUL, no padding is added (JCL `RTalk.java:280-298`; DEV "Additions in version 0.2").
- **DT_INT**: 4 bytes (JCL `RTalk.java:322-331`).
- **DT_BYTESTREAM**: raw bytes (JCL `RFileOutputStream.java:74-82`).
- **DT_SEXP**: one encoded REXP (§2.5).

### 2.4 Commands Rock needs
Codes from RSRV `Rsrv.h:197-257` and JCL `RTalk.java:36-65`; request bodies from JCL; server handlers from RSRV `Rserv.c`.

| Cmd | Code | Request body | OK response body | Server handler |
|---|---|---|---|---|
| CMD_login | 0x001 | DT_STRING `user\npwd` (crypt: `user\n` + `crypt(salt,pwd)`) (JCL `RConnection.java:500-519`) | none | `Rserv.c:4354-4385` |
| CMD_eval | 0x003 | DT_STRING `expr + "\n"` (JCL `RConnection.java:311-318`) | DT_SEXP (or DT_SEXP\|DT_LARGE, 8-byte header) + REXP (JCL `:283-306`) | `Rserv.c:4707-4880` |
| CMD_shutdown | 0x004 | none (JCL `:444-451`) | none; the server then SIGTERMs its parent and exits, unless conf `shutdown disable` → ERR_disabled | `Rserv.c:4389-4406` |
| CMD_openFile | 0x010 | DT_STRING fn (JCL `RFileInputStream.java:36-42`) | none | `fopen(fn,"rb")`, `Rserv.c:4470-4486` |
| CMD_createFile | 0x011 | DT_STRING fn (JCL `RFileOutputStream.java:42-48`) | none | `fopen(fn,"wb")`, same block |
| CMD_closeFile | 0x012 | empty (JCL `RFileInputStream.java:81-86`) | none | `Rserv.c:4508-4519` |
| CMD_readFile | 0x013 | DT_INT max bytes (JCL `RFileInputStream.java:62-76`) | **raw bytes with no DT header**; empty means EOF | `Rserv.c:4521-4556` |
| CMD_writeFile | 0x014 | DT_BYTESTREAM chunk (JCL `RFileOutputStream.java:74-82`) | none | `Rserv.c:4558-4583` |
| CMD_setSEXP | 0x020 | DT_STRING sym, then DT_STRING value, or DT_SEXP value (JCL `RConnection.java:324-352`, `:393-417`) | none | `Rserv.c:4587-4650` |
| CMD_setEncoding | 0x082 | DT_STRING `native`, `latin1` or `utf8` (JCL `:478-484`) | none; any other value → ERR_inv_par | `Rserv.c:4417-4433`, `:723-727` |

Semantics:
- `CMD_setSEXP` with a DT_STRING value creates a length-1 character vector with the value **not parsed**, and binds it in
  `.GlobalEnv` (`Rserv.c:4618-4624`). The symbol name is not parsed either: `install(name)` (JCL doc `RConnection.java:321`).
- `CMD_eval` with a string: the server parses it into as many expressions as it contains, evaluates them in order with
  `R_tryEval`, stops at the first error, and returns the **last** value (`Rserv.c:4738-4770`).
  - A parse failure returns `RESP_ERR` with stat = ParseStatus: 2 means incomplete, 3 means syntax error (`:4749-4750`; JCL `RserveException.java:29-30`).
  - An R error returns `RESP_ERR` with `SET_STAT(.., -Rerror)` (`:4794`). `R_tryEval` sets the flag to 1, so the status reads back as **127** (`(-1)&127`, `Rsrv.h:110`).
  - A result too big for the send buffer returns `ERR_object_too_big` (0x4c) with a 4-byte size, but only if `maxsendbuf` is set; by default the server grows a temporary buffer (`:4810-4860`).
- `CMD_readFile`: if no DT_INT is sent, the server uses its own buffer size. Above that size it mallocs a temporary buffer (`:4530-4545`).
  `fread` returning 0 sends `RESP_OK` with no body; Java treats that as EOF (`RFileInputStream.java:68-72`).
  DEV says the response is DT_BYTESTREAM, **but the server sends the bytes bare** (`Rserv.c:4549`). Follow the server.
- File I/O needs conf `fileio enable` (the default, `Rserv.c:318,1600-1601`); otherwise the server returns ERR_accessDenied.
  Paths are relative to the per-connection workdir. Only one file is open at a time per connection: opening another closes the previous one (`:4476`).
- "No commands except CMD_set/assignREXP with DT_SEXP accept large input, in particular all file operations" (`Rserv.c:56-59`).
  So **writeFile chunks must stay ≤ 0xfffff0**. Java's own chunks are the `BufferedOutputStream` size (8 KiB) and the `BufferedInputStream`
  size of 81920 bytes for reads (`AbstractROperation.java:29,145,177`).
- Incoming packets larger than `maxinbuf` (default 256 MiB, `Rserv.c:981`, conf key `maxinbuf` in KiB `:1426-1431`) are
  drained and answered with ERR_data_overflow (0x4b) (`:4170-4184`). **A raw upload over 256 MiB fails** unless conf raises it.
- Responses are written all at once from one send buffer (default 2 MiB, auto-grows; `Rserv.c:253-254,3961`).

### 2.5 REXP encoding (XT_*)
Header: `byte type | 24-bit len`. `type & 0x3f` is the XT code, `0x40` is XT_LARGE (an 8-byte header with a 56-bit length, as for DT),
and `0x80` is XT_HAS_ATTR (RSRV `Rsrv.h:283-345`). When XT_HAS_ATTR is set, **the attribute REXP comes first**, inside
the outer length, and is followed by the data (DEV "Attributes"; decoder RSRV `qap_decode.c:53-60`; JCL `REXPFactory.java:133-144`).
The attribute is always an XT_LIST_TAG pairlist, i.e. the R `ATTRIB(x)` (`qap_encode.c:30,56,157,175-193`).

| XT | Code | Payload as the server sends it (RSRV `qap_encode.c`) | Java decode (JCL `REXPFactory.java`) |
|---|---|---|---|
| XT_NULL | 0 | empty (`:160-165`) | `REXPNull` (`:145-148`) |
| XT_SYMNAME | 19 | C string, NUL, **zero** padding to 4 (`:350-366`) | `REXPSymbol` (`:383-397`) |
| XT_VECTOR | 16 | n × REXP, with no count (`:309-318`) | `REXPGenericVector`; names come from attr `names` (`:306-337`) |
| XT_LIST_TAG | 21 | pairs `value REXP, tag REXP(SYMNAME)` (`:175-193`) | `REXPList` with names (`:254-277`) |
| XT_ARRAY_INT | 32 | n × int32; NA = `0x80000000` (`:320-340`; JRE `REXPInteger.java:8`) | `REXPInteger`, or `REXPFactor` if the attrs are class=factor plus levels (`:216-244`) |
| XT_ARRAY_DOUBLE | 33 | n × f64; NA = bits `0x7ff00000000007a2` (`:205-222`; JRE `REXPDouble.java:8-17`) | `REXPDouble` (`:160-174`) |
| XT_ARRAY_STR | 34 | for each element: bytes, NUL. **NA = `0xFF 0x00`**; a real leading `0xFF` is doubled; **padding is `0x01`** (`:27-28,284-307`) | counts NULs, then splits; `0xFF,0x00` → null; a leading `0xFF` is skipped (`:338-366`) |
| XT_ARRAY_BOOL | 36 | int32 n, then n bytes (0, 1, 2=NA), **padding `0xFF`** (`:262-282`) | any byte other than 0 or 1 → NA (`:196-205`) |
| XT_RAW | 37 | int32 n, then n bytes, **zero padding** (`:247-260`) | `REXPRaw` (`:245-253`) |

Other codes (XT_LANG_*, XT_CLOS=18, XT_S4=7, XT_UNKNOWN=48, XT_ARRAY_CPLX=38, XT_VECTOR_EXP=26, plus the types removed in 0103:
XT_INT/DOUBLE/STR/LANG/SYM/BOOL/LIST) are listed in `Rsrv.h:290-319`. Skip them using `len`, as Java does with `o=eox`.
Server-side `CHARSXP` → XT_STR is reached only through attributes; decode it the same way as SYMNAME.

**Encoding XT_RAW for `assign`** (JCL `REXPFactory.java:469,591-597`; `RConnection.java:393-417`):
`DT_STRING(sym)` + `DT_SEXP hdr(len = 4 + rawLen padded + 4)` + `XT_RAW hdr(len = 4 + pad4(n))` + `int32 n` + bytes + zeros.
If the inner length is > 0xfffff0, use the large header on both the DT and the XT level. The server accepts DT_SEXP|DT_LARGE here (`Rserv.c:4628-4632`).

**Alignment**: every length must be a multiple of 4 (`Rsrv.h:74-77`; DEV "Additions in version 0.2"). The server keeps strings and raw
data 4-aligned itself.

### 2.6 Strings and encoding
- Java encodes and decodes every string as UTF-8, through a fixed static `RConnection.transferCharset = "UTF-8"` (JCL
  `RConnection.java:37-38`; used in `RTalk.java:282`, `REXPFactory.java:352-354,388`). The client never transcodes.
- Server: incoming C strings are tagged with `string_encoding` (`mkCharCE`, `Rserv.c:706-707`). Outgoing CHARSXPs are re-encoded
  to `string_encoding` (`qap_encode.c:20-24`). The default is `native`; set it with conf `encoding` or `CMD_setEncoding` (`Rserv.c:723-727`).
  JCL recommends always using `utf8` (`RConnection.java:466-477`).

### 2.7 Errors
ERR codes are in RSRV `Rsrv.h:138-191`; Java's messages are in JCL `RserveException.java:26-47`. Relevant codes: 0x41 auth_failed, 0x43 inv_cmd,
0x44 inv_par, 0x45 Rerror, 0x46 IOerror, 0x47 notOpen, 0x48 accessDenied, 0x4b data_overflow, 0x4c object_too_big,
0x4d out_of_mem, 0x61 disabled, plus parse statuses 2 and 3 and R error 127.
Java: every non-OK response becomes `RserveException(msg, stat)`, and `getMessage()` appends `", request status: <desc>"`
(`RserveException.java:50-52`). An I/O failure makes the request return `null`, which gives stat −1 and no suffix (`RTalk.java:235-238,270-273`).
File streams throw `IOException("Request return code: "+stat)` (`RFileInputStream.java:40,67`).

### 2.8 How try-errors are detected
Rock sends `try(<expr>)`, or `try(serialize({<expr>}, NULL))` when serializing (`AbstractROperation.java:104-110`). `try()` catches
the R error, so the server returns **RESP_OK** with a character vector carrying the attributes `class="try-error"` and
`condition=<simpleError list>`. Rock checks `evaled.inherits("try-error")` (`:115`). REngine's `inherits` looks **only at the
explicit `class` attribute**: any element equal to the name returns true (JRE `REXP.java:143-157`).
The R error text is `asStrings()` of that result (`REvaluationRuntimeException.java:41-50`), and it becomes HTTP 400 (`RSessionAdvice.java:69-73`).
Any error **outside** the `try` (for example a parse error) is RESP_ERR → RserveException → `RRuntimeException` (`AbstractROperation.java:111-114`).

## 3. Existing Rust crates

| Crate / repo | Version, date | What it is | Fit |
|---|---|---|---|
| `rserve` (crates.io) | 0.1.9, 2024-06-09 | **unrelated**: an actix static file server (`src/main.rs`) | none |
| `rserve-rust-client` (crates.io, MIT, no repo link) | 0.1.0, 2025-01-09, the only release | ~326 LOC tokio client: `connect` + `eval`/`voidEval` only | no |
| `WiedenWei/rserve_client` (GitHub, GPL-3.0) | 3 commits, 2024-09-08 | almost the same 326-line `lib.rs` | no (and GPL) |

`rserve-rust-client` has no login, no setEncoding, no assign, no file ops, no shutdown, no attributes, no XT_RAW, no
XT_VECTOR, and no NA handling. XT_ARRAY_STR is decoded with `split("\0")`, which keeps the `\x01` padding as a junk element, and
`from_utf8().unwrap()` panics on bad UTF-8 (`src/lib.rs:228-237`). It does not support DT_LARGE (`:260-263`).
A GitHub search for Rust repos named `rserve` and a code search for `Rsrv0103QAP1` found nothing else.

**Recommendation: write our own** sync or tokio client, limited to: handshake, login (plain; crypt optional), setEncoding,
eval, setSEXP (string and raw), the 5 file commands, shutdown, and the decoder for the 9 XT types in §1.2 plus skip-by-length.
It needs no dependencies beyond std (plus `pwhash`/`des`-crypt only if `ARuc` auth must be supported).

## 4. Semantic traps

- **T1 NA strings**: on the wire an NA is `0xFF 0x00`, and a real string starting with `0xFF` gets an extra `0xFF` (`qap_encode.c:27,296-299`). Java turns NA into
  `null` (`REXPFactory.java:348-350`). `RStringMatrix` and `asStrings()` pass those nulls through to JSON. Use `Option<String>`.
- **T2 Padding differs per type**: STR uses `0x01`, BOOL uses `0xFF`, RAW and SYMNAME/DT_STRING use `0x00`. To decode STR, count the NULs and ignore whatever
  follows the last NUL. Do not `split('\0')`.
- **T3 Attributes come first**, inside the parent's length. Rust must parse the attr pairlist (value, tag) before reading the payload.
- **T4 Int sizes**: the length fields are 24-bit, or 56-bit with the LARGE flag; the header has 32+32 bits. Java uses `int` everywhere, so it is limited to 2 GiB.
  A Rust client can use u64, but the server caps input at `maxinbuf` (256 MiB) and file commands must use non-large chunks.
- **T5 Endianness**: everything is little-endian, including the f64 bit patterns (`RTalk.java:177-187`). R's NA_real is a NaN payload, so compare bits, not values.
- **T6 Partial reads**: Java does a single `read()` for the 16-byte header and the 32-byte ID (`RTalk.java:215`, `RConnection.java:152`), and
  the body loop does not check for `-1` (`RTalk.java:228-231`). Rust: use `read_exact`.
- **T7 R errors**: in a raw `eval` (without try), R errors come back as RESP_ERR with status 127, not as a try-error. Rock's session setup evals
  (`RSessionService.java:130,133`) raise `RRuntimeException`. Parse errors give status 3 (or 2) even inside `try(...)`.
- **T8 Trailing `\n`**: Java appends `"\n"` to every eval string (`RConnection.java:314`). The server splits on newlines and `;` to count expressions
  (`Rserv.c:1735-1749`). Keep the `\n` so multi-statement scripts behave the same.
- **T9 DT_STRING quirk**: Java allocates `sl+5` bytes, so it sends one trailing zero byte beyond the parameter, and the payload length is not a multiple
  of 4 (`RTalk.java:285,293`). The server ignores it. Rust may send exactly `4+sl` bytes.
- **T10 `asNativeJavaObject` key/value swap (0.6-8.1 only)**: in Rock's REngine 0.6-8.1, a named list becomes a
  `Map<value, name>` (`map.put(value, names[i])`). This was fixed upstream on 2014-05-23 (REngine commit `678d0bcbb7`), and current
  master does `put(name, value)` (JRE `REXPGenericVector.java:31-67`). Rock's `RPackagesService.java:65-67` is written for
  the **swapped** form: `Map<String[], String>`, where `k[0]` is the field value and `get(k)` is the field name. Port the intent
  (field name → first string value), not the Java map shape. Also note: `inherits` and `getAttribute` return the first match only (JRE `RList.java:92-97`).
- **T11 `asInteger` on doubles truncates** (JRE `REXPDouble.java:49-53`). `system.info()` can return the double `-1` for `freeMemory`.
  Integer NA comes back as `i32::MIN`.
- **T12 `isConnected()` is just a flag**: it is not updated when the peer closes the connection (`RConnection.java:534-538`). Rock relies on it only to skip a second close.
- **T13 Connection model**: Rock uses a new TCP connection, which means a new forked R process and a new `conn<pid>` workdir, for each server-level operation,
  plus one per R session. Because Rock runs on the same host, it deletes the returned `getwd()` directory locally after each one (`RServerService.java:127-132`).
- **T14 `shutdown()`**: the response arrives before the server exits. It kills the **parent** daemon (`Rserv.c:4389-4406`). It fails with ERR_disabled if the conf
  has `shutdown disable`, and a failure in the Java client is swallowed by Rock (`RServerService.java:223,250`).
- **T15 Auth**: when crypt is available the server advertises `ARuc` + salt `K..`, and Java prefers crypt over plaintext (`RConnection.java:191-204,506-513`).
  Supporting Rock's optional `auth required` therefore needs DES `crypt(3)`, unless the conf also sets `plaintext enable`. The shipped conf has auth off.
- **T16 Encoding mismatch**: if `encoding native` is used under a non-UTF-8 locale, Java still decodes UTF-8, and `new String` replaces invalid bytes with U+FFFD.
  Use `String::from_utf8_lossy` to match, and always call setEncoding with the conf value (default `native`), as `RServerService.java:310` does.
- **T17 readFile EOF**: EOF is a response with no body, not a negative length. A 0-byte file gives EOF on the first read. CMD_closeFile must still be sent.
