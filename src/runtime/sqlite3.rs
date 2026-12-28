use std::ffi::{c_char, c_int, c_void, CStr, CString};

/// The functions of SQLite that Rat uses. macOS and Windows have the library, and so have most
/// Linux systems. It is opened when the program runs, so nothing has to be built.
macro_rules! rat_sql_api {
    ($($name:ident($($arg:ty),*) $(-> $out:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct RatSqlApi { $($name: unsafe extern "system" fn($($arg),*) $(-> $out)?,)* }

        impl RatSqlApi {
            fn load() -> Option<Self> {
                let library = rat_sql_library()?;
                // SAFETY: the types are those of the C functions with these names.
                unsafe {
                    Some(Self { $($name: std::mem::transmute::<*mut c_void, unsafe extern "system" fn($($arg),*) $(-> $out)?>(
                        rat_sql_symbol(library, concat!("sqlite3_", stringify!($name), "\0"))?,
                    ),)* })
                }
            }
        }
    };
}

rat_sql_api! {
    open_v2(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
    close(*mut c_void) -> c_int;
    errmsg(*mut c_void) -> *const c_char;
    extended_errcode(*mut c_void) -> c_int;
    busy_timeout(*mut c_void, c_int) -> c_int;
    prepare_v2(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int;
    step(*mut c_void) -> c_int;
    reset(*mut c_void) -> c_int;
    finalize(*mut c_void) -> c_int;
    clear_bindings(*mut c_void) -> c_int;
    bind_parameter_count(*mut c_void) -> c_int;
    bind_parameter_name(*mut c_void, c_int) -> *const c_char;
    bind_int64(*mut c_void, c_int, i64) -> c_int;
    bind_double(*mut c_void, c_int, f64) -> c_int;
    bind_text(*mut c_void, c_int, *const c_char, c_int, isize) -> c_int;
    bind_blob(*mut c_void, c_int, *const c_void, c_int, isize) -> c_int;
    bind_null(*mut c_void, c_int) -> c_int;
    column_count(*mut c_void) -> c_int;
    column_name(*mut c_void, c_int) -> *const c_char;
    column_type(*mut c_void, c_int) -> c_int;
    column_int64(*mut c_void, c_int) -> i64;
    column_double(*mut c_void, c_int) -> f64;
    column_text(*mut c_void, c_int) -> *const u8;
    column_blob(*mut c_void, c_int) -> *const u8;
    column_bytes(*mut c_void, c_int) -> c_int;
    changes(*mut c_void) -> c_int;
    total_changes(*mut c_void) -> c_int;
    last_insert_rowid(*mut c_void) -> i64;
    get_autocommit(*mut c_void) -> c_int;
    complete(*const c_char) -> c_int;
    libversion() -> *const c_char;
    backup_init(*mut c_void, *const c_char, *mut c_void, *const c_char) -> *mut c_void;
    backup_step(*mut c_void, c_int) -> c_int;
    backup_finish(*mut c_void) -> c_int;
}

#[cfg(unix)]
fn rat_sql_library() -> Option<*mut c_void> {
    extern "C" {
        fn dlopen(name: *const c_char, how: c_int) -> *mut c_void;
    }
    let names = if cfg!(target_os = "macos") {
        [c"/usr/lib/libsqlite3.dylib", c"libsqlite3.dylib"]
    } else {
        [c"libsqlite3.so.0", c"libsqlite3.so"]
    };
    // SAFETY: the names are C strings; 2 is RTLD_NOW.
    names.iter().map(|n| unsafe { dlopen(n.as_ptr(), 2) }).find(|l| !l.is_null())
}

#[cfg(unix)]
unsafe fn rat_sql_symbol(library: *mut c_void, name: &str) -> Option<*mut c_void> {
    extern "C" {
        fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    Some(dlsym(library, name.as_ptr().cast())).filter(|f| !f.is_null())
}

#[cfg(windows)]
fn rat_sql_library() -> Option<*mut c_void> {
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExA(name: *const c_char, file: *mut c_void, how: u32) -> *mut c_void;
    }
    // SAFETY: the names are C strings; 0x800 looks in the folder of Windows only, 0x200 in that
    // of the program.
    [(c"winsqlite3.dll", 0x800), (c"sqlite3.dll", 0x200)]
        .iter()
        .map(|(n, how)| unsafe { LoadLibraryExA(n.as_ptr(), std::ptr::null_mut(), *how) })
        .find(|l| !l.is_null())
}

#[cfg(windows)]
unsafe fn rat_sql_symbol(library: *mut c_void, name: &str) -> Option<*mut c_void> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetProcAddress(library: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    Some(GetProcAddress(library, name.as_ptr().cast())).filter(|f| !f.is_null())
}

fn rat_sql() -> &'static RatSqlApi {
    static API: std::sync::OnceLock<Option<RatSqlApi>> = std::sync::OnceLock::new();
    API.get_or_init(RatSqlApi::load).as_ref().unwrap_or_else(|| {
        let help = if cfg!(target_os = "linux") { ": install it, for example with `sudo apt install libsqlite3-0`" } else { "" };
        rat_raise("sqlite3__OperationalError", format!("this computer has no SQLite library{}", help))
    })
}

const RAT_SQL_ROW: c_int = 100;
const RAT_SQL_DONE: c_int = 101;
/// Tells SQLite to copy a text or bytes.
const RAT_SQL_COPY: isize = -1;
/// So many finished statements are kept for the next time, as Python does.
const RAT_SQL_KEPT: usize = 128;

type RatSqlResult<T> = Result<T, RatPayload>;
type RatSqlValue = Option<RatUnion>;

fn rat_sql_error<T>(kind: &str, text: impl Into<String>) -> RatSqlResult<T> {
    Err(rat_payload(&format!("sqlite3__{}", kind), text.into()))
}

/// A connection. What refers to it in the program is a `bytes` with its number, and the numbers
/// of its cursors: the end of the last one frees it.
struct RatSqlConnection {
    db: *mut c_void,
    handle: std::sync::Weak<Vec<u8>>,
    /// None: each statement is a transaction.
    level: Option<String>,
    thread: Option<std::thread::ThreadId>,
    is_named: bool,
    cursors: std::collections::HashMap<u64, RatSqlCursor>,
    next: u64,
    kept: std::collections::HashMap<String, (RatSqlStatement, u64)>,
    uses: u64,
}

// SAFETY: a connection is used behind a lock, and SQLite's own state is not bound to a thread.
unsafe impl Send for RatSqlConnection {}

struct RatSqlCursor {
    handle: std::sync::Weak<Vec<u8>>,
    is_closed: bool,
    is_named: bool,
    arraysize: i64,
    rowcount: i64,
    lastrowid: Option<i64>,
    /// The names of the columns with a `\0` between them.
    names: RatBytes,
    columns: c_int,
    /// The statement that has a row now.
    running: Option<RatSqlStatement>,
}

struct RatSqlStatement {
    stmt: *mut c_void,
    sql: String,
    is_dml: bool,
}

type RatSqlShared = std::sync::Arc<std::sync::Mutex<RatSqlConnection>>;

fn rat_sql_connections() -> std::sync::MutexGuard<'static, std::collections::HashMap<u64, RatSqlShared>> {
    static ALL: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u64, RatSqlShared>>> = std::sync::OnceLock::new();
    rat_lock(ALL.get_or_init(Default::default))
}

/// Closes the connections that the program has let go of, as Python does.
fn rat_sql_sweep() {
    rat_sql_connections().retain(|_, c| {
        let Ok(mut c) = c.try_lock() else { return true };
        let used = c.handle.strong_count() > 0 || c.cursors.values().any(|c| c.handle.strong_count() > 0);
        if !used {
            c.close();
        }
        used
    });
}

/// Closes all connections when the program ends, so that no journal stays behind.
extern "C" fn rat_sql_at_exit() {
    let all: Vec<RatSqlShared> = rat_sql_connections().drain().map(|(_, c)| c).collect();
    all.iter().filter_map(|c| c.try_lock().ok()).for_each(|mut c| c.close());
}

fn rat_sql_number_at(handle: &RatBytes, at: usize) -> u64 {
    let part = handle.0.get(at..at + 8).and_then(|b| b.try_into().ok());
    part.map_or(0, u64::from_le_bytes)
}

/// Runs `run` with the connection of the handle, and raises its error once the lock is gone.
fn rat_sql_with<T>(handle: &RatBytes, run: impl FnOnce(&mut RatSqlConnection) -> RatSqlResult<T>) -> T {
    let found = rat_sql_connections().get(&rat_sql_number_at(handle, 0)).cloned();
    let result = match found {
        None => rat_sql_error("ProgrammingError", "Cannot operate on a closed database."),
        Some(c) => {
            let mut c = rat_lock(&c);
            c.check().and_then(|_| run(&mut c))
        }
    };
    rat_ok(result)
}

/// The same with the cursor, which is taken out of the connection meanwhile.
fn rat_sql_with_cursor<T>(
    handle: &RatBytes,
    run: impl FnOnce(&mut RatSqlConnection, &mut RatSqlCursor) -> RatSqlResult<T>,
) -> T {
    rat_sql_with(handle, |c| {
        let id = rat_sql_number_at(handle, 8);
        let mut cursor = match c.cursors.remove(&id) {
            Some(cursor) => cursor,
            None => return rat_sql_error("ProgrammingError", "Cannot operate on a closed database."),
        };
        let result = if cursor.is_closed {
            rat_sql_error("ProgrammingError", "Cannot operate on a closed cursor.")
        } else {
            run(c, &mut cursor)
        };
        c.cursors.insert(id, cursor);
        result
    })
}

fn rat_sql_text(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: SQLite gives a C string.
    unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
}

fn rat_sql_c_string(text: &str) -> RatSqlResult<CString> {
    CString::new(text).or_else(|_| rat_sql_error("ProgrammingError", "the query contains a null character"))
}

/// Does the statement change rows? Python looks at its first word, too.
fn rat_sql_is_dml(sql: &str) -> bool {
    let mut rest = sql;
    loop {
        rest = rest.trim_start_matches([' ', '\t', '\x0c', '\n', '\r']);
        if let Some(comment) = rest.strip_prefix("--") {
            rest = comment.split_once('\n').map_or("", |(_, r)| r);
        } else if let Some(comment) = rest.strip_prefix("/*") {
            rest = comment.split_once("*/").map_or("", |(_, r)| r);
        } else {
            break;
        }
    }
    ["insert", "update", "delete", "replace"].iter().any(|w| rest.get(..w.len()).is_some_and(|r| r.eq_ignore_ascii_case(w)))
}

impl RatSqlConnection {
    fn check(&self) -> RatSqlResult<()> {
        if self.db.is_null() {
            return rat_sql_error("ProgrammingError", "Cannot operate on a closed database.");
        }
        if self.thread.is_some_and(|t| t != std::thread::current().id()) {
            let text = "SQLite objects created in a thread can only be used in that same thread; `connect(..., check_same_thread=False)` allows more.";
            return rat_sql_error("ProgrammingError", text);
        }
        Ok(())
    }

    /// The exception for the last error.
    fn problem<T>(&self) -> RatSqlResult<T> {
        // SAFETY: `db` is open.
        let (code, text) = unsafe { ((rat_sql().extended_errcode)(self.db), rat_sql_text((rat_sql().errmsg)(self.db))) };
        rat_sql_error(rat_sql_kind(code), text)
    }

    /// The statement in `sql`, or None if there is only a comment.
    fn prepare(&mut self, sql: &str) -> RatSqlResult<Option<RatSqlStatement>> {
        if let Some((s, _)) = self.kept.remove(sql) {
            return Ok(Some(s));
        }
        let text = rat_sql_c_string(sql)?;
        let (stmt, rest) = self.prepare_part(&text, 0)?;
        if stmt.is_null() {
            return Ok(None);
        }
        let s = RatSqlStatement { stmt, sql: sql.to_string(), is_dml: rat_sql_is_dml(sql) };
        // Is there more than a comment behind it?
        let second = self.prepare_part(&text, rest);
        if !matches!(second, Ok((next, _)) if next.is_null()) {
            // SAFETY: both statements are not used again.
            unsafe {
                (rat_sql().finalize)(s.stmt);
                if let Ok((next, _)) = second {
                    (rat_sql().finalize)(next);
                }
            }
            return rat_sql_error("ProgrammingError", "You can only execute one statement at a time.");
        }
        Ok(Some(s))
    }

    /// The first statement from `start` on, and where the next one starts.
    fn prepare_part(&self, sql: &CStr, start: usize) -> RatSqlResult<(*mut c_void, usize)> {
        let (mut stmt, mut tail) = (std::ptr::null_mut(), std::ptr::null());
        let size = c_int::try_from(sql.to_bytes_with_nul().len() - start);
        let Ok(size) = size else { return rat_sql_error("DataError", "query string is too large") };
        // SAFETY: `start` is in `sql`, and `tail` will point into it, too.
        unsafe {
            let from = sql.as_ptr().add(start);
            if (rat_sql().prepare_v2)(self.db, from, size, &mut stmt, &mut tail) != 0 {
                return self.problem();
            }
            Ok((stmt, start + tail.offset_from(from) as usize))
        }
    }

    /// Keeps a statement that has ended for the next time.
    fn give_back(&mut self, s: RatSqlStatement) {
        // SAFETY: the statement is one of this connection.
        unsafe {
            (rat_sql().reset)(s.stmt);
            (rat_sql().clear_bindings)(s.stmt);
        }
        if self.kept.len() >= RAT_SQL_KEPT {
            let oldest = self.kept.iter().min_by_key(|(_, s)| s.1).map(|(sql, _)| sql.clone());
            if let Some((old, _)) = oldest.and_then(|sql| self.kept.remove(&sql)) {
                // SAFETY: nothing uses it any more.
                unsafe { (rat_sql().finalize)(old.stmt) };
            }
        }
        self.uses += 1;
        if let Some((same, _)) = self.kept.insert(s.sql.clone(), (s, self.uses)) {
            // SAFETY: as above.
            unsafe { (rat_sql().finalize)(same.stmt) };
        }
    }

    /// Ends the statements of cursors that the program has let go of: they would lock the file.
    fn sweep(&mut self) {
        if !self.cursors.values().any(|c| c.handle.strong_count() == 0) {
            return;
        }
        let gone: Vec<u64> = self.cursors.iter().filter(|(_, c)| c.handle.strong_count() == 0).map(|(id, _)| *id).collect();
        for id in gone {
            if let Some(s) = self.cursors.remove(&id).and_then(|c| c.running) {
                self.give_back(s);
            }
        }
    }

    fn is_in_transaction(&self) -> bool {
        // SAFETY: `db` is open.
        unsafe { (rat_sql().get_autocommit)(self.db) == 0 }
    }

    /// Runs a statement without results.
    fn simple(&self, sql: &str) -> RatSqlResult<()> {
        let (stmt, _) = self.prepare_part(&rat_sql_c_string(sql)?, 0)?;
        // SAFETY: `stmt` was made here.
        unsafe {
            let code = (rat_sql().step)(stmt);
            let result = if code == RAT_SQL_DONE || code == RAT_SQL_ROW { Ok(()) } else { self.problem() };
            (rat_sql().finalize)(stmt);
            result
        }
    }

    fn close(&mut self) {
        if self.db.is_null() {
            return;
        }
        let running = self.cursors.values_mut().filter_map(|c| c.running.take()).map(|s| s.stmt);
        let all: Vec<*mut c_void> = running.chain(self.kept.drain().map(|(_, s)| s.0.stmt)).collect();
        // SAFETY: these are all statements of the connection, and none is used again.
        unsafe {
            all.into_iter().for_each(|s| {
                (rat_sql().finalize)(s);
            });
            (rat_sql().close)(self.db);
        }
        self.db = std::ptr::null_mut();
    }

    fn bind(&self, s: &RatSqlStatement, names: &[String], values: &[RatSqlValue]) -> RatSqlResult<()> {
        // SAFETY: `s` is a statement of this connection that isn't running.
        let count = unsafe { (rat_sql().bind_parameter_count)(s.stmt) };
        if names.is_empty() && count as usize != values.len() {
            let text = format!(
                "Incorrect number of bindings supplied. The current statement uses {}, and there are {} supplied.",
                count,
                values.len()
            );
            return rat_sql_error("ProgrammingError", text);
        }
        for i in 1..=count {
            // SAFETY: as above.
            let name = rat_sql_text(unsafe { (rat_sql().bind_parameter_name)(s.stmt, i) });
            let value = if names.is_empty() {
                if !name.is_empty() && !name.starts_with('?') {
                    let text = format!(
                        "Binding {} ('{}') is a named parameter, but you supplied a sequence which requires nameless (qmark) placeholders.",
                        i, name
                    );
                    return rat_sql_error("ProgrammingError", text);
                }
                &values[i as usize - 1]
            } else {
                if name.is_empty() {
                    let text = format!("Binding {} has no name, but you supplied a dictionary (which has only names).", i);
                    return rat_sql_error("ProgrammingError", text);
                }
                match names.iter().rposition(|n| *n == name[1..]) {
                    Some(at) => &values[at],
                    None => {
                        let text = format!("You did not supply a value for binding parameter :{}.", &name[1..]);
                        return rat_sql_error("ProgrammingError", text);
                    }
                }
            };
            let size = |n: usize| c_int::try_from(n).or_else(|_| rat_sql_error("DataError", "string or blob too big"));
            // SAFETY: SQLite copies the texts and bytes, which are as long as it is told.
            let code = unsafe {
                match value {
                    None | Some(RatUnion::Empty) => (rat_sql().bind_null)(s.stmt, i),
                    Some(RatUnion::V_int(n)) => (rat_sql().bind_int64)(s.stmt, i, *n),
                    Some(RatUnion::V_float(x)) => (rat_sql().bind_double)(s.stmt, i, *x),
                    Some(RatUnion::V_str(t)) => (rat_sql().bind_text)(s.stmt, i, t.as_ptr().cast(), size(t.len())?, RAT_SQL_COPY),
                    Some(RatUnion::V_bytes(b)) => {
                        // An empty `Vec` may have no real address, which SQLite would take for NULL.
                        let start = if b.0.is_empty() { c"".as_ptr().cast() } else { b.0.as_ptr().cast() };
                        (rat_sql().bind_blob)(s.stmt, i, start, size(b.0.len())?, RAT_SQL_COPY)
                    }
                    #[allow(unreachable_patterns)]
                    _ => return rat_sql_error("ProgrammingError", format!("Error binding parameter {}: type is not supported", i)),
                }
            };
            if code != 0 {
                return self.problem();
            }
        }
        Ok(())
    }

    /// Goes on to the next row, or to the end.
    fn step(&mut self, cursor: &mut RatSqlCursor, s: RatSqlStatement) -> RatSqlResult<()> {
        // SAFETY: `s` is a statement of this connection.
        let code = unsafe { (rat_sql().step)(s.stmt) };
        if code == RAT_SQL_ROW {
            cursor.running = Some(s);
            return Ok(());
        }
        let result = if code == RAT_SQL_DONE { Ok(()) } else { self.problem() };
        if s.is_dml && result.is_ok() {
            // SAFETY: `db` is open.
            cursor.rowcount += i64::from(unsafe { (rat_sql().changes)(self.db) });
        }
        self.give_back(s);
        result
    }

    /// Ends what the cursor did before, and gives the statement in `sql`, with a transaction if it needs one.
    fn start(&mut self, cursor: &mut RatSqlCursor, sql: &str) -> RatSqlResult<Option<RatSqlStatement>> {
        self.sweep();
        if let Some(s) = cursor.running.take() {
            self.give_back(s);
        }
        cursor.columns = 0;
        cursor.rowcount = -1;
        let s = self.prepare(sql)?;
        if s.as_ref().is_some_and(|s| s.is_dml) {
            cursor.rowcount = 0;
        }
        Ok(s)
    }

    fn rows<T>(
        &mut self,
        cursor: &mut RatSqlCursor,
        count: i64,
        read: impl Fn(&RatSqlRow) -> RatSqlResult<T>,
    ) -> RatSqlResult<Vec<T>> {
        let mut out = Vec::new();
        while count < 0 || (out.len() as i64) < count {
            let Some(s) = cursor.running.take() else { break };
            let row = read(&RatSqlRow { stmt: s.stmt, names: &cursor.names, columns: cursor.columns });
            self.step(cursor, s)?;
            out.push(row?);
        }
        Ok(out)
    }

    fn begin(&self, s: &RatSqlStatement) -> RatSqlResult<()> {
        match &self.level {
            Some(level) if s.is_dml && !self.is_in_transaction() => self.simple(&format!("BEGIN {}", level)),
            _ => Ok(()),
        }
    }
}

fn rat_sql_kind(code: c_int) -> &'static str {
    match code & 0xff {
        2 | 12 => "InternalError",
        1 | 3..=6 | 8..=10 | 13..=17 => "OperationalError",
        18 => "DataError",
        19 | 20 => "IntegrityError",
        21 | 25 => "InterfaceError",
        _ => "DatabaseError",
    }
}

fn rat_sql_check_level(level: Option<String>) -> Option<String> {
    let level = level?;
    let upper = level.to_uppercase();
    if !["", "DEFERRED", "IMMEDIATE", "EXCLUSIVE"].contains(&&*upper) {
        rat_raise("ValueError", "isolation_level string must be '', 'DEFERRED', 'IMMEDIATE', or 'EXCLUSIVE'".to_string());
    }
    Some(upper)
}

fn rat_sql_connect(path: String, timeout: f64, level: Option<String>, one_thread: bool, uri: bool) -> RatBytes {
    static AT_EXIT: std::sync::Once = std::sync::Once::new();
    extern "C" {
        fn atexit(run: extern "C" fn()) -> c_int;
    }
    let level = rat_sql_check_level(level);
    let api = rat_sql();
    rat_sql_sweep();
    let Ok(name) = CString::new(path) else { rat_raise("ValueError", "embedded null character".to_string()) };
    let mut db = std::ptr::null_mut();
    // Read and write, create, and a lock of its own; 0x40 allows `file:` names.
    let flags = 0x2 | 0x4 | 0x10000 | if uri { 0x40 } else { 0 };
    // SAFETY: `name` is a C string and `db` a place for the connection.
    unsafe {
        let code = (api.open_v2)(name.as_ptr(), &mut db, flags, std::ptr::null());
        if code != 0 {
            let text = if db.is_null() { "out of memory".to_string() } else { rat_sql_text((api.errmsg)(db)) };
            (api.close)(db);
            rat_raise(&format!("sqlite3__{}", rat_sql_kind(code)), text);
        }
        (api.busy_timeout)(db, (timeout * 1000.0) as c_int);
        AT_EXIT.call_once(|| {
            atexit(rat_sql_at_exit);
        });
    }
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let handle = rat_bytes(id.to_le_bytes().to_vec());
    let connection = RatSqlConnection {
        db,
        handle: std::sync::Arc::downgrade(&handle.0),
        level,
        thread: one_thread.then(|| std::thread::current().id()),
        is_named: false,
        cursors: std::collections::HashMap::new(),
        next: 0,
        kept: std::collections::HashMap::new(),
        uses: 0,
    };
    rat_sql_connections().insert(id, std::sync::Arc::new(std::sync::Mutex::new(connection)));
    handle
}

fn rat_sql_cursor(connection: RatBytes) -> RatBytes {
    rat_sql_with(&connection, |c| {
        c.sweep();
        c.next += 1;
        let handle = rat_bytes([&connection.0[..8], &c.next.to_le_bytes()].concat());
        let cursor = RatSqlCursor {
            handle: std::sync::Arc::downgrade(&handle.0),
            is_closed: false,
            is_named: c.is_named,
            arraysize: 1,
            rowcount: -1,
            lastrowid: None,
            names: RatBytes::default(),
            columns: 0,
            running: None,
        };
        c.cursors.insert(c.next, cursor);
        Ok(handle)
    })
}

fn rat_sql_run(handle: RatBytes, sql: String, names: Vec<String>, values: Vec<RatSqlValue>) {
    rat_sql_with_cursor(&handle, |c, cursor| {
        let Some(s) = c.start(cursor, &sql)? else { return Ok(()) };
        if let Err(e) = c.bind(&s, &names, &values).and_then(|_| c.begin(&s)) {
            c.give_back(s);
            return Err(e);
        }
        let stmt = s.stmt;
        c.step(cursor, s)?;
        // SAFETY: the statement is running or kept.
        unsafe {
            cursor.columns = (rat_sql().column_count)(stmt);
            if cursor.columns > 0 {
                let name = |i| rat_sql_text((rat_sql().column_name)(stmt, i));
                cursor.names = rat_bytes((0..cursor.columns).map(name).collect::<Vec<_>>().join("\0").into_bytes());
            }
            cursor.lastrowid = Some((rat_sql().last_insert_rowid)(c.db));
        }
        Ok(())
    })
}

fn rat_sql_run_many(handle: RatBytes, sql: String, rows: Vec<(Vec<String>, Vec<RatSqlValue>)>) {
    rat_sql_with_cursor(&handle, |c, cursor| {
        let Some(s) = c.start(cursor, &sql)? else { return Ok(()) };
        if !s.is_dml {
            c.give_back(s);
            return rat_sql_error("ProgrammingError", "executemany() can only execute DML statements.");
        }
        for (names, values) in &rows {
            if let Err(e) = c.bind(&s, names, values).and_then(|_| c.begin(&s)) {
                c.give_back(s);
                return Err(e);
            }
            // SAFETY: `s` is a statement of this connection.
            let code = loop {
                let code = unsafe { (rat_sql().step)(s.stmt) };
                if code != RAT_SQL_ROW {
                    break code;
                }
            };
            if code != RAT_SQL_DONE {
                let result = c.problem();
                c.give_back(s);
                return result;
            }
            // SAFETY: as above.
            unsafe {
                cursor.rowcount += i64::from((rat_sql().changes)(c.db));
                (rat_sql().reset)(s.stmt);
            }
        }
        c.give_back(s);
        Ok(())
    })
}

fn rat_sql_script(handle: RatBytes, sql: String) {
    rat_sql_with_cursor(&handle, |c, _| {
        c.sweep();
        let sql = rat_sql_c_string(&sql)?;
        if c.is_in_transaction() {
            c.simple("COMMIT")?;
        }
        let mut at = 0;
        while at < sql.to_bytes().len() {
            let (stmt, next) = c.prepare_part(&sql, at)?;
            at = next;
            if stmt.is_null() {
                continue;
            }
            // SAFETY: `stmt` was made here.
            unsafe {
                let code = loop {
                    let code = (rat_sql().step)(stmt);
                    if code != RAT_SQL_ROW {
                        break code;
                    }
                };
                let result = if code == RAT_SQL_DONE { Ok(()) } else { c.problem() };
                (rat_sql().finalize)(stmt);
                result?;
            }
        }
        Ok(())
    })
}

/// The row that a statement has now.
struct RatSqlRow<'a> {
    stmt: *mut c_void,
    names: &'a RatBytes,
    columns: c_int,
}

