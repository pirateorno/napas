use super::*;
use tl::enums::{DialogFilter, InputPeer};

pub enum FolderEdit {
    Create(String, EntityId),
    Rename(i32, String, String),
    Delete(i32, String),
    Membership(i32, String, EntityId, bool),
}

fn title(value: &str) -> Result<tl::enums::TextWithEntities> {
    let text = value.trim();
    if text.is_empty() || text.chars().count() > 12 || text.chars().any(char::is_control) {
        return Err(TelegramError::SettingsRejected);
    }
    Ok(tl::types::TextWithEntities {
        text: text.into(),
        entities: vec![],
    }
    .into())
}

fn new_folder(id: i32, name: &str, peer: InputPeer) -> Result<tl::types::DialogFilter> {
    Ok(tl::types::DialogFilter {
        id,
        title: title(name)?,
        contacts: false,
        non_contacts: false,
        groups: false,
        broadcasts: false,
        bots: false,
        exclude_muted: false,
        exclude_read: false,
        exclude_archived: false,
        title_noanimate: false,
        emoticon: None,
        color: None,
        pinned_peers: vec![],
        include_peers: vec![peer],
        exclude_peers: vec![],
    })
}

fn membership(
    rule: &mut tl::types::DialogFilter,
    own: PeerId,
    peer: InputPeer,
    include: bool,
) -> Result<()> {
    let target = input_peer_id(&peer, Some(own)).ok_or(TelegramError::InvalidId)?;
    let other = |item: &InputPeer| input_peer_id(item, Some(own)) != Some(target);
    rule.exclude_peers.retain(other);
    rule.include_peers.retain(other);
    if include {
        if rule.pinned_peers.iter().all(other) {
            rule.include_peers.push(peer);
        }
    } else {
        rule.pinned_peers.retain(other);
        if rule.contacts || rule.non_contacts || rule.groups || rule.broadcasts || rule.bots {
            rule.exclude_peers.push(peer);
        } else if rule.include_peers.is_empty() && rule.pinned_peers.is_empty() {
            return Err(TelegramError::SettingsRejected);
        }
    }
    Ok(())
}

fn filter_id(filter: &DialogFilter) -> i32 {
    match filter {
        DialogFilter::Default => 0,
        DialogFilter::Filter(rule) => rule.id,
        DialogFilter::Chatlist(rule) => rule.id,
    }
}

// Like TDLib DialogFilter::set_dialog_is_pinned, move the peer between lists.
// Compare peer IDs, since access hashes and the representation of Self may differ.
fn move_pin(filter: &mut DialogFilter, peer: InputPeer, own: PeerId, pinned: bool) -> Result<bool> {
    let target = input_peer_id(&peer, Some(own)).ok_or(TelegramError::InvalidId)?;
    let matches = |candidate: &InputPeer| input_peer_id(candidate, Some(own)) == Some(target);
    let (pins, included) = match filter {
        DialogFilter::Filter(rule) if !rule.exclude_peers.iter().any(matches) => {
            (&mut rule.pinned_peers, &mut rule.include_peers)
        }
        DialogFilter::Chatlist(rule)
            if rule
                .pinned_peers
                .iter()
                .chain(&rule.include_peers)
                .any(matches) =>
        {
            (&mut rule.pinned_peers, &mut rule.include_peers)
        }
        _ => return Err(TelegramError::SettingsRejected),
    };
    if pins.iter().any(matches) == pinned {
        return Ok(false);
    }
    if pinned {
        included.retain(|item| !matches(item));
        pins.insert(0, peer);
    } else {
        pins.retain(|item| !matches(item));
        if !included.iter().any(matches) {
            included.push(peer);
        }
    }
    Ok(true)
}

// ID 0 marks All chats. Keep its position even if it lies between custom folders.
fn swap_folders(mut order: Vec<i32>, first: i32, second: i32) -> Result<Vec<i32>> {
    let custom: Vec<_> = order.iter().copied().filter(|&id| id != 0).collect();
    if !custom.windows(2).any(|pair| pair == [first, second])
        || first == second
        || order.iter().collect::<HashSet<_>>().len() != order.len()
    {
        return Err(TelegramError::SettingsRejected);
    }
    let a = order.iter().position(|&id| id == first).unwrap();
    let b = order.iter().position(|&id| id == second).unwrap();
    order.swap(a, b);
    if !order.contains(&0) {
        order.insert(0, 0);
    }
    Ok(order)
}

impl TelegramClient {
    pub async fn edit_folder(&self, edit: FolderEdit) -> Result<()> {
        let filters = self.current_filters().await?;
        let (id, filter) = match edit {
            FolderEdit::Create(name, channel) => {
                let id = (2..=255)
                    .find(|id| filters.iter().all(|item| filter_id(item) != *id))
                    .ok_or(TelegramError::SettingsRejected)?;
                let peer = self.peer_ref(&channel).await?;
                (
                    id,
                    Some(DialogFilter::Filter(new_folder(id, &name, peer.into())?)),
                )
            }
            change => {
                let (id, old_name) = match &change {
                    FolderEdit::Rename(id, old, _)
                    | FolderEdit::Delete(id, old)
                    | FolderEdit::Membership(id, old, ..) => (*id, old),
                    FolderEdit::Create(..) => unreachable!(),
                };
                let Some(DialogFilter::Filter(mut rule)) = filters
                    .into_iter()
                    .find(|item| id >= 2 && filter_id(item) == id)
                else {
                    return Err(TelegramError::SettingsRejected);
                };
                let tl::enums::TextWithEntities::Entities(current) = &rule.title;
                if &current.text != old_name {
                    return Err(TelegramError::SettingsRejected);
                }
                let updated = match change {
                    FolderEdit::Rename(_, _, name) => {
                        rule.title = title(&name)?;
                        Some(DialogFilter::Filter(rule))
                    }
                    FolderEdit::Membership(_, _, channel, include) => {
                        let peer = self.peer_ref(&channel).await?;
                        membership(&mut rule, self.account.id(), peer.into(), include)?;
                        Some(DialogFilter::Filter(rule))
                    }
                    FolderEdit::Delete(..) => None,
                    FolderEdit::Create(..) => unreachable!(),
                };
                (id, updated)
            }
        };
        if !self
            .client
            .invoke(&tl::functions::messages::UpdateDialogFilter { id, filter })
            .await?
        {
            return Err(TelegramError::SettingsRejected);
        }
        Ok(())
    }

