use super::*;

impl Monos {
    pub(crate) fn search_conversations(&self) -> Vec<Entity<Conversation>> {
        self.chats
            .values()
            .chain(self.running.values().map(|r| &r.view))
            .cloned()
            .collect()
    }
    pub(crate) fn open_search_session(
        &mut self,
        session: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Conversation>> {
        let mono = self.roster.of_session(session)?;
        let id = mono.id.clone();
        let thread = mono.thread_of_session(session).map(str::to_owned);
        if let Some(thread) = thread
            && let Some(mono) = self.roster.get_mut(&id)
        {
            mono.select_thread(&thread);
        }
        self.open(&id, window, cx);
        self.selected_chat(&id)
    }
}