impl RatSqlRow<'_> {
    fn kind(&self, i: c_int) -> c_int {
        // SAFETY: the statement has a row, and `i` is one of its columns.
        unsafe { (rat_sql().column_type)(self.stmt, i) }
    }

    fn name(&self, i: c_int) -> String {
        let names = String::from_utf8_lossy(&self.names.0).into_owned();
        names.split('\0').nth(i as usize).unwrap_or_default().to_string()
    }

    fn data(&self, i: c_int) -> &[u8] {
        // SAFETY: as above; the data stays until the next step, and the size is asked for last.
        unsafe {
            let start = (rat_sql().column_blob)(self.stmt, i);
            let size = (rat_sql().column_bytes)(self.stmt, i);
            if start.is_null() { &[] } else { std::slice::from_raw_parts(start, size as usize) }
        }
    }

    fn text(&self, i: c_int) -> RatSqlResult<String> {
        String::from_utf8(self.data(i).to_vec()).or_else(|e| {
            let shown = String::from_utf8_lossy(e.as_bytes()).into_owned();
            rat_sql_error("OperationalError", format!("Could not decode to UTF-8 column '{}' with text '{}'", self.name(i), shown))
        })
    }

    fn any(&self, i: c_int) -> RatSqlResult<RatSqlValue> {
        // SAFETY: as above.
        Ok(match self.kind(i) {
            1 => Some(RatUnion::V_int(unsafe { (rat_sql().column_int64)(self.stmt, i) })),
            2 => Some(RatUnion::V_float(unsafe { (rat_sql().column_double)(self.stmt, i) })),
            3 => Some(RatUnion::V_str(self.text(i)?)),
            4 => Some(RatUnion::V_bytes(std::boxed::Box::new(rat_bytes(self.data(i).to_vec())))),
            _ => None,
        })
    }

    #[cold]
    fn wrong<T>(&self, i: c_int, wanted: &str) -> RatSqlResult<T> {
        let got = rat_sql_shown(&self.any(i)?);
        Err(rat_payload("TypeError", format!("the column `{}` has {} where `{}` is declared", self.name(i), got, wanted)))
    }

    fn count(&self, wanted: c_int) -> RatSqlResult<()> {
        if self.columns == wanted {
            return Ok(());
        }
        Err(rat_payload("TypeError", format!("the rows have {} columns, but {} are declared", self.columns, wanted)))
    }

    fn int(&self, i: c_int) -> RatSqlResult<i64> {
        if self.kind(i) == 1 { Ok(unsafe { (rat_sql().column_int64)(self.stmt, i) }) } else { self.wrong(i, "int") }
    }

    fn float(&self, i: c_int) -> RatSqlResult<f64> {
        if matches!(self.kind(i), 1 | 2) { Ok(unsafe { (rat_sql().column_double)(self.stmt, i) }) } else { self.wrong(i, "float") }
    }

    fn str(&self, i: c_int) -> RatSqlResult<String> {
        if self.kind(i) == 3 { self.text(i) } else { self.wrong(i, "str") }
    }

    fn bytes(&self, i: c_int) -> RatSqlResult<RatBytes> {
        if self.kind(i) == 4 { Ok(rat_bytes(self.data(i).to_vec())) } else { self.wrong(i, "bytes") }
    }

    fn option<T>(&self, i: c_int, read: impl FnOnce() -> RatSqlResult<T>) -> RatSqlResult<Option<T>> {
        if self.kind(i) == 5 { Ok(None) } else { read().map(Some) }
    }

    fn union(&self, i: c_int, wanted: &str) -> RatSqlResult<RatUnion> {
        match self.any(i)? {
            Some(v) if wanted.split(" | ").any(|w| w == rat_sql_type(&v)) => Ok(v),
            Some(RatUnion::V_int(n)) if wanted.split(" | ").any(|w| w == "float") => Ok(RatUnion::V_float(n as f64)),
            _ => self.wrong(i, wanted),
        }
    }
}

