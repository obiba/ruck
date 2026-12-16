# Decisions

## ADR-001: One Rust server replaces Rock
Status: accepted (2026-12-16)
Context: Rock is a Spring Boot 4 server (25 routes, ~2.7k LOC) entered via `Application.java`.
Decision: A single axum server with the same routes, port (8085), status codes, headers that matter and JSON. The Java Rock in `../rock` stays as reference only.
Consequences: Proof is HTTP record/replay against the original, not per-class JNI bridges (4 of 6 units are blocked on Spring).

## ADR-002: Error bodies are exact
Status: accepted (2026-12-16)
Context: rockr, Opal and DSLite read `ErrorMessage` JSON (`status`, `key`, `args`, `message`).
Decision: Record with `--error-bodies exact` (default); error text matches byte for byte, R's own error text included.
Consequences: Spring's default error pages (404/405 HTML or JSON) must be reproduced as recorded.

## ADR-003: Configuration compatibility
Status: accepted (2026-12-16), env vars narrowed by ADR-013
Context: Deployments use `$ROCK_HOME/conf/application.yml`, `conf/Rserv.conf`, and Spring-style env vars in Docker.
Decision: Read `application.yml` and `ROCK_HOME` unchanged; support only the env vars the Docker image and Debian/RPM packages actually set (listed in port/research/spring-auth-config.md).
Consequences: No general Spring relaxed binding.

## ADR-004: Password formats
Status: superseded by ADR-011 (2026-12-16)
Decision: Accept plain secrets, `{noop}`, `{bcrypt}`, `{pbkdf2}`. Any other `{id}` fails at startup with a clear error.

## ADR-005: Own Rserve QAP1 client subset
Status: accepted (2026-12-16)
Context: No mature Rust Rserve client is known (to confirm in port/research/rserve-qap1.md). Rock uses a small subset: login, eval (`try(...)`), assign string/raw, file create/open/read/write, close; results are R-serialized raw, JSON strings or a string matrix.
Decision: Write a crate for that subset only, tested against a real Rserve. Keep Rserve (and AppArmor) as Rock runs them.

## ADR-006: Full scope
Status: accepted (2026-12-16)
Decision: Port everything: `/_log`, DataSHIELD package listing, Opal registration, AppArmor strict mode, async commands, auto-restart.

## ADR-007: Checkpoint after each wave
Status: accepted (2026-12-16)
Decision: Stop for the user's go-ahead after each wave in MAP.md.

## ADR-008: Shadow before cutover
Status: accepted (2026-12-16)
Decision: Run the Rust build beside the Java Rock with `app shadow` on real traffic for one release cycle; Docker image is the first target.

