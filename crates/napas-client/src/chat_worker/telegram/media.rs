//! Uploads, downloads and image loading for the Telegram actor.

use super::*;

/// Uploads, downloads, votes and video jobs running at once.
const MAX_ACTIVE_MEDIA: usize = 16;

// Media cache keys: one place, because the archive looks up what the loaders stored.
fn media_key(tag: u128, parts: impl Hash) -> u128 {
    let mut hash = DefaultHasher::new();
    parts.hash(&mut hash);
    (tag << 64) | u128::from(hash.finish())
}

pub(super) fn photo_key(channel: &EntityId, id: &EntityId, edited_at: Option<i64>) -> u128 {
    media_key(0x7467_7068_6f74_6f00, (channel, id, edited_at))
}

pub(super) fn voice_key(channel: &EntityId, id: &EntityId) -> u128 {
    media_key(0x7467_766f_6963_6500, (channel, id))
}

pub(super) fn video_key(channel: &EntityId, id: &EntityId, edited_at: Option<i64>) -> u128 {
    media_key(0x7467_7669_6465_6f00, (channel, id, edited_at, "video"))
}

/// The still picture and link card of a message, see `decode_post_preview`.
pub(super) fn preview_key(channel: &EntityId, id: &EntityId, edited_at: Option<i64>) -> u128 {
    media_key(u128::from(u64::from_be_bytes(*b"tgpostpv")), (channel, id, edited_at))
}

pub(super) fn avatar_key(photo: i64) -> u128 {
    (0x7467_6176_6174_6172 << 64) | u128::from(photo as u64)
}