fn rat_sql_type(v: &RatUnion) -> &'static str {
    match v {
        RatUnion::V_int(_) => "int",
        RatUnion::V_float(_) => "float",
        RatUnion::V_str(_) => "str",
        _ => "bytes",
    }
}

fn rat_sql_shown(v: &RatSqlValue) -> String {
    match v {
        None => "None".to_string(),
        Some(RatUnion::V_int(n)) => n.to_string(),
        Some(RatUnion::V_float(x)) => x.rat_repr(),
        Some(RatUnion::V_str(s)) => rat_repr_str(s),
        _ => "bytes".to_string(),
    }
}

/// The next rows, all of them if `count` is negative, each made by `read`.
fn rat_sql_rows<T>(handle: &RatBytes, count: i64, read: impl Fn(&RatSqlRow) -> RatSqlResult<T>) -> Vec<T> {
    rat_sql_with_cursor(handle, |c, cursor| c.rows(cursor, count, read))
}

fn rat_sql_one<T>(handle: &RatBytes, read: impl Fn(&RatSqlRow) -> RatSqlResult<T>) -> Option<T> {
    rat_sql_rows(handle, 1, read).pop()
}

/// The rows, the names of their columns, and whether the program can use these.
fn rat_sql_fetch(handle: RatBytes, count: i64) -> (Vec<Vec<RatSqlValue>>, RatBytes, i64) {
    rat_sql_with_cursor(&handle, |c, cursor| {
        let rows = c.rows(cursor, count, |row| (0..row.columns).map(|i| row.any(i)).collect())?;
        Ok((rows, cursor.names.clone(), i64::from(cursor.is_named)))
    })
}

