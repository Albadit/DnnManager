//! What DNN Manager remembers between starts besides its settings: the `state` table's values by area and key, and
//! the record of the operation that is running, so the next start can say what may be left half done.

use crate::records::utc_now_round_trip;

/// The `state` table (`dnnmanager.db`): the window, the page, the guide, the running operation.
pub trait StateStore: Send + Sync {
    fn state(&self, area: &str, key: &str) -> Result<Option<String>, String>;
    fn set_state(&self, area: &str, key: &str, value: &str) -> Result<(), String>;
    /// A value that is not there has no row.
    fn delete_state(&self, area: &str, key: &str) -> Result<(), String>;
}

/// The running operation's area (`UnfinishedOperation.Area`).
const UNFINISHED: &str = "operation";

/// An operation that was running when DNN Manager ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnfinishedOperation {
    pub title: String,
    /// UTC, as .NET's round-trip format writes it.
    pub started_utc: Option<String>,
    /// What it would still have undone, last step first.
    pub left: Vec<String>,
}

fn left_count(store: &dyn StateStore) -> usize {
    store.state(UNFINISHED, "left").ok().flatten().and_then(|c| c.parse().ok()).unwrap_or(0)
}

fn left_key(index: usize) -> String {
    format!("left[{index}]")
}

impl UnfinishedOperation {
    pub fn read(store: &dyn StateStore) -> Option<Self> {
        let get = |key: &str| store.state(UNFINISHED, key).ok().flatten();
        let title = get("title")?;
        Some(Self {
            title,
            started_utc: get("startedUtc"),
            left: (0..left_count(store)).filter_map(|i| get(&left_key(i))).collect(),
        })
    }

    /// Notes the running operation and what it would undo now; its start is noted once.
    pub fn write(store: &dyn StateStore, title: &str, left: &[String]) -> Result<(), String> {
        store.set_state(UNFINISHED, "title", title)?;
        if store.state(UNFINISHED, "startedUtc")?.is_none() {
            store.set_state(UNFINISHED, "startedUtc", &utc_now_round_trip())?;
        }
        for i in left.len()..left_count(store) {
            store.delete_state(UNFINISHED, &left_key(i))?;
        }
        store.set_state(UNFINISHED, "left", &left.len().to_string())?;
        for (i, what) in left.iter().enumerate() {
            store.set_state(UNFINISHED, &left_key(i), what)?;
        }
        Ok(())
    }

    /// The operation ended: nothing to report at the next start.
    pub fn clear(store: &dyn StateStore) -> Result<(), String> {
        for i in 0..left_count(store) {
            store.delete_state(UNFINISHED, &left_key(i))?;
        }
        for key in ["title", "startedUtc", "left"] {
            store.delete_state(UNFINISHED, key)?;
        }
        Ok(())
    }

    /// What the next start says; `started` is the start in the user's own time and format.
    pub fn message(&self, started: &str) -> String {
        let what = if self.left.is_empty() {
            "It hadn't changed anything that needed undoing yet.".to_string()
        } else {
            format!("It may have left half done what these would have undone: {}.", self.left.join("; "))
        };
        format!("'{}' didn't finish - DNN Manager ended while it ran (started {started}). {what}", self.title)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Memory(Mutex<BTreeMap<(String, String), String>>);

    impl StateStore for Memory {
        fn state(&self, area: &str, key: &str) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(&(area.into(), key.into())).cloned())
        }
        fn set_state(&self, area: &str, key: &str, value: &str) -> Result<(), String> {
            self.0.lock().unwrap().insert((area.into(), key.into()), value.into());
            Ok(())
        }
        fn delete_state(&self, area: &str, key: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(&(area.into(), key.into()));
            Ok(())
        }
    }

    #[test]
    fn notes_what_is_left_to_undo_and_forgets_it_when_it_ends() {
        let store = Memory::default();
        assert_eq!(UnfinishedOperation::read(&store), None);
        UnfinishedOperation::write(&store, "Create 'a'", &["Remove the site".into(), "Drop [a]".into()]).unwrap();
        let first = UnfinishedOperation::read(&store).unwrap();
        assert_eq!(first.left, ["Remove the site", "Drop [a]"]);
        assert!(first.started_utc.is_some());

        // A shorter list leaves nothing of the longer one, and the start stays the first.
        UnfinishedOperation::write(&store, "Create 'a'", &["Remove the site".into()]).unwrap();
        let second = UnfinishedOperation::read(&store).unwrap();
        assert_eq!((second.left.len(), &second.started_utc), (1, &first.started_utc));
        assert_eq!(
            second.message("24-12-2026 10:00"),
            "'Create 'a'' didn't finish - DNN Manager ended while it ran (started 24-12-2026 10:00). It may have left half done what these would have undone: Remove the site."
        );
        UnfinishedOperation::clear(&store).unwrap();
        assert!(store.0.lock().unwrap().is_empty());
    }

    #[test]
    fn says_when_nothing_needed_undoing() {
        let nothing = UnfinishedOperation { title: "x".into(), started_utc: None, left: Vec::new() };
        assert!(nothing.message("").ends_with("It hadn't changed anything that needed undoing yet."));
    }
}
