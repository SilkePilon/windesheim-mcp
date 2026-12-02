//! Source-neutral parts of the download tools (`ans_download`, `bs_download`): where a file is
//! saved, and the tool result with a resource link to it.

use std::path::{Path, PathBuf};

use rmcp::model::{CallToolResult, ContentBlock, Resource};
use serde::Serialize;

use crate::server::WhServer;

/// `file://` URL of a saved file (MCP and CLI).
pub fn file_uri(path: &str) -> Result<String, String> {
    url::Url::from_file_path(path)
        .map(|u| u.to_string())
        .map_err(|()| format!("not an absolute path: {path}"))
}

/// The resource link to a saved file and its `file://` URL.
pub(crate) fn file_link(
    path: &str,
    file_name: &str,
    size_bytes: u64,
    content_type: Option<&str>,
) -> Result<(String, Resource), String> {
    let uri = file_uri(path)?;
    let mut link = Resource::new(uri.clone(), file_name.to_owned()).with_size(size_bytes);
    if let Some(ct) = content_type {
        link = link.with_mime_type(ct.to_owned());
    }
    Ok((uri, link))
}

/// A download tool's result: `out` as structured content, plus `link`.
pub(crate) fn with_link<O: Serialize>(out: &O, link: Resource) -> Result<CallToolResult, String> {
    let value = serde_json::to_value(out).map_err(|e| e.to_string())?;
    let mut result = CallToolResult::structured(value);
    result.content.push(ContentBlock::resource_link(link));
    Ok(result)
}

impl WhServer {
    /// The directory a download goes to: the call's absolute `dir`, else the server's
    /// (`downloads_dir`, default `<state_dir>/downloads`).
    pub(crate) fn download_dir(&self, dir: Option<&str>) -> Result<PathBuf, String> {
        match dir {
            Some(d) if Path::new(d).is_absolute() => Ok(PathBuf::from(d)),
            Some(d) => Err(format!("`dir` must be an absolute path, not {d:?}")),
            None => match &self.inner.opts.downloads_dir {
                Some(d) => Ok(d.clone()),
                None => Ok(wh_session::download::default_dir(
                    self.manager()?.state_dir(),
                )),
            },
        }
    }
}