impl Actor {
    pub(super) fn start_media(&mut self, request: Request) {
        // Each task may hold a whole file in RAM for up to 15 minutes: cap how many run.
        if self.media.len() >= MAX_ACTIVE_MEDIA {
            reply_unavailable(request, self.live.as_mut(), &self.output, "Идёт слишком много загрузок. Дождитесь окончания");
            return;
        }
        let Some(live) = self.live.as_mut().filter(|live| live.events.is_some()) else {
            reply_disconnected(request, None, &self.output);
            return;
        };
        match request {
            Request::Vote(channel, id, options) => {
                let vote = live.client.vote(&channel, &id, options);
                self.media.spawn(async move { MediaResult::Refreshed(rpc(vote).await) });
            }
            Request::SendSticker(row, sticker) => {
                let send = live.client.send_sticker(&row, sticker);
                self.uploads
                    .insert(row.message.id.clone(), row.message.channel.clone());
                let owner = Owner::Upload(row.message.id.clone());
                self.spawn_owned(owner, async move { MediaResult::Sent(Box::new((row, rpc(send).await))) });
            }
            Request::SendPoll(row, poll) => {
                let send = live.client.send_poll(&row, poll);
                self.uploads
                    .insert(row.message.id.clone(), row.message.channel.clone());
                let owner = Owner::Upload(row.message.id.clone());
                self.spawn_owned(owner, async move { MediaResult::Sent(Box::new((row, rpc(send).await))) });
            }
            Request::SendShared(row, media) => {
                let send = live.client.send_shared(&row, media);
                self.uploads
                    .insert(row.message.id.clone(), row.message.channel.clone());
                let owner = Owner::Upload(row.message.id.clone());
                self.spawn_owned(owner, async move { MediaResult::Sent(Box::new((row, rpc(send).await))) });
            }
            Request::Schedule(row, None, at) => {
                let (id, channel) = (row.message.id, row.message.channel);
                let send =
                    live.client
                        .schedule_text(channel.clone(), row.message.body, row.reply_to, at);
                self.uploads.insert(id.clone(), channel.clone());
                self.spawn_owned(Owner::Upload(id.clone()), async move {
                    MediaResult::Scheduled(id, channel, rpc(send).await)
                });
            }
            request @ (Request::Quiet(_, Some(_))
            | Request::SendMedia(..)
            | Request::Schedule(_, Some(_), _)) => {
                let silent = matches!(&request, Request::Quiet(..));
                let (row, draft, schedule) = match request {
                    Request::Quiet(row, Some(draft)) => (row, draft, None),
                    Request::SendMedia(row, draft) => (row, draft, None),
                    Request::Schedule(row, Some(draft), at) => (row, draft, Some(at)),
                    _ => unreachable!(),
                };
                if !draft.extra.is_empty() && (silent || schedule.is_some()) {
                    self.emit(Response::Saved(
                        row.message.id,
                        row.message.channel,
                        Err("Выберите обычную отправку альбома".into()),
                    ));
                    return;
                }
                let upload = Upload {
                    row,
                    files: std::iter::once((draft.source, draft.filename))
                        .chain(draft.extra)
                        .collect(),
                    as_photo: draft.as_photo,
                    schedule,
                    silent,
                };
                self.uploads.insert(
                    upload.row.message.id.clone(),
                    upload.row.message.channel.clone(),
                );
                if !upload.as_photo {
                    self.spawn_upload(upload);
                    return;
                }
                // Decoding and re-encoding photos takes up to seconds per file and
                // must not stall Telegram updates and other requests on this actor.
                self.spawn_owned(Owner::Upload(upload.row.message.id.clone()), async move {
                    let mut upload = upload;
                    let files = std::mem::take(&mut upload.files);
                    let prepared = tokio::task::spawn_blocking(move || {
                        files
                            .into_iter()
                            .map(|(source, name)| {
                                crate::telegram_media::prepare_photo(source, name)
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|files| files);
                    let result = prepared.map(|files| upload.files = files);
                    MediaResult::Prepared(Box::new((upload, result)))
                });
            }
            Request::FullPhoto(revision, channel, id, revealed) => {
                let edited_at = live
                    .store
                    .chat_message(&id)
                    .ok()
                    .flatten()
                    .and_then(|row| row.edited_at_ms);
                let key = photo_key(&channel, &id, edited_at);
                let cached = if revealed.is_none() {
                    live.store.media().get(key).ok().flatten()
                } else {
                    None
                };
                let photo = live.client.full_photo(&channel, &id, revealed);
                self.cancel_full_photo();
                let slots = self.photo_slots.clone();
                let task = self.media.spawn(async move {
                    let result =
                        load_cached_image(cached, photo, slots, MAX_PHOTO_BYTES, full_photo_buffer)
                            .await;
                    let result =
                        result.map(|(image, bytes)| (image, bytes.filter(|_| revealed.is_none())));
                    MediaResult::Photo(revision, key, result)
                });
                self.full_photo = Some((revision, task));
            }
            Request::Voice(channel, id) => {
                let key = voice_key(&channel, &id);
                let cached = live.store.media().get(key).ok().flatten();
                let remote = live.client.voice_bytes(&channel, &id);
                let slots = self.photo_slots.clone();
                self.media.spawn(async move {
                    MediaResult::Voice(id, key, load_voice(cached, remote, slots).await)
                });
            }
            Request::SendVoice(row, samples, rate) => {
                self.uploads
                    .insert(row.message.id.clone(), row.message.channel.clone());
                self.spawn_owned(Owner::Upload(row.message.id.clone()), async move {
                    let note = tokio::task::spawn_blocking(move || {
                        crate::voice::prepare_note(&samples, rate)
                    })
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|note| note);
                    MediaResult::VoiceEncoded(Box::new((row, note)))
                });
            }
            Request::SendRound(row, encoder, samples, rate) => {
                self.uploads
                    .insert(row.message.id.clone(), row.message.channel.clone());
                self.spawn_owned(Owner::Upload(row.message.id.clone()), async move {
                    let round = tokio::task::spawn_blocking(move || finish_round(*encoder, samples, rate))
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|round| round);
                    MediaResult::RoundEncoded(Box::new((row, round)))
                });
            }
            Request::Video(revision, channel, id, revealed) => {
                // An edit can replace the file, so it changes the key.
                let edited_at = live.store.chat_message(&id).ok().flatten().and_then(|row| row.edited_at_ms);
                let key = video_key(&channel, &id, edited_at);
                let cached = if revealed.is_none() {
                    live.store.media().get(key).ok().flatten()
                } else {
                    None
                };
                let video = live.client.video_bytes(&channel, &id, revealed);
                self.cancel_full_photo();
                let task = self.media.spawn(async move {
                    MediaResult::Video(revision, key, load_video(cached, video, revealed).await)
                });
                self.full_photo = Some((revision, task));
            }
            Request::Story(revision, channel, id, video) => {
                let seen = (!live.ghost).then(|| live.client.read_story(&channel, id));
                let story = live.client.story_bytes(&channel, id);
                let story = async move {
                    let bytes = story.await?;
                    // Apart from this task: closing the viewer must not lose the mark.
                    seen.map(tokio::spawn);
                    Ok(bytes)
                };
                self.cancel_full_photo();
                let slots = self.photo_slots.clone();
                // Stories are gone in a day: nothing is cached, so the key is never used.
                let key = photo_key(&channel, &channel, None);
                let task = self.media.spawn(async move {
                    if video {
                        return MediaResult::Video(revision, key, transfer(story).await.map(|bytes| (bytes, false)));
                    }
                    let photo = load_cached_image(None::<std::io::Empty>, story, slots, MAX_PHOTO_BYTES, full_photo_buffer);
                    MediaResult::Photo(revision, key, photo.await.map(|(image, _)| (image, None)))
                });
                self.full_photo = Some((revision, task));
            }
            #[cfg(not(target_os = "android"))]
            Request::DownloadFile(channel, id, path, revealed) => {
                if self.downloads.contains_key(&path) {
                    self.emit(Response::FileSaved(
                        id,
                        Err("Файл уже скачивается по этому пути".into()),
                    ));
                    return;
                }
                self.downloads.insert(path.clone(), id.clone());
                let download = live
                    .client
                    .download_file(&channel, &id, path.clone(), revealed);
                self.spawn_owned(Owner::Download(path.clone()), async move {
                    MediaResult::Downloaded(id, path, transfer(download).await)
                });
            }
            _ => unreachable!(),
        }
    }

    /// Spawns a media task that holds an `uploads`/`downloads` entry, so a panic can release it.
    pub(super) fn spawn_owned(&mut self, owner: Owner, task: impl Future<Output = MediaResult> + Send + 'static) {
        let task = self.media.spawn(task);
        self.media_owners.insert(task.id(), (owner, task));
    }

    /// Sends each upload's percent when it changed; called on a 100 ms tick.
    pub(super) fn report_progress(&mut self) {
        let uploads = &self.uploads;
        self.upload_progress.retain(|id, _| uploads.contains_key(id));
        let mut changed = Vec::new();
        for (id, (progress, last)) in &mut self.upload_progress {
            if let Some(percent) = progress.percent().filter(|percent| Some(*percent) != *last) {
                *last = Some(percent);
                changed.push(Response::UploadProgress(id.clone(), percent));
            }
        }
        for response in changed {
            self.emit(response);
        }
    }

    /// Stops a row's upload at any stage and tells the UI it was not sent.
    pub(super) fn cancel_upload(&mut self, id: EntityId) {
        let Some(channel) = self.uploads.remove(&id) else { return };
        self.recordings.remove(&id);
        self.upload_progress.remove(&id);
        self.media_owners.retain(|_, (owner, task)| {
            let held = matches!(owner, Owner::Upload(upload) if *upload == id);
            if held {
                task.abort();
            }
            !held
        });
        self.emit(Response::Saved(id, channel, Err("Отправка отменена".into())));
    }

    /// A media task panicked: frees what it held and tells the UI, so a retry works.
    pub(super) fn media_panicked(&mut self, task: tokio::task::Id) {
        match self.media_owners.remove(&task).map(|(owner, _)| owner) {
            Some(Owner::Upload(id)) => {
                if let Some(channel) = self.uploads.remove(&id) {
                    if let Some(recording) = self.recordings.remove(&id) {
                        self.emit(Response::Unsent(channel.clone(), recording));
                    }
                    self.emit(Response::Saved(id, channel, Err("Сбой отправки, повторите".into())));
                }
            }
            #[cfg_attr(target_os = "android", allow(unused_variables))]
            Some(Owner::Download(path)) => {
                #[cfg(not(target_os = "android"))]
                if let Some(id) = self.downloads.remove(&path) {
                    self.emit(Response::FileSaved(id, Err("Сбой скачивания, повторите".into())));
                }
            }
            None => self.emit(Response::Status("Сбой обработки медиа".into())),
        }
    }

    pub(super) fn cancel_full_photo(&mut self) {
        if let Some((_, task)) = self.full_photo.take() {
            task.abort();
        }
    }

    /// Starts the network transfer. The caller has registered the row in `uploads`.
    pub(super) fn spawn_upload(&mut self, upload: Upload) {
        let Some(live) = self.live.as_ref().filter(|live| live.events.is_some()) else {
            self.uploads.remove(&upload.row.message.id);
            reply_disconnected(Request::Send(upload.row), None, &self.output);
            return;
        };
        let Upload {
            row,
            mut files,
            as_photo,
            schedule,
            silent,
        } = upload;
        if files.len() > 1 {
            let progress = Arc::new(napas_telegram::UploadProgress::default());
            let send = live.client.send_album(&row, files, as_photo, progress.clone());
            self.upload_progress.insert(row.message.id.clone(), (progress, None));
            let owner = Owner::Upload(row.message.id.clone());
            self.spawn_owned(owner, async move { MediaResult::Album(Box::new((row, transfer(send).await))) });
            return;
        }
        let Some((source, filename)) = files.pop() else {
            self.uploads.remove(&row.message.id);
            self.emit(Response::Saved(
                row.message.id,
                row.message.channel,
                Err("Нет файла для отправки".into()),
            ));
            return;
        };
        let progress = Arc::new(napas_telegram::UploadProgress::default());
        self.upload_progress.insert(row.message.id.clone(), (progress.clone(), None));
        let send = live.client.send_media(
            &row.message.channel,
            source,
            filename,
            as_photo,
            row.message.body.clone(),
            row.reply_to.as_ref(),
            schedule,
            silent,
            progress,
        );
        self.spawn_owned(Owner::Upload(row.message.id.clone()), async move {
            let result = transfer(send).await;
            if schedule.is_some() {
                MediaResult::Scheduled(row.message.id, row.message.channel, result.map(drop))
            } else {
                MediaResult::Sent(Box::new((row, result)))
            }
        });
    }

    pub(super) fn finish_media(&mut self, result: MediaResult) {
        if let MediaResult::Prepared(prepared) = result {
            let (upload, result) = *prepared;
            match result {
                // The upload was cancelled by a disconnect or logout in the meantime.
                _ if !self.uploads.contains_key(&upload.row.message.id) => {}
                Ok(()) => self.spawn_upload(upload),
                Err(error) => {
                    self.uploads.remove(&upload.row.message.id);
                    self.emit(Response::Saved(
                        upload.row.message.id,
                        upload.row.message.channel,
                        Err(error.into()),
                    ));
                }
            }
            return;
        }
        let (result, encoded) = match result {
            MediaResult::VoiceEncoded(encoded) => {
                let (row, note) = *encoded;
                (None, Some((row, note.map(Encoded::Voice))))
            }
            MediaResult::RoundEncoded(encoded) => {
                let (row, round) = *encoded;
                (None, Some((row, round.map(Encoded::Round))))
            }
            other => (Some(other), None),
        };
        if let Some((row, note)) = encoded {
            if !self.uploads.contains_key(&row.message.id) {
                return;
            }
            let Some(live) = self.live.as_ref().filter(|live| live.events.is_some()) else {
                self.uploads.remove(&row.message.id);
                let recording = match note {
                    Ok(Encoded::Voice(note)) => Some(unsent(note.ogg, VOICE_FILE)),
                    Ok(Encoded::Round(round)) => Some(unsent(round.mp4, ROUND_FILE)),
                    Err(_) => None,
                };
                if let Some(recording) = recording {
                    self.emit(Response::Unsent(row.message.channel.clone(), recording));
                }
                reply_disconnected(Request::Send(row), None, &self.output);
                return;
            };
            match note {
                Ok(Encoded::Voice(note)) => {
                    // The recording exists only here: a failed send hands it back to the composer.
                    self.recordings.insert(row.message.id.clone(), unsent(note.ogg.clone(), VOICE_FILE));
                    let progress = Arc::new(napas_telegram::UploadProgress::default());
                    self.upload_progress.insert(row.message.id.clone(), (progress.clone(), None));
                    let send = live.client.send_voice(
                        &row.message.channel,
                        note,
                        // The body is only the local placeholder, not a caption.
                        String::new(),
                        row.reply_to.as_ref(),
                        progress,
                    );
                    self.spawn_owned(Owner::Upload(row.message.id.clone()), async move {
                        let result = transfer(send).await
                            .map_err(|error| format!("{error}. Запись вернулась во вложения").into());
                        MediaResult::Sent(Box::new((row, result)))
                    });
                }
                Ok(Encoded::Round(round)) => {
                    self.recordings.insert(row.message.id.clone(), unsent(round.mp4.clone(), ROUND_FILE));
                    let progress = Arc::new(napas_telegram::UploadProgress::default());
                    self.upload_progress.insert(row.message.id.clone(), (progress.clone(), None));
                    let send = live.client.send_round(
                        &row.message.channel,
                        round,
                        row.reply_to.as_ref(),
                        progress,
                    );
                    self.spawn_owned(Owner::Upload(row.message.id.clone()), async move {
                        let result = transfer(send).await
                            .map_err(|error| format!("{error}. Запись вернулась во вложения").into());
                        MediaResult::Sent(Box::new((row, result)))
                    });
                }
                Err(error) => {
                    self.uploads.remove(&row.message.id);
                    self.emit(Response::Saved(
                        row.message.id,
                        row.message.channel,
                        Err(error.into()),
                    ));
                }
            }
            return;
        }
        let Some(result) = result else { return };
        let Some(live) = &mut self.live else { return };
        match result {
            MediaResult::Prepared(_)
            | MediaResult::VoiceEncoded(_)
            | MediaResult::RoundEncoded(_) => {
                unreachable!()
            }
            MediaResult::Voice(id, key, result) => {
                let result = result.map(|(samples, bytes)| {
                    if let Some(bytes) = bytes {
                        let _ = live.store.media().put(key, &bytes);
                    }
                    samples
                });
                self.emit(Response::Voice(id, result));
            }
            MediaResult::Refreshed(Ok(message)) => {
                let event = napas_telegram::TelegramEvent::MessageEdited(Arc::new(message));
                if let Err(error) = live.apply_event(event, self.active.then_some(&self.output)) {
                    self.emit(Response::Status(format!("Не удалось обновить опрос: {error}")));
                }
            }
            MediaResult::Refreshed(Err(error)) => {
                self.emit(Response::VoteFailed(format!("Не удалось проголосовать: {error}")));
            }
            MediaResult::Scheduled(id, channel, result) => {
                self.uploads.remove(&id);
                // Scheduled IDs live in a separate namespace and must not enter normal history.
                self.emit(Response::Saved(id, channel, result.map(|()| None)));
            }
            MediaResult::Album(sent) => {
                let (local, result) = *sent;
                self.uploads.remove(&local.message.id);
                match result {
                    Err(e) => self.emit(Response::Saved(
                        local.message.id,
                        local.message.channel,
                        Err(e),
                    )),
                    Ok(rows) if rows.is_empty() => self.emit(Response::Saved(
                        local.message.id,
                        local.message.channel,
                        Ok(None),
                    )),
                    Ok(rows) => {
                        for (i, mut row) in rows.into_iter().enumerate() {
                            let id = if i == 0 {
                                row.reply_preview.clone_from(&local.reply_preview);
                                local.message.id.clone()
                            } else {
                                row.message.id.clone()
                            };
                            live.cache_after_mutation(&row, &self.output);
                            publish(
                                &self.output,
                                Response::Saved(id, local.message.channel.clone(), Ok(Some(row))),
                            );
                        }
                    }
                }
            }
            MediaResult::Sent(sent) => {
                let (local, result) = *sent;
                self.uploads.remove(&local.message.id);
                let unsent = self.recordings.remove(&local.message.id).filter(|_| result.is_err());
                let result = result.map(|mut row| {
                    row.reply_preview.clone_from(&local.reply_preview);
                    live.cache_after_mutation(&row, &self.output);
                    row
                });
                if let Some(draft) = unsent {
                    self.emit(Response::Unsent(local.message.channel.clone(), draft));
                }
                self.emit(Response::Saved(
                    local.message.id,
                    local.message.channel,
                    result.map(Some),
                ));
            }
            MediaResult::Video(revision, key, result) => {
                if self
                    .full_photo
                    .as_ref()
                    .is_none_or(|(current, _)| *current != revision)
                {
                    return;
                }
                self.full_photo = None;
                let result = result.map(|(bytes, cache)| {
                    if cache {
                        let _ = live.store.media().put(key, &bytes);
                    }
                    bytes
                });
                self.emit(Response::Video(revision, result));
            }
            MediaResult::Photo(revision, key, result) => {
                if self
                    .full_photo
                    .as_ref()
                    .is_none_or(|(current, _)| *current != revision)
                {
                    return;
                }
                self.full_photo = None;
                let result = result.map(|(image, bytes)| {
                    if let Some(bytes) = bytes {
                        let _ = live.store.media().put(key, &bytes);
                    }
                    image
                });
                self.emit(Response::FullPhoto(revision, result));
            }
            #[cfg(not(target_os = "android"))]
            MediaResult::Downloaded(id, path, result) => {
                self.downloads.remove(&path);
                self.emit(Response::FileSaved(id, result.map(|()| path)));
            }
        }
    }
}

pub(super) async fn decode_image(
    slot: OwnedSemaphorePermit,
    bytes: Vec<u8>,
    side: u32,
) -> Option<(Option<ImageBuffer>, Vec<u8>)> {
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        (crate::telegram_media::image_buffer(&bytes, side), bytes)
    })
    .await
    .ok()
}