    pub async fn swap_folders(&self, first: i32, second: i32) -> Result<()> {
        let filters = self.current_filters().await?;
        let order = swap_folders(filters.iter().map(filter_id).collect(), first, second)?;
        if !self
            .client
            .invoke(&tl::functions::messages::UpdateDialogFiltersOrder { order })
            .await?
        {
            return Err(TelegramError::SettingsRejected);
        }
        Ok(())
    }

    async fn current_filters(&self) -> Result<Vec<DialogFilter>> {
        let tl::enums::messages::DialogFilters::Filters(result) = self
            .client
            .invoke(&tl::functions::messages::GetDialogFilters {})
            .await?;
        Ok(result.filters)
    }

    pub async fn set_folder_pin(
        &self,
        folder: i32,
        channel: &EntityId,
        pinned: bool,
    ) -> Result<()> {
        let peer = self.peer_ref(channel).await?;
        let mut filter = self
            .current_filters()
            .await?
            .into_iter()
            .find(|item| folder > 0 && filter_id(item) == folder)
            .ok_or(TelegramError::SettingsRejected)?;
        if move_pin(&mut filter, peer.into(), self.account.id(), pinned)?
            && !self
                .client
                .invoke(&tl::functions::messages::UpdateDialogFilter {
                    id: folder,
                    filter: Some(filter),
                })
                .await?
        {
            return Err(TelegramError::SettingsRejected);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_membership_preserves_rules_and_refuses_empty_manual_folders() {
        assert!(title("  ").is_err());
        assert!(title("1234567890123").is_err());
        assert!(title("абвгдеёжзийк").is_ok());
        let own = PeerId::user(2).unwrap();
        let chat: InputPeer = tl::types::InputPeerChat { chat_id: 8 }.into();
        let mut rule = new_folder(3, "Работа", InputPeer::PeerSelf).unwrap();
        membership(&mut rule, own, chat.clone(), true).unwrap();
        membership(&mut rule, own, chat.clone(), true).unwrap();
        assert_eq!(rule.include_peers.len(), 2);
        membership(&mut rule, own, chat.clone(), false).unwrap();
        assert!(rule.exclude_peers.is_empty());
        assert!(membership(&mut rule.clone(), own, InputPeer::PeerSelf, false).is_err());
        rule.groups = true;
        rule.pinned_peers.push(chat.clone());
        membership(&mut rule, own, chat.clone(), false).unwrap();
        assert!(rule.pinned_peers.is_empty() && rule.groups);
        assert_eq!(rule.exclude_peers.len(), 1);
        membership(&mut rule, own, chat, true).unwrap();
        assert!(rule.exclude_peers.is_empty());
    }

    #[test]
    fn reorder_keeps_all_chats_in_place_and_rejects_stale_neighbors() {
        assert_eq!(swap_folders(vec![2, 0, 4, 5], 2, 4).unwrap(), [4, 0, 2, 5]);
        assert_eq!(swap_folders(vec![2, 3], 2, 3).unwrap(), [0, 3, 2]);
        for order in [vec![2, 3, 4], vec![4, 2], vec![2, 4, 4], vec![2]] {
            assert!(swap_folders(order, 2, 4).is_err());
        }
        assert!(swap_folders(vec![0, 2], 0, 2).is_err());
    }

    #[test]
    fn folder_pin_moves_one_member_and_preserves_shared_folder_settings() {
        let own = PeerId::user(11).unwrap();
        let me = InputPeer::PeerSelf;
        let other: InputPeer = tl::types::InputPeerChat { chat_id: 8 }.into();
        let mut filter = DialogFilter::Chatlist(tl::types::DialogFilterChatlist {
            id: 7,
            has_my_invites: true,
            title_noanimate: true,
            title: tl::types::TextWithEntities {
                text: "Работа".into(),
                entities: vec![],
            }
            .into(),
            emoticon: None,
            color: Some(2),
            pinned_peers: vec![other.clone()],
            include_peers: vec![me.clone()],
        });
        let user = tl::types::InputPeerUser {
            user_id: 11,
            access_hash: 0,
        }
        .into();
        assert!(move_pin(&mut filter, user, own, true).unwrap());
        assert!(!move_pin(&mut filter, me.clone(), own, true).unwrap());
        let DialogFilter::Chatlist(rule) = &filter else {
            unreachable!()
        };
        assert!(rule.include_peers.is_empty());
        assert_eq!(input_peer_id(&rule.pinned_peers[0], Some(own)), Some(own));
        assert!(move_pin(&mut filter, me, own, false).unwrap());
        let DialogFilter::Chatlist(rule) = &filter else {
            unreachable!()
        };
        assert_eq!(rule.pinned_peers.len(), 1);
        assert_eq!(rule.include_peers.len(), 1);
        assert!(rule.has_my_invites && rule.title_noanimate && rule.color == Some(2));
        let missing = tl::types::InputPeerChat { chat_id: 7 }.into();
        assert!(move_pin(&mut filter, missing, own, true).is_err());
        assert!(move_pin(&mut DialogFilter::Default, other, own, true).is_err());
    }
}
