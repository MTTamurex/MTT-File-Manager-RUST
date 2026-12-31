use super::{open_prefs_readonly, state_db_path};
use crate::app::explorer_preferences::ExplorerPreferences;
use rusqlite::Connection;
use std::time::Duration;

/// Read the current settings together on each delete, including changes made
/// while the viewer was open. An unreadable DB is distinct from a first launch.
pub(crate) fn saved_delete_preferences() -> Option<ExplorerPreferences> {
    let Some(conn) = open_prefs_readonly() else {
        return (!state_db_path()?.try_exists().ok()?).then(ExplorerPreferences::default);
    };
    conn.busy_timeout(Duration::ZERO).ok()?;
    delete_preferences(&conn).ok()
}

fn delete_preferences(conn: &Connection) -> rusqlite::Result<ExplorerPreferences> {
    let mut statement = conn.prepare(
        "SELECT key, value FROM user_preferences WHERE key IN (
            'native_copy_engine', 'confirm_recycle_delete', 'direct_recycle',
            'auto_dismiss_successful_deletions'
        )",
    )?;
    let values = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ExplorerPreferences::load(&values))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::copy_engine::CopyRuntime;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn viewer_reads_current_delete_settings_with_manager_defaults() {
        let conn = Connection::open_in_memory().unwrap();
        assert!(delete_preferences(&conn).is_err());
        conn.execute_batch("CREATE TABLE user_preferences (key TEXT PRIMARY KEY, value TEXT)")
            .unwrap();
        assert_eq!(
            delete_preferences(&conn).unwrap(),
            ExplorerPreferences::default()
        );
        conn.execute_batch(
            "INSERT INTO user_preferences VALUES
                ('native_copy_engine', 'true'), ('confirm_recycle_delete', 'false'),
                ('direct_recycle', 'true'), ('auto_dismiss_successful_deletions', 'true')",
        )
        .unwrap();
        let runtime = CopyRuntime::default();
        let prefs = delete_preferences(&conn).unwrap();
        prefs.configure_copy_runtime(&runtime);
        assert!(runtime.enabled.load(Relaxed));
        assert!(runtime.skip_recycle_confirmation.load(Relaxed));
        assert!(runtime.direct_recycle.load(Relaxed));
        assert!(prefs.auto_dismiss_successful_deletions);

        conn.execute_batch("UPDATE user_preferences SET value = 'invalid'")
            .unwrap();
        delete_preferences(&conn)
            .unwrap()
            .configure_copy_runtime(&runtime);
        assert!(!runtime.enabled.load(Relaxed));
        assert!(!runtime.skip_recycle_confirmation.load(Relaxed));
        assert!(!runtime.direct_recycle.load(Relaxed));
    }
}
