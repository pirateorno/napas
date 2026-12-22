use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write},
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};

use crate::DialogState;
use grammers_session::{
    BoxFuture, Session, SessionData,
    types::{ChannelState, DcOption, PeerId, PeerInfo, UpdateState, UpdatesState},
};
use serde::{Deserialize, Serialize};

const VERSION: u8 = 1;

#[derive(Clone, Serialize, Deserialize)]
struct State {
    version: u8,
    #[serde(default)]
    api_id: Option<i32>,
    home_dc: i32,
    dc_options: HashMap<i32, DcOption>,
    peers: HashMap<PeerId, PeerInfo>,
    updates: UpdatesState,
    #[serde(skip)]
    deferred: Vec<ChannelState>,
    #[serde(default)]
    dialog_states: HashMap<PeerId, DialogState>,
    /// When the file was last written, and whether memory holds changes since then.
    #[serde(skip)]
    written_at: Option<std::time::Instant>,
    #[serde(skip)]
    pending: bool,
}

/// Update checkpoints and dialog flags closer together than this are merged into one write
/// (a full serialize + seal + fsync each). Keys, DCs and the account are always written at once.
const MERGE_WRITES: std::time::Duration = std::time::Duration::from_secs(5);

impl Default for State {
    fn default() -> Self {
        let defaults = SessionData::default();
        Self {
            version: VERSION,
            api_id: None,
            home_dc: defaults.home_dc,
            dc_options: defaults.dc_options,
            peers: defaults.peer_infos,
            updates: defaults.updates_state,
            deferred: Vec::new(),
            dialog_states: HashMap::new(),
            written_at: None,
            pending: false,
        }
    }
}

impl State {
    fn cache_peers(&mut self, peers: Vec<PeerInfo>) {
        for peer in peers {
            self.peers
                .entry(peer.id())
                .and_modify(|stored| {
                    stored.extend_info(&peer);
                })
                .or_insert(peer);
        }
    }
}

/// grammers session data stored without a second copy of SQLite in the process.
pub(crate) struct FileSession {
    path: PathBuf,
    state: Mutex<State>,
}

impl FileSession {
    pub(crate) fn api_id(&self) -> io::Result<Option<i32>> {
        Ok(self.state()?.api_id)
    }

    pub(crate) fn bind_api_id(&self, api_id: i32) -> io::Result<()> {
        let mut state = self.state()?;
        if state.api_id == Some(api_id) {
            return Ok(());
        }
        let mut next = state.clone();
        next.api_id = Some(api_id);
        self.commit(&mut state, next)
    }

    pub(crate) fn open(path: PathBuf) -> io::Result<Self> {
        // Holds the MTProto auth keys: sealed with the vault key like the rest of the profile.
        let state = match fs::read(&path).and_then(|bytes| napas_core::vault::unseal(&path, bytes)) {
            Ok(bytes) => {
                let state: State = sonic_rs::from_slice(&bytes).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "invalid Telegram session file")
                })?;
                if state.version != VERSION {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "unsupported Telegram session version",
                    ));
                }
                state
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => State::default(),
            Err(error) => return Err(error),
        };
        Ok(Self {
            path,
            state: Mutex::new(state),
        })
    }

    pub(crate) fn clear_account(&self) -> io::Result<()> {
        let mut state = self.state()?;
        if !state.peers.values().any(is_self) && state.dialog_states.is_empty() {
            return Ok(());
        }
        let mut next = state.clone();
        next.peers.clear();
        next.updates = UpdatesState::default();
        next.deferred.clear();
        next.dialog_states.clear();
        for dc in next
            .dc_options
            .values_mut()
            .filter(|dc| dc.id != next.home_dc)
        {
            dc.auth_key = None;
        }
        self.commit(&mut state, next)
    }

    pub(crate) fn dialog_states(&self) -> io::Result<HashMap<PeerId, DialogState>> {
        Ok(self.state()?.dialog_states.clone())
    }

    pub(crate) fn can_delete_messages(&self, peer: PeerId) -> io::Result<bool> {
        Ok(self.state()?.dialog_states.get(&peer).is_some_and(|s| s.can_delete_messages))
    }

    pub(crate) fn replace_dialog_states(
        &self,
        dialogs: HashMap<PeerId, DialogState>,
    ) -> io::Result<()> {
        let mut state = self.state()?;
        if state.dialog_states == dialogs {
            return Ok(());
        }
        let mut next = state.clone();
        next.dialog_states = dialogs;
        self.commit_soon(&mut state, next)
    }

    fn state(&self) -> io::Result<MutexGuard<'_, State>> {
        self.state
            .lock()
            .map_err(|_| io::Error::other("Telegram session lock poisoned"))
    }

    /// Like `commit`, but a write right after another one waits: memory has it now, the file
    /// gets it with the next write or on drop. A crash loses at most a few seconds of update
    /// cursors, which Telegram then sends again (no data, only a re-fetch).
    fn commit_soon(&self, state: &mut State, next: State) -> io::Result<()> {
        if state.written_at.is_some_and(|at| at.elapsed() < MERGE_WRITES) {
            *state = next;
            state.pending = true;
            return Ok(());
        }
        self.commit(state, next)
    }

    fn commit(&self, state: &mut State, mut next: State) -> io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(
            self.path
                .parent()
                .unwrap_or_else(|| std::path::Path::new(".")),
        )?;
        let json = zeroize::Zeroizing::new(sonic_rs::to_vec(&next).map_err(io::Error::other)?);
        file.write_all(&napas_core::vault::seal(&self.path, &json)?)?;
        file.as_file().sync_all()?;
        file.persist(&self.path).map_err(|error| error.error)?;
        next.written_at = Some(std::time::Instant::now());
        next.pending = false;
        *state = next;
        Ok(())
    }
}

