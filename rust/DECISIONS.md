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
Status: accepted (2026-12-16)
Context: Deployments use `$ROCK_HOME/conf/application.yml`, `conf/Rserv.conf`, and Spring-style env vars in Docker.
Decision: Read `application.yml` and `ROCK_HOME` unchanged; support only the env vars the Docker image and Debian/RPM packages actually set (listed in research/spring-auth-config.md).
Consequences: No general Spring relaxed binding.

## ADR-004: Password formats
Status: accepted (2026-12-16)
Decision: Accept plain secrets (hashed at startup as Rock does), `{noop}`, `{bcrypt}`, `{pbkdf2}`. Any other `{id}` fails at startup with a clear error.

## ADR-005: Own Rserve QAP1 client subset
Status: accepted (2026-12-16)
Context: No mature Rust Rserve client is known (to confirm in research/rserve-qap1.md). Rock uses a small subset: login, eval (`try(...)`), assign string/raw, file create/open/read/write, close; results are R-serialized raw, JSON strings or a string matrix.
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
Decision: Record the source build (`../rock/target/rock-*-dist`) via `rust/run-original.sh`: fresh temp `ROCK_HOME`, Rserve on a free port, HTTP port from the recorder. Destructive package routes (install/remove) are not recorded against the system R library.
Consequences: The recorded Rock runs with `HOME=/tmp/ruck-rock` (Rock's Rprofile.R uses `$HOME/R/library`), seeded with copies of jsonlite and dsBase only, so cases do not depend on the real user library and package install/remove can be recorded safely (still open in MAP.md).
