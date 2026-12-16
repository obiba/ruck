# Glossary
| Rock term | Meaning | Rust name |
|---|---|---|
| R server / Rserve | the R process Rock spawns and talks to over QAP1 | `rserve::Server` (process), `rserve::Connection` |
| RServeSession | a stateful R session owned by a subject, with its own connection | `session::Session` |
| RServeCommand / RCommand | async R operation queued in a session, with id and status | `session::Command` |
| ROperation | one unit of R work run on a connection (eval, assign, file read/write) | `r::Op` |
| subject | authenticated username owning a session | `subject: String` |
| roles | administrator, manager, user (`ROLE_` prefixed upper case in Spring) | `auth::Role` |
| ErrorMessage | JSON error body `{status,key,args,message}` | `error::ErrorMessage` |
| node | this server's id/cluster/tags, as seen by Opal | `config::Node` |
