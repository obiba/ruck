//! R sessions: Rock's RSessionService, RServeSession, RServeCommand and the R operations they
//! run (RScriptROperation, RScriptAssignROperation, RScriptToJSONROperation,
//! DataAssignROperation), plus RSessionController's file transfers.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, mpsc};
use std::time::Duration;

use chrono::{DateTime, Utc};
use rserve::{Connection, Rexp, Value};

use crate::models::{RCommand, RSession, Sessions};
use crate::rserver::{ConnectError, ROpError, eval};
use crate::{java, mime};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// RScriptToJSONROperation's helper, assigned before each evaluation.
const TO_JSON: &str = "base::assign('.rock.toJSON', function(x) { tryCatch(jsonlite::toJSON(x, auto_unbox = T, null = 'null', na = 'null', digits = NA), error = function(e) { jsonlite::serializeJSON(x) }) })";

/// An R operation a session runs, now or queued.
pub enum Op {
    /// RScriptROperation: the value, serialized when `serialize`.
    Script { script: String, serialize: bool },
    /// RScriptAssignROperation: `base::assign('<symbol>', <script>)`, its result ignored.
    Assign { symbol: String, script: String },
    /// RScriptToJSONROperation: the value as JSON text.
    Json(String),
    /// DataAssignROperation: a serialized R object, unserialized into `symbol`.
    Data { symbol: String, content: Vec<u8> },
}

impl Op {
    /// DataAssignROperation's constructor: base64 without line breaks (Java's basic decoder).
    pub fn data(symbol: String, base64: &str) -> Result<Op, ROpError> {
        let text: String = base64
            .chars()
            .filter(|c| !matches!(c, '\n' | '\r'))
            .collect();
        let content = java::base64_decode(&text).map_err(ROpError::IllegalArgument)?;
        Ok(Op::Data { symbol, content })
    }

    /// The operation's `toString`, shown as a command's `script`.
    pub fn script(&self) -> String {
        match self {
            Op::Script { script, .. } | Op::Json(script) => script.clone(),
            Op::Assign { symbol, script } => format!("base::assign('{symbol}', {script})"),
            Op::Data { symbol, content } => format!("{symbol} <- byte[{}]", content.len()),
        }
    }

    /// doWithConnection; `result` is AbstractROperationWithResult's field, set by each eval.
    fn run(&self, c: &mut Connection, result: &mut Option<Rexp>) -> Result<(), ROpError> {
        match self {
            Op::Script { script, serialize } => {
                *result = None;
                *result = eval(c, script, *serialize)?;
            }
            Op::Assign { .. } => {
                *result = None;
                *result = eval(c, &format!("is.null({})", self.script()), true)?;
            }
            Op::Json(script) => {
                *result = None;
                *result = eval(c, TO_JSON, false)?;
                *result = eval(c, &format!(".rock.toJSON({{{script}}})"), false)?;
            }
            Op::Data { symbol, content } => {
                c.assign_raw(symbol, content)
                    .map_err(|e| ROpError::Runtime(e.to_string()))?;
                eval(
                    c,
                    &format!("is.null(base::assign('{symbol}', value=unserialize({symbol})))"),
                    false,
                )?;
            }
        }
        Ok(())
    }

    /// ROperationWithResult.hasResult (DataAssignROperation has none, RScriptAssign ignores it).
    fn has_result(&self, result: &Option<Rexp>) -> bool {
        matches!(self, Op::Script { .. } | Op::Json(_)) && result.is_some()
    }
}

/// What an evaluation answers with.
pub enum Output {
    /// A raw vector: `application/octet-stream`.
    Raw(Vec<u8>),
    /// JSON text (`None`: R's NA, an empty body).
    Json(Option<String>),
}

