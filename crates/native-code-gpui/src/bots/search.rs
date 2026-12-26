use super::*;

impl Bots {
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
        let bot = self.roster.of_session(session)?;
        let id = bot.id.clone();
        let thread = bot.thread_of_session(session).map(str::to_owned);
        if let Some(thread) = thread
            && let Some(bot) = self.roster.get_mut(&id)
        {
            bot.select_thread(&thread);
        }
        self.open(&id, window, cx);
        self.selected_chat(&id)
    }
}
