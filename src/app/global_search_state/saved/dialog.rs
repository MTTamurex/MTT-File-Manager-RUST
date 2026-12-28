use super::SavedSearch;
use crate::infrastructure::app_state_db::AppStateDb;
use eframe::egui;
use std::sync::{mpsc, Arc};

pub(crate) enum Action {
    Load,
    Save(String, SavedSearch),
    Remove(i64),
}

pub(crate) struct Entry {
    pub id: i64,
    pub name: String,
    pub search: Option<SavedSearch>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Loaded,
    Saved,
    Duplicate,
    Invalid,
    Failed,
}

type Reply = (Status, Vec<Entry>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SavedPopup {
    Menu,
    Save,
}

/// The catalog and pending writes outlive either popup. Closing a popup must
/// never discard a worker's reply or allow a second load to race a write.
#[derive(Default)]
pub(crate) struct SavedSearches {
    pub entries: Vec<Entry>,
    pub popup: Option<SavedPopup>,
    pub name: String,
    /// The search controls stay locked while the name is being edited.
    pub form_chips: Vec<String>,
    pub confirm_remove: Option<i64>,
    pub cursor: usize,
    pub status: Option<Status>,
    pub focus: bool,
    pub composing: bool,
    pending: Option<mpsc::Receiver<Option<Reply>>>,
}

impl SavedSearches {
    pub fn dismiss(&mut self) {
        self.popup = None;
        self.form_chips.clear();
        self.confirm_remove = None;
        self.composing = false;
        self.focus = false;
        if !self.busy() {
            self.name.clear();
        }
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn submit(&mut self, action: Action, db: &Arc<AppStateDb>, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        let db = db.clone();
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.status = None;
        self.confirm_remove = None;
        self.pending = Some(rx);
        if crate::spawn_named("saved-searches", move || {
            let _ = tx.send(execute(action, &db));
            ctx.request_repaint();
        })
        .is_err()
        {
            self.pending = None;
            self.status = Some(Status::Failed);
        }
    }

    pub fn receive(&mut self) -> Option<Status> {
        let status = match self.pending.as_ref()?.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Ok(Some((status, entries))) => {
                self.entries = entries;
                status
            }
            _ => Status::Failed,
        };
        self.pending = None;
        self.status = Some(status);
        self.focus = self.popup.is_some();
        Some(status)
    }
}

fn execute(action: Action, db: &AppStateDb) -> Option<Reply> {
    let status = match action {
        Action::Load => Status::Loaded,
        Action::Save(name, search) => {
            if name.trim().is_empty() {
                return None;
            }
            match search.encode() {
                None => Status::Invalid,
                Some(json) if db.insert_saved_search(&name, &json).ok()? => Status::Saved,
                Some(_) => Status::Duplicate,
            }
        }
        Action::Remove(id) => {
            db.remove_saved_search(id).ok()?;
            Status::Loaded
        }
    };
    let entries = db
        .saved_searches()
        .ok()?
        .into_iter()
        .map(|entry| Entry {
            id: entry.id,
            name: entry.name,
            search: SavedSearch::decode(&entry.definition),
        })
        .collect();
    Some((status, entries))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::global_search_state::GlobalSearchState;

    #[test]
    fn invalid_mtt_pattern_is_rejected_before_the_search_worker_answers() {
        let db = AppStateDb::new_in_memory().unwrap();
        let (sender, _) = mpsc::channel();
        let (_, receiver) = mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.query = "[".into();
        search.search_mode = mtt_search_protocol::search_pattern::SearchMode::Regex;
        assert!(search.regex_error.is_none());
        let action = Action::Save("Files".into(), SavedSearch::capture(&search));
        let (status, entries) = execute(action, &db).unwrap();
        assert!(matches!(status, Status::Invalid));
        assert!(entries.is_empty());
    }

    #[test]
    fn dismissing_a_pending_write_keeps_its_reply_and_name_for_feedback() {
        for status in [Status::Duplicate, Status::Saved] {
            let (tx, rx) = mpsc::channel();
            let mut dialog = SavedSearches {
                popup: Some(SavedPopup::Save),
                name: "Files".into(),
                pending: Some(rx),
                ..Default::default()
            };
            dialog.dismiss();
            assert!(dialog.receive().is_none());
            assert!(dialog.busy());
            assert_eq!(dialog.name, "Files");
            tx.send(Some((
                status,
                vec![Entry {
                    id: 1,
                    name: "Files".into(),
                    search: None,
                }],
            )))
            .unwrap();
            assert!(dialog.receive() == Some(status));
            assert!(dialog.receive().is_none());
            assert!(!dialog.busy());
            assert_eq!(dialog.entries.len(), 1);
            assert!(dialog.popup.is_none());
            assert!(!dialog.focus);
        }
    }

    #[test]
    fn old_definitions_and_new_searches_with_the_same_query_remain_independent() {
        use crate::workers::global_search_worker::SearchEngine;
        let db = AppStateDb::new_in_memory().unwrap();
        // A record from the previous UI, independent of today's serializer.
        let original = r#"{
            "query":"file","engine":"Mtt","regex":false,
            "filters":{"category":"Documents","drive_filter":"D","min_size_mb":1,
                "max_size_mb":null,"created_after":null,"created_before":null,"tag_filter":"All"},
            "sort_mode":"Name","sort_descending":false
        }"#;
        assert!(db.insert_saved_search("Documents", original).unwrap());
        let (_, rows) = execute(Action::Load, &db).unwrap();
        let previous = rows[0].search.as_ref().unwrap();
        assert_eq!(previous.filters.drive_filter.letters(), ['D']);
        let mut next = previous.clone();
        next.engine = SearchEngine::Everything;
        next.filters.drive_filter.set('C', true);
        let (status, rows) = execute(Action::Save("Other".into(), next.clone()), &db).unwrap();
        assert!(status == Status::Saved);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].search.as_ref(), Some(previous));
        assert_eq!(rows[1].search.as_ref(), Some(&next));
        let (_, rows) = execute(Action::Remove(rows[1].id), &db).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(db.saved_searches().unwrap()[0].definition, original);
    }

    #[test]
    fn saved_queries_survive_reopening_the_database_and_isolate_invalid_rows() {
        let dir = tempfile::tempdir().unwrap();
        let db = AppStateDb::new(dir.path().to_owned()).unwrap();
        assert!(db.is_on_primary_path());
        let (sender, _) = mpsc::channel();
        let (_, receiver) = mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.query = "file".into();
        search.drive_filter = 'D'.into();
        let saved = SavedSearch::capture(&search);
        let save = |name: &str| Action::Save(name.into(), saved.clone());
        assert!(execute(save("  "), &db).is_none());
        assert!(matches!(
            execute(save("Files"), &db),
            Some((Status::Saved, _))
        ));
        assert!(matches!(
            execute(save("files"), &db),
            Some((Status::Duplicate, _))
        ));
        assert!(db.insert_saved_search("Other", "invalid").unwrap());
        drop(db);

        let db = AppStateDb::new(dir.path().to_owned()).unwrap();
        assert!(db.is_on_primary_path());
        let (_, entries) = execute(Action::Load, &db).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].search.as_ref(), Some(&saved));
        assert!(entries[1].search.is_none());
        let (_, remaining) = execute(Action::Remove(entries[1].id), &db).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].name, "Files");
    }
}
