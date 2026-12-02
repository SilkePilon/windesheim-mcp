//! The cross-source tools (spec §5): `deadlines`, `whats_new`, `search`. A source that fails is
//! reported in `sources` and the others still answer; only an invalid argument fails the call.

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{schemars, tool, tool_router};
use serde::Deserialize;
use wh_core::{Core, Origin};

use crate::DynStore;
use crate::core_output::{DeadlinesOutput, SearchOutput, WhatsNewOutput};
use crate::server::WhServer;

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct DeadlinesArgs {
    /// First day (local date, `2026-12-02`); default: today.
    pub from: Option<String>,
    /// Last day, inclusive (local date); default: 13 days after `from`.
    pub to: Option<String>,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct WhatsNewArgs {
    /// Look back to this local date (`2026-11-01`) or time instead of the last look; the "last
    /// seen" markers then stay where they are, and Ans results of those days show even when
    /// shown before. New assignments are still found by comparing with the list of the last
    /// call without `since`.
    pub since: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchArgs {
    /// Words to find in titles and file names (case and accents ignored; every word must match).
    pub query: String,
    /// Only these sources (`ans`, `brightspace`, `mijn`); default: all.
    pub sources: Option<Vec<Origin>>,
}

impl WhServer {
    pub(crate) fn core(&self) -> Result<&Core<DynStore>, String> {
        self.inner.core.as_ref().map_err(Clone::clone)
    }
}

#[tool_router(router = core_router, vis = "pub(crate)")]
impl WhServer {
    #[tool(
        description = "Every deadline between two local dates (default: today and the next 13 \
                       days) from Ans assignments, Brightspace dropbox folders and the Brightspace \
                       calendar, merged and sorted; the same deadline in two sources is one item \
                       (`also`). `sources` says per read whether it worked; a failed source does \
                       not hide the others.",
        annotations(
            title = "Deadlines",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn deadlines(
        &self,
        Parameters(args): Parameters<DeadlinesArgs>,
    ) -> Result<Json<DeadlinesOutput>, String> {
        let d = self
            .core()?
            .deadlines(args.from.as_deref(), args.to.as_deref())
            .await?;
        Ok(Json(DeadlinesOutput::new(
            d,
            self.own_login_running().await,
        )))
    }

    #[tool(
        description = "What is new since the last call (per source; the first call looks one \
                       week back): Ans results, new Ans assignments, Brightspace announcements and \
                       new dropbox folders, official results, mijn.windesheim news, announcements \
                       and personal messages. Moves the student's \"last seen\" markers to now \
                       (`marked`, per source) unless `since` is given. Ans results carry a date \
                       only; a result already shown is not shown again. New assignments and \
                       folders compare with the list stored at the last call without `since`. \
                       Use `since` to look back without moving the markers.",
        annotations(
            title = "What's new",
            // only a local marker changes, nothing on any site
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn whats_new(
        &self,
        Parameters(args): Parameters<WhatsNewArgs>,
    ) -> Result<Json<WhatsNewOutput>, String> {
        let w = self.core()?.whats_new(args.since.as_deref()).await?;
        Ok(Json(WhatsNewOutput::new(w, self.own_login_running().await)))
    }

    #[tool(
        description = "Search the titles and file names of the student's Brightspace content, \
                       dropbox folders and announcements (with attachments), Ans assignments and \
                       mijn.windesheim news. Files come with their `bs_download` reference. A \
                       local index, rebuilt per source after 30 minutes (after a failed rebuild \
                       not before 5 minutes); no file contents. A course whose content cannot \
                       be read is left out (`notes`).",
        annotations(
            title = "Search",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn search(
        &self,
        Parameters(args): Parameters<SearchArgs>,
    ) -> Result<Json<SearchOutput>, String> {
        let s = self
            .core()?
            .search(&args.query, args.sources.as_deref())
            .await?;
        Ok(Json(SearchOutput::new(
            &args.query,
            s,
            self.own_login_running().await,
        )))
    }
}
