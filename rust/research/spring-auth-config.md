# Rock security, password encoding, configuration and error bodies (for the Rust port)

Scope: what Rock (Java, `/home/yannick/projects/rock`) does today, so the axum port can match it.
Rock refs are `path:line` relative to the rock repo. Rock `pom.xml:10-13` sets the parent `spring-boot-starter-parent` **4.2.0**.
The built dist (`target/rock-2.3.1-dist/.../lib/rock-2.3.1.jar`) bundles spring-security-* **7.2.0**,
spring-core/web/webmvc **7.1.0**, Jetty **12.1.15** (`spring-boot-jetty`, not Tomcat), jackson-databind **3.1.8**, snakeyaml **2.7**.

Primary-source prefixes used below:
- `SS:` = https://github.com/spring-projects/spring-security/blob/7.2.0/
- `SB:` = https://github.com/spring-projects/spring-boot/blob/v4.2.0/
- `SF:` = https://github.com/spring-projects/spring-framework/blob/v7.1.0/
- `SY:` = snakeyaml-2.7-sources.jar (Maven Central), `org/yaml/snakeyaml/resolver/Resolver.java`
- `DR:` = https://github.com/obiba/docker-rock at `4f2a2fe`; `RD:` = https://github.com/obiba/rock-doc at `e7adcb8`

**[LIVE]** = observed on 2026-12-16 by running the rock-2.3.1 dist locally (JDK 21, R 4.6.2, port 18085) and probing with curl.
Byte-level samples below are copied from that run.

---

## 1. Security (Rock)

### 1.1 How users are built
- `security.enabled` default `true` (`src/main/java/org/obiba/rock/SecurityProperties.java:26`).
- `getUsers()` (`SecurityProperties.java:42-49`):
  - `users == null` (key absent) -> `[defaultAdmin]`.
  - Otherwise users with null/empty `id` **or** null/empty `secret` are dropped; if nothing remains -> `[defaultAdmin]`.
  - `defaultAdmin` = id `administrator`, secret `password`, roles `["ADMINISTRATOR"]` (`SecurityProperties.java:32`, `security/Roles.java:17`).
- Per-user `roles` default `["user"]` (`SecurityProperties.java:70`); `setRoles(null|[])` is ignored, so `roles:` left empty keeps `["user"]` (`:97-100`).
  A scalar `roles: administrator, user` becomes a list via Spring's comma split + trim ([LIVE], `SF:spring-core/.../StringToCollectionConverter.java:68,75`).
- Users go into an `InMemoryUserDetailsManager` (`security/SecurityConfiguration.java:100-118`):
  - roles mapped with `String::toUpperCase` (`:111`), then `User.withUsername(id).roles(...)` adds `ROLE_` (`SS:core/.../userdetails/User.java:412-417`).
    `roles(...)` **asserts the role does not already start with `ROLE_`** -> a configured role `role_user` (upper-cased to `ROLE_USER`) aborts startup.
    Unknown role names (e.g. `foo`) are accepted and simply grant nothing.
  - password: `secret.startsWith("{") ? secret : passwordEncoder.encode(secret)` (`SecurityConfiguration.java:113`).
    The encoder's encode id is `noop` (see 2.1), so a plain `password` is stored as `{noop}password`, **not** hashed.
  - Usernames are keyed `toLowerCase(Locale.ROOT)` -> login is **case-insensitive on the username**; two ids equal ignoring case abort startup
    with `user should not exist` (`SS:core/.../provisioning/InMemoryUserDetailsManager.java:102-108,153`).
  - Debug log prints `id:secret:roles` in clear (`SecurityConfiguration.java:109`). Do not port that.
- Role predicates used by services: `Roles.isAdmin/isManager/isUser(null) == true` (`Roles.java:28-38`), i.e. with security disabled every caller is admin.