fn rat_sql_names(handle: RatBytes) -> RatBytes {
    rat_sql_with_cursor(&handle, |_, cursor| Ok(cursor.names.clone()))
}

fn rat_sql_find(names: RatBytes, name: String) -> i64 {
    let same = |n: &[u8]| n.eq_ignore_ascii_case(name.as_bytes());
    names.0.split(|b| *b == 0).position(same).map_or(-1, |i| i as i64)
}

fn rat_sql_number(handle: RatBytes, what: String) -> i64 {
    if handle.0.len() == 8 {
        return rat_sql_with(&handle, |c| {
            Ok(match &*what {
                "in_transaction" => i64::from(c.is_in_transaction()),
                "row_factory" => i64::from(c.is_named),
                // SAFETY: `db` is open.
                _ => i64::from(unsafe { (rat_sql().total_changes)(c.db) }),
            })
        });
    }
    rat_sql_with_cursor(&handle, |_, c| match &*what {
        "columns" => Ok(i64::from(c.columns)),
        "row_factory" => Ok(i64::from(c.is_named)),
        "rowcount" => Ok(c.rowcount),
        "arraysize" => Ok(c.arraysize),
        _ => c.lastrowid.map_or_else(|| rat_sql_error("ProgrammingError", "`lastrowid` needs an `execute` first"), Ok),
    })
}

