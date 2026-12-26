//! The media archive and other slow work on the account's store.
//!
//! The actor thread owns the store it serves events from. Everything slow (encryption, whole files,
//! VACUUM, the board's wide queries) runs on one more thread with a connection of its own, one job
//! after another, so an answer never overtakes the work asked for before it.

use super::*;
use crate::chat_worker::ArchivedFile;

/// A file is held in RAM whole while it is sealed.
const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;
/// Waiting jobs: enough for a chat cleared of hundreds of messages at once.
const QUEUE: usize = 512;

type Work = Box<dyn FnOnce(ChatResult<&StorageEngine>) + Send>;
type Cached = Box<dyn Read + Send>;

pub(super) struct Archivist {
    queue: std::sync::mpsc::SyncSender<Option<(PathBuf, Work)>>,
    thread: Option<std::thread::JoinHandle<()>>,
    output: ToUISender<Response>,
    downloads: Arc<Semaphore>,
}

impl Archivist {
    pub(super) fn new(output: ToUISender<Response>) -> Self {
        let (queue, jobs) = std::sync::mpsc::sync_channel::<Option<(PathBuf, Work)>>(QUEUE);
        let thread = std::thread::spawn(move || {
            let mut open: Option<(PathBuf, StorageEngine)> = None;
            while let Ok(Some((folder, work))) = jobs.recv() {
                if open.as_ref().is_none_or(|(current, _)| *current != folder) {
                    open = None;
                    match StorageEngine::open(&folder, MEDIA_BUDGET) {
                        Ok(store) => open = Some((folder, store)),
                        Err(error) => {
                            work(Err(error.into()));
                            continue;
                        }
                    }
                }
                if let Some((_, store)) = &open {
                    work(Ok(store));
                }
            }
        });
        Self { queue, thread: Some(thread), output, downloads: Arc::new(Semaphore::new(2)) }
    }

    /// `folder` is the account's, named by its id.
    pub(super) fn jobs(&self, folder: PathBuf) -> Jobs {
        Jobs { queue: self.queue.clone(), folder, output: self.output.clone(), downloads: self.downloads.clone() }
    }
}

impl Drop for Archivist {
    /// Finishes what is queued: the caller may clear or lock this store next. The end is a message
    /// because tasks still being cancelled can hold a `Jobs`.
    fn drop(&mut self) {
        let _ = self.queue.send(None);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Clone)]
pub(super) struct Jobs {
    queue: std::sync::mpsc::SyncSender<Option<(PathBuf, Work)>>,
    folder: PathBuf,
    output: ToUISender<Response>,
    /// Pinned media being downloaded, each up to 64 MiB in RAM.
    downloads: Arc<Semaphore>,
}

impl Jobs {
    /// Sends to the UI whichever service is open.
    pub(super) fn publish(&self, response: Response) {
        publish(&self.output, response);
    }

    fn send(&self, work: Work) {
        use std::sync::mpsc::TrySendError;
        if let Err(TrySendError::Full(Some((_, work))) | TrySendError::Disconnected(Some((_, work)))) =
            self.queue.try_send(Some((self.folder.clone(), work)))
        {
            work(Err("Архив занят, повторите позже".into()));
        }
    }

    /// Runs `work` on the archive thread and always sends its answer.
    fn run<T: 'static>(
        &self,
        answer: impl FnOnce(ChatResult<T>) -> Response + Send + 'static,
        work: impl FnOnce(&StorageEngine) -> ChatResult<T> + Send + 'static,
    ) {
        let output = self.output.clone();
        self.send(Box::new(move |store| publish(&output, answer(store.and_then(work)))));
    }

    /// Keeps a cached file nobody asked for: a failure is only logged.
    fn copy(&self, name: String, reason: &'static str, read: impl FnOnce() -> Option<Vec<u8>> + Send + 'static) {
        self.send(Box::new(move |store| {
            let kept = store.and_then(|store| {
                if let Some(bytes) = read() {
                    store.archive_put(&name, is_image(&bytes), &bytes, reason)?;
                }
                Ok(())
            });
            if let Err(error) = kept {
                eprintln!("archive: {error}");
            }
        }));
    }

    fn put(&self, store: &StorageEngine, message: Option<EntityId>, name: String, bytes: &[u8]) -> ChatResult<ArchivedFile> {
        let image = is_image(bytes);
        let blob = store.archive_put(&name, image, bytes, "board")?;
        let account = self.folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Ok(ArchivedFile { message, name, size: bytes.len() as u64, image, blob, account })
    }

    fn keep_file(&self, path: PathBuf) {
        let jobs = self.clone();
        self.run(Response::Archived, move |store| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if !std::fs::metadata(&path)?.is_file() {
                return Err(format!("«{name}» не файл").into());
            }
            let file = std::fs::File::open(&path)?;
            let mut bytes = Vec::new();
            // The file may grow while it is read, so the length alone is not enough.
            if file.metadata()?.len() <= MAX_FILE_BYTES {
                file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
            }
            if bytes.len() as u64 > MAX_FILE_BYTES || (bytes.is_empty() && std::fs::metadata(&path)?.len() > 0) {
                return Err(format!("«{name}» больше {} МиБ", MAX_FILE_BYTES >> 20).into());
            }
            jobs.put(store, None, name, &bytes)
        });
    }
}