### 1.2 Route -> role rules (security enabled, `SecurityConfiguration.java:65-79`, first match wins)
| Pattern | Rule |
|---|---|
| `/rserver/**` (also matches `/rserver` itself, [LIVE]) | ROLE_ADMINISTRATOR or ROLE_MANAGER |
| `/r/sessions/**` | ADMINISTRATOR, MANAGER or USER |
| `/r/session/**` | ADMINISTRATOR or USER (manager -> 403, [LIVE]) |
| `/`, `/_check`, `/_info` (exact) | permitAll |
| anything else | denyAll |
- CSRF disabled, form login disabled, HTTP Basic with realm `RockRealm` + custom entry point, `SessionCreationPolicy.STATELESS`. No cookies are ever set ([LIVE], no `Set-Cookie` seen).
- Basic parsing (`SS:web/.../www/BasicAuthenticationConverter.java:79-100`): header trimmed; scheme matched case-insensitively; `Basic` with no token ->
  `Empty basic authentication token`; bad base64 -> `Failed to decode basic authentication token`; no `:` -> `Invalid basic authentication token`;
  split on the **first** `:`; UTF-8.
- Wrong user or wrong password -> `Bad credentials` (user-not-found hidden, `SS:core/.../dao/AbstractUserDetailsAuthenticationProvider.java:147-150`).
- A failing `Authorization` header triggers 401 **even on permitAll routes** (`SS:web/.../www/BasicAuthenticationFilter.java:238-242`; [LIVE] `-u bad:bad /_check` -> 401 `Bad credentials`).
- Empty password never matches (`SS:crypto/.../password/AbstractValidatingPasswordEncoder.java:47-51`).

