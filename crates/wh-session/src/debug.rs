//! Outlines (secrets left out) of unrecognised login pages in `<state_dir>/debug/` (spec §7).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use wh_auth::{AuthError, PageDump};

use crate::store::{create_private_dir, create_private_new};

/// How many dumps are kept; older ones are removed.
pub const KEEP_DUMPS: usize = 20;

pub fn debug_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("debug")
}

/// Write `dump` (a structural outline, see [`wh_auth::dump::redact`]) to
/// `<state_dir>/debug/login-<millis>-<n>.txt`, owner-only, and remove all but the newest
/// [`KEEP_DUMPS`] dumps.
pub fn save_dump(state_dir: &Path, dump: &PageDump, detail: &str) -> std::io::Result<PathBuf> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    save_dump_at(state_dir, dump, detail, millis)
}

fn save_dump_at(
    state_dir: &Path,
    dump: &PageDump,
    detail: &str,
    millis: u128,
) -> std::io::Result<PathBuf> {
    let dir = debug_dir(state_dir);
    create_private_dir(&dir)?;
    let bytes = format!(
        "windesheim-mcp debug dump: page outline without values\nurl: {}\nstatus: {}\ndetail: {}\n\n{}",
        dump.url,
        dump.status,
        detail.replace('\n', " "),
        dump.html,
    );
    // zero-padded, so names sort by age; create_new never overwrites an existing dump.
    // Continue after the highest number already used in this millisecond: reusing a number
    // that prune() removed would make the newest dump sort as the oldest one.
    let prefix = format!("login-{millis:013}-");
    let mut n = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|name| {
            name.strip_prefix(&prefix)?
                .strip_suffix(".txt")?
                .parse::<u32>()
                .ok()
        })
        .max()
        .map_or(0, |max| max + 1);
    let path = loop {
        let path = dir.join(format!("login-{millis:013}-{n:03}.txt"));
        match create_private_new(&path, bytes.as_bytes()) {
            Ok(()) => break path,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e),
        }
    };
    // the dump is saved; failing to tidy up older ones must not lose its path
    let _ = prune(&dir);
    Ok(path)
}

