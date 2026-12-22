//! File uploads that count the bytes handed to Telegram, for a progress bar.

use std::{
    io,
    pin::Pin,
    sync::atomic::{AtomicU64, Ordering},
    task::{Context, Poll},
};

use grammers_client::media::Uploaded;
use tokio::io::{AsyncRead, ReadBuf};

use super::*;

/// Bytes of an outgoing message's files read for upload, out of their total.
#[derive(Debug, Default)]
pub struct UploadProgress {
    sent: AtomicU64,
    total: AtomicU64,
}

impl UploadProgress {
    /// Whole percent done; `None` until the size is known.
    pub fn percent(&self) -> Option<u8> {
        let total = self.total.load(Ordering::Relaxed);
        let sent = self.sent.load(Ordering::Relaxed).min(total);
        (total > 0).then(|| (sent * 100 / total) as u8)
    }

    pub(crate) fn add_total(&self, bytes: u64) {
        self.total.fetch_add(bytes, Ordering::Relaxed);
    }
}

/// The size `upload` will read from a source.
pub(crate) async fn source_size(source: &MediaSource) -> io::Result<u64> {
    match source {
        MediaSource::Path(path) => Ok(tokio::fs::metadata(path).await?.len()),
        MediaSource::Bytes(bytes) => Ok(bytes.len() as u64),
    }
}

/// `Client::upload_file` / `upload_stream` that adds every read byte to `progress`.
// shortcut: counts bytes read, which runs up to 4 parts (2 MiB) ahead of the network; exact
// progress needs grammers' upload loop copied here.
pub(crate) async fn upload(
    client: &Client,
    source: MediaSource,
    name: String,
    progress: &UploadProgress,
) -> io::Result<Uploaded> {
    match source {
        MediaSource::Path(path) => {
            let file = tokio::fs::File::open(&path).await?;
            let size = file.metadata().await?.len() as usize;
            let name = path
                .file_name()
                .map_or(name, |name| name.to_string_lossy().into_owned());
            let mut stream = Counted { inner: file, progress };
            client.upload_stream(&mut stream, size, name).await
        }
        MediaSource::Bytes(bytes) => {
            let mut stream = Counted { inner: bytes.as_ref(), progress };
            client.upload_stream(&mut stream, bytes.len(), name).await
        }
    }
}

pub(crate) async fn upload_bytes(
    client: &Client,
    bytes: &[u8],
    name: &str,
    progress: &UploadProgress,
) -> io::Result<Uploaded> {
    progress.add_total(bytes.len() as u64);
    let mut stream = Counted { inner: bytes, progress };
    client.upload_stream(&mut stream, bytes.len(), name.into()).await
}

struct Counted<'a, R> {
    inner: R,
    progress: &'a UploadProgress,
}

impl<R: AsyncRead + Unpin> AsyncRead for Counted<'_, R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let poll = Pin::new(&mut self.inner).poll_read(cx, buf);
        let read = buf.filled().len() - before;
        self.progress.sent.fetch_add(read as u64, Ordering::Relaxed);
        poll
    }
}

#[tokio::test]
async fn counted_reads_add_up_to_the_total() {
    use tokio::io::AsyncReadExt as _;
    let progress = UploadProgress::default();
    assert_eq!(progress.percent(), None);
    let data = [7u8; 1000];
    progress.add_total(data.len() as u64);
    let mut stream = Counted { inner: &data[..], progress: &progress };
    let mut part = [0u8; 250];
    stream.read_exact(&mut part).await.unwrap();
    assert_eq!(progress.percent(), Some(25));
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).await.unwrap();
    assert_eq!(progress.percent(), Some(100));
}
