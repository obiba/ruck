# Handoff
State (2026-12-16): wave 2 done. `rust/rock-core` holds config, models, auth; `rust/rserve` is the Rserve QAP1 client (blocking; `cargo test` needs R with Rserve, it compares with the Java client's output in `tests/java.txt`). The front door answers `GET /` and `GET /_info` in Rust and proxies the rest to the Java Rock. Replay: 90/90, fallback 70.0%.
Next: wave 3, Rserve process control (spawn, shutdown, liveness every 10 s, log tail) and `/_check`, `/rserver/**`, using `rserve` from `spawn_blocking`. Read first: [MAP.md](MAP.md), `research/rserve-qap1.md` §1.3, `../rock/.../service/RServerService.java`.
Replay the Rust build: `rust-anything app replay . --build "rust/run-rust.sh {port}"` (after `cargo build --release` in `rust/app`). Replay the original: `rust-anything app replay .`.
Rebuild the original after `../rock` changes: `mvn -Dmaven.test.skip=true install` in `../rock`; refresh `reference/` (a gitignored copy of its source).
Cases: edit `rust/make-inputs.py` → `python3 rust/make-inputs.py` → `rust-anything app record . --http --inputs rust/inputs.jsonl`. Both servers read `rust/test-conf/application.yml`.
Skill to load next: rust-anything (whole-app.md).
