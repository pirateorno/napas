//! Answers for requests that cannot reach Telegram right now.

use super::*;

pub(super) fn cached_original(
    store: &StorageEngine,
    channel: &EntityId,
    id: &EntityId,
) -> Option<napas_core::model::UnifiedMessage> {
    store
        .chat_message(id)
        .ok()
        .flatten()
        .map(|row| row.message)
        .filter(|message| &message.channel == channel)
}

pub(super) fn reply_disconnected(
    request: Request,
    live: Option<&mut Live>,
    output: &ToUISender<Response>,
) {
    reply_unavailable(request, live, output, "Telegram переподключается");
}

/// The answer when no Telegram account is running at all.
pub(in crate::chat_worker) fn refuse(request: Request, output: &ToUISender<Response>) {
    reply_unavailable(request, None, output, "Telegram не подключён");
}

pub(super) fn reply_unavailable(
    request: Request,
    live: Option<&mut Live>,
    output: &ToUISender<Response>,
    reason: &str,
) {
    let response = match request {
        Request::Open(revision, channel, anchor, _) => {
            let result = match live {
                Some(live) => {
                    live.channel = Some(channel.clone());
                    live.store
                        .chat_page(&channel, anchor.as_ref())
                        .map(|rows| (rows, live.read_state(&channel)))
                        .map_err(Into::into)
                }
                None => Err(reason.into()),
            };
            Response::Opened(revision, anchor, result)
        }
        Request::OlderHistory(revision, _, before) => {
            Response::OlderHistory(revision, before, Err(reason.into()))
        }
        Request::Search(revision, query, channel) => Response::Search(
            revision,
            match live {
                Some(live) => live.search_cached(&query, false, channel.as_ref()),
                None => Err(reason.into()),
            },
        ),
        Request::MessageEdits(revision, id) => Response::MessageEdits(
            revision,
            match live {
                Some(live) => live.store.message_edits(&id).map_err(Into::into),
                None => Err(reason.into()),
            },
        ),
        Request::Gallery(rev, ..) => Response::Gallery(rev, Err(reason.into())),
        Request::InstalledStickers => Response::InstalledStickers(Err(reason.into())),
        Request::Suggest(emoji) => Response::Suggested(emoji, Err(reason.into())),
        Request::StickerPacks(rev) => Response::StickerPacks(rev, Err(reason.into())),
        Request::SavedGifs(rev) | Request::PackStickers(rev, _) => {
            Response::PackStickers(rev, Err(reason.into()))
        }
        Request::PackPreview(rev, sticker) => Response::PackPreview(rev, sticker.id(), None),
        // Not marked missing: the UI asks again later. A reminder nobody confirmed is shown again.
        Request::CustomEmoji(_) | Request::ReminderShown(..) => return,
        Request::Schedule(row, ..)
        | Request::Send(row)
        | Request::SendSticker(row, _)
        | Request::SendPoll(row, _)
        | Request::SendShared(row, _)
        | Request::Quiet(row, _)
        | Request::SendMedia(row, _) => {
            Response::Saved(row.message.id, row.message.channel, Err(reason.into()))
        }
        Request::Edit(id, channel, _) | Request::Delete(id, channel) => {
            Response::Saved(id, channel, Err(reason.into()))
        }
        Request::Forward { from_channel, messages, to_channels, comment, drop_author } => {
            Response::Forwarded(Box::new(Forwarded {
                from: from_channel,
                messages,
                comment,
                drop_author,
                failed: to_channels,
                uncommented: Vec::new(),
                status: reason.into(),
            }))
        }
        Request::Pin { .. }
        | Request::EditFolder(..)
        | Request::SwapFolders(..)
        | Request::PinDialog(..)
        | Request::DeleteDialog(..)
        | Request::ClearHistory(..)
        | Request::NextPin(..)
        | Request::UnpinAll(..)
        | Request::Unpin { .. }
        | Request::MuteChat(..)
        | Request::ClearMentions(..)
        | Request::MarkRead(..)
        | Request::ReadThrough(..)
        | Request::MarkUnread(..)
        | Request::MarkFolderRead(..)
        | Request::Presence(..)
        | Request::ArchiveChat(..) => Response::Status(reason.into()),
        Request::PersonLogs(..) => Response::PersonLogs(Err(reason.into())),
        Request::Intersections(_) => Response::Intersections(Err(reason.into())),
        Request::Timeline(..) => Response::Timeline(Err(reason.into())),
        Request::ArchiveFile(_) | Request::ArchiveMedia(_) => Response::Archived(Err(reason.into())),
        Request::ArchiveRead(blob) => Response::ArchiveRead(blob, Err(reason.into())),
        Request::Vacuum => Response::Vacuumed(Err(reason.into())),
        Request::ArchiveSize => Response::ArchiveSize(Err(reason.into())),
        Request::FullPhoto(revision, ..) => Response::FullPhoto(revision, Err(reason.into())),
        Request::Remind(..) => Response::Status(reason.into()),
        Request::Video(revision, ..) | Request::Story(revision, .., true) => Response::Video(revision, Err(reason.into())),
        Request::Story(revision, .., false) => Response::FullPhoto(revision, Err(reason.into())),
        Request::StoryFeed => Response::StoryFeed(Err(reason.into())),
        Request::PeerStories(channel) => Response::PeerStories(channel, Err(reason.into())),
        Request::Voice(_, id) => Response::Voice(id, Err(reason.into())),
        // Kept here and sent with the next dialog refresh.
        Request::SaveDraft(channel, body) => {
            let stored = live.map(|live| live.store_local_draft(channel.clone(), body.clone()));
            match stored {
                Some(Ok(_)) => return,
                // Not written anywhere: tell the UI so it sends this text again.
                Some(Err(_)) | None => Response::DraftUnsaved(channel, body, reason.into()),
            }
        }
        Request::OpenLink(link) | Request::JoinLink(link) => {
            Response::Link(link, Err(reason.into()))
        }
        Request::CreateChat(_) => Response::ChatCreated(Err(reason.into())),
        Request::ForumTopics(forum) => Response::ForumTopicsFailed(forum, reason.into()),
        Request::CreateTopic(..) | Request::OpenComments(..) | Request::Moderate(..) => {
            Response::Status(reason.into())
        }
        Request::Profile(channel) => Response::Profile(channel, Err(reason.into())),
        Request::OwnProfile(_) => Response::OwnProfile(Err(reason.into())),
        Request::Account(crate::chat_worker::AccountRequest::Contacts) => Response::Contacts(Err(reason.into())),
        Request::Account(crate::chat_worker::AccountRequest::Sessions) => Response::Sessions(Err(reason.into())),
        Request::Account(
            crate::chat_worker::AccountRequest::SetContact(..) | crate::chat_worker::AccountRequest::EndSession(_),
        ) => Response::AccountFailed(reason.into()),
        Request::Account(_) => Response::Status(reason.into()),
        Request::AccountSettings(_) => Response::AccountSettings(Err(reason.into())),
        Request::Vote(..) => Response::VoteFailed(reason.into()),
        Request::BotButton(..) => Response::Status(reason.into()),
        Request::InlineQuery(revision, ..) => Response::InlineResults(revision, Err(reason.into())),
        Request::SendInline(channel, ..) => Response::InlineSent(channel, Err(reason.into())),
        Request::SearchGlobal(revision, _) => Response::GlobalSearch(revision, Err(reason.into())),
        request @ (Request::SendVoice(..) | Request::SendRound(..)) => {
            let (Request::SendVoice(row, ..) | Request::SendRound(row, ..)) = &request else { return };
            let (id, channel) = (row.message.id.clone(), row.message.channel.clone());
            hand_back(request, output.clone());
            Response::Saved(id, channel, Err(format!("{reason}. Запись вернётся во вложения").into()))
        }
        #[cfg(not(target_os = "android"))]
        Request::DownloadFile(_, id, ..) => Response::FileSaved(id, Err(reason.into())),
        Request::ToggleReaction {
            channel, message, ..
        } => Response::ReactionToggled(channel, message, Err(reason.into())),
        Request::EditText(id, channel) => Response::EditText(id, channel, Err(reason.into())),
        Request::Translate(rev, ..) => Response::Translation(rev, Err(reason.into())),
        Request::ReplyOriginal(rev, channel, _, id) => {
            let original = live.and_then(|live| cached_original(&live.store, &channel, &id));
            Response::ReplyOriginal(rev, id, original)
        }
        Request::PostPreview(generation, _, id, _, revealed, _) => {
            Response::PostPreview(generation, id, revealed, None)
        }
        Request::DialogPhoto(generation, channel) => {
            Response::DialogPhoto(generation, channel, None)
        }
        _ => return,
    };
    let opened = if let Response::Opened(revision, _, _) = &response {
        Some(*revision)
    } else {
        None
    };
    publish(output, response);
    if let Some(revision) = opened {
        publish(output, Response::HistorySynced(revision));
    }
}