fn rat_sql_set_number(handle: RatBytes, what: String, value: i64) {
    if handle.0.len() == 8 {
        return rat_sql_with(&handle, |c| {
            c.is_named = value == 1;
            Ok(())
        });
    }
    rat_sql_with_cursor(&handle, |_, c| {
        match &*what {
            "row_factory" => c.is_named = value == 1,
            _ => c.arraysize = value,
        }
        Ok(())
    })
}

fn rat_sql_end(handle: RatBytes, how: String) {
    rat_sql_with(&handle, |c| {
        c.sweep();
        if c.is_in_transaction() { c.simple(&how) } else { Ok(()) }
    })
}

fn rat_sql_close_cursor(handle: RatBytes) {
    rat_sql_with(&handle, |c| {
        let running = c.cursors.get_mut(&rat_sql_number_at(&handle, 8)).and_then(|cursor| {
            cursor.is_closed = true;
            cursor.running.take()
        });
        if let Some(s) = running {
            c.give_back(s);
        }
        Ok(())
    })
}

fn rat_sql_close(handle: RatBytes) {
    let found = rat_sql_connections().get(&rat_sql_number_at(&handle, 0)).cloned();
    if let Some(c) = found {
        let mut c = rat_lock(&c);
        if !c.db.is_null() {
            let result = c.check();
            if result.is_ok() {
                c.close();
            }
            drop(c);
            rat_ok(result);
        }
    }
}