## ADR-009: Recording setup
Status: accepted (2026-12-16)
Context: The installed Rock service owns port 8085 and its Rserve port.
Decision: Record the source build (`../rock/target/rock-*-dist`) via `port/run-original.sh`: fresh temp `ROCK_HOME`, Rserve on a free port, HTTP port from the recorder. Destructive package routes (install/remove) are not recorded against the system R library.
Consequences: The recorded Rock runs with `HOME=/tmp/ruck-rock` (Rock's Rprofile.R uses `$HOME/R/library`), seeded with copies of jsonlite and dsBase only, so cases do not depend on the real user library and package install/remove can be recorded safely. Wave 5: the test config's `r.repos` is a local repository `/tmp/ruck-rock/repo` with one package, `ruckpkg` (built by `rock-home.sh` and removed from the library at each start), so installs and updates are recorded offline.

## ADR-010: application.yml overrides the built-in defaults
Status: accepted (2026-12-16)
Context: In the Java jar, the built-in `application.properties` sits at the same classpath location as `$ROCK_HOME/conf/application.yml` and wins, so `server.port`, `security.apparmor.strict` and the multipart limits in the yml are ignored (port/research/spring-auth-config.md 3.2). The native Docker image honours them.
Decision: Precedence is `--key=value` arguments > application.yml > built-in defaults.
Consequences: A yml with a port other than 8085 changes the port, unlike the Java jar. Shipped templates all say 8085.

## ADR-011: Password encodings (supersedes ADR-004)
Status: accepted (2026-12-16)
Context: Rock's DelegatingPasswordEncoder defaults to `noop`: plain secrets are compared as text, not hashed. It also accepts `{scrypt}`; an unknown `{id}` only makes that user's logins fail.
Decision: Accept plain (= `{noop}`), `{noop}`, `{bcrypt}` ($2a/$2b/$2y, 72-byte truncation), `{pbkdf2}` (Spring 5.8+ defaults: SHA-256, 310000 iterations, 16-byte salt, hex) and `{scrypt}`. An unknown `{id}` stops startup with a clear error.

## ADR-012: Fail fast on secrets Java would silently change
Status: accepted (2026-12-16)
Context: Spring reads YAML 1.1: plain `0123` becomes `83`, `yes` becomes `true`; Rock's noop check removes every `{noop}` inside a plain secret.
Decision: Startup fails on a plain scalar YAML 1.1 would retype in a text setting (asking to quote it), on a non-decimal integer setting, on a secret with `{noop}` after its start, on an unquoted `{...}` secret (parsed as a mapping), on duplicate keys, several documents or aliases. User names that differ only in case, or roles starting with `ROLE_`, fail as they do in Java.

## ADR-013: No Spring environment-variable binding
Status: accepted (2026-12-16)
Context: No deployment (docker-rock, deb/rpm, Opal's k8s spawner, rock-doc) sets Spring-style variables; Docker writes `ROCK_*` values into application.yml at first run.
Decision: Read only `ROCK_HOME`, `--key=value` arguments and `${VAR}` / `${VAR:default}` placeholders in application.yml.

## ADR-014: Wave 3 boundary: Rust owns its own Rserve, sessions stay in Java until wave 4
Status: accepted (2026-12-16)
Context: The front door runs the Java Rock beside the Rust server; each Rock manages its own Rserve. `/_check`, `/rserver` start/stop and the Rserve log must agree with each other, and `GET /rserver` reports the session counts, which only the Java Rock knows until wave 4.
Decision: The Rust server starts, probes and stops its own Rserve (port from its own ROCK_HOME's Rserv.conf; `rock-home.sh` gives each test server a free port, never 7311). `/_check`, `GET/PUT/DELETE /rserver`, `/rserver/_log`, `/rserver/_version` move together. Session counts are 0 and stopping does not close the Java sessions until wave 4. The stop/start cases run before the session cases (`a91`…`a97`) so the Rserve log holds only what the Rust server caused.

## ADR-015: Cleaning the R working directory does not follow symbolic links
Status: accepted (2026-12-16, the user chose the safe behaviour)
Context: On stop, Rock deletes the R working directory's contents with a `java.io.File` walk that follows symbolic links to directories, deleting the files they point to outside `work/R`.
Decision: The Rust port deletes the links themselves, never their targets.

## ADR-016: Ruck packages, a separate service; the Docker image from docker-ruck
Status: accepted (2026-12-16)
Context: Ruck is its own project: once it works, nothing in its sources may depend on Rock, which will be decommissioned. It is a separate service: it must not reuse an installed Rock's configuration, data or logs.
Decision: `packaging/` builds the `ruck` deb and rpm (version from `crates/ruck/Cargo.toml`, 0.1.0): binary `ruck` in `/usr/share/ruck-<version>` (linked from `/usr/share/ruck`), configuration in `/etc/ruck` (linked from `/var/lib/ruck/conf`), defaults in `/etc/default/ruck`, home `/var/lib/ruck`, `ruck.service` run as the `ruck` user, its stdout and stderr appended to `/var/log/ruck/` (no `rock.log`: stderr is enough). Nothing of Rock's installs is migrated or read. The binary still reads `ROCK_HOME` (the attested environment, ADR-021), which `/etc/default/ruck` sets, and `/_info` still says `"type": "rock"` (Opal reads it). The Docker image lives in its own repository, `docker-ruck`, built like `docker-rock` but with no Rock in it: a `rocker/r-ver` base, the same system libraries and R packages, the same entrypoint and first-run configuration (`ROCK_*` variables, `/srv` volume, port 8085), the `ruck` user, and Ruck built from its sources at `RUCK_REF`. Only the verification harness still uses Rock: `run-original.sh` runs the Java original for `app record` and `app replay`; `run-rust.sh` uses `packaging/conf`.
Consequences: Ruck and Rock can be installed side by side, but both default to port 8085 and Rserve port 7311: on one host, change `server.port` and Rserv.conf's `port` in `/etc/ruck`. The harness's dependency on `../rock` goes when Rock is decommissioned, with the recorded cases kept as the regression suite.

## ADR-017: Attest 1 family: export
Status: accepted (2026-12-16)
Context: the ledger cannot prove this family complete (`export`: unknown, 0 listed, 0 not listed)
Decision: attested by a person, because Rock is a server, not a library: its only public static methods are Application.main and internal helpers (Resources, Roles); its API is HTTP.
Consequences: `app lift` accepts the family as it is listed today; the attestation stops holding as soon as the ledger of the family changes, and a new one is then needed

## ADR-018: Attest 1 family: command
Status: accepted (2026-12-16)
Context: the ledger cannot prove this family complete (`command`: unknown, 0 listed, 1 not listed)
Decision: attested by a person, because One command, the server itself (bin/rock, Application.main); every recorded case runs it.
Consequences: `app lift` accepts the family as it is listed today; the attestation stops holding as soon as the ledger of the family changes, and a new one is then needed

## ADR-019: Attest 1 family: flag
Status: accepted (2026-12-16)
Context: the ledger cannot prove this family complete (`flag`: unknown, 0 listed, 1 not listed)
Decision: attested by a person, because Spring --key=value arguments, kept as ADR-010 says; --spring.config.* is refused (ADR-012).
Consequences: `app lift` accepts the family as it is listed today; the attestation stops holding as soon as the ledger of the family changes, and a new one is then needed

## ADR-020: Attest 1 family: route
Status: accepted (2026-12-16)
Context: the ledger cannot prove this family complete (`route`: unknown, 0 listed, 0 not listed)
Decision: attested by a person, because 28 routes on 18 paths in 7 controllers, all recorded; unknown routes and methods are covered by the f-series cases and port/raw-check.py.
Consequences: `app lift` accepts the family as it is listed today; the attestation stops holding as soon as the ledger of the family changes, and a new one is then needed

## ADR-021: Attest 1 family: env
Status: accepted (2026-12-16)
Context: the ledger cannot prove this family complete (`env`: unknown, 0 listed, 0 not listed)
Decision: attested by a person, because ROCK_HOME is the only variable Rock reads; no Spring environment binding (ADR-013).
Consequences: `app lift` accepts the family as it is listed today; the attestation stops holding as soon as the ledger of the family changes, and a new one is then needed

## ADR-022: Attest 1 family: error-path
Status: accepted (2026-12-16)
Context: the ledger cannot prove this family complete (`error-path`: partial, 0 listed, 0 not listed)
Decision: attested by a person, because Every @ExceptionHandler of Rock's controller advice and every Spring and Jetty error page is recorded or checked by port/raw-check.py.
Consequences: `app lift` accepts the family as it is listed today; the attestation stops holding as soon as the ledger of the family changes, and a new one is then needed

## ADR-023: A Cargo workspace at the root; the port's records in port/
Status: accepted (2026-12-16)
Context: rust-anything put the Rust code in `rust/` next to the original, each crate its own workspace with its own lock file and target directory. Ruck is a Rust project now.
Decision: A Cargo workspace at the repository root, one `Cargo.lock` and `target/`: `crates/ruck` (the server binary, was `rust/app`), `crates/ruck-core` (was `rust/rock-core`), `crates/rserve`. The port's records (MAP, HANDOFF, GLOSSARY, research, obligations, audit) and the regression suite (recorded cases, inputs, scripts, test config) are in `port/`, which rust-anything takes as the repository root (`port/rust/app-cases`); design decisions in `docs/DECISIONS.md`. Earlier ADRs use the new paths.
Consequences: `cargo build --release` and `cargo test --workspace` at the root. rust-anything's commands that expect `rust/app` (`app wire`, `app lift`) no longer apply; `app replay` and `app record` run on `port`.
