# Handoff
State (2026-12-16): wave 0 done. Front door in `rust/app` proxies every route to the Java Rock; `rust-anything app replay .` → 63/63, fallback 100%.
Next: wave 1 (config, models, auth, error JSON), then wave 2 (`rserve` crate). Read first: [MAP.md](MAP.md), [DECISIONS.md](DECISIONS.md) ADR-002/003/004/005, `research/spring-auth-config.md`, `research/rserve-qap1.md`.
Rebuild the original after `../rock` changes: `mvn -Dmaven.test.skip=true install` in `../rock`; launcher is `rust/run-original.sh`.
Cases: edit `rust/make-inputs.py` → `python3 rust/make-inputs.py` → `rust-anything app record . --http --inputs rust/inputs.jsonl`.
Skill to load next: rust-anything (whole-app.md).
