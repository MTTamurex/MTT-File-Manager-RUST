//! Keep the persisted spelling intact. Only the directory metadata needs a
//! secondary index: file rows can still be reached by their literal dir_path.
use rusqlite::{Connection, Transaction};
use std::sync::LazyLock;

// Match `key` below. The watcher can report a DOS or UNC path without the
// namespace prefix used by the scan. Only a drive letter folds case. The final separator
// makes every subtree a contiguous range of binary keys, including its root.
// Encode each separator as '\/' so the boundaries of adjacent components
// do not overlap. Removing '/.\' and '/\' then skips every "." and empty
// component, even in runs. The extra leading '\' preserves the UNC prefix.
const KEY: &str = r"(
    CASE WHEN substr(dir_path, 1, 4) IN ('\\?\', '\\.\') AND substr(dir_path, 6, 1) = ':' THEN ''
         WHEN replace(substr(dir_path, 1, 2), '/', '\') = '\\' THEN '\' ELSE '' END ||
    replace(replace(replace(
        replace(replace(
            CASE WHEN upper(substr(dir_path, 1, 8)) = '\\?\UNC\' THEN substr(dir_path, 8)
                 WHEN substr(dir_path, 1, 4) IN ('\\?\', '\\.\', '\??\') AND substr(dir_path, 6, 1) = ':'
                 THEN upper(substr(dir_path, 5, 1)) || substr(dir_path, 6)
                 WHEN substr(dir_path, 2, 1) = ':'
                 THEN upper(substr(dir_path, 1, 1)) || substr(dir_path, 2)
                 ELSE dir_path END || '\', '/', '\'), '\', '\/'),
        '/.\', ''), '/\', ''), '/', ''))";

pub(super) fn key(path: &str) -> String {
    let verbatim_unc = path
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\UNC\"));
    let path = if verbatim_unc {
        &path[7..]
    } else if matches!(path.get(..4), Some(r"\\?\" | r"\\.\" | r"\??\"))
        && path.as_bytes().get(5) == Some(&b':')
    {
        &path[4..]
    } else {
        path
    };
    let mut parts = path.split(['/', '\\']);
    let mut key = String::with_capacity(path.len() + 1);
    key.push_str(parts.next().unwrap_or_default());
    if key.as_bytes().get(1) == Some(&b':') {
        key[..1].make_ascii_uppercase();
    }
    if verbatim_unc || (key.is_empty() && matches!(path.as_bytes().get(1), Some(b'/' | b'\\'))) {
        key.push('\\');
    }
    key.push('\\');
    for part in parts {
        if !matches!(part, "" | ".") {
            key.push_str(part);
            key.push('\\');
        }
    }
    key
}

pub(super) fn ancestors(key: &str) -> impl Iterator<Item = &str> {
    key.rmatch_indices('\\').map(|(i, _)| &key[..=i])
}

pub(super) fn create_index(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        &format!("CREATE INDEX IF NOT EXISTS idx_directory_key_v2 ON directory_index({KEY})"),
        [],
    )?;
    Ok(())
}

pub(super) fn resolve(conn: &Connection, key: &str) -> Option<String> {
    // Several old spellings may disagree. Only a fresh scan can replace them.
    static SELECT: LazyLock<String> = LazyLock::new(|| {
        format!("SELECT min(dir_path) FROM directory_index WHERE {KEY} = ?1 HAVING count(*) = 1")
    });
    conn.prepare_cached(&SELECT)
        .ok()?
        .query_row([key], |row| row.get(0))
        .ok()
}

fn deletes(predicate: &str) -> [String; 2] {
    [
        format!(
            "DELETE FROM file_index WHERE dir_path IN
                 (SELECT dir_path FROM directory_index WHERE {predicate})"
        ),
        format!("DELETE FROM directory_index WHERE {predicate}"),
    ]
}

static EXACT: LazyLock<[String; 2]> = LazyLock::new(|| deletes(&format!("{KEY} = ?1")));
static RANGE: LazyLock<String> = LazyLock::new(|| format!("{KEY} >= ?1 AND {KEY} < ?2"));
static SUBTREE: LazyLock<[String; 2]> = LazyLock::new(|| deletes(&RANGE));

fn upper_bound(key: &str) -> String {
    // ']' immediately follows '\' in SQLite's BINARY ordering. Unlike
    // LIKE, this range treats %, _ and case-sensitive names literally.
    format!("{}]", key.strip_suffix('\\').unwrap())
}

pub(super) fn has_subtree(conn: &Connection, key: &str) -> rusqlite::Result<bool> {
    static SELECT: LazyLock<String> =
        LazyLock::new(|| format!("SELECT 1 FROM directory_index WHERE {} LIMIT 1", *RANGE));
    conn.prepare_cached(&SELECT)?
        .exists([key, &upper_bound(key)])
}

pub(super) fn delete(tx: &Transaction<'_>, key: &str, recursive: bool) -> rusqlite::Result<()> {
    if recursive {
        let upper = upper_bound(key);
        for sql in SUBTREE.iter() {
            tx.prepare_cached(sql)?.execute([key, &upper])?;
        }
    } else {
        for sql in EXACT.iter() {
            tx.prepare_cached(sql)?.execute([key])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::directory_index::DirectoryIndex;
    use std::path::Path;

    #[test]
    fn exact_deletes_seek_both_indexes() {
        let index = DirectoryIndex::open(Path::new(":memory:")).unwrap();
        let conn = index.conn.lock();
        for (i, sql) in EXACT.iter().enumerate() {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let plan = stmt
                .query_map([key("C:/Data/")], |row| row.get::<_, String>(3))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert!(
                plan.iter().all(|step| !step.starts_with("SCAN ")),
                "{plan:?}"
            );
            assert!(
                plan.iter()
                    .any(|step| step.starts_with("SEARCH directory_index ")
                        && step.contains("idx_directory_key")),
                "{plan:?}"
            );
            if i == 0 {
                assert!(
                    plan.iter()
                        .any(|step| step.starts_with("SEARCH file_index ")),
                    "{plan:?}"
                );
            }
        }
    }
}