impl Drop for FileSession {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock()
            && state.pending
        {
            let next = state.clone();
            if let Err(error) = self.commit(&mut state, next) {
                eprintln!("telegram.session: last checkpoint not written: {error}");
            }
        }
    }
}

impl Session for FileSession {
    type Error = io::Error;

    fn home_dc_id(&self) -> io::Result<i32> {
        Ok(self.state()?.home_dc)
    }

    fn set_home_dc_id(&self, dc_id: i32) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move {
            let mut state = self.state()?;
            let mut next = state.clone();
            next.home_dc = dc_id;
            self.commit(&mut state, next)
        })
    }

    fn dc_option(&self, dc_id: i32) -> io::Result<Option<DcOption>> {
        Ok(self.state()?.dc_options.get(&dc_id).cloned())
    }

    fn set_dc_option(&self, dc_option: &DcOption) -> BoxFuture<'_, io::Result<()>> {
        let dc = dc_option.clone();
        Box::pin(async move {
            let mut state = self.state()?;
            let mut next = state.clone();
            next.dc_options.insert(dc.id, dc);
            self.commit(&mut state, next)
        })
    }

    fn peer(&self, peer: PeerId) -> BoxFuture<'_, io::Result<Option<PeerInfo>>> {
        Box::pin(async move {
            let state = self.state()?;
            if peer == PeerId::self_user() {
                Ok(state.peers.values().find(|peer| is_self(peer)).cloned())
            } else {
                Ok(state.peers.get(&peer).cloned())
            }
        })
    }

    fn cache_peer(&self, peer: PeerInfo) -> BoxFuture<'_, io::Result<()>> {
        self.cache_peers(vec![peer])
    }

    fn cache_peers(&self, peers: Vec<PeerInfo>) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move {
            let mut state = self.state()?;
            // Persist the logged-in account immediately. Cache other peers with the next checkpoint.
            if peers
                .iter()
                .any(|peer| is_self(peer) && state.peers.get(&peer.id()) != Some(peer))
            {
                let mut next = state.clone();
                next.cache_peers(peers);
                self.commit(&mut state, next)
            } else {
                state.cache_peers(peers);
                Ok(())
            }
        })
    }

    fn updates_state(&self) -> BoxFuture<'_, io::Result<UpdatesState>> {
        Box::pin(async move {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            Ok(self.state()?.catch_up_state(now))
        })
    }

    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move {
            let mut state = self.state()?;
            match update {
                UpdateState::All(updates) => {
                    let mut next = state.clone();
                    next.sync_updates(updates);
                    self.commit_soon(&mut state, next)?;
                }
                UpdateState::Primary { pts, date, seq } => {
                    state.updates.pts = pts;
                    state.updates.date = date;
                    state.updates.seq = seq;
                }
                UpdateState::Secondary { qts } => state.updates.qts = qts,
                UpdateState::Channel { id, pts } => {
                    state.updates.channels.retain(|channel| channel.id != id);
                    state.updates.channels.push(ChannelState { id, pts });
                }
            }
            Ok(())
        })
    }
}