/// Decodes a voice note from the media cache, or downloads it. Returns the
/// downloaded file when it should enter the cache.
/// A recording encoded off the actor thread.
/// A failed recording as a composer attachment; it goes again as a file.
const VOICE_FILE: &str = "Голосовое.ogg";
const ROUND_FILE: &str = "Кружок.mp4";

fn finish_round(encoder: crate::round::RoundEncoder, samples: Vec<f32>, rate: f64) -> Result<napas_telegram::RoundVideo, String> {
    let file = encoder
        .finish(samples, rate)
        .recv_timeout(std::time::Duration::from_secs(120))
        .map_err(|_| "Кодировщик кружка не ответил".to_string())??;
    Ok(napas_telegram::RoundVideo {
        mp4: file.mp4,
        duration: file.duration,
        side: crate::round::SIDE as i32,
    })
}

/// A recording that could not even be queued exists only in this request: it is encoded on its
/// own thread and comes back to the composer as an attachment.
pub(crate) fn hand_back(request: Request, output: ToUISender<Response>) {
    std::thread::spawn(move || {
        let (channel, file) = match request {
            Request::SendVoice(row, samples, rate) => {
                (row.message.channel, crate::voice::prepare_note(&samples, rate).map(|note| unsent(note.ogg, VOICE_FILE)))
            }
            Request::SendRound(row, encoder, samples, rate) => {
                (row.message.channel, finish_round(*encoder, samples, rate).map(|round| unsent(round.mp4, ROUND_FILE)))
            }
            _ => return,
        };
        publish(
            &output,
            match file {
                Ok(file) => Response::Unsent(channel, file),
                Err(error) => Response::Status(format!("Запись не сохранена: {error}")),
            },
        );
    });
}

