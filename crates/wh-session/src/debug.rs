//! Redacted dumps of unrecognised login pages in `<state_dir>/debug/` (spec §7).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use wh_auth::{AuthError, PageDump};

use crate::store::{create_private_dir, write_private};

/// How many dumps are kept; older ones are removed.
pub const KEEP_DUMPS: usize = 20;

pub fn debug_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("debug")
}

/// Write `dump` (already redacted) to `<state_dir>/debug/login-<millis>-<n>.html`, owner-only, and
/// remove all but the newest [`KEEP_DUMPS`] dumps.
pub fn save_dump(state_dir: &Path, dump: &PageDump, detail: &str) -> std::io::Result<PathBuf> {
    let dir = debug_dir(state_dir);
    create_private_dir(&dir)?;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    // zero-padded, so names sort by age
    let mut n = 0u32;
    let mut path = dir.join(format!("login-{millis:013}-{n:03}.html"));
    while path.exists() {
        n += 1;
        path = dir.join(format!("login-{millis:013}-{n:03}.html"));
    }
    let header = format!(
        "<!-- windesheim-mcp debug dump, secrets redacted\n     url: {}\n     status: {}\n     detail: {} -->\n",
        dump.url,
        dump.status,
        detail.replace("--", "- -"),
    );
    write_private(&path, format!("{header}{}", dump.html).as_bytes())?;
    prune(&dir)?;
    Ok(path)
}

fn prune(dir: &Path) -> std::io::Result<()> {
    let mut dumps: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("login-") && n.ends_with(".html"))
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
            dump.saved_to = save_dump(state_dir, &dump, &detail).ok();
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
        }
    }

    #[test]
    fn writes_a_private_file_with_a_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = save_dump(dir.path(), &dump("<p>page</p>"), "unrecognised ADFS page").unwrap();
        assert!(path.starts_with(dir.path().join("debug")));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("<!-- windesheim-mcp debug dump, secrets redacted"));
        assert!(text.contains("url: https://sts.example/adfs/ls/"));
        assert!(text.contains("detail: unrecognised ADFS page -->"));
        assert!(text.ends_with("<p>page</p>"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(&dir.path().join("debug")), 0o700);
        }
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
}
