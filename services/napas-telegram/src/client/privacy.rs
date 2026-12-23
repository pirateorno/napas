//! Who sees what (account.getPrivacy / setPrivacy) and the default notifications per chat type.
//!
//! Rule order and the "first option wins, none means Nobody" reading follow tdesktop's
//! `api/api_user_privacy.cpp`.

use std::collections::HashMap;

use grammers_client::tl;

use super::TelegramClient;
use crate::{Result, TelegramError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrivacyKey {
    Phone,
    LastSeen,
    Photo,
    Forwards,
    Calls,
    Invites,
    About,
}

impl PrivacyKey {
    pub const ALL: [Self; 7] = [
        Self::Phone,
        Self::LastSeen,
        Self::Photo,
        Self::Forwards,
        Self::Calls,
        Self::Invites,
        Self::About,
    ];

    fn input(self) -> tl::enums::InputPrivacyKey {
        use tl::enums::InputPrivacyKey as Key;
        match self {
            Self::Phone => Key::PhoneNumber,
            Self::LastSeen => Key::StatusTimestamp,
            Self::Photo => Key::ProfilePhoto,
            Self::Forwards => Key::Forwards,
            Self::Calls => Key::PhoneCall,
            Self::Invites => Key::ChatInvite,
            Self::About => Key::About,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrivacyOption {
    Everyone,
    Contacts,
    Nobody,
}

/// The base option and how many people or chats are exceptions to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrivacyRule {
    pub option: PrivacyOption,
    pub allowed: usize,
    pub denied: usize,
}

fn option_of(rule: &tl::enums::PrivacyRule) -> Option<PrivacyOption> {
    use tl::enums::PrivacyRule as R;
    match rule {
        R::PrivacyValueAllowAll => Some(PrivacyOption::Everyone),
        R::PrivacyValueAllowContacts => Some(PrivacyOption::Contacts),
        R::PrivacyValueDisallowAll => Some(PrivacyOption::Nobody),
        _ => None,
    }
}

pub(crate) fn rule_from_tl(rules: &[tl::enums::PrivacyRule]) -> PrivacyRule {
    use tl::enums::PrivacyRule as R;
    let mut rule = PrivacyRule {
        option: rules.iter().find_map(option_of).unwrap_or(PrivacyOption::Nobody),
        allowed: 0,
        denied: 0,
    };
    for raw in rules {
        match raw {
            R::PrivacyValueAllowUsers(list) => rule.allowed += list.users.len(),
            R::PrivacyValueAllowChatParticipants(list) => rule.allowed += list.chats.len(),
            R::PrivacyValueDisallowUsers(list) => rule.denied += list.users.len(),
            R::PrivacyValueDisallowChatParticipants(list) => rule.denied += list.chats.len(),
            _ => {}
        }
    }
    rule
}

/// The rules to send: every exception kept as is, the base option replaced (and moved last,
/// since the server reads rules in order). Fails rather than drop an exception it cannot name.
pub(crate) fn rules_to_input(
    rules: &[tl::enums::PrivacyRule],
    hashes: &HashMap<i64, i64>,
    option: PrivacyOption,
) -> Result<Vec<tl::enums::InputPrivacyRule>> {
    use tl::enums::{InputPrivacyRule as I, PrivacyRule as R};
    let input_users = |ids: &[i64]| -> Result<Vec<tl::enums::InputUser>> {
        ids.iter()
            .map(|&user_id| {
                let access_hash = *hashes.get(&user_id).ok_or(TelegramError::UnknownPeer)?;
                Ok(tl::enums::InputUser::User(tl::types::InputUser { user_id, access_hash }))
            })
            .collect()
    };
    let mut input = Vec::with_capacity(rules.len() + 1);
    for rule in rules {
        input.push(match rule {
            R::PrivacyValueAllowAll
            | R::PrivacyValueAllowContacts
            | R::PrivacyValueDisallowAll
            | R::PrivacyValueAllowCloseFriends => continue,
            R::PrivacyValueDisallowContacts => I::InputPrivacyValueDisallowContacts,
            R::PrivacyValueAllowPremium => I::InputPrivacyValueAllowPremium,
            R::PrivacyValueAllowBots => I::InputPrivacyValueAllowBots,
            R::PrivacyValueDisallowBots => I::InputPrivacyValueDisallowBots,
            R::PrivacyValueAllowUsers(list) => {
                I::InputPrivacyValueAllowUsers(tl::types::InputPrivacyValueAllowUsers {
                    users: input_users(&list.users)?,
                })
            }
            R::PrivacyValueDisallowUsers(list) => {
                I::InputPrivacyValueDisallowUsers(tl::types::InputPrivacyValueDisallowUsers {
                    users: input_users(&list.users)?,
                })
            }
            R::PrivacyValueAllowChatParticipants(list) => I::InputPrivacyValueAllowChatParticipants(
                tl::types::InputPrivacyValueAllowChatParticipants { chats: list.chats.clone() },
            ),
            R::PrivacyValueDisallowChatParticipants(list) => {
                I::InputPrivacyValueDisallowChatParticipants(
                    tl::types::InputPrivacyValueDisallowChatParticipants { chats: list.chats.clone() },
                )
            }
        });
    }
    input.push(match option {
        PrivacyOption::Everyone => I::InputPrivacyValueAllowAll,
        PrivacyOption::Contacts => I::InputPrivacyValueAllowContacts,
        PrivacyOption::Nobody => I::InputPrivacyValueDisallowAll,
    });
    Ok(input)
}

/// The account-wide notification default of one chat type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyScope {
    Users,
    Chats,
    Broadcasts,
}

impl NotifyScope {
    pub const ALL: [Self; 3] = [Self::Users, Self::Chats, Self::Broadcasts];

    fn input(self) -> tl::enums::InputNotifyPeer {
        match self {
            Self::Users => tl::enums::InputNotifyPeer::InputNotifyUsers,
            Self::Chats => tl::enums::InputNotifyPeer::InputNotifyChats,
            Self::Broadcasts => tl::enums::InputNotifyPeer::InputNotifyBroadcasts,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifyDefault {
    pub muted: bool,
    pub previews: bool,
}

impl Default for NotifyDefault {
    fn default() -> Self {
        Self { muted: false, previews: true }
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64)
}

impl TelegramClient {
    /// The current rule of every key in [`PrivacyKey::ALL`].
    pub fn privacy(&self) -> impl Future<Output = Result<Vec<(PrivacyKey, PrivacyRule)>>> + use<> {
        let client = self.client.clone();
        async move {
            let mut out = Vec::with_capacity(PrivacyKey::ALL.len());
            for key in PrivacyKey::ALL {
                let tl::enums::account::PrivacyRules::Rules(rules) = client
                    .invoke(&tl::functions::account::GetPrivacy { key: key.input() })
                    .await?;
                out.push((key, rule_from_tl(&rules.rules)));
            }
            Ok(out)
        }
    }

    /// Changes the base option of a key, keeping its exceptions; returns the server's rule.
    pub fn set_privacy(
        &self,
        key: PrivacyKey,
        option: PrivacyOption,
    ) -> impl Future<Output = Result<PrivacyRule>> + use<> {
        let client = self.client.clone();
        async move {
            let tl::enums::account::PrivacyRules::Rules(current) = client
                .invoke(&tl::functions::account::GetPrivacy { key: key.input() })
                .await?;
            let hashes = current
                .users
                .iter()
                .filter_map(|user| match user {
                    tl::enums::User::User(user) => Some((user.id, user.access_hash?)),
                    tl::enums::User::Empty(_) => None,
                })
                .collect();
            let rules = rules_to_input(&current.rules, &hashes, option)?;
            let tl::enums::account::PrivacyRules::Rules(saved) = client
                .invoke(&tl::functions::account::SetPrivacy { key: key.input(), rules })
                .await?;
            Ok(rule_from_tl(&saved.rules))
        }
    }

    pub fn notify_defaults(
        &self,
    ) -> impl Future<Output = Result<Vec<(NotifyScope, NotifyDefault)>>> + use<> {
        let client = self.client.clone();
        async move {
            let mut out = Vec::with_capacity(NotifyScope::ALL.len());
            for scope in NotifyScope::ALL {
                let tl::enums::PeerNotifySettings::Settings(settings) = client
                    .invoke(&tl::functions::account::GetNotifySettings { peer: scope.input() })
                    .await?;
                out.push((
                    scope,
                    NotifyDefault {
                        muted: settings.mute_until.is_some_and(|until| i64::from(until) > unix_now()),
                        previews: settings.show_previews.unwrap_or(true),
                    },
                ));
            }
            Ok(out)
        }
    }

    /// Mutes or unmutes a chat type and toggles its previews; sounds and stories stay as they were.
    pub fn set_notify_default(
        &self,
        scope: NotifyScope,
        value: NotifyDefault,
    ) -> impl Future<Output = Result<()>> + use<> {
        let client = self.client.clone();
        async move {
            let tl::enums::PeerNotifySettings::Settings(previous) = client
                .invoke(&tl::functions::account::GetNotifySettings { peer: scope.input() })
                .await?;
            let updated = client
                .invoke(&tl::functions::account::UpdateNotifySettings {
                    peer: scope.input(),
                    settings: tl::enums::InputPeerNotifySettings::Settings(
                        tl::types::InputPeerNotifySettings {
                            show_previews: Some(value.previews),
                            silent: previous.silent,
                            mute_until: mute_until(previous.mute_until, value.muted, unix_now()),
                            sound: previous.other_sound,
                            stories_muted: previous.stories_muted,
                            stories_hide_sender: previous.stories_hide_sender,
                            stories_sound: previous.stories_other_sound,
                        },
                    ),
                })
                .await?;
            if !updated {
                return Err(TelegramError::SettingsRejected);
            }
            Ok(())
        }
    }
}

/// The new end of the silence; a temporary one keeps its time when only something else changes.
fn mute_until(previous: Option<i32>, muted: bool, now: i64) -> Option<i32> {
    let was_muted = previous.is_some_and(|until| i64::from(until) > now);
    if was_muted == muted { previous } else { Some(if muted { i32::MAX } else { 0 }) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tl::enums::{InputPrivacyRule as I, PrivacyRule as R};

    #[test]
    fn a_temporary_silence_keeps_its_end() {
        assert_eq!(mute_until(Some(200), true, 100), Some(200));
        assert_eq!(mute_until(Some(200), false, 100), Some(0));
        assert_eq!(mute_until(Some(50), true, 100), Some(i32::MAX));
        assert_eq!(mute_until(None, false, 100), None);
    }

    #[test]
    fn first_option_wins_and_exceptions_are_counted() {
        let rules = [
            R::PrivacyValueAllowUsers(tl::types::PrivacyValueAllowUsers { users: vec![1, 2] }),
            R::PrivacyValueDisallowChatParticipants(tl::types::PrivacyValueDisallowChatParticipants {
                chats: vec![7],
            }),
            R::PrivacyValueAllowContacts,
            R::PrivacyValueDisallowAll,
        ];
        assert_eq!(
            rule_from_tl(&rules),
            PrivacyRule { option: PrivacyOption::Contacts, allowed: 2, denied: 1 }
        );
        // No option at all reads as Nobody, like tdesktop.
        assert_eq!(rule_from_tl(&[]).option, PrivacyOption::Nobody);
    }

    #[test]
    fn setting_an_option_keeps_exceptions_and_puts_the_option_last() {
        let rules = [
            R::PrivacyValueAllowAll,
            R::PrivacyValueDisallowUsers(tl::types::PrivacyValueDisallowUsers { users: vec![5] }),
            R::PrivacyValueAllowBots,
        ];
        let input = rules_to_input(&rules, &HashMap::from([(5, 55)]), PrivacyOption::Nobody).unwrap();
        assert_eq!(input.len(), 3);
        assert!(matches!(&input[0], I::InputPrivacyValueDisallowUsers(list)
            if matches!(list.users.as_slice(), [tl::enums::InputUser::User(u)] if u.user_id == 5 && u.access_hash == 55)));
        assert!(matches!(input[1], I::InputPrivacyValueAllowBots));
        assert!(matches!(input[2], I::InputPrivacyValueDisallowAll));
        // An exception without an access hash is refused, not silently dropped.
        assert!(rules_to_input(&rules, &HashMap::new(), PrivacyOption::Everyone).is_err());
    }
}