fn rat_sql_level(handle: RatBytes) -> Option<String> {
    rat_sql_with(&handle, |c| Ok(c.level.clone()))
}

fn rat_sql_set_level(handle: RatBytes, level: Option<String>) {
    let level = rat_sql_check_level(level);
    rat_sql_with(&handle, |c| {
        if level.is_none() && c.is_in_transaction() {
            c.simple("COMMIT")?;
        }
        c.level = level;
        Ok(())
    })
}

fn rat_sql_backup(source: RatBytes, target: RatBytes) {
    if rat_sql_number_at(&source, 0) == rat_sql_number_at(&target, 0) {
        rat_raise("ValueError", "target cannot be the same connection instance".to_string());
    }
    let to = rat_sql_connections().get(&rat_sql_number_at(&target, 0)).cloned();
    rat_sql_with(&source, |c| {
        let Some(to) = to else { return rat_sql_error("ProgrammingError", "Cannot operate on a closed database.") };
        // Two threads that copy in both directions would wait for each other.
        let Ok(to) = to.try_lock() else { return rat_sql_error("OperationalError", "target is in use") };
        to.check()?;
        // SAFETY: both connections are open and locked.
        unsafe {
            let api = rat_sql();
            let backup = (api.backup_init)(to.db, c"main".as_ptr(), c.db, c"main".as_ptr());
            if backup.is_null() {
                return to.problem();
            }
            (api.backup_step)(backup, -1);
            if (api.backup_finish)(backup) != 0 { to.problem() } else { Ok(()) }
        }
    })
}

