# Handoff
State (2026-12-16): wave 1 done. `rust/rock-core` holds config, models, auth; the front door answers `GET /` and `GET /_info` in Rust and proxies the rest to the Java Rock. Replay: 79/79, fallback 79.7%.
Next: wave 2, the `rserve` crate (QAP1 subset). Read first: [MAP.md](MAP.md), [DECISIONS.md](DECISIONS.md) ADR-005, `research/rserve-qap1.md`.
Replay the Rust build: `rust-anything app replay . --build "rust/run-rust.sh {port}"` (after `cargo build --release` in `rust/app`). Replay the original: `rust-anything app replay .`.
Rebuild the original after `../rock` changes: `mvn -Dmaven.test.skip=true install` in `../rock`; refresh `reference/` (a gitignored copy of its source).
Cases: edit `rust/make-inputs.py` → `python3 rust/make-inputs.py` → `rust-anything app record . --http --inputs rust/inputs.jsonl`. Both servers read `rust/test-conf/application.yml`.
Skill to load next: rust-anything (whole-app.md).
