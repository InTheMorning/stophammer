use rusqlite::{Connection, ffi};
use stophammer::db::disable_sqlite_memory_counter;

#[test]
fn sqlite_memory_counter_is_zero_after_a_query() -> rusqlite::Result<()> {
    // SAFETY: This is the only test in this process. SQLite has not started.
    unsafe { disable_sqlite_memory_counter()? };
    let conn = Connection::open_in_memory()?;
    let value: i64 = conn.query_row("SELECT 42", [], |row| row.get(0))?;
    assert_eq!(value, 42);
    // SAFETY: sqlite3_memory_used takes no arguments and reads the counter.
    assert_eq!(unsafe { ffi::sqlite3_memory_used() }, 0);

    // SAFETY: No other thread calls SQLite. SQLite rejects the change after startup.
    let error = unsafe { disable_sqlite_memory_counter() }.unwrap_err();
    assert_eq!(
        error.sqlite_error().map(|error| error.extended_code),
        Some(ffi::SQLITE_MISUSE)
    );
    Ok(())
}