### 1.3 Security disabled (`security.enabled: false`)
- `csrf` disabled and `/**` permitAll, **no httpBasic** -> `Authorization` header ignored ([LIVE] `-u bad:bad /_check` -> 204) (`SecurityConfiguration.java:60-63`).
- `userDetailsService` returns an empty manager (`:104`); services see a null user -> admin (`Roles.java:29`).
- Spring Security default headers are **still** emitted ([LIVE]).
- Used in production: Opal's Kubernetes spawner sets `ROCK_SECURITY_ENABLED=false` for Rock pods
  (https://github.com/obiba/opal/blob/5713acc/opal-r/src/main/java/org/obiba/opal/r/kubernetes/RockSpawnerService.java#L480-L482), consumed by DR `bin/first_run.sh:57-58`.

### 1.4 Headers added to every response by Spring Security ([LIVE], same with security disabled)
```
X-Content-Type-Options: nosniff
X-XSS-Protection: 0
Cache-Control: no-cache, no-store, max-age=0, must-revalidate
Pragma: no-cache
Expires: 0
X-Frame-Options: DENY
```
Sources: `SS:web/.../header/writers/CacheControlHeadersWriter.java:73-74`, `XXssProtectionHeaderWriter.java:46,52`, `SS:config/.../configurers/HeadersConfigurer.java:91-99`.
HSTS is only written for secure (HTTPS) requests. Observed order on a 200: `Date, Content-Type, X-Content-Type-Options, X-XSS-Protection, Cache-Control, Pragma, Expires, X-Frame-Options, Content-Length`. No `Server` header.
When Jetty renders an error page (1.6/4.3) it **replaces** Cache-Control with `must-revalidate,no-cache,no-store` and `Expires` disappears.

### 1.5 401 body (`security/CustomBasicAuthenticationEntryPoint.java:24-36`)
- Status 401, `WWW-Authenticate: Basic realm="RockRealm"`, `Content-Type: application/json` (no charset), body written with `println`:
```
{"status": "401", "key": "UnAuthorized", "message": "<authEx.getMessage()>"}\n
```
  Note the spaces after `:`/`,`, status is a **string**, trailing LF (0x0a) ([LIVE] xxd). The message is concatenated, not JSON-escaped; all possible messages are constants:
  `Full authentication is required to access this resource` (no/anonymous credentials, `SS:web/.../access/ExceptionTranslationFilter.java:199`),
  `Bad credentials`, and the three Basic-parsing messages in 1.2.
- Anonymous request to a denyAll/unknown route -> 401 with the "Full authentication" message (not 404) ([LIVE] `GET /nope`).

### 1.6 403 (authenticated but not allowed)
Authorization denial happens in the filter chain, so `RSessionAdvice`'s `AccessDeniedException` handler (`rest/RSessionAdvice.java:89-94`) never fires.
The 403 goes through `sendError` -> ERROR dispatch to `/error`, which is itself denyAll, so **Jetty's built-in error page** is served ([LIVE]). Format depends on `Accept` and method; see 4.3.

### 1.7 AppArmor (`SecurityProperties.java:55-57,107-135`; `service/RSessionService.java:129-130`)
- Props: `security.apparmor.enabled` (bool, default false), `.profile` (string), `.strict` (bool; class default false, but jar `application.properties:3` sets `true`).
- YAML key `apparmor` binds to field `appArmor` (relaxed binding; [LIVE] confirmed: enabled+bogus profile made `POST /r/sessions` return 500, disabling it via `--security.app-armor.enabled=false` returned 200).
- Active iff `enabled && profile non-empty`; applied on each new R connection when `strict || !admin`: `RAppArmor::aa_change_profile('<profile>')` (profile not escaped).

---

## 2. Password encoding

### 2.1 Rock's `DelegatingPasswordEncoder` (`SecurityConfiguration.java:86-93`)
`new DelegatingPasswordEncoder("noop", {noop: Rock NoOp, bcrypt: BCryptPasswordEncoder(-1, SecureRandom), pbkdf2: Pbkdf2PasswordEncoder.defaultsForSpringSecurity_v5_8(), scrypt: SCryptPasswordEncoder.defaultsForSpringSecurity_v5_8()})`
- Encode id = **`noop`**: plain secrets are stored/compared as plain text. PBKDF2 is only used for secrets the operator wrote as `{pbkdf2}...`.
- `{scrypt}` works in Rock today (`:91`); the port's decision drops it -> fail at startup.
- matches (`SS:crypto/.../password/DelegatingPasswordEncoder.java:240-305`):
  - id = text between a leading `{` (must be at index 0) and the first `}`; encoded part = everything after the **first** `}` (`:251-264,278-281`).
  - Unknown id, or no closing brace -> `UnmappedIdPasswordEncoder` throws `IllegalArgumentException` (messages `:134-140`). In Rock this escapes the filter,
    gets dispatched to `/error` and returns 401 "Full authentication is required..." with Jetty-style headers ([LIVE] `{sha256}abc`). The app starts fine and the user can never log in.
    -> Rust: reject at startup any secret starting with `{` whose id is not `noop|bcrypt|pbkdf2` (covers `{scrypt}`, `{sha256}`, `{abc` with no `}`, `{}`).
- Rock's NoOp quirk (`SecurityConfiguration.java:127-129`): `raw.equals(encoded.replace("{noop}", ""))` runs on the already-stripped value, so **every** `{noop}` substring is deleted:
  plain secret `pa{noop}ss` matches raw `pass`. Not constant-time. Port: strip the prefix once, then compare (constant-time); document the deviation or replicate it.

### 2.2 `{pbkdf2}` (Pbkdf2PasswordEncoder, `SS:crypto/.../password/Pbkdf2PasswordEncoder.java`)
- `defaultsForSpringSecurity_v5_8()` = secret `""`, salt length **16**, iterations **310000**, **PBKDF2WithHmacSHA256**, hash width **256 bits** (`:51-57,154-155`).
- Output encoding: **lower-case hex** by default (`encodeHashAsBase64=false`, `:186-207`; Spring `Hex.decode` also accepts upper case).
- Stored: `{pbkdf2}` + hex(salt[16] || dk[32]) = `{pbkdf2}` + **96 hex chars**.
- KDF salt = `salt || utf8(secret)` = just the 16-byte salt here (`:224-229`). Password chars -> PBEKeySpec (UTF-8 for HmacSHA256 keys).
- matches: decode hex, salt = first 16 bytes, recompute `salt || PBKDF2(...)`, compare **whole** buffer with `MessageDigest.isEqual` (constant-time) (`:211-214`).
- [LIVE] verified: a hash made by Python `hashlib.pbkdf2_hmac('sha256', pw, salt, 310000, 32)` with `{pbkdf2}`+hex(salt+dk) authenticates against Rock.
- Rust: `pbkdf2 = "0.13"` (default feature `hmac`) + `sha2 = "0.11"`:
  `pbkdf2::pbkdf2_hmac::<sha2::Sha256>(raw.as_bytes(), &salt, 310_000, &mut dk32)`; `hex = "0.4"` decode; compare with `subtle::ConstantTimeEq` (`subtle = "2.6"`).
  Startup validation: after prefix, exactly 96 hex chars, else fail. Cost: ~310k HMAC-SHA256 per login -> run in `spawn_blocking`.

### 2.3 `{bcrypt}` (`SS:crypto/.../bcrypt/BCryptPasswordEncoder.java`, `BCrypt.java`)
- Constructed with strength `-1` -> 10, version `$2a` (only matters for encode, which Rock never calls for bcrypt) (`BCryptPasswordEncoder.java:84-85,104-111`).
- matches: must fully match `\A\$2(a|y|b)?\$(\d\d)\$[./0-9A-Za-z]{53}` (`:40`), else warn + `false` (-> `Bad credentials`); then `BCrypt.checkpw` (`:124-130`).
  So `$2a$`, `$2b$`, `$2y$` (and odd `$2$`) are accepted; `$2x$` is rejected. [LIVE] `$2b$` and `$2y$` hashes both authenticate.
- `checkpw` uses `for_check=true` -> passwords > 72 bytes are **truncated, not rejected** (`BCrypt.java:615-616`); comparison `equalsNoEarlyReturn` (`:766-782`).
  Minor `a/b/y` all append the NUL terminator identically (`:655-656`).
- Rust: `bcrypt = "0.19"`, `bcrypt::verify(raw, hash)` (truncating, `ct_eq` inside; accepts 2a/2b/2x/2y, 60 ASCII chars) - **not** `non_truncating_verify`.
  Startup validation: apply Spring's regex but without the `$2$` branch (bcrypt crate cannot parse it) and without `$2x$` (Spring rejects it) -> fail clearly.
  Cost 10 ≈ tens of ms -> `spawn_blocking`.

### 2.4 `{noop}`: plain compare after the prefix. Plain secrets (no leading `{`) behave as `{noop}<secret>`.

---

## 3. Configuration

### 3.1 Properties Rock binds (no `@Value` anywhere; all `@ConfigurationProperties`)
| Key (YAML) | Type | Default | Source / consumer |
|---|---|---|---|
| `server.port` | int | 8085 (jar `application.properties:2`) | Spring Boot |
| `spring.servlet.multipart.max-file-size` / `max-request-size` | DataSize | `5GB` (jar `application.properties:4-5`, binary units = 5·1024³) | Spring Boot |
| `node.id` | string | `rserver`, empty ignored | `NodeProperties.java:27,35-38` |
| `node.type` | string | `rock`, empty ignored | `:29,60-63` |
| `node.cluster` | string | `default`, empty ignored | `:31,69-72` |
| `node.tags` | list<string> | `[]`, null/empty ignored | `:33,74-77` |
| `node.server` | string | null | `:25,52-54` (self-registration URL) |
| `opal.server` / `opal.token` | string | null | `OpalProperties.java:21-23`; https if prefix `https://` |
| `r.exec` | string | `/usr/bin/R` | `RProperties.java:23` |
| `r.repos` | list<string> | `[https://cloud.r-project.org]`, null/empty ignored, items trimmed | `:25,41-44`; `service/RPackagesService.java:193` |
| `r.sessionTimeout` | int minutes | 240; `<=0` = no timeout | `RProperties.java:27`; `service/RSessionService.java:102-104` |
| `security.enabled` | bool | true | 1.1 |
| `security.users[].id/secret/roles` | string/string/list | see 1.1 | `SecurityProperties.java:67-105` |
| `security.apparmor.enabled/profile/strict` | bool/string/bool | false/null/**true** (jar props) | 1.7 |
- Ignored but present in real files: `consul.server/token/interval` (DR `conf/application.yml:17-21`, RD `admin/configuration.rst`; no Consul code in Rock), `logging.*` (none in Rock files).
  RD also advertises `server.ssl.*` (Spring Boot standard). Unknown keys must be ignored, not rejected. Suggest: fail at startup if `server.ssl.*` is set and TLS is not implemented.
- Spring converters relevant to existing files: comma-split + trim for scalar->list (`node.tags: a, b`, `r.repos`, `roles`); booleans accept `true/on/yes/1`, `false/off/no/0`
  (`SF:spring-core/.../support/StringToBooleanConverter.java:36,38`); relaxed key names: `sessionTimeout` == `session-timeout`, `apparmor` == `app-armor`
  (https://docs.spring.io/spring-boot/reference/features/external-config.html#features.external-config.typesafe-configuration-properties.relaxed-binding).
  Rust: compare keys after lowercasing and removing `-`/`_`.

### 3.2 Where `application.yml` comes from
- Launchers put `$ROCK_HOME/conf` first on the classpath: `src/main/bin/rock:44,54`, `src/main/deb/systemd/start.sh:3`, `src/main/rpm/start.sh:3`.
  Spring Boot default locations: `optional:classpath:/;optional:classpath:/config/` then `optional:file:./;optional:file:./config/;optional:file:./config/*/`
  (`SB:core/spring-boot/.../context/config/ConfigDataEnvironment.java:82-83`); overrides `spring.config.location` / `spring.config.additional-location` (`:57,62`).
  So the file is `$ROCK_HOME/conf/application.yml` found as `classpath:/application.yml` ([LIVE] TRACE log).
- **Trap [LIVE]:** the jar's `classpath:/application.properties` and the conf `classpath:/application.yml` are the *same location*, and `.properties` wins over YAML there
  (docs.spring.io external-config: "If you have configuration files with both .properties and YAML format in the same location, .properties takes precedence").
  Result: `server.port`, `security.apparmor.strict`, and the two multipart limits **in application.yml are ignored** in JVM deployments.
  Proof: yml `server.port: 18085` -> Rock tried 8085 ("Port 8085 was already in use"). Only CLI args (`ROCK_ARGS="--server.port=..."`), `-D` in `JAVA_ARGS`/`JAVA_OPTS`, or env vars override them.
  The native image (DR `native/start.sh:7-9`) uses `--spring.config.additional-location=file:$ROCK_HOME/conf/`, which outranks the jar, so there the yml *is* honoured.
  -> Decision needed for Rust: honour yml (matches intent, native image, RD docs) vs. keep JVM behaviour. Shipped templates all say 8085, so they agree.
- Working dir: systemd `WorkingDirectory=/var/lib/rock` (`src/main/deb/systemd/rock.service:9`, `src/main/rpm/rock.service:9`); Docker `WORKDIR /srv` (DR `Dockerfile:65`). No `./application.yml` or `./config/` exists in either.
- Logging: `$ROCK_HOME/conf/logback.xml` (classpath) -> `${ROCK_HOME}/logs/rock.log`, rolling 10 MB x 10, console only ERROR (`src/dist/conf/logback.xml:8-38`).
- YAML `${...}` placeholders are resolved by Spring from env/system props ([LIVE] `secret: ${MGR_PW}` with env `MGR_PW=envpw` logged in). Not used by shipped templates; port should at least support `${NAME}`/`${NAME:default}` or fail clearly on `${`.

### 3.3 `ROCK_HOME` and other files
- `Resources.getRServerHomeDir()`: env `ROCK_HOME`, else system property `ROCK_HOME`, else `IllegalStateException` (`Resources.java:42-53`). `bin/rock` exits 2 if unset (`src/main/bin/rock:28-32`) and creates `$ROCK_HOME/logs` (`:49`).
- Files under it: `conf/Rserv.conf` (port default 6311, encoding default `native`; `key value` lines, `#` comments, split on single space, `Resources.java:29-31,55-107`),
  `conf/system.info.R` (`service/RServerInfoService.java:47`), `work/R` (`service/RServerService.java:354`), `logs/Rserve.log` (`:364`).

### 3.4 Env vars and files actually used by deployments
| Deployment | Env vars | Files |
|---|---|---|
| deb/rpm (`/etc/default/rock` = `src/main/deb/default/rock`, `src/main/rpm/rock.default`; systemd `EnvironmentFile=`) | `ROCK_HOME=/var/lib/rock`, `ROCK_DIST=/usr/share/rock`, `ROCK_LOG=/var/log/rock`, `ROCK_ARGS=""`, `JAVA`, `JAVA_ARGS`; unused by start.sh: `NAME`, `ROCK_USER`, `MAXOPENFILES` | `/etc/rock` symlinked as `/var/lib/rock/conf` (`src/main/deb/debian/postinst:40-42`, `src/main/rpm/scripts/postinstall.sh:24`); `/var/lib/rock/logs` -> `/var/log/rock` (`postinst:72-81`) |
| tarball `bin/rock` | `ROCK_HOME` (required), `JAVA_OPTS`; derives `ROCK_DIST`, `ROCK_LOG` | `$ROCK_HOME/conf/*` |
| Docker `obiba/rock` | `ROCK_HOME=/srv`, `JAVA_OPTS` (DR `Dockerfile:17-20`). First run only, templated into yml by shell (DR `bin/first_run.sh:25-76`): `ROCK_SERVER`, `ROCK_ID`, `ROCK_CLUSTER`, `ROCK_TAGS`, `ROCK_CONSUL_SERVER/TOKEN`, `ROCK_OPAL_SERVER/TOKEN`, `ROCK_REPOS`, `ROCK_SECURITY_ENABLED`, `ROCK_{ADMINISTRATOR,MANAGER,USER}_{NAME,PASSWORD}` | `/srv/conf/application.yml` copied from `/usr/share/rock/conf` (DR `docker-entrypoint.sh:8-12`), template DR `conf/application.yml`; marker `conf/.first_run.done` |
| Opal K8s spawner | `ROCK_CLUSTER`, `ROCK_SECURITY_ENABLED=false` (via the Docker first-run script) | - |
- **No Spring-style env var** (`SERVER_PORT`, `SECURITY_*`, `SPRING_*`) appears in docker-rock, deb/rpm, Opal's spawner, or rock-doc (GitHub code search in the `obiba` org on 2026-12-16).
  Per the decision, the port needs only `ROCK_HOME`; consider also accepting `--server.port=` style CLI args since `ROCK_ARGS` passes CLI args straight to Spring.
- Docker template traps: unset vars give `tags: ` / `server: ` / `id: ` / `secret: ` -> YAML null (user entry filtered); passwords are single-quoted (`yaml_quote`, `first_run.sh:18-21`); `r.exec: /usr/local/bin/R`.
- Spring env-var relaxed rules (only if ever needed): uppercase, `.`->`_`, `-` removed, list index as `_0_` (`SB:core/spring-boot/.../properties/source/SystemEnvironmentPropertyMapper.java:18-20,62-71`). An env list replaces the whole YAML list.

---

## 4. Error responses

### 4.1 Rock JSON error body (`ErrorMessage`, generated by jsonschema2pojo from `src/main/resources/schema/ErrorMessage.json`)
- `@JsonInclude(NON_NULL)`, `@JsonPropertyOrder({status,key,args,message})` (`target/generated-sources/jsonschema2pojo/org/obiba/rock/model/ErrorMessage.java:16-22`).
- `ExceptionErrorMessage`: `status` = numeric code **as string**, `key` = exception simple class name, `message` = `getMessage()` (omitted if null), `args` = varargs (always present, `[]` if none) (`domain/ExceptionErrorMessage.java:19-31`).
- Compact Jackson output, `Content-Type: application/json` (no charset), `Content-Length`, no trailing newline, Spring Security headers. [LIVE]:
```
{"status":"404","key":"RSessionNotFoundException","args":["abc"],"message":"No such R session: abc"}
{"status":"500","key":"RRuntimeException","args":[],"message":"eval failed, request status: error code: 127"}
```
- Handlers (`rest/RSessionAdvice.java:33-94`): 404 `RSessionNotFoundException`(args=[id]), `NoSuchRCommandException`(args=[id]), `NoSuchElementException`; 500 `RRuntimeException`, `RserveException`, `REXPMismatchException`;
  400 `IllegalArgumentException`, `REvaluationRuntimeException`; 403 `AccessDeniedException` (dead in practice, 1.6). Keys/messages of Java exceptions must be reproduced as strings.
- JSON escaping: Jackson 3 escapes `"`, `\`, control chars; leaves `/` and non-ASCII raw (UTF-8). `serde_json` matches for these cases.

### 4.2 Security **disabled**: Spring Boot `/error` JSON ([LIVE])
Body keys in order `timestamp, status, error, path` (`SB:module/spring-boot-webmvc/.../error/DefaultErrorAttributes.java:93,107,109,214`; `message`/`exception`/`trace` off by default):
```
404 GET /nope            {"timestamp":"2026-12-16T07:50:35.920Z","status":404,"error":"Not Found","path":"/nope"}
405 PATCH /r/sessions    {"timestamp":"...","status":405,"error":"Method Not Allowed","path":"/r/sessions"}   + header Allow: DELETE, GET, POST
415 wrong Content-Type   {"timestamp":"...","status":415,"error":"Unsupported Media Type","path":"/r/session/abc/_eval"}   + header Accept: application/x-rscript
406 bad Accept           empty body, Content-Length: 0, + header Accept: application/json
```
- `status` is a **number** here. `Content-Type: application/json`, `Transfer-Encoding: chunked`, no trailing newline.
  Headers: `X-Content-Type-Options, X-XSS-Protection: 0, Pragma: no-cache, X-Frame-Options: DENY, Cache-Control: must-revalidate,no-cache,no-store` (no `Expires`).
- Non-deterministic: `timestamp` (UTC, ISO-8601, millisecond precision, `Z`) and `Date` header. Ordering inside `Allow` came out differently (`GET, POST, DELETE` vs `DELETE, GET, POST`) between runs -> treat as unordered.

### 4.3 Security **enabled**: every MVC-level error becomes 401/403 ([LIVE])
Because `/error` is denyAll, 404/405/406/415 from MVC are re-dispatched and denied:
- anonymous -> the 401 JSON of 1.5 (message "Full authentication...") with headers from the original error (e.g. `Allow`) plus Jetty's Cache-Control.
- authenticated -> **403** Jetty error page, also for unmatched routes under allowed prefixes (`/r/sessions/foo`) and allowed routes with wrong method/media type.
- Controller-advice errors (4.1) are unaffected: they are normal responses.

Jetty 403 body variants (URL = full request URL `scheme://host:port/path` from the request; lengths verified):
- `Accept` missing, `*/*`, `text/html` -> `Content-Type: text/html;charset=iso-8859-1`:
```
<html>\n<head>\n<meta http-equiv="Content-Type" content="text/html;charset=ISO-8859-1"/>\n<title>Error 403 Forbidden</title>\n</head>\n<body>\n<h2>HTTP ERROR 403 Forbidden</h2>\n<table>\n<tr><th>URI:</th><td>{URL}</td></tr>\n<tr><th>STATUS:</th><td>403</td></tr>\n<tr><th>MESSAGE:</th><td>Forbidden</td></tr>\n</table>\n\n</body>\n</html>\n
```
- `Accept: application/json` -> `Content-Type: application/json`: `{\n"message":"Forbidden",\n"url":"{URL}",\n"status":"403"\n}` (no trailing LF)
- `Accept: text/plain` -> `Content-Type: text/plain;charset=iso-8859-1`: `HTTP ERROR 403 Forbidden\nURI: {URL}\nSTATUS: 403\nMESSAGE: Forbidden\n`
- Methods other than GET/POST/HEAD (PATCH, DELETE...) -> empty body, `Content-Length: 0`, no Content-Type. HEAD -> headers of the HTML variant, no body.
- Headers: `X-Content-Type-Options, X-XSS-Protection: 0, Pragma: no-cache, X-Frame-Options: DENY, Cache-Control: must-revalidate,no-cache,no-store`, plus `Allow`/`Accept` when the original error set them. No `Expires`.

### 4.4 Summary matrix (security enabled)
| Case | Status | Body |
|---|---|---|
| no credentials, protected/unknown route | 401 | 1.5 JSON, "Full authentication is required to access this resource" |
| bad credentials or malformed Basic header, any route | 401 | 1.5 JSON with that message |
| valid user, wrong role / unknown route / 404-405-406-415 from MVC | 403 | Jetty page (4.3) |
| valid user, handled exception | 400/404/500 | 4.1 JSON |

---

## 5. Rust crates for config

Recommendation: **one YAML parser + a small hand-written Spring-like binder** (~200 lines + tests), not figment/config.
Their layered env/profile machinery is unneeded (no Spring env vars per decision), and neither reproduces: comma-split scalar->list, relaxed key matching
(`apparmor`/`app-armor`, `sessionTimeout`/`session-timeout`), YAML 1.1 scalar resolution, `${}` placeholders, and "empty value keeps default" setters.

- Parser: `serde-saphyr` 3.1 (pure Rust, active) or `serde_yaml_ng` 0.10 (libyaml port, last release 2024-05). `serde_yaml` is deprecated and `serde_yml` unmaintained (crates.io, 2026-12-16).
  Prefer an API that exposes the **raw scalar text and quoting style** (e.g. the `saphyr` event/node API) so the binder can apply YAML 1.1 rules to plain scalars only.
- Traps (Spring uses SnakeYAML = YAML **1.1**, `SY:Resolver.java:29-50`; Spring Boot disables only timestamps and forbids duplicate keys, `SB:core/spring-boot/.../env/OriginTrackedYamlLoader.java:56,164-167`):
  - Plain scalars are typed first, then `toString`-ed into string fields. [LIVE] `secret: 0123` -> password is **`83`** (octal). Likewise `0x1F`->`31`, `1_000`->`1000`,
    `yes/on/True`->`true`, `no/off`->`false`, `1.50`->`1.5`, `1e3`->`1000.0`, `~/null/empty`->null (user filtered). YAML 1.2 parsers keep these as strings.
    Pragmatic port: for string-typed fields, fail at startup on a plain scalar that YAML 1.1 would retype (tell the user to quote it); for bool fields accept `true/false/yes/no/on/off/1/0` (case-insensitive) - [LIVE] `enabled: yes` works.
  - A leading `{` starts a YAML flow mapping, so `{bcrypt}...`/`{pbkdf2}...`/`{noop}...` secrets must be quoted (RD `admin/configuration.rst:90-98`). If an unquoted one parses as a mapping, fail with a "quote the secret" message.
  - Duplicate keys are an error in Spring; serde-based parsers may silently keep the last one -> check.
  - Scalar where a list is expected (`roles: administrator`, `repos: url`, `tags: a, b`) -> split on `,`, trim each, keep empty elements (`a,,b` -> `a`, ``, `b`; `SF:.../StringToCollectionConverter.java:68,75`).
  - Null/empty for `node.id/type/cluster`, `node.tags`, `r.repos`, `roles` must keep the default (Java setters ignore them); `r.sessionTimeout` null keeps 240.
  - Ints: `server.port`, `r.sessionTimeout` may be written as strings in YAML (`"8085"`) -> Spring converts; accept both.
  - Multi-document files / `spring.config.activate.on-profile` / `spring.config.import`: not used by any shipped file; reject with a clear error rather than silently merge.
  - Keys: normalize (`lowercase`, strip `-` and `_`) before matching; ignore unknown keys (`consul`, `logging`, `spring.*` other than multipart).
- Passwords/crypto: `pbkdf2 0.13` + `sha2 0.11` + `hex 0.4` + `subtle 2.6`; `bcrypt 0.19` (`verify`, truncating). `hmac 0.13` comes transitively via `pbkdf2`'s default `hmac` feature, no direct dependency needed.

## 6. Open points for the parent
1. `server.port` & co. in yml: Rock-JVM ignores them (3.2); choose honour-yml (recommended) or replicate.
2. `{scrypt}` is accepted by Rock today; dropping it is a visible break for anyone using it (rock-doc only documents bcrypt).
3. Error parity under security-enabled means emulating Jetty's 403 page (Accept- and method-dependent) and Jetty's Cache-Control rewrite.
4. Rock NoOp `{noop}`-substring quirk and YAML 1.1 numeric secrets (`0123` -> `83`): replicate or fail fast.