/// The controller's view of a result: a raw vector, else `asString()` with `{}` read as `null`.
fn output(op: &Op, result: &Option<Rexp>) -> Result<Option<Output>, ROpError> {
    let Some(r) = result.as_ref().filter(|_| op.has_result(result)) else {
        return Ok(None);
    };
    Ok(Some(match &r.value {
        Value::Raw(bytes) => Output::Raw(bytes.clone()),
        // asString(): the first item; an empty vector is Java's ArrayIndexOutOfBounds.
        Value::Str(v) => match v.first() {
            Some(s) => Output::Json(
                s.as_ref()
                    .map(|s| if s == "{}" { "null".into() } else { s.clone() }),
            ),
            None => return Err(ROpError::Unhandled),
        },
        _ => {
            return Err(ROpError::Runtime(
                "No eval result could be extracted as a string".into(),
            ));
        }
    }))
}

struct CommandState {
    status: &'static str,
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
    error: Option<String>,
    with_error: bool,
    finished: bool,
    result: Option<Rexp>,
    /// Bumped by each `notifyAll` (end of the run, removal).
    wakeups: u64,
}

/// RServeCommand.
pub struct Command {
    pub id: String,
    session_id: String,
    op: Op,
    created: DateTime<Utc>,
    state: Mutex<CommandState>,
    changed: Condvar,
}

impl Command {
    fn update(&self, f: impl FnOnce(&mut CommandState)) {
        f(&mut lock(&self.state));
        self.changed.notify_all();
    }

    fn notify(&self) {
        self.update(|s| s.wakeups += 1);
    }

    pub fn json(&self) -> RCommand {
        let s = lock(&self.state);
        RCommand {
            id: self.id.clone(),
            session_id: self.session_id.clone(),
            status: s.status.into(),
            finished: s.finished,
            created_date: Some(self.created),
            start_date: s.start,
            end_date: s.end,
            with_error: s.with_error,
            error: s.error.clone(),
            with_result: self.op.has_result(&s.result),
            script: self.op.script(),
        }
    }

    pub fn finished(&self) -> bool {
        lock(&self.state).finished
    }