/// What the board can draw as a picture.
fn is_image(bytes: &[u8]) -> bool {
    use image::ImageFormat::{Jpeg, Png, WebP};
    matches!(image::guess_format(bytes), Ok(Jpeg | Png | WebP))
}

fn read_cached(file: Cached) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    // The media cache holds no file above its own budget.
    file.take(MEDIA_BUDGET).read_to_end(&mut bytes).ok()?;
    (!bytes.is_empty()).then_some(bytes)
}

fn read_preview(file: Cached) -> Option<Vec<u8>> {
    live::decode_post_preview(&read_cached(file)?)?.image.filter(|image| !image.is_empty())
}

/// A small copy must not pass for the original.
fn preview_name(name: &str) -> String {
    format!("Превью {name}")
}

enum Media {
    Photo,
    Video,
    Voice,
    Gif(i64),
    Sticker(i64),
    Document,
}

/// A stored message's media, its file name, and the id that opens it if it is a spoiler.
fn media_of(row: &ChatMessage) -> Option<(Media, String, Option<i64>)> {
    let file = row.message.attachments.first()?;
    let remote = file.id.remote.as_str();
    let mime = file.content_type.as_deref().unwrap_or_default();
    let spoiler = remote.strip_prefix("spoiler:").and_then(|rest| rest.split(':').next()?.parse().ok());
    let media = if let Some(id) = remote.strip_prefix("sticker:") {
        Media::Sticker(id.parse().ok()?)
    } else if let Some(id) = live::gif_document(&row.message) {
        Media::Gif(id)
    } else if row.voice_duration.is_some() {
        Media::Voice
    } else if remote.ends_with(":photo") || matches!(mime, "image/jpeg" | "image/png" | "image/webp") {
        Media::Photo
    } else if remote.ends_with(":round") || mime.starts_with("video/") {
        Media::Video
    } else {
        Media::Document
    };
    Some((media, file.filename.clone(), spoiler))
}

impl Live {
    /// The cached file of a message and its cached small preview.
    fn cached_media(&mut self, row: &ChatMessage, media: &Media) -> (Option<Cached>, Option<Cached>) {
        let (channel, id, edited) = (&row.message.channel, &row.message.id, row.edited_at_ms);
        let key = match media {
            Media::Photo => Some(photo_key(channel, id, edited)),
            Media::Video => Some(video_key(channel, id, edited)),
            Media::Voice => Some(voice_key(channel, id)),
            Media::Gif(document) => Some(live::gif_key(*document)),
            Media::Sticker(_) | Media::Document => None,
        };
        let cache = self.store.media();
        let mut open = |key| Some(Box::new(cache.get(key).ok()??) as Cached);
        (key.and_then(&mut open), open(preview_key(channel, id, edited)))
    }

    /// Keeps what the cache still has of a message about to change or go; never downloads.
    pub(super) fn archive_copy(&mut self, row: &ChatMessage, reason: &'static str) {
        // Opened spoilers are not cached either: they are kept only when pinned by hand.
        let Some((media, name, None)) = media_of(row) else { return };
        match self.cached_media(row, &media) {
            (Some(file), _) => self.jobs.copy(name, reason, move || read_cached(file)),
            (None, Some(file)) => self.jobs.copy(preview_name(&name), reason, move || read_preview(file)),
            (None, None) => {}
        }
    }

    /// Keeps the cached avatars that `states` replaces.
    pub(super) fn archive_avatars(&mut self, states: &HashMap<EntityId, DialogState>) {
        for (channel, state) in states {
            // `None` is an unknown photo and 0 is no photo: neither is a change of one.
            let old = self.dialog_states.get(channel).and_then(|old| old.photo_id).filter(|old| *old != 0);
            if let (Some(old), Some(new)) = (old, state.photo_id)
                && old != new
                && let Ok(Some(file)) = self.store.media().get(avatar_key(old))
            {
                self.jobs.copy(format!("Аватар {}.jpg", channel.remote), "avatar", move || read_cached(Box::new(file)));
            }
        }
    }

