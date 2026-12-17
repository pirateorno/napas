use std::{
    collections::HashMap,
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
    #[serde(default)]
    dialog_states: HashMap<PeerId, DialogState>,
}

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
            dialog_states: HashMap::new(),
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
        let state = match fs::read(&path).and_then(napas_core::vault::unseal) {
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
        self.commit(&mut state, next)
    }

    fn state(&self) -> io::Result<MutexGuard<'_, State>> {
        self.state
            .lock()
            .map_err(|_| io::Error::other("Telegram session lock poisoned"))
    }

    fn commit(&self, state: &mut State, next: State) -> io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(
            self.path
                .parent()
                .unwrap_or_else(|| std::path::Path::new(".")),
        )?;
        let json = zeroize::Zeroizing::new(sonic_rs::to_vec(&next).map_err(io::Error::other)?);
        file.write_all(&napas_core::vault::seal(&json)?)?;
        file.as_file().sync_all()?;
        file.persist(&self.path).map_err(|error| error.error)?;
        *state = next;
        Ok(())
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
        Box::pin(async move { Ok(catch_up_state(&self.state()?.updates)) })
    }

    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move {
            let mut state = self.state()?;
            match update {
                UpdateState::All(updates) => {
                    let mut next = state.clone();
                    next.updates = updates;
                    self.commit(&mut state, next)?;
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

/// The update state grammers starts from. grammers asks for the difference of
/// every channel it knows, one request after another, before it hands over a
/// single live update: with hundreds of channels new messages arrive a minute
/// late. Only the channels that changed last are caught up; the dialog refresh
/// that follows every connect brings the latest message of all the others.
fn catch_up_state(updates: &UpdatesState) -> UpdatesState {
    let mut state = updates.clone();
    // `set_update_state` moves a channel to the end whenever its pts changes.
    let skip = state.channels.len().saturating_sub(CATCH_UP_CHANNELS);
    state.channels.drain(..skip);
    state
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
    fn catches_up_only_the_channels_that_changed_last() {
        let mut updates = UpdatesState {
            pts: 7,
            ..UpdatesState::default()
        };
        updates.channels = (0..40).map(|id| ChannelState { id, pts: 1 }).collect();
        let state = catch_up_state(&updates);
        assert_eq!(state.pts, 7);
        let kept: Vec<_> = state.channels.iter().map(|channel| channel.id).collect();
        assert_eq!(kept, (24..40).collect::<Vec<_>>());
        updates.channels.truncate(3);
        assert_eq!(catch_up_state(&updates).channels.len(), 3);
    }
}