    /// `rCommand.wait()` until the next `notifyAll`. Unlike Rock, a command that ends between
    /// the caller's `finished` check and the wait does not leave the caller waiting forever.
    pub fn wait(&self) {
        let mut s = lock(&self.state);
        let seen = s.wakeups;
        while !s.finished && s.wakeups == seen {
            s = self.changed.wait(s).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// The finished command's answer: `None` is 204.
    pub fn output(&self) -> Result<Option<Output>, ROpError> {
        output(&self.op, &lock(&self.state).result)
    }
}

struct SessionState {
    busy: bool,
    last_access: DateTime<Utc>,
    commands: Vec<Arc<Command>>,
    next_id: u32,
}

/// RServeSession: one Rserve connection, used by one operation at a time.
pub struct Session {
    pub id: String,
    pub subject: String,
    created: DateTime<Utc>,
    work_dir: Option<String>,
    temp_dir: Option<String>,
    /// The session's monitor (`synchronized` + its lock); `None` once closed.
    conn: Mutex<Option<Connection>>,
    state: Mutex<SessionState>,
    /// The commands consumer's queue, started by the first async operation.
    queue: Mutex<Option<mpsc::Sender<Arc<Command>>>>,
}

impl Session {
    fn new(subject: String, conn: Connection) -> Session {
        let now = Utc::now();
        let mut s = Session {
            id: uuid::Uuid::new_v4().to_string(),
            subject,
            created: now,
            work_dir: None,
            temp_dir: None,
            conn: Mutex::new(Some(conn)),
            state: Mutex::new(SessionState {
                busy: false,
                last_access: now,
                commands: vec![],
                next_id: 1,
            }),
            queue: Mutex::new(None),
        };
        // Any failure leaves the directories unknown (Rock ignores it).
        s.work_dir = s.string("base::getwd()");
        if s.work_dir.is_some() {
            s.temp_dir = s.update_temp_dir();
        }
        s
    }

    /// An unserialized script's `asString()`; `None` on failure or NA.
    fn string(&self, script: &str) -> Option<String> {
        self.execute(|c| eval(c, script, false))
            .ok()
            .flatten()
            .and_then(|r| match r.value {
                Value::Str(v) => v.into_iter().next().flatten(),
                _ => None,
            })
    }

    /// A temporary directory of the session's own, under R's.
    fn update_temp_dir(&self) -> Option<String> {
        for script in [
            "if (!require(unixtools)) { install.packages('unixtools', repos = 'https://www.rforge.net/') }",
            "unixtools::set.tempdir(base::file.path(base::tempdir(), base::basename(base::getwd())))",
            "base::dir.create(base::tempdir(), recursive = TRUE)",
        ] {
            self.execute(|c| eval(c, script, false)).ok()?;
        }
        self.string("base::tempdir()")
    }

    fn touch(&self) {
        lock(&self.state).last_access = Utc::now();
    }

    fn set_busy(&self, busy: bool) {
        let mut s = lock(&self.state);
        s.busy = busy;
        s.last_access = Utc::now();
    }

    pub fn json(&self) -> RSession {
        let s = lock(&self.state);
        RSession {
            id: self.id.clone(),
            subject: self.subject.clone(),
            busy: s.busy,
            created_date: self.created,
            last_access_date: s.last_access,
        }
    }

    /// RServeSession.execute: holds the session while R works.
    fn execute<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T, ROpError>,
    ) -> Result<T, ROpError> {
        let mut conn = lock(&self.conn);
        self.set_busy(true);
        let result = match conn.as_mut() {
            Some(c) => f(c),
            None => Err(ROpError::Runtime("Not connected".into())),
        };
        self.set_busy(false);
        result
    }

    /// Runs `op` now: the answer of doEval, `Ok(None)` for an assignment.
    pub fn run(&self, op: &Op) -> Result<Option<Output>, ROpError> {
        let mut result = None;
        self.execute(|c| op.run(c, &mut result))?;
        output(op, &result)
    }

    /// RServeSession.executeAsync: queues `op` and returns its command.
    pub fn run_async(self: &Arc<Self>, op: Op) -> Arc<Command> {
        let cmd = {
            let _monitor = lock(&self.conn);
            self.touch();
            let mut queue = lock(&self.queue);
            let sender = queue.get_or_insert_with(|| self.start_consumer());
            let mut s = lock(&self.state);
            let cmd = Arc::new(Command {
                id: s.next_id.to_string(),
                session_id: self.id.clone(),
                op,
                created: Utc::now(),
                state: Mutex::new(CommandState {
                    status: "PENDING",
                    start: None,
                    end: None,
                    error: None,
                    with_error: false,
                    finished: false,
                    result: None,
                    wakeups: 0,
                }),
                changed: Condvar::new(),
            });
            s.next_id += 1;
            s.commands.push(cmd.clone());
            let _ = sender.send(cmd.clone());
            cmd
        };
        // Rock's consumer thread picks a command up before its 201 is written; keep that order.
        // ponytail: timing only; a command queued behind another is answered still PENDING.
        let s = lock(&cmd.state);
        let _ = cmd
            .changed
            .wait_timeout_while(s, Duration::from_millis(500), |s| s.status == "PENDING");
        self.touch();
        cmd
    }

    fn start_consumer(self: &Arc<Self>) -> mpsc::Sender<Arc<Command>> {
        let (tx, rx) = mpsc::channel::<Arc<Command>>();
        let session = Arc::clone(self);
        std::thread::spawn(move || {
            while let Ok(cmd) = rx.recv() {
                // A command removed meanwhile is skipped.
                if session.command(&cmd.id).is_ok() {
                    cmd.update(|s| {
                        s.status = "IN_PROGRESS";
                        s.start = Some(Utc::now());
                    });
                    let ran = session.execute(|c| {
                        let mut result = None;
                        let ran = cmd.op.run(c, &mut result);
                        lock(&cmd.state).result = result;
                        ran
                    });
                    cmd.update(|s| {
                        s.end = Some(Utc::now());
                        s.finished = true;
                        match ran {
                            Ok(()) => s.status = "COMPLETED",
                            Err(e) => {
                                eprintln!("Error when consuming R command: {e:?}");
                                s.status = "FAILED";
                                s.error = e.message();
                                s.with_error = true;
                            }
                        }
                    });
                }
                cmd.notify();
            }
        });
        tx
    }

    pub fn commands(&self) -> Vec<Arc<Command>> {
        self.touch();
        lock(&self.state).commands.clone()
    }

    pub fn command(&self, id: &str) -> Result<Arc<Command>, ROpError> {
        self.touch();
        let s = lock(&self.state);
        s.commands
            .iter()
            .find(|c| c.id == id)
            .cloned()
            .ok_or_else(|| ROpError::CommandNotFound(id.into()))
    }

    pub fn remove_command(&self, id: &str) -> Result<(), ROpError> {
        let cmd = self.command(id)?;
        cmd.notify();
        lock(&self.state).commands.retain(|c| !Arc::ptr_eq(c, &cmd));
        Ok(())
    }

    fn has_expired(&self, timeout_minutes: i64) -> bool {
        let s = lock(&self.state);
        !s.busy && (Utc::now() - s.last_access).num_milliseconds() > timeout_minutes * 60 * 1000
    }

    /// RServeSession.close: R's directories removed, the connection closed, commands dropped.
    fn close(&self) {
        if lock(&self.conn).is_none() {
            return;
        }
        // A failure skips the rest of the cleaning, as in Rock.
        let _ = [&self.work_dir, &self.temp_dir].iter().try_for_each(|dir| {
            match dir.as_deref().filter(|d| !d.is_empty()) {
                Some(d) => self
                    .execute(|c| eval(c, &format!("base::unlink('{d}', recursive=TRUE)"), false))
                    .map(drop),
                None => Ok(()),
            }
        });
        *lock(&self.conn) = None;
        // Dropping the queue stops the consumer once its current command ends.
        lock(&self.queue).take();
        let dropped = std::mem::take(&mut lock(&self.state).commands);
        // Rock leaves their waiters waiting forever; here they are woken.
        dropped.iter().for_each(|c| c.notify());
    }

    fn root(&self, temp: bool) -> Option<&str> {
        if temp { &self.temp_dir } else { &self.work_dir }.as_deref()
    }

    /// RSessionController.doWriteFile: `dest` relative to the session's work (or temp) folder.
    pub fn write_file(
        &self,
        mut from: impl Read,
        dest: &str,
        overwrite: bool,
        temp: bool,
    ) -> Result<(), ROpError> {
        let invalid = |m: &str| ROpError::IllegalArgument(m.into());
        let failed = |_| ROpError::Runtime("File write failed".into());
        // An unknown folder: `new File(null, dest)` is relative to the server's own folder.
        let root = self.root(temp);
        let out = PathBuf::from(java::file_path(root, dest));
        if out.exists() {
            if out.is_dir() {
                return Err(invalid("Destination file cannot be a directory"));
            } else if !overwrite {
                return Err(invalid("File exists and cannot be overridden"));
            }
        }
        // `new File(null)`: NullPointerException.
        let root = root.ok_or(ROpError::Unhandled)?;
        let root_real = fs::canonicalize(root).map_err(failed)?;
        let mut parent = out.parent().ok_or(ROpError::Unhandled)?;
        while !parent.exists() {
            parent = parent.parent().ok_or(ROpError::Unhandled)?;
        }
        if !fs::canonicalize(parent)
            .map_err(failed)?
            .starts_with(&root_real)
        {
            return Err(invalid("Destination folder is not valid"));
        }
        let dir = out.parent().ok_or(ROpError::Unhandled)?;
        // File.mkdirs: a `..` after a missing folder fails here, never escaping the root.
        if !dir.exists() && !java::mkdirs(dir) {
            return Err(invalid("File parent folder cannot be created"));
        }
        let mut file = fs::File::create(&out).map_err(failed)?;
        std::io::copy(&mut from, &mut file).map_err(failed)?;
        Ok(())
    }

    /// RSessionController.downloadFile's checks: the file, its name and its content type.
    pub fn read_file(
        &self,
        path: Option<&str>,
        temp: bool,
    ) -> Result<(PathBuf, String, String), ROpError> {
        let invalid = |m: &str| ROpError::IllegalArgument(m.into());
        // `new File(root, null)`: NullPointerException.
        let path = path.ok_or(ROpError::Unhandled)?;
        let path = java::url_decode(path).map_err(ROpError::IllegalArgument)?;
        // An unknown folder: the path is relative to the server's own folder.
        let file = java::file_path(self.root(temp), &path);
        let source = Path::new(&file);
        if !source.exists() {
            return Err(invalid("File does not exist"));
        } else if source.is_dir() {
            return Err(invalid("File is a directory"));
        }
        let (Some(work), Some(tmp)) = (&self.work_dir, &self.temp_dir) else {
            return Err(ROpError::Unhandled);
        };
        let real =
            |p: &str| fs::canonicalize(p).map_err(|_| invalid("Source file path is not valid"));
        let (source_real, work_real, temp_real) = (real(&file)?, real(work)?, real(tmp)?);
        if !source_real.starts_with(work_real) && !source_real.starts_with(temp_real) {
            return Err(invalid("Source file path is not valid"));
        }
        let name = java::file_name(&file);
        let content_type = mime::guess_content_type_from_name(&name)
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "application/octet-stream".into());
        Ok((source.to_path_buf(), name, content_type))
    }
}