    /// Keeps the media of a pinned message: the original if it can be had, else its preview.
    fn archive_media(&mut self, id: EntityId, tasks: &mut JoinSet<Option<(u128, Vec<u8>)>>) -> ChatResult<()> {
        let row = self.store.chat_message(&id)?.ok_or("Сообщение не сохранено")?;
        let (media, name, spoiler) = media_of(&row).ok_or("В сообщении нет вложения")?;
        let (original, preview) = self.cached_media(&row, &media);
        let channel = row.message.channel;
        let remote: Option<StickerDownload> = if row.deleted_at_ms.is_some() || self.events.is_none() {
            None
        } else {
            match media {
                Media::Photo => Some(Box::pin(self.client.full_photo(&channel, &id, spoiler))),
                Media::Video => Some(Box::pin(self.client.video_bytes(&channel, &id, spoiler))),
                Media::Voice => Some(Box::pin(self.client.voice_bytes(&channel, &id))),
                Media::Gif(_) => Some(Box::pin(self.client.gif_bytes(&channel, &id, spoiler))),
                Media::Sticker(document) => Some(Box::pin(self.client.sticker_bytes(channel, id.clone(), document))),
                // shortcut: napas-telegram gives other documents only as a plain file on disk, which
                // may not be left beside a sealed profile; add a bytes download there to keep them.
                Media::Document => return Err("Такие документы пока не сохраняются в архив".into()),
            }
        };
        let jobs = self.jobs.clone();
        tasks.spawn(async move {
            let slot = jobs.downloads.clone().acquire_owned().await.ok();
            let mut name = name;
            let mut result: ChatResult<Vec<u8>> = Err("Вложения нет в кэше, а скачать его нельзя".into());
            if let Some(file) = original
                && let Ok(Some(bytes)) = tokio::task::spawn_blocking(move || read_cached(file)).await
            {
                result = Ok(bytes);
            } else if let Some(remote) = remote {
                result = transfer(remote).await;
            }
            if result.is_err()
                && let Some(file) = preview
                && let Ok(Some(bytes)) = tokio::task::spawn_blocking(move || read_preview(file)).await
            {
                name = preview_name(&name);
                result = Ok(bytes);
            }
            let keeper = jobs.clone();
            jobs.run(Response::Archived, move |store| {
                // Held until the bytes are on disk, so waiting downloads do not pile up in RAM.
                let _slot = slot;
                keeper.put(store, Some(id), name, &result?)
            });
            None
        });
        Ok(())
    }
}

impl Actor {
    pub(super) fn archive_request(&mut self, request: Request) {
        let Some(live) = &mut self.live else {
            if self.reconnect_at.is_some() {
                reply_disconnected(request, None, &self.output);
            } else {
                refuse(request, &self.output);
            }
            return;
        };
        let jobs = live.jobs.clone();
        match request {
            Request::Intersections(people) => {
                jobs.run(Response::Intersections, move |store| Ok(store.intersections(&people)?));
            }
            Request::Timeline(people, since) => jobs.run(Response::Timeline, move |store| {
                let mut rows = Vec::new();
                for person in people {
                    let events = store.timeline(&person, since)?;
                    rows.push((person, events));
                }
                Ok(rows)
            }),
            Request::ArchiveFile(path) => jobs.keep_file(path),
            // Not among the previews: leaving the tab must not cancel what was pinned.
            Request::ArchiveMedia(id) => {
                if let Err(error) = live.archive_media(id, &mut self.actions) {
                    jobs.publish(Response::Archived(Err(error)));
                }
            }
            Request::ArchiveRead(blob) => {
                let asked = blob.clone();
                jobs.run(move |result| Response::ArchiveRead(asked, result), move |store| Ok(store.archive_get(&blob)?));
            }
            Request::ArchiveSize => jobs.run(Response::ArchiveSize, |store| Ok(store.archive_size()?)),
            Request::Vacuum => {
                let (done, finished) = oneshot::channel::<()>();
                self.vacuum = Some(finished);
                jobs.run(Response::Vacuumed, move |store| {
                    let _done = done;
                    Ok(store.vacuum()?)
                });
            }
            _ => {}
        }
    }

    /// Waits for a running compaction; the connection to Telegram stays alive meanwhile.
    pub(super) async fn finish_vacuum(&mut self) {
        if let Some(finished) = &mut self.vacuum {
            let _ = finished.await;
            self.vacuum = None;
        }
    }
}

#[cfg(all(test, windows, feature = "fixture-preview"))]
#[path = "../../../../../services/napas-telegram/tests/fake/mod.rs"]
#[allow(dead_code, clippy::duplicate_mod)]
mod fake;

#[cfg(test)]
mod tests {
    use super::*;
    use makepad_widgets::ToUIReceiver;

