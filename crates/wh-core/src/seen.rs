//! What `whats_new` saw last time, per source: the time of the last look, and the assignment
//! and folder ids listed then (Ans and Brightspace show no "created" date, so a new one is an id
//! not seen before). Kept in `<state_dir>/whats_new.json` (owner-only); a missing or unreadable
//! file starts afresh. Two processes may race: the last writer wins (at worst an item shows twice).

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::item::Origin;

pub const FILE: &str = "whats_new.json";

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
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

impl Seen {
    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(path(dir))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Written to a temporary file first, then renamed over the old one.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path(dir))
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
    fn new_ids_only_after_a_first_list() {
        let now: BTreeSet<u64> = [1, 2, 3].into();
        assert!(Seen::new_ids(None, &now).is_empty());
        let before: BTreeSet<u64> = [1, 2].into();
        assert_eq!(Seen::new_ids(Some(&before), &now), [3].into());
    }
}