fn rat_sql_version() -> String {
    // SAFETY: SQLite gives a C string.
    rat_sql_text(unsafe { (rat_sql().libversion)() })
}

fn rat_sql_complete(statement: String) -> bool {
    let Ok(text) = CString::new(statement) else { return false };
    // SAFETY: `text` is a C string.
    unsafe { (rat_sql().complete)(text.as_ptr()) != 0 }
}

/// Makes a value of a declared type of one whose type the program doesn't know.
fn rat_sql_as<T>(v: RatSqlValue, wanted: &str, read: impl FnOnce(RatUnion) -> Result<T, RatUnion>) -> T {
    let v = match v {
        Some(v) => match read(v) {
            Ok(t) => return t,
            Err(v) => Some(v),
        },
        None => None,
    };
    rat_raise("TypeError", format!("the database has {} where `{}` is declared", rat_sql_shown(&v), wanted))
}

fn rat_sql_as_int(v: RatUnion) -> Result<i64, RatUnion> {
    if let RatUnion::V_int(n) = v { Ok(n) } else { Err(v) }
}

fn rat_sql_as_float(v: RatUnion) -> Result<f64, RatUnion> {
    match v {
        RatUnion::V_float(x) => Ok(x),
        RatUnion::V_int(n) => Ok(n as f64),
        v => Err(v),
    }
}

fn rat_sql_as_str(v: RatUnion) -> Result<String, RatUnion> {
    if let RatUnion::V_str(s) = v { Ok(s) } else { Err(v) }
}

fn rat_sql_as_bytes(v: RatUnion) -> Result<RatBytes, RatUnion> {
    if let RatUnion::V_bytes(b) = v { Ok(*b) } else { Err(v) }
}

fn rat_sql_as_union(v: RatUnion, wanted: &str) -> Result<RatUnion, RatUnion> {
    let has = |w: &str| wanted.split(" | ").any(|t| t == w);
    match v {
        v if has(rat_sql_type(&v)) => Ok(v),
        RatUnion::V_int(n) if has("float") => Ok(RatUnion::V_float(n as f64)),
        v => Err(v),
    }
}
