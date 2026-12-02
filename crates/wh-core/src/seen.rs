//! What `whats_new` saw last time, per source: the time of the last look, the assignment and
//! folder ids listed then (Ans and Brightspace show no "created" date, so a new one is an id not
//! seen before), and the ids of the Ans results shown (Ans' results feed has dates only, so a
//! result of the day of the last look would otherwise show again). Kept in
//! `<state_dir>/whats_new.json` (owner-only). A missing file starts afresh; an unreadable one is
//! moved aside to `whats_new.json.broken-<unix time>` and the answer says the markers were reset.
//! In one process `whats_new` holds [`LOCK`] from loading to saving; two processes may still race:
//! the last writer wins (at worst an item shows twice).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::item::Origin;

pub const FILE: &str = "whats_new.json";

/// Held by `whats_new` from loading the markers to saving them (one process).
pub(crate) static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// Unix seconds of the last `whats_new` per source (`ans`, `brightspace`, `mijn`).
    #[serde(default)]
    pub last: BTreeMap<String, i64>,
    /// Ans assignment ids listed last time (`None`: never listed).
    #[serde(default)]
    pub ans_assignments: Option<BTreeSet<u64>>,
    /// Brightspace folder ids listed last time.
    #[serde(default)]
    pub bs_folders: Option<BTreeSet<u64>>,
    /// Ans result ids (results feed) shown since the day of the last look.
    #[serde(default)]
    pub ans_results: BTreeSet<u64>,
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

impl Seen {
    /// The markers as stored, or none (missing or unreadable file); changes nothing.
    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(path(dir))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// The markers for a look at `now`: none when the file is missing; when it cannot be read,
    /// none as well, the file moved aside to `whats_new.json.broken-<now>`, and a note that says
    /// so.
    pub fn open(dir: &Path, now: i64) -> (Self, Option<String>) {
        let file = path(dir);
        let problem = match std::fs::read_to_string(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Self::default(), None),
            Err(e) => e.to_string(),
            Ok(text) => match serde_json::from_str(&text) {
                Ok(seen) => return (seen, None),
                Err(e) => e.to_string(),
            },
        };
        let aside = format!("{FILE}.broken-{now}");
        let kept = match std::fs::rename(&file, dir.join(&aside)) {
            Ok(()) => format!("the old file was kept as {aside}"),
            Err(e) => format!("it could not be moved aside: {e}"),
        };
        let note = format!(
            "the \"last seen\" markers could not be read ({problem}) and were reset ({kept}); \
             this look goes one week back"
        );
        (Self::default(), Some(note))
    }

    /// Written to a temporary file of its own first, then renamed over the old one.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        crate::store::write_private(dir, FILE, &bytes)
    }

    pub fn last(&self, source: Origin) -> Option<i64> {
        self.last.get(source.as_str()).copied()
    }

    pub fn mark(&mut self, source: Origin, at: i64) {
        self.last.insert(source.as_str().to_owned(), at);
    }

    /// The ids of `now` that `before` did not have; nothing when there was no earlier list
    /// (the first look only records).
    pub fn new_ids(before: Option<&BTreeSet<u64>>, now: &BTreeSet<u64>) -> BTreeSet<u64> {
        match before {
            Some(b) => now.difference(b).copied().collect(),
            None => BTreeSet::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_survive_a_save_and_a_broken_file_starts_afresh() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Seen::load(dir.path()), Seen::default());
        let mut seen = Seen::default();
        seen.mark(Origin::Brightspace, 42);
        seen.ans_assignments = Some([1, 2].into());
        seen.save(dir.path()).unwrap();
        let back = Seen::load(dir.path());
        assert_eq!(back.last(Origin::Brightspace), Some(42));
        assert_eq!(back.last(Origin::Ans), None);
        assert_eq!(back, seen);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::write(dir.path().join(FILE), "{").unwrap();
        assert_eq!(Seen::load(dir.path()), Seen::default());
    }

    #[test]
    fn a_missing_file_starts_afresh_and_a_broken_one_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let (seen, note) = Seen::open(dir.path(), 1_796_200_200);
        assert_eq!((seen, note), (Seen::default(), None));
        std::fs::write(dir.path().join(FILE), "{").unwrap();
        let (seen, note) = Seen::open(dir.path(), 1_796_200_200);
        assert_eq!(seen, Seen::default());
        let note = note.expect("a note that the markers were reset");
        assert!(note.contains("reset"), "{note}");
        assert!(!dir.path().join(FILE).exists());
        let kept = dir.path().join(format!("{FILE}.broken-1796200200"));
        assert_eq!(std::fs::read_to_string(kept).unwrap(), "{");
        assert!(note.contains("whats_new.json.broken-1796200200"), "{note}");
    }

    #[test]
    fn saves_at_the_same_time_do_not_trip_over_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let dir = dir.path().to_owned();
                std::thread::spawn(move || {
                    for j in 0..25 {
                        let mut seen = Seen::default();
                        seen.mark(Origin::Ans, i * 100 + j);
                        seen.save(&dir).unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert!(Seen::load(dir.path()).last(Origin::Ans).is_some());
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, vec![std::ffi::OsString::from(FILE)]);
    }

    #[test]
    fn new_ids_only_after_a_first_list() {
        let now: BTreeSet<u64> = [1, 2, 3].into();
        assert!(Seen::new_ids(None, &now).is_empty());
        let before: BTreeSet<u64> = [1, 2].into();
        assert_eq!(Seen::new_ids(Some(&before), &now), [3].into());
    }
}
