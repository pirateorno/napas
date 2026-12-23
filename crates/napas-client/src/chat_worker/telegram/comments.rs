//! Comments under channel posts. A post's comments are a reply thread in the
//! channel's discussion group, opened as a chat of its own like a forum topic
//! (`<group>:topic:<root>`, with the channel as its parent).

use napas_telegram::split_topic;

use super::*;

impl Live {
    /// Opens a post's comments: lists the thread and answers with its chat.
    pub(super) async fn open_comments(
        &mut self,
        channel: EntityId,
        post: EntityId,
        output: &ToUISender<Response>,
    ) -> Response {
        match rpc(self.client.open_comments(&channel, &post)).await {
            Ok((thread, read)) => {
                let id = thread.id.clone();
                self.comments.insert(id.clone(), (thread, read));
                // Only this thread's count is fresh; the others may have been read since they were opened.
                self.snapshot.read_states.retain(|known| known.channel != id);
                self.list_comments();
                if let Err(error) = self.store.replace_client_state(&service(), &self.snapshot) {
                    publish(output, Response::Status(format!("Ошибка кэша: {error}")));
                }
                publish(output, Response::Dialogs(Box::new(self.snapshot.clone())));
                Response::CommentsOpened(id, post)
            }
            Err(error) => action_error("открыть комментарии", error.as_ref()),
        }
    }

    /// Puts the opened comment threads into the snapshot, after a dialog
    /// refresh replaced it. Threads of channels that left the list go too.
    pub(super) fn list_comments(&mut self) {
        let listed: HashSet<EntityId> = self
            .snapshot
            .channels
            .iter()
            .map(|channel| channel.id.clone())
            .collect();
        self.comments.retain(|_, (thread, _)| {
            thread
                .parent
                .as_ref()
                .is_some_and(|parent| listed.contains(parent))
        });
        let snapshot = &mut self.snapshot;
        for (thread, read) in self.comments.values() {
            match snapshot
                .channels
                .iter_mut()
                .find(|channel| channel.id == thread.id)
            {
                Some(channel) => *channel = thread.clone(),
                None => snapshot.channels.push(thread.clone()),
            }
            if !snapshot.read_states.iter().any(|known| known.channel == thread.id) {
                snapshot.read_states.push(read.clone());
            }
        }
    }

    pub(super) fn is_comments(&self, channel: &EntityId) -> bool {
        self.comments.contains_key(channel)
    }

    /// Files a new group message under the open comment thread it answers,
    /// so comments arrive live while the thread is on screen.
    pub(super) fn route_comment(&self, row: &mut ChatMessage, thread: Option<i32>) {
        let Some(open) = self.channel.as_ref().filter(|open| self.is_comments(open)) else {
            return;
        };
        if let (Some((group, root)), Some(thread)) = (split_topic(open), thread)
            && group == row.message.channel
            && root == thread
        {
            row.message.channel = open.clone();
        }
    }
}