/// RSessionService's map, iterated as Java's ConcurrentHashMap does: by hash bin, then in
/// insertion order. ponytail: the order within a bin after the table grows (12+ sessions) is
/// not modelled.
struct Registry {
    sessions: Vec<Arc<Session>>,
    table: usize,
}

static SESSIONS: LazyLock<Mutex<Registry>> = LazyLock::new(|| {
    Mutex::new(Registry {
        sessions: vec![],
        table: 16,
    })
});

fn bin(id: &str, table: usize) -> usize {
    let h = java::string_hash(id);
    ((h ^ ((h as u32) >> 16) as i32) as u32 as usize) & (table - 1)
}

/// RSessionService.getRSessions.
pub fn list() -> Vec<Arc<Session>> {
    let r = lock(&SESSIONS);
    let mut sessions = r.sessions.clone();
    sessions.sort_by_key(|s| bin(&s.id, r.table));
    sessions
}

pub fn counts() -> Sessions {
    let r = lock(&SESSIONS);
    Sessions {
        total: r.sessions.len() as i32,
        busy: r.sessions.iter().filter(|s| lock(&s.state).busy).count() as i32,
    }
}

/// RSessionService.createRSession: a connection set up for the user, then the session.
pub fn create(subject: &str, admin: bool) -> Result<Arc<Session>, ROpError> {
    let conn = new_connection(admin).map_err(|e| {
        eprintln!("Error while connecting to R: {e}");
        ROpError::Runtime(e)
    })?;
    let session = Arc::new(Session::new(subject.into(), conn));
    let mut r = lock(&SESSIONS);
    r.sessions.push(session.clone());
    // ConcurrentHashMap doubles its table once it holds three quarters of it.
    while r.sessions.len() >= r.table * 3 / 4 {
        r.table *= 2;
    }
    Ok(session)
}

