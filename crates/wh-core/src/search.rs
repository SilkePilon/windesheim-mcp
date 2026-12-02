//! `search`: a local index over titles the student can see (Brightspace modules, topics and
//! files, dropbox folders and their attachments, announcements and their attachments; Ans
//! assignments; mijn news and announcements). No file is downloaded: file names and titles only.
//!
//! The index is built per source on the first search that needs it and kept in
//! `<state_dir>/search-index.json` (owner-only; shared by every process) for [`INDEX_SECS`]; a
//! stale source is rebuilt on the next search. A source that cannot be read keeps its old
//! entries (if any) and is reported as a failed run; when the source itself answered with an
//! error (not a session problem), its rebuild is not tried again for [`RETRY_SECS`] (the answer
//! notes it), so not every search repeats the whole fan-out. A Brightspace course whose content
//! cannot be read is left out with a note; the other courses are indexed.

use std::collections::BTreeMap;
use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use wh_brightspace::{ContentModule, FileRef};
use wh_http::clock;
use wh_session::SecretStore;

use crate::core::Core;
use crate::item::Origin;
use crate::run::{Failure, SourceRun, read};
use crate::store;

/// How long a source's part of the index is used before it is rebuilt.
pub const INDEX_SECS: i64 = 30 * 60;
pub const FILE: &str = "search-index.json";
/// After a failed rebuild of a source, it is not tried again for this long.
pub const RETRY_SECS: i64 = 5 * 60;
/// At most this many hits are returned.
pub const MAX_HITS: usize = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    /// A content module (Brightspace).
    Module,
    /// A file (a content topic, folder or announcement attachment): `reference` is its
    /// `bs_download` reference.
    File,
    /// A link or other content topic.
    Topic,
    /// An Ans assignment.
    Assignment,
    /// A Brightspace dropbox folder.
    Dropbox,
    /// An announcement (Brightspace or mijn).
    Announcement,
    /// Windesheim news (mijn).
    News,
}

/// One searchable entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Doc {
    pub source: Origin,
    pub kind: DocKind,
    pub course: Option<String>,
    pub title: String,
    /// Where it sits (module titles from the top, or the folder or announcement of an
    /// attachment).
    pub path: Vec<String>,
    /// For a file: the `bs_download` reference; else the item reference (`ans:assignment/<id>`,
    /// `brightspace:folder/<course>/<id>`, `brightspace:topic/<course>/<id>`,
    /// `brightspace:module/<course>/<id>`, `brightspace:news/<course>/<id>`, `mijn:news/<id>`).
    pub reference: String,
    pub url: Option<String>,
}

/// A doc that matched, best first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Hit {
    #[serde(flatten)]
    pub doc: Doc,
    pub score: u32,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Index {
    /// Unix seconds when each source's part was built.
    #[serde(default)]
    built: BTreeMap<String, i64>,
    #[serde(default)]
    docs: Vec<Doc>,
    /// Unix seconds of each source's last failed rebuild (the source's own error).
    #[serde(default)]
    failed: BTreeMap<String, i64>,
}

/// The answer of a search.
#[derive(Debug)]
pub struct Search {
    pub hits: Vec<Hit>,
    /// How many docs matched (more than `hits` when cut at [`MAX_HITS`]).
    pub total: usize,
    /// Per searched source, when its part of the index was built (local time).
    pub built: BTreeMap<Origin, String>,
    /// The reads made to rebuild stale parts (empty when the index was fresh).
    pub runs: Vec<SourceRun>,
    /// Remarks: courses left out, sources whose rebuild waits after a failure.
    pub notes: Vec<String>,
}