    /// The first answer `pick` accepts.
    #[track_caller]
    fn wait<T>(answers: &ToUIReceiver<Response>, mut pick: impl FnMut(Response) -> Option<T>) -> T {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            assert!(std::time::Instant::now() < deadline, "no answer");
            match answers.try_recv() {
                Ok(response) => {
                    let response = if let Response::Telegram(inner) = response { *inner } else { response };
                    if let Some(found) = pick(response) {
                        return found;
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    fn archived(response: Response) -> Option<ChatResult<ArchivedFile>> {
        if let Response::Archived(result) = response { Some(result) } else { None }
    }

    fn size(response: Response) -> Option<ChatResult<u64>> {
        if let Response::ArchiveSize(result) = response { Some(result) } else { None }
    }

    #[test]
    fn dropped_files_and_cached_copies_are_kept_in_order() {
        let folder = tempfile::tempdir().unwrap();
        let answers = ToUIReceiver::default();
        let archivist = Archivist::new(answers.sender());
        let jobs = archivist.jobs(folder.path().join("42"));
        let path = folder.path().join("чек.png");
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nrest").unwrap();
        jobs.keep_file(path.clone());
        let file = wait(&answers, archived).unwrap();
        assert_eq!((file.name.as_str(), file.size, file.image, file.account.as_str()), ("чек.png", 12, true, "42"));

        std::fs::File::create(&path).unwrap().set_len(MAX_FILE_BYTES + 1).unwrap();
        jobs.keep_file(path);
        assert!(wait(&answers, archived).err().unwrap().to_string().contains("больше"));
        jobs.keep_file(folder.path().into());
        assert!(wait(&answers, archived).is_err());

        // The size asked for after a copy already counts it.
        jobs.copy("a.jpg".into(), "deleted", || Some(b"photo".to_vec()));
        jobs.run(Response::ArchiveSize, |store| Ok(store.archive_size()?));
        assert_eq!(wait(&answers, size).unwrap(), 17);
    }

    #[test]
    fn a_signed_out_account_still_answers() {
        let folder = tempfile::tempdir().unwrap();
        let answers = ToUIReceiver::default();
        let (requests, worker) = crate::chat_worker::start_worker(
            answers.sender(),
            folder.path().into(),
            Passport::default(),
            [true, false],
        );
        requests.send(Request::Vacuum).unwrap();
        requests.send(Request::ArchiveSize).unwrap();
        let vacuumed = |response| if let Response::Vacuumed(result) = response { Some(result) } else { None };
        assert!(wait(&answers, vacuumed).is_err());
        assert!(wait(&answers, size).is_err());
        drop(requests);
        worker.join().unwrap();
    }

    #[cfg(all(windows, feature = "fixture-preview"))]
    #[test]
    fn pinned_media_is_downloaded_into_the_archive() {
        let folder = tempfile::tempdir().unwrap();
        let server = fake::Fake::start();
        server.sign_in(&folder.path().join("telegram"));
        let answers = ToUIReceiver::default();
        let (requests, worker) = crate::chat_worker::start_at(answers.sender(), folder.path().into());
        let id = |remote: String| EntityId { service: service(), remote };
        let friend = id(fake::FRIEND.to_string());
        requests.send(Request::Select(crate::chat_worker::Service::Telegram)).unwrap();
        wait(&answers, |response| match response {
            Response::Dialogs(snapshot) => snapshot.channels.iter().any(|chat| chat.id == friend).then_some(()),
            _ => None,
        });
        requests.send(Request::Open(1, friend.clone(), None, false)).unwrap();
        wait(&answers, |response| matches!(response, Response::HistorySynced(1)).then_some(()));

        // Discord is open from here on: the board works all the same.
        requests.send(Request::Select(crate::chat_worker::Service::Discord)).unwrap();
        for number in [103, 105, 106, 110] {
            let message = id(format!("message:{number}"));
            requests.send(Request::ArchiveMedia(message.clone())).unwrap();
            let file = wait(&answers, archived).unwrap();
            assert_eq!((file.message, file.size), (Some(message), 4), "{number}");
            requests.send(Request::ArchiveRead(file.blob.clone())).unwrap();
            let bytes = wait(&answers, |response| match response {
                Response::ArchiveRead(blob, result) if blob == file.blob => Some(result),
                _ => None,
            });
            assert_eq!(bytes.unwrap(), b"DATA");
        }
        // Text has nothing to keep.
        requests.send(Request::ArchiveMedia(id("message:101".into()))).unwrap();
        assert!(wait(&answers, archived).is_err());
        requests.send(Request::ArchiveSize).unwrap();
        assert_eq!(wait(&answers, size).unwrap(), 4);
        drop(requests);
        worker.join().unwrap();
    }
}
