# Handoff
State (2026-12-16): the port is complete and lifted: `rust/app` is a pure Rust server (no Java fallback). Replay of the pure binary 431/431 (`rust-anything app replay . --build "rust/run-rust.sh {port}"`); raw checks 147/147 and 42/42 (`rust/raw-check.py`). Obligation families attested by the user (ADR-017 to ADR-022). Packages: `packaging/` (`make deb rpm`: the separate `ruck` service, ADR-016); the Docker image: `../docker-ruck` (`make build tag=test`, `make run`, `make test`).
Lift note: `rust-anything app lift` cannot replay this app (it runs the binary with only `PORT`, Rock needs `ROCK_HOME`), so the lift was done by hand and checked by the replay above.
Rock is needed only by `run-original.sh` (recording and replaying the original); `run-rust.sh` uses `packaging/conf`.
Next: install-test the rpm on an RPM-based machine (the deb was tested in an Ubuntu 24.04 container); publish a ruck release, then point docker-ruck's `RUCK_REF` at it.
Raw checks: start `rust/run-original.sh P1` and `rust/run-rust.sh P2` (and with `RUCK_TEST_CONF` = the test config plus `security: enabled: false` for the second file), then `python3 rust/raw-check.py P1 P2 rust/raw-requests.txt`.
Rebuild the original after `../rock` changes: `mvn -Dmaven.test.skip=true install` in `../rock`; refresh `reference/` (a gitignored copy of its source).
Cases: edit `rust/make-inputs.py` → `python3 rust/make-inputs.py` → `rust-anything app record . --http --inputs rust/inputs.jsonl`. Both servers read `rust/test-conf/application.yml`.