/// Lower case without accents (`Café` → `cafe`).
pub fn fold(s: &str) -> String {
    s.nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// The folded words of a query (`IP-plan` → `ip`, `plan`).
pub fn query_words(query: &str) -> Vec<String> {
    fold(query)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The score of `doc` for the folded query words, or `None` when a word is missing: 3 per word
/// at the start of a title word, 2 elsewhere in the title, 1 in the path or course.
pub fn score(doc: &Doc, words: &[String]) -> Option<u32> {
    let title = fold(&doc.title);
    let rest = fold(&format!(
        "{} {}",
        doc.path.join(" "),
        doc.course.as_deref().unwrap_or_default()
    ));
    let mut total = 0;
    for w in words {
        let starts = title
            .split(|c: char| !c.is_alphanumeric())
            .any(|t| t.starts_with(w.as_str()));
        total += if starts {
            3
        } else if title.contains(w.as_str()) {
            2
        } else if rest.contains(w.as_str()) {
            1
        } else {
            return None;
        };
    }
    Some(total)
}

fn load(dir: &Path) -> Index {
    std::fs::read_to_string(dir.join(FILE))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Written to a temporary file of its own first, then renamed over the old one.
fn save(dir: &Path, index: &Index) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(index).map_err(std::io::Error::other)?;
    crate::store::write_private(dir, FILE, &bytes)
}

fn file_doc(f: &FileRef, course: &str, path: Vec<String>) -> Doc {
    Doc {
        source: Origin::Brightspace,
        kind: DocKind::File,
        course: Some(course.to_owned()),
        title: f.name.clone(),
        path,
        reference: f.download.clone(),
        url: None,
    }
}

/// Docs of a course's content tree (modules, topics, files).
pub fn content_docs(
    course_id: u64,
    course: &str,
    modules: &[ContentModule],
    path: &[String],
    out: &mut Vec<Doc>,
) {
    for m in modules.iter().filter(|m| !m.hidden) {
        out.push(Doc {
            source: Origin::Brightspace,
            kind: DocKind::Module,
            course: Some(course.to_owned()),
            title: m.title.clone(),
            path: path.to_vec(),
            reference: format!("brightspace:module/{course_id}/{}", m.id),
            url: None,
        });
        let mut inner = path.to_vec();
        inner.push(m.title.clone());
        for t in m.topics.iter().filter(|t| !t.hidden) {
            out.push(Doc {
                source: Origin::Brightspace,
                kind: if t.download.is_some() {
                    DocKind::File
                } else {
                    DocKind::Topic
                },
                course: Some(course.to_owned()),
                title: t.title.clone(),
                path: inner.clone(),
                reference: t
                    .download
                    .clone()
                    .unwrap_or_else(|| format!("brightspace:topic/{course_id}/{}", t.id)),
                url: t.url.clone(),
            });
        }
        content_docs(course_id, course, &m.modules, &inner, out);
    }
}

impl<S: SecretStore + 'static> Core<S> {
    async fn ans_docs(&self, runs: &mut Vec<SourceRun>) -> Option<Vec<Doc>> {
        let list = self.ans_assignments(runs).await?;
        Some(
            list.iter()
                .map(|a| Doc {
                    source: Origin::Ans,
                    kind: DocKind::Assignment,
                    course: Some(a.course.clone()),
                    title: a.title.clone(),
                    path: Vec::new(),
                    reference: format!("ans:assignment/{}", a.id),
                    url: None,
                })
                .collect(),
        )
    }

    async fn bs_docs(
        &self,
        runs: &mut Vec<SourceRun>,
        notes: &mut Vec<String>,
    ) -> Option<Vec<Doc>> {
        let courses = read(
            runs,
            Origin::Brightspace,
            "courses",
            self.bs.courses(false),
            Failure::Brightspace,
        )
        .await?;
        let mut docs = Vec::new();
        for c in &courses {
            let course = c.id.to_string();
            let Some(content) = read(
                runs,
                Origin::Brightspace,
                "content",
                self.bs.content(&course, None),
                Failure::Brightspace,
            )
            .await
            else {
                // a session problem stops the source; the course's own error only this course
                if matches!(
                    runs.last().and_then(|r| r.failure.as_ref()),
                    Some(Failure::Session(_))
                ) {
                    return None;
                }
                notes.push(format!(
                    "brightspace: the content of {:?} could not be read and is left out of the \
                     index",
                    c.name
                ));
                continue;
            };
            content_docs(c.id, &c.name, &content.modules, &[], &mut docs);
        }
        for a in self.bs_assignments(runs).await? {
            for f in &a.attachments {
                docs.push(file_doc(f, &a.course, vec![a.name.clone()]));
            }
            docs.push(Doc {
                source: Origin::Brightspace,
                kind: DocKind::Dropbox,
                course: Some(a.course.clone()),
                title: a.name.clone(),
                path: Vec::new(),
                reference: format!("brightspace:folder/{}/{}", a.course_id, a.id),
                url: None,
            });
        }
        let news = read(
            runs,
            Origin::Brightspace,
            "announcements",
            self.bs.announcements(None, None),
            Failure::Brightspace,
        )
        .await?;
        for n in &news {
            for f in &n.attachments {
                docs.push(file_doc(f, &n.course, vec![n.title.clone()]));
            }
            docs.push(Doc {
                source: Origin::Brightspace,
                kind: DocKind::Announcement,
                course: Some(n.course.clone()),
                title: n.title.clone(),
                path: Vec::new(),
                reference: format!("brightspace:news/{}/{}", n.course_id, n.id),
                url: None,
            });
        }
        Some(docs)
    }

    async fn mijn_docs(&self, runs: &mut Vec<SourceRun>) -> Option<Vec<Doc>> {
        // personal messages are not indexed, so their query is not sent
        let news = read(
            runs,
            Origin::Mijn,
            "news",
            self.mijn.news_of(
                &[wh_mijn::NewsKind::News, wh_mijn::NewsKind::Announcement],
                None,
            ),
            Failure::Mijn,
        )
        .await?;
        Some(
            news.items
                .iter()
                .filter_map(|n| {
                    let (kind, prefix) = match n.kind {
                        wh_mijn::NewsKind::News => (DocKind::News, "news"),
                        wh_mijn::NewsKind::Announcement => (DocKind::Announcement, "announcement"),
                        // personal messages are short-lived: `mijn_news` lists them
                        wh_mijn::NewsKind::Message => return None,
                    };
                    Some(Doc {
                        source: Origin::Mijn,
                        kind,
                        course: None,
                        title: n.title.clone(),
                        path: Vec::new(),
                        reference: format!("mijn:{prefix}/{}", n.id),
                        url: n.url.clone(),
                    })
                })
                .collect(),
        )
    }

    /// Search titles and file names of `sources` (default: all three) for every word of
    /// `query` (case and accents ignored), best first, at most [`MAX_HITS`]. Stale parts of the
    /// index are rebuilt first.
    pub async fn search(&self, query: &str, sources: Option<&[Origin]>) -> Result<Search, String> {
        let words = query_words(query);
        if words.is_empty() {
            return Err("`query` is empty".into());
        }
        let sources: Vec<Origin> = match sources {
            Some(s) if !s.is_empty() => s.to_vec(),
            _ => vec![Origin::Ans, Origin::Brightspace, Origin::Mijn],
        };
        let now = self.now();
        let dir = self.state_dir.clone();
        let mut index = store::blocking(move || load(&dir)).await;
        let mut runs = Vec::new();
        let mut notes = Vec::new();
        let mut changed = false;
        for &source in &sources {
            let name = source.as_str();
            let built = index.built.get(name).copied();
            if built.is_some_and(|b| now >= b && now - b < INDEX_SECS) {
                continue;
            }
            if let Some(f) = index
                .failed
                .get(name)
                .copied()
                .filter(|f| now >= *f && now - f < RETRY_SECS)
            {
                notes.push(format!(
                    "{name}: the index could not be rebuilt at {} (that read failed); it is \
                     tried again from {} on{}",
                    clock::amsterdam_local(f),
                    clock::amsterdam_local(f + RETRY_SECS),
                    if built.is_some() {
                        ", until then older entries are searched"
                    } else {
                        ""
                    }
                ));
                continue;
            }
            let first = runs.len();
            let docs = match source {
                Origin::Ans => self.ans_docs(&mut runs).await,
                Origin::Brightspace => self.bs_docs(&mut runs, &mut notes).await,
                Origin::Mijn => self.mijn_docs(&mut runs).await,
            };
            match docs {
                Some(docs) => {
                    index.docs.retain(|d| d.source != source);
                    index.docs.extend(docs);
                    index.built.insert(name.to_owned(), now);
                    index.failed.remove(name);
                    changed = true;
                }
                // the source's own error (not a login or a busy session): wait before retrying
                None if runs[first..].iter().any(|r| {
                    r.failure
                        .as_ref()
                        .is_some_and(|f| !matches!(f, Failure::Session(_)))
                }) =>
                {
                    index.failed.insert(name.to_owned(), now);
                    changed = true;
                }
                None => {}
            }
        }
        if changed {
            // a failed save only means the next search rebuilds
            let dir = self.state_dir.clone();
            index = store::blocking(move || {
                let _ = save(&dir, &index);
                index
            })
            .await;
        }
        let mut hits: Vec<Hit> = index
            .docs
            .iter()
            .filter(|d| sources.contains(&d.source))
            .filter_map(|d| {
                score(d, &words).map(|score| Hit {
                    doc: d.clone(),
                    score,
                })
            })
            .collect();
        hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.doc.title.cmp(&b.doc.title)));
        let total = hits.len();
        hits.truncate(MAX_HITS);
        let built = sources
            .iter()
            .filter_map(|o| {
                index
                    .built
                    .get(o.as_str())
                    .map(|b| (*o, clock::amsterdam_local(*b)))
            })
            .collect();
        Ok(Search {
            hits,
            total,
            built,
            runs,
            notes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(title: &str, path: &[&str]) -> Doc {
        Doc {
            source: Origin::Brightspace,
            kind: DocKind::File,
            course: Some("Basisconcepten ICT 1".into()),
            title: title.into(),
            path: path.iter().map(|s| s.to_string()).collect(),
            reference: "topic/1/2".into(),
            url: None,
        }
    }

    #[test]
    fn folding_ignores_case_and_accents() {
        assert_eq!(fold("Café Ü"), "cafe u");
    }

    #[test]
    fn every_word_must_match_and_titles_count_most() {
        let words = query_words;
        let d = doc("IP-plan template.docx", &["Infrastructuur", "Week 3"]);
        assert_eq!(score(&d, &words("ip")), Some(3));
        assert_eq!(score(&d, &words("plan")), Some(3));
        assert_eq!(score(&d, &words("lan")), Some(2));
        assert_eq!(score(&d, &words("infra ip")), Some(4));
        assert_eq!(score(&d, &words("basisconcepten")), Some(1));
        assert_eq!(score(&d, &words("ip excel")), None);
        assert_eq!(score(&d, &words("IP-Plan")), Some(6));
    }
}