/// RSessionService.newRConnection: AppArmor for non-administrators, the node's `.info`.
fn new_connection(admin: bool) -> Result<Connection, String> {
    let mut c = crate::rserver::connect_session().map_err(|e| match e {
        ConnectError::Port(m) => m,
        ConnectError::Rserve(e) => e.to_string(),
    })?;
    let config = &crate::state().config;
    let apparmor = &config.apparmor;
    if let Some(profile) = apparmor.profile.as_deref().filter(|p| !p.is_empty())
        && apparmor.enabled
        && (apparmor.strict || !admin)
    {
        c.eval(&format!("RAppArmor::aa_change_profile('{profile}')"))
            .map_err(|e| e.to_string())?;
    }
    c.eval(&format!(
        ".info <- jsonlite::fromJSON('{}')",
        config.node.as_json()
    ))
    .map_err(|e| e.to_string())?;
    Ok(c)
}

/// RSessionService.getRServeSession.
pub fn get(id: &str) -> Result<Arc<Session>, ROpError> {
    lock(&SESSIONS)
        .sessions
        .iter()
        .find(|s| s.id == id)
        .cloned()
        .ok_or_else(|| ROpError::SessionNotFound(id.into()))
}

/// RSessionService.closeRSession.
pub fn close(id: &str) {
    let session = {
        let mut r = lock(&SESSIONS);
        let Some(i) = r.sessions.iter().position(|s| s.id == id) else {
            return;
        };
        r.sessions.remove(i)
    };
    eprintln!("Closing R session: {id}");
    session.close();
}

