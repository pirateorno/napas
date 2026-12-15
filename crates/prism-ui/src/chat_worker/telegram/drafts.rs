//! Cloud drafts: SQLite keeps each chat's unsent text, Telegram shares it with
//! the account's other devices. Local edits are stored unsynced first and
//! marked synced once Telegram has them, so offline edits survive a refresh.

use prism_core::storage::Draft;

use super::*;

/// Synced drafts Telegram no longer lists were cleared or sent elsewhere,
/// unless they changed this recently (a save may still be on its way).
const CLEARED_AFTER_MS: i64 = 60_000;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

impl Live {
    pub(super) fn drafts_response(&self) -> Response {
        Response::Drafts(self.store.drafts(&service()).unwrap_or_default())
    }

    /// Stores a draft typed here; it waits for Telegram as unsynced.
    pub(super) fn store_local_draft(&self, channel: EntityId, body: String) -> ChatResult<Draft> {
        let draft = Draft {
            channel,
            body,
            updated_at_ms: now_ms(),
            synced: false,
        };
        self.store.save_draft(&draft)?;
        Ok(draft)
    }

    /// Sends a stored draft to Telegram and marks it synced. Topic drafts stay on
    /// this device: Telegram keeps them per thread, which the chat-wide sync skips.
    pub(super) async fn push_draft(&self, draft: Draft) -> ChatResult<()> {
        if prism_telegram::split_topic(&draft.channel).is_none() {
            rpc(self.client.save_draft(&draft.channel, &draft.body)).await?;
        }
        self.store.save_draft(&Draft {
            synced: true,
            ..draft
        })?;
        Ok(())
    }

    /// A draft changed on another device. Returns whether the UI should hear of it.
    pub(super) fn remote_draft(&self, draft: Draft) -> ChatResult<bool> {
        Ok(self.store.save_draft(&draft)?)
    }
}

impl Actor {
    /// Reconciles the cloud drafts of a dialog refresh with SQLite.
    pub(super) async fn sync_drafts(&mut self, remote: Option<Vec<Draft>>) {
        let Some(remote) = remote else { return };
        let Some(live) = self.live.as_ref().filter(|live| live.events.is_some()) else {
            return;
        };
        let result: ChatResult<()> = async {
            for draft in &remote {
                live.store.save_draft(draft)?;
            }
            let now = now_ms();
            for local in live.store.drafts(&service())? {
                if prism_telegram::split_topic(&local.channel).is_some() {
                    continue;
                }
                if !local.synced {
                    live.push_draft(local).await?;
                } else if !remote.iter().any(|draft| draft.channel == local.channel)
                    && now - local.updated_at_ms > CLEARED_AFTER_MS
                {
                    live.store.save_draft(&Draft {
                        body: String::new(),
                        updated_at_ms: now,
                        synced: true,
                        ..local
                    })?;
                }
            }
            Ok(())
        }
        .await;
        if let Err(error) = result {
            self.emit(Response::Status(format!(
                "Черновики не синхронизированы с Telegram: {error}"
            )));
        }
        if let Some(live) = &self.live {
            let drafts = live.drafts_response();
            self.emit(drafts);
        }
    }
}