/// Channels whose missed updates are fetched one by one at startup.
const CATCH_UP_CHANNELS: usize = 16;

const LONG_OFFLINE_SECONDS: u64 = 3600;

impl State {
    fn catch_up_state(&mut self, now: u64) -> UpdatesState {
        let mut state = self.updates.clone();
        // grammers fetches differences serially before delivering live updates.
        // Keep short reconnects fast, but replay every known channel after an hour.
        self.deferred.clear();
        if now.saturating_sub(state.date.max(0) as u64) < LONG_OFFLINE_SECONDS {
            let skip = state.channels.len().saturating_sub(CATCH_UP_CHANNELS);
            self.deferred.extend(state.channels.drain(..skip));
        }
        state
    }

    fn sync_updates(&mut self, mut updates: UpdatesState) {
        // grammers returns only the cursors it loaded or learned during this session.
        if !self.deferred.is_empty() {
            let known: HashSet<_> = updates.channels.iter().map(|c| c.id).collect();
            let skipped = self.deferred.drain(..).filter(|c| !known.contains(&c.id));
            // Skipped ones go last: the next quick reconnect catches up the tail, so every channel
            // gets its turn instead of the same 16 each time.
            updates.channels.extend(skipped);
        }
        self.updates = updates;
    }
}

fn is_self(peer: &PeerInfo) -> bool {
    matches!(
        peer,
        PeerInfo::User {
            is_self: Some(true),
            ..
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_reconnect_preserves_cursors_for_full_catch_up() {
        let mut session = State::default();
        session.updates.date = 100;
        session.updates.channels = (0..40).map(|id| ChannelState { id, pts: 1 }).collect();
        let mut quick = session.catch_up_state(100 + LONG_OFFLINE_SECONDS - 1);
        let kept: Vec<_> = quick.channels.iter().map(|channel| channel.id).collect();
        assert_eq!(kept, (24..40).collect::<Vec<_>>());
        quick.channels.push(ChannelState { id: 3, pts: 7 });
        session.sync_updates(quick);
        // The next quick reconnect takes the channels skipped last time.
        let next = session.clone().catch_up_state(100 + LONG_OFFLINE_SECONDS - 1);
        assert_eq!(next.channels.iter().map(|c| c.id).collect::<Vec<_>>(), (8..24).collect::<Vec<_>>());
        let full = session.catch_up_state(100 + LONG_OFFLINE_SECONDS);
        assert_eq!(full.channels.len(), 40);
        assert_eq!(full.channels.iter().find(|c| c.id == 3).unwrap().pts, 7);
        assert_eq!(full.channels.iter().map(|c| c.id).collect::<HashSet<_>>().len(), 40);
    }

    #[test]
    fn close_checkpoints_merge_and_drop_writes_the_last_one() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("telegram.session");
        let session = FileSession::open(path.clone()).unwrap();
        session.replace_dialog_states(HashMap::from([(PeerId::user(1).unwrap(), DialogState::default())])).unwrap();
        let first = std::fs::read(&path).unwrap();
        session.replace_dialog_states(HashMap::from([(PeerId::user(2).unwrap(), DialogState::default())])).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), first, "the second write waits");
        drop(session);
        let reopened = FileSession::open(path).unwrap();
        assert!(reopened.dialog_states().unwrap().contains_key(&PeerId::user(2).unwrap()));
    }

    /// Cost of one checkpoint with a big account: 5000 peers, 300 channels, 2000 dialogs.
    /// `cargo test --release -p napas-telegram measure_commit -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn measure_commit() {
        let directory = tempfile::tempdir().unwrap();
        let session = FileSession::open(directory.path().join("telegram.session")).unwrap();
        let mut state = session.state().unwrap();
        for id in 0..5000 {
            state.cache_peers(vec![PeerInfo::User {
                id,
                auth: Some(grammers_session::types::PeerAuth::from_hash(id * 7)),
                bot: Some(false),
                is_self: Some(false),
            }]);
        }
        state.updates.channels = (0..300).map(|id| ChannelState { id, pts: 1000 }).collect();
        let template = state.clone();
        let runs = 50;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            session.commit(&mut state, template.clone()).unwrap();
        }
        let per = started.elapsed() / runs;
        let bytes = std::fs::metadata(directory.path().join("telegram.session")).unwrap().len();
        println!("MEASURE commit: {per:?} per checkpoint, file {} KiB", bytes / 1024);
    }
}