fn prune(dir: &Path) -> std::io::Result<()> {
    let mut dumps: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("login-") && n.ends_with(".txt"))
        })
        .collect();
    dumps.sort();
    let excess = dumps.len().saturating_sub(KEEP_DUMPS);
    for old in &dumps[..excess] {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

/// For a `SiteChanged` error that carries a page: save it and record where, so the error message
/// names the file. Other errors pass through. A failed write only loses the dump.
pub fn save_error_dump(state_dir: &Path, err: AuthError) -> AuthError {
    match err {
        AuthError::SiteChanged {
            url,
            detail,
            dump: Some(mut dump),
        } if dump.saved_to.is_none() => {
            match save_dump(state_dir, &dump, &detail) {
                Ok(path) => dump.saved_to = Some(path),
                Err(e) => dump.save_failed = Some(format!("{:?}", e.kind())),
            }
            AuthError::SiteChanged {
                url,
                detail,
                dump: Some(dump),
            }
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dump(html: &str) -> PageDump {
        PageDump {
            url: "https://sts.example/adfs/ls/".into(),
            status: 200,
            html: html.into(),
            saved_to: None,
            save_failed: None,
        }
    }

    #[test]
    fn writes_a_private_file_with_a_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = save_dump(dir.path(), &dump("<p>page</p>"), "unrecognised ADFS page").unwrap();
        assert!(path.starts_with(dir.path().join("debug")));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("windesheim-mcp debug dump: page outline without values\n"));
        assert!(text.contains("\nurl: https://sts.example/adfs/ls/\n"));
        assert!(text.contains("\nstatus: 200\n"));
        assert!(text.contains("\ndetail: unrecognised ADFS page\n"));
        assert!(text.ends_with("\n\n<p>page</p>"));
        assert_eq!(path.extension().unwrap(), "txt");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(&dir.path().join("debug")), 0o700);
        }
    }

    #[test]
    fn numbers_continue_after_pruned_dumps_in_the_same_millisecond() {
        // many dumps in one millisecond: prune removes the lowest numbers, the newest must survive
        let dir = tempfile::tempdir().unwrap();
        let mut last = None;
        for i in 0..KEEP_DUMPS + 5 {
            last = Some(save_dump_at(dir.path(), &dump(&format!("{i}")), "d", 7).unwrap());
        }
        assert!(last.unwrap().exists());
        assert_eq!(
            std::fs::read_dir(debug_dir(dir.path())).unwrap().count(),
            KEEP_DUMPS
        );
    }

    #[test]
    fn keeps_only_the_newest_dumps() {
        let dir = tempfile::tempdir().unwrap();
        let mut paths = Vec::new();
        for i in 0..KEEP_DUMPS + 3 {
            paths.push(save_dump(dir.path(), &dump(&format!("{i}")), "d").unwrap());
        }
        let left = std::fs::read_dir(debug_dir(dir.path())).unwrap().count();
        assert_eq!(left, KEEP_DUMPS);
        assert!(!paths[0].exists());
        assert!(paths.last().unwrap().exists());
    }

    #[test]
    fn error_dump_is_saved_once_and_named_in_the_message() {
        let dir = tempfile::tempdir().unwrap();
        let err = AuthError::SiteChanged {
            url: "https://sts.example/adfs/ls/".into(),
            detail: "unrecognised ADFS page".into(),
            dump: Some(Box::new(dump("<p>x</p>"))),
        };
        let err = save_error_dump(dir.path(), err);
        let AuthError::SiteChanged { dump: Some(d), .. } = &err else {
            panic!("{err:?}")
        };
        let path = d.saved_to.clone().unwrap();
        assert!(path.exists());
        assert!(
            err.to_string().contains(&path.display().to_string()),
            "{err}"
        );
        // a second pass does not write another file
        let _ = save_error_dump(dir.path(), err);
        assert_eq!(std::fs::read_dir(debug_dir(dir.path())).unwrap().count(), 1);
        // other errors pass through untouched
        assert!(matches!(
            save_error_dump(dir.path(), AuthError::LoginRequired),
            AuthError::LoginRequired
        ));
    }

    #[test]
    fn a_failing_save_is_named_in_the_error() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("state");
        std::fs::write(&blocker, "file, not dir").unwrap();
        let err = AuthError::SiteChanged {
            url: "u".into(),
            detail: "d".into(),
            dump: Some(Box::new(dump("<p>x</p>"))),
        };
        let err = save_error_dump(&blocker, err);
        let text = err.to_string();
        assert!(text.contains("(could not save debug page: "), "{text}");
    }

    #[test]
    fn colliding_names_are_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let debug = debug_dir(dir.path());
        std::fs::create_dir_all(&debug).unwrap();
        // the name the next save in millisecond 42 would use is already taken
        let taken = debug.join("login-0000000000042-000.txt");
        std::fs::write(&taken, "older dump").unwrap();
        let path = save_dump_at(dir.path(), &dump("newer"), "d", 42).unwrap();
        assert_eq!(path, debug.join("login-0000000000042-001.txt"));
        assert_eq!(std::fs::read_to_string(&taken).unwrap(), "older dump");
        assert!(std::fs::read_to_string(&path).unwrap().ends_with("newer"));
    }

    #[test]
    fn a_failing_prune_keeps_the_saved_path() {
        let dir = tempfile::tempdir().unwrap();
        let debug = debug_dir(dir.path());
        std::fs::create_dir_all(&debug).unwrap();
        // sorts oldest, so prune tries to remove it, and remove_file fails on a directory
        std::fs::create_dir(debug.join("login-0000000000000-000.txt")).unwrap();
        for i in 0..KEEP_DUMPS {
            std::fs::write(debug.join(format!("login-0000000000001-{i:03}.txt")), "x").unwrap();
        }
        let path = save_dump(dir.path(), &dump("new"), "d").unwrap();
        assert!(path.exists());
    }
}
