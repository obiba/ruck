# Glossary
| Rock term | Meaning | Rust name |
|---|---|---|
| R server / Rserve | the R process Rock spawns and talks to over QAP1 | `rserve::Server` (process), `rserve::Connection` |
| RServeSession | a stateful R session owned by a subject, with its own connection | `session::Session` |
| RServeCommand / RCommand | async R operation queued in a session, with id and status | `session::Command` |
| ROperation | one unit of R work run on a connection (eval, assign, file read/write) | `r::Op` |
| subject | authenticated username owning a session | `subject: String` |
| roles | administrator, manager, user (`ROLE_` prefixed upper case in Spring) | `auth::Role` |
| secret | a user's configured password: plain (= `{noop}`) or `{bcrypt}`/`{pbkdf2}`/`{scrypt}` hash | `auth::Secret` |
| user (config) / UserDetails | a configured login | `config::User` (as configured), `auth::Account` (ready to log in) |
| filter chain | Spring Security's per-request authentication + route rules | `auth::decide` → `auth::Decision` |
| ErrorMessage | JSON error body `{status,key,args,message}` | `error::ErrorMessage` |
| node | this server's id/cluster/tags, as seen by Opal | `port::Node` |
| properties | Spring `@ConfigurationProperties` values | `config::Props` (flattened), `config::Config` (bound) |
