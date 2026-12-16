# Development shortcuts. Packages: see packaging/Makefile.

.PHONY: setup version bump-patch bump-minor bump-major

# tools the shortcuts below need
setup:
	cargo install cargo-edit

version:
	@cargo metadata --no-deps --format-version 1 | sed -n 's/.*"name":"ruck","version":"\([^"]*\)".*/\1/p'

# set the workspace version in Cargo.toml and Cargo.lock: make bump-patch, bump-minor or bump-major
bump-patch bump-minor bump-major: bump-%:
	cargo set-version --bump $*