fn unsent(bytes: Vec<u8>, filename: &str) -> MediaDraft {
    MediaDraft {
        extra: Vec::new(),
        size_bytes: bytes.len() as u64,
        source: napas_telegram::MediaSource::Bytes(bytes.into()),
        filename: filename.into(),
        as_photo: false,
        can_send_as_photo: false,
    }
}

enum Encoded {
    Voice(napas_telegram::VoiceNote),
    Round(napas_telegram::RoundVideo),
}

pub(super) async fn load_voice(
    cached: Option<impl Read + Send + 'static>,
    remote: impl Future<Output = napas_telegram::Result<Vec<u8>>>,
    slots: Arc<Semaphore>,
) -> ChatResult<(Arc<[f32]>, Option<Vec<u8>>)> {
    let limit = napas_telegram::MAX_VOICE_BYTES;
    if let Some(file) = cached {
        let slot = slots.clone().acquire_owned().await?;
        let samples = tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let mut bytes = Vec::new();
            file.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
            (bytes.len() <= limit)
                .then(|| crate::voice::decode_ogg_opus(&bytes).ok())
                .flatten()
        })
        .await?;
        if let Some(samples) = samples {
            return Ok((samples.into(), None));
        }
    }
    let bytes = rpc(remote).await?;
    let slot = slots.acquire_owned().await?;
    let samples = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        crate::voice::decode_ogg_opus(&bytes).map(|samples| (samples.into(), Some(bytes)))
    })
    .await?;
    Ok(samples?)
}

