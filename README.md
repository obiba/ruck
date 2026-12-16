# Ruck

Ruck is an R server controller: a REST API to manage an R server ([Rserve](https://www.rforge.net/Rserve/)) and to run R sessions on it, for [Opal](https://www.obiba.org/pages/products/opal/) and [DataSHIELD](https://www.datashield.org/).

It is a rewrite in Rust of [Rock](https://github.com/obiba/rock) (Java, Spring Boot), with the same REST API: same routes, answers, error bodies and status codes, checked against the recorded behavior of Rock. It is a single binary: no JVM.

## REST API

| Path | Methods | Purpose |
|---|---|---|
| `/`, `/_info` | GET | service info (id, cluster, tags, version) |
| `/_check` | GET | health check |
| `/rserver` | GET, PUT, DELETE | R server status, start, stop |
| `/rserver/_version`, `/rserver/_log` | GET | R version, R server log |
| `/rserver/packages` | GET, PUT, POST, DELETE | list, update, install, remove R packages |
| `/rserver/packages/_datashield` | GET | DataSHIELD packages and methods |
| `/rserver/package/{name}` | GET, DELETE | one R package |
| `/r/sessions` | GET, POST, DELETE | R sessions |
| `/r/session/{id}` | GET, DELETE | one R session |
| `/r/session/{id}/_eval`, `_assign` | POST | evaluate R code, assign a value (`?async=true` for commands) |
| `/r/session/{id}/_upload`, `_download` | POST, GET | file transfers with the session's working directory |
| `/r/session/{id}/commands`, `command/{cmdId}`, `command/{cmdId}/result` | GET, DELETE | asynchronous commands |

Users have the roles `administrator` (everything), `manager` (R server and sessions, no R) or `user` (R sessions), with HTTP Basic authentication.

## Install

Debian and RPM packages: `ruck` (see [Build](#build)). Ruck is its own service, separate from Rock:

| Path | Content |
|---|---|
| `/usr/share/ruck` | the `ruck` binary and the default configuration |
| `/etc/ruck` | configuration (`application.yml`, `Rserv.conf`, `Rprofile.R`, `system.info.R`), linked from `/var/lib/ruck/conf` |
| `/etc/default/ruck` | service environment (`ROCK_HOME`, `RUCK_ARGS`) |
| `/var/lib/ruck` | home: R library and R working directories |
| `/var/log/ruck` | the service's `stdout.log` and `stderr.log`, and `Rserve.log` (`/var/lib/ruck/logs` links here) |

`ruck.service` runs as the `ruck` user. The package installs Rserve and a few R packages with R (`r-base-core`). Ruck and Rock both default to port 8085 and Rserve port 7311: to run both on one host, change `server.port` in `/etc/ruck/application.yml` and `port` in `/etc/ruck/Rserv.conf`.

Docker: [obiba/docker-ruck](https://github.com/obiba/docker-ruck) (`rocker/r-ver` base, with the R packages Opal and DataSHIELD use).

## Configuration

Ruck reads `$ROCK_HOME/conf/application.yml` (see [packaging/conf/application.yml](packaging/conf/application.yml)): `server.port`, node `id`, `cluster` and `tags`, Opal self-registration, `r.exec` and `r.repos`, `security` (users, roles, AppArmor). Rserve is configured by `Rserv.conf`, R by `Rprofile.R`.

- `--key=value` arguments override application.yml, which overrides the built-in defaults (`ruck --server.port=8086`).
- `${VAR}` and `${VAR:default}` in application.yml are replaced by environment variables; `ROCK_HOME` is the only other variable Ruck reads.
- Secrets: plain, `{noop}`, `{bcrypt}`, `{pbkdf2}` or `{scrypt}`.
- Ruck refuses to start on a configuration Rock would silently misread (a YAML 1.1 value such as `0123` or `yes` where text is expected, an unknown `{id}` encoding, duplicate keys) and says what to fix.

Logs go to stderr.

## Build

Rust 1.97 or later. The repository is a Cargo workspace.

```sh
cargo build --release                           # target/release/ruck
ROCK_HOME=/path/to/home target/release/ruck     # $ROCK_HOME/conf holds the configuration

cd packaging
make deb        # target/ruck_<version>_<arch>.deb
make rpm        # target/<arch>/ruck-<version>-1.<arch>.rpm
```

The version is `version` in the root `Cargo.toml` (`[workspace.package]`); `make deb version=x.y.z` overrides it.

## Release

CI (`.github/workflows/ci.yml`) checks formatting, lints, runs the tests (with R and Rserve) and builds the packages on every push and pull request.

To release, set the version with `make bump-patch` (or `bump-minor`, `bump-major`; `make setup` once installs `cargo-edit`, which they use). This sets `version` in the root `Cargo.toml` (`[workspace.package]`) and in `Cargo.lock`; `make version` prints it. Commit both, and push a tag with the same name:

```sh
make bump-patch
git commit -am "Version $(make -s version)"
git tag $(make -s version) && git push origin master $(make -s version)
```

The release workflow creates the GitHub release and attaches, for amd64 and arm64, the `ruck-<version>-linux-<arch>` binary, the deb and the rpm, also uploaded to OBiBa's Artifactory (secrets `ARTIFACTORY_USER`, `ARTIFACTORY_PWD`). The binaries are linked against glibc 2.28: they run on Debian 10+, Ubuntu 20.04+ and RHEL 8+.

## Repository

| Path | Content |
|---|---|
| `crates/ruck` | the server binary: HTTP routing, and the behavior of Rock's web stack (Jetty, Spring Security, Spring MVC) at the edge |
| `crates/ruck-core` | the service: configuration, authentication, R server, sessions, commands, packages, Opal registration |
| `crates/rserve` | Rserve client (QAP1 protocol subset) |
| `packaging` | deb and rpm |
| `docs/DECISIONS.md` | design decisions |
| `port` | the port from Rock: recorded cases, test scripts, notes ([port/MAP.md](port/MAP.md): known differences from Rock) |

## Tests

```sh
cargo test --workspace
```

The recorded cases (431 requests, with Rock's answers, in `port/rust/app-cases`) are replayed against the build with [rust-anything](https://crates.io/crates/rust-anything):

```sh
cargo build --release
rust-anything app replay port --build "run-rust.sh {port}"
```

`port/raw-check.py` compares raw HTTP requests on a Rock and a Ruck server. Recording new cases and `port/run-original.sh` need Rock's build in `../rock`; once Rock is gone, `port/` keeps only the regression suite.