pub fn close_all() {
    let ids: Vec<String> = lock(&SESSIONS)
        .sessions
        .iter()
        .map(|s| s.id.clone())
        .collect();
    ids.iter().for_each(|id| close(id));
}

/// RSessionService.checkExpiredSessions: at once, then 10 minutes after each check.
pub fn spawn_expiry() {
    std::thread::spawn(|| {
        loop {
            let timeout = crate::state().config.session_timeout;
            if timeout > 0 {
                list()
                    .iter()
                    .filter(|s| s.has_expired(timeout))
                    .for_each(|s| close(&s.id));
            }
            std::thread::sleep(Duration::from_secs(600));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_as_rock_shows_them() {
        let a = Op::Assign {
            symbol: "x".into(),
            script: "1:3".into(),
        };
        assert_eq!(a.script(), "base::assign('x', 1:3)");
        let d = Op::data("w".into(), "QU\r\nJD\n")
            .map_err(|_| ())
            .map(|d| d.script());
        assert_eq!(d, Ok("w <- byte[3]".into()));
        assert!(matches!(
            Op::data("w".into(), "@@@"),
            Err(ROpError::IllegalArgument(m)) if m == "Illegal base64 character 40"
        ));
    }

    #[test]
    fn json_output() {
        let op = Op::Json("x".into());
        let s = |v: &str| {
            Some(Rexp {
                value: Value::Str(vec![Some(v.into())]),
                attrs: vec![],
            })
        };
        let json = |r| match output(&op, &r) {
            Ok(Some(Output::Json(j))) => j,
            _ => Some("?".into()),
        };
        assert_eq!(json(s("{}")), Some("null".into()));
        assert_eq!(json(s("[1]")), Some("[1]".into()));
        assert!(matches!(output(&op, &None), Ok(None)));
        let ignored = Op::Assign {
            symbol: "x".into(),
            script: "1".into(),
        };
        assert!(matches!(output(&ignored, &s("x")), Ok(None)));
    }

    #[test]
    fn order_as_concurrent_hash_map() {
        // Insertion order;iteration order of a JDK 21 ConcurrentHashMap (random UUID keys).
        for line in include_str!("../tests/data/chm-order.txt").lines() {
            let (inserted, java) = line.split_once(';').unwrap_or_default();
            let mut ids: Vec<&str> = inserted.split(',').collect();
            ids.sort_by_key(|id| bin(id, 16));
            assert_eq!(ids.join(","), java);
        }
    }

    #[test]
    fn bins_as_concurrent_hash_map() {
        // String.hashCode("a") = 97: bin 1 of 16; "b" = 98: bin 2.
        assert_eq!(bin("a", 16), 1);
        assert_eq!(bin("b", 16), 2);
    }
}