/// Videos up to this size enter the media cache; larger ones would evict
/// hundreds of photos for a single replay.
const CACHED_VIDEO_BYTES: usize = 16 * 1024 * 1024;

/// Reads a video from the media cache, or downloads it.
pub(super) async fn load_video(
    cached: Option<impl Read + Send + 'static>,
    remote: impl Future<Output = napas_telegram::Result<Vec<u8>>>,
    revealed: Option<i64>,
) -> ChatResult<(Vec<u8>, bool)> {
    if let Some(file) = cached {
        let bytes = tokio::task::spawn_blocking(move || {
            let mut bytes = Vec::new();
            file.take(CACHED_VIDEO_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            (!bytes.is_empty() && bytes.len() <= CACHED_VIDEO_BYTES).then_some(bytes)
        })
        .await?;
        if let Some(bytes) = bytes {
            return Ok((bytes, false));
        }
    }
    // Up to 64 MiB: the file transfer limit, not the 20 s RPC limit.
    let bytes = transfer(remote).await?;
    let cache = revealed.is_none() && bytes.len() <= CACHED_VIDEO_BYTES;
    Ok((bytes, cache))
}

pub(super) fn full_photo_buffer(bytes: &[u8]) -> Option<ImageBuffer> {
    crate::telegram_media::image_buffer(bytes, 4096)
}

pub(super) async fn load_cached_image(
    cached: Option<impl Read + Send + 'static>,
    remote: impl Future<Output = napas_telegram::Result<Vec<u8>>>,
    slots: Arc<Semaphore>,
    limit: usize,
    decode: fn(&[u8]) -> Option<ImageBuffer>,
) -> ChatResult<LoadedPhoto> {
    if let Some(file) = cached {
        let slot = slots.clone().acquire_owned().await?;
        let image = tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let mut bytes = Vec::new();
            file.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
            (bytes.len() <= limit).then(|| decode(&bytes)).flatten()
        })
        .await?;
        if let Some(image) = image {
            return Ok((image, None));
        }
    }
    let slot = slots.acquire_owned().await?;
    let bytes = rpc(remote).await?;
    let result = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let image = (bytes.len() <= limit).then(|| decode(&bytes))??;
        Some((image, Some(bytes)))
    })
    .await?;
    result.ok_or_else(|| "Не удалось открыть изображение".into())
}
