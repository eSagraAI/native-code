//! The Email app view: a three-pane mail client (folders, message list,
//! reading pane) on top of `native_code_core::email`, plus the compose
//! surface. Every service call is blocking, so all of them run on the
//! background executor and apply their result with a generation counter
//! that discards stale answers, like the Inbox does.
mod compose;
mod model;
mod ui;

#[cfg(test)]
pub(crate) use model::{LIST_WIDTH, SIDEBAR_WIDTH};
pub(crate) use model::{Selection, SmartFolder, unread_badge_label};

use crate::{
    input::{self, Input},
    theme::*,
};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, ListAlignment,
    ListState, ScrollHandle, Subscription, Window, px,
};
use native_code_core::email::{
    self, AccountStatus, Avatar, EmailEvent, EmailService, EventPoll, FLAG_FLAGGED, FLAG_SEEN,
    FolderView, LiveStatus, MessageDetail, MessageSummary, NO_SUCH_MESSAGE_ERROR, Rule,
    SpecialFolder,
};
use std::collections::HashMap;
use std::sync::Arc;

/// Rows requested per page; "Load more" grows the limit by this step.
const PAGE_SIZE: usize = 100;

pub(crate) enum Event {
    Close,
    /// Empty states link to Settings → Email to add an account or rules.
    OpenSettings,
}

pub(crate) struct Email {
    focus: FocusHandle,
    service: Option<Arc<EmailService>>,
    accounts: Vec<AccountStatus>,
    account_id: Option<String>,
    folders: Vec<FolderView>,
    selection: Selection,
    messages: Vec<MessageSummary>,
    /// Total rows matching the current query (ignoring the page limit).
    total_messages: i64,
    /// Current page limit for the message list (grows with "Load more").
    page_limit: usize,
    #[cfg(test)]
    rows_built: std::cell::Cell<usize>,
    selected: Option<i64>,
    detail: Option<MessageDetail>,
    rules: Vec<Rule>,
    search: Entity<Input>,
    list: ListState,
    read_scroll: ScrollHandle,
    loading: bool,
    loaded: bool,
    detail_loading: bool,
    body_loading: bool,
    syncing: bool,
    acting: bool,
    error: Option<String>,
    detail_error: Option<String>,
    notice: Option<String>,
    generation: u64,
    detail_generation: u64,
    active: bool,
    /// Messages whose remote images the user asked to see (persisted via the
    /// service; this set mirrors the persisted state for the open session).
    show_images: std::collections::HashSet<i64>,
    images_loading: std::collections::HashSet<i64>,
    /// Resolved avatars keyed by sender address, so list renders never
    /// re-derive initials/colors or re-check the disk cache per frame.
    avatars: HashMap<String, Avatar>,
    /// Senders whose avatar photo download is in flight.
    avatar_loading: std::collections::HashSet<String>,
    compose: Option<compose::Compose>,
    move_menu_open: bool,
    /// Inline "delete permanently?" confirmation in the Trash view.
    confirm_delete: bool,
    /// Background sync status per account, from service status events and
    /// each refresh.
    live_statuses: HashMap<String, LiveStatus>,
    event_task: Option<gpui::Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Event> for Email {}
impl Focusable for Email {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Email {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut input = Input::field("Filter messages", "Filter messages", content(0.4), cx);
            input.set_font_size(12.);
            input
        });
        let subscriptions = vec![cx.subscribe(&search, |this, _, _: &input::Changed, cx| {
            this.reload_list(cx);
        })];
        let mut this = Self {
            focus: cx.focus_handle(),
            service: email::global(),
            accounts: Vec::new(),
            account_id: None,
            folders: Vec::new(),
            selection: Selection::Smart(SmartFolder::Inbox),
            messages: Vec::new(),
            total_messages: 0,
            page_limit: PAGE_SIZE,
            #[cfg(test)]
            rows_built: std::cell::Cell::new(0),
            selected: None,
            detail: None,
            rules: Vec::new(),
            search,
            list: ListState::new(0, ListAlignment::Top, px(320.)),
            read_scroll: ScrollHandle::new(),
            loading: false,
            loaded: false,
            detail_loading: false,
            body_loading: false,
            syncing: false,
            acting: false,
            error: None,
            detail_error: None,
            notice: None,
            generation: 0,
            detail_generation: 0,
            active: false,
            show_images: Default::default(),
            images_loading: Default::default(),
            avatars: HashMap::new(),
            avatar_loading: Default::default(),
            compose: None,
            move_menu_open: false,
            confirm_delete: false,
            live_statuses: HashMap::new(),
            event_task: None,
            _subscriptions: subscriptions,
        };
        // Live sync is independent of this view; while the view is open it
        // listens for new mail and background status changes and refreshes
        // reactively without making the user press Refresh.
        if let Some(service) = this.service.clone() {
            let mut events = service.subscribe_events();
            let task = cx.spawn(async move |this, cx| {
                loop {
                    match events.recv().await {
                        EventPoll::Event(event) => {
                            if this
                                .update(cx, |this, cx| this.on_service_event(event, cx))
                                .is_err()
                            {
                                break;
                            }
                        }
                        EventPoll::Lagged => {
                            if this
                                .update(cx, |this, cx| {
                                    if this.active && !this.syncing {
                                        this.refresh(cx);
                                    }
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                        EventPoll::Closed => break,
                        EventPoll::Empty => {}
                    }
                }
            });
            this.event_task = Some(task);
        }
        this.refresh(cx);
        this
    }

    /// Applies one service event. Mailbox changes triggered by our own
    /// manual sync are skipped because `sync()` already refreshes on
    /// completion; background pushes refresh the open view immediately.
    fn on_service_event(&mut self, event: EmailEvent, cx: &mut Context<Self>) {
        match event {
            EmailEvent::Status { account_id, status } => {
                self.live_statuses.insert(account_id, status);
                cx.notify();
            }
            EmailEvent::Mailbox { account_id, .. } => {
                if self.active
                    && !self.syncing
                    && self.account_id.as_deref() == Some(account_id.as_str())
                {
                    self.refresh(cx);
                }
            }
            EmailEvent::Accounts => {
                if self.active && !self.acting && !self.syncing {
                    self.refresh(cx);
                }
            }
            EmailEvent::Local { .. } => {
                // This view's own actions already reconcile their state on
                // completion; the Shell badge uses Local independently.
            }
        }
    }

    pub(crate) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.refresh(cx);
        }
        cx.notify();
    }

    fn service(&self) -> Option<Arc<EmailService>> {
        self.service.clone()
    }

    /// Pre-resolves avatars for every visible message so list renders never
    /// touch the disk cache or re-derive colors mid-frame. Also kicks off
    /// background photo downloads for senders not yet cached.
    fn prefetch_avatars(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.service() else {
            return;
        };
        let Some(account_id) = self.account_id.clone() else {
            return;
        };
        let mut download = Vec::new();
        for message in &self.messages {
            Self::prefetch_one_avatar(
                &service,
                &account_id,
                &mut self.avatars,
                &mut self.avatar_loading,
                &mut download,
                &message.from_name,
                &message.from_addr,
            );
        }
        self.start_avatar_downloads(download, service, cx);
    }

    /// Resolves (and queues a download for) one sender avatar, unless it is
    /// already resolved. Used for list rows and for the open message's
    /// sender so the reading pane header always gets a photo.
    #[allow(clippy::too_many_arguments)]
    fn prefetch_one_avatar(
        service: &Arc<EmailService>,
        account_id: &str,
        avatars: &mut HashMap<String, Avatar>,
        loading: &mut std::collections::HashSet<String>,
        download: &mut Vec<(String, String)>,
        name: &str,
        address: &str,
    ) {
        if address.trim().is_empty() {
            return;
        }
        let key = address.to_ascii_lowercase();
        if avatars.contains_key(&key) {
            return;
        }
        let avatar = service.resolve_avatar(account_id, name, address);
        if let Some(url) = avatar.photo_url.clone()
            && !loading.contains(&key)
        {
            loading.insert(key.clone());
            download.push((address.to_owned(), url));
        }
        avatars.insert(key, avatar);
    }

    fn start_avatar_downloads(
        &mut self,
        to_download: Vec<(String, String)>,
        service: Arc<EmailService>,
        cx: &mut Context<Self>,
    ) {
        for (address, url) in to_download {
            let key = address.to_ascii_lowercase();
            let service = service.clone();
            let task = cx
                .background_executor()
                .spawn(async move { service.fetch_avatar(&address, &url) });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.avatar_loading.remove(&key);
                    if result.is_ok() {
                        // Drop the cached entry so the next prefetch picks up
                        // the now-cached photo from disk.
                        this.avatars.remove(&key);
                        this.prefetch_avatars(cx);
                        if let Some(detail) = this.detail.as_ref() {
                            let name = detail.summary.from_name.clone();
                            let address = detail.summary.from_addr.clone();
                            if address.to_ascii_lowercase() == key
                                && let Some(service) = this.service()
                                && let Some(account_id) = this.account_id.clone()
                            {
                                let mut download = Vec::new();
                                Self::prefetch_one_avatar(
                                    &service,
                                    &account_id,
                                    &mut this.avatars,
                                    &mut this.avatar_loading,
                                    &mut download,
                                    &name,
                                    &address,
                                );
                                this.start_avatar_downloads(download, service, cx);
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// The cached avatar for a sender, or a generated fallback. Cheap: only
    /// reads the pre-resolved map, never the disk.
    fn avatar_cached(&self, address: &str) -> Option<Avatar> {
        self.avatars.get(&address.to_ascii_lowercase()).cloned()
    }

    fn selected_summary(&self) -> Option<MessageSummary> {
        let id = self.selected?;
        self.messages
            .iter()
            .find(|message| message.id == id)
            .cloned()
    }

    /// Reloads accounts, folders, the message list and the rules together.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.service() else {
            self.error = Some(
                "The email service is not available. Open Settings → Email to add an account."
                    .into(),
            );
            self.loaded = true;
            cx.notify();
            return;
        };
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        self.error = None;
        let account_id = self.account_id.clone();
        let selection = self.selection;
        let filter = self.search.read(cx).content.to_string();
        let page_limit = self.page_limit;
        let task = cx.background_executor().spawn(async move {
            let accounts = service.list_accounts()?;
            let account_id = account_id
                .filter(|id| accounts.iter().any(|status| status.account.id == *id))
                .or_else(|| accounts.first().map(|status| status.account.id.clone()));
            let mut folders = Vec::new();
            let mut messages = Vec::new();
            let mut total = 0i64;
            let mut rules = Vec::new();
            let mut live_status = None;
            if let Some(id) = account_id.as_deref() {
                folders = service.folders(id)?;
                if let Some(mut query) = selection.query(id) {
                    let filter = filter.trim().to_owned();
                    if !filter.is_empty() {
                        query.query = Some(filter);
                    }
                    query.limit = page_limit.clamp(1, 500);
                    messages = service.messages(&query)?;
                    total = service
                        .count_messages(&query)
                        .unwrap_or(messages.len() as i64);
                }
                rules = service.list_rules(Some(id)).unwrap_or_default();
                live_status = service.live_status(id);
            }
            Ok::<_, String>((
                accounts,
                account_id,
                folders,
                messages,
                total,
                rules,
                live_status,
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                this.loaded = true;
                match result {
                    Ok((accounts, account_id, folders, messages, total, rules, live_status)) => {
                        if this.account_id != account_id {
                            this.selected = None;
                            this.detail = None;
                            this.detail_error = None;
                            this.avatars.clear();
                            this.live_statuses.clear();
                        }
                        if let (Some(id), Some(status)) = (account_id.as_deref(), live_status) {
                            this.live_statuses.insert(id.to_owned(), status);
                        }
                        this.accounts = accounts;
                        this.account_id = account_id;
                        this.folders = folders;
                        this.messages = messages;
                        this.total_messages = total;
                        this.list.reset(this.messages.len());
                        this.rules = rules;
                        this.drop_missing_selection();
                        this.prefetch_avatars(cx);
                    }
                    Err(error) => {
                        log::error!("Email refresh failed: {error}");
                        this.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Reloads only the message list (a filter or selection changed).
    fn reload_list(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.service() else {
            return;
        };
        let Some(account_id) = self.account_id.clone() else {
            return;
        };
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        let selection = self.selection;
        let filter = self.search.read(cx).content.to_string();
        let page_limit = self.page_limit;
        let task = cx.background_executor().spawn(async move {
            let mut messages = Vec::new();
            let mut total = 0i64;
            if let Some(mut query) = selection.query(&account_id) {
                let filter = filter.trim().to_owned();
                if !filter.is_empty() {
                    query.query = Some(filter);
                }
                query.limit = page_limit.clamp(1, 500);
                messages = service.messages(&query)?;
                total = service
                    .count_messages(&query)
                    .unwrap_or(messages.len() as i64);
            }
            Ok::<_, String>((messages, total))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok((messages, total)) => {
                        this.messages = messages;
                        this.total_messages = total;
                        this.list.reset(this.messages.len());
                        this.drop_missing_selection();
                        this.prefetch_avatars(cx);
                    }
                    Err(error) => {
                        log::error!("Email list reload failed: {error}");
                        this.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn select_account(&mut self, id: String, cx: &mut Context<Self>) {
        if self.account_id.as_deref() == Some(id.as_str()) {
            return;
        }
        self.account_id = Some(id);
        self.selected = None;
        self.detail = None;
        self.detail_error = None;
        self.confirm_delete = false;
        self.page_limit = PAGE_SIZE;
        self.total_messages = 0;
        self.refresh(cx);
    }

    fn select_folder(&mut self, selection: Selection, cx: &mut Context<Self>) {
        if self.selection == selection {
            return;
        }
        self.selection = selection;
        self.selected = None;
        self.detail = None;
        self.detail_error = None;
        self.move_menu_open = false;
        self.confirm_delete = false;
        self.page_limit = PAGE_SIZE;
        self.total_messages = 0;
        self.messages.clear();
        self.list.reset(0);
        self.reload_list(cx);
    }

    /// Drops the selection when its row left the list (a sync pruned it as
    /// deleted on the server, or an action reloaded the folder) and surfaces
    /// the pending reading-pane error as a banner instead of losing it.
    fn drop_missing_selection(&mut self) {
        if let Some(selected) = self.selected
            && !self.messages.iter().any(|message| message.id == selected)
        {
            self.selected = None;
            self.detail = None;
            self.body_loading = false;
            self.confirm_delete = false;
            if let Some(error) = self.detail_error.take() {
                self.error = Some(error);
            }
        }
    }

    /// Loads the next page of the current folder.
    fn load_more(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.messages.len() >= self.total_messages as usize {
            return;
        }
        self.page_limit = (self.page_limit + PAGE_SIZE).min(500);
        self.reload_list(cx);
    }

    /// Opens a message in the reading pane, fetching its body when the
    /// headers-only sync left it pending. Honors the persisted image
    /// preferences (per-message, per-sender, per-account) so images load
    /// automatically when the user allowed them.
    fn select(&mut self, id: i64, cx: &mut Context<Self>) {
        // Clicking the open message again is a no-op, unless the last load
        // failed: then it retries (same path as the Retry button).
        if self.selected == Some(id)
            && self.detail_error.is_none()
            && (self.detail.is_some() || self.detail_loading || self.body_loading)
        {
            return;
        }
        self.move_menu_open = false;
        self.confirm_delete = false;
        self.selected = Some(id);
        self.detail = None;
        self.detail_error = None;
        self.detail_generation += 1;
        let generation = self.detail_generation;
        self.detail_loading = true;
        self.read_scroll = ScrollHandle::new();
        let Some(service) = self.service() else {
            self.detail_loading = false;
            return;
        };
        // Read the message and its persisted image choices off the UI thread:
        // the email store mutex is shared with background sync/fetches, so a
        // synchronous lock here can freeze the whole window.
        let task = cx.background_executor().spawn(async move {
            let allowed = service.images_allowed_for_message(id);
            let auto_show = service.should_auto_show_images(id);
            (allowed, auto_show, service.message(id))
        });
        cx.spawn(async move |this, cx| {
            let (allowed, auto_show, detail) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.detail_generation != generation || this.selected != Some(id) {
                    return;
                }
                this.detail_loading = false;
                match detail {
                    Ok(Some(detail)) => {
                        // Restore the persisted per-message image choice into
                        // the session set.
                        if allowed {
                            this.show_images.insert(id);
                        } else {
                            this.show_images.remove(&id);
                        }
                        let pending = detail.body_pending;
                        let has_remote = detail.has_remote_images;
                        let sender_name = detail.summary.from_name.clone();
                        let sender_addr = detail.summary.from_addr.clone();
                        this.detail = Some(detail);
                        // The reading-pane header avatar may belong to a
                        // sender that is not in the visible list (e.g. a
                        // search result opened earlier): resolve it too.
                        if let (Some(service), Some(account_id)) =
                            (this.service(), this.account_id.clone())
                        {
                            let mut download = Vec::new();
                            Self::prefetch_one_avatar(
                                &service,
                                &account_id,
                                &mut this.avatars,
                                &mut this.avatar_loading,
                                &mut download,
                                &sender_name,
                                &sender_addr,
                            );
                            this.start_avatar_downloads(download, service, cx);
                        }
                        if pending {
                            this.fetch_body(id, cx);
                        } else {
                            this.mark_seen(id, cx);
                            // Auto-load images when the user allowed them.
                            if auto_show && has_remote && !this.show_images.contains(&id) {
                                this.show_images.insert(id);
                                this.show_remote_images(cx);
                            }
                        }
                    }
                    Ok(None) => {
                        this.detail_error = Some("The message is no longer available.".into())
                    }
                    Err(error) => {
                        log::error!("Email message load failed: {error}");
                        this.detail_error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Downloads a pending body, then marks the message as seen.
    fn fetch_body(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(service) = self.service() else {
            return;
        };
        self.detail_generation += 1;
        let generation = self.detail_generation;
        self.body_loading = true;
        self.detail_error = None;
        let task = cx.background_executor().spawn(async move {
            let auto_show = service.should_auto_show_images(id);
            let result = service.fetch_body(id);
            (auto_show, result)
        });
        cx.spawn(async move |this, cx| {
            let (auto_show, result) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.detail_generation != generation || this.selected != Some(id) {
                    return;
                }
                this.body_loading = false;
                match result {
                    Ok(detail) => {
                        let has_remote = detail.has_remote_images;
                        this.detail = Some(detail);
                        this.mark_seen(id, cx);
                        if auto_show && has_remote && !this.show_images.contains(&id) {
                            this.show_images.insert(id);
                            this.show_remote_images(cx);
                        }
                    }
                    Err(error) => {
                        log::error!("Email body download failed: {error}");
                        let gone = error == NO_SUCH_MESSAGE_ERROR;
                        this.detail_error = Some(error);
                        // Reconcile with the cache: if the row was pruned as
                        // gone from the server, `refresh` drops the selection
                        // and surfaces the error as a banner; a transient
                        // network failure keeps the message with Retry.
                        if gone {
                            this.refresh(cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Marks an unread message as seen, best-effort on the server, and
    /// keeps the local counters in step without reloading the list.
    fn mark_seen(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(service) = self.service() else {
            return;
        };
        let Some(message) = self
            .messages
            .iter()
            .find(|message| message.id == id)
            .cloned()
        else {
            return;
        };
        if !message.is_unread() {
            return;
        }
        // Local counters/row settle at once; the service persists the flag
        // off the UI thread and broadcasts the same total for the Shell.
        self.apply_seen(id, &message);
        let task = cx
            .background_executor()
            .spawn(async move { service.set_flags(id, Some(true), None) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if result.is_err() {
                    // Local write failed: reconcile with SQLite.
                    this.refresh(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_seen(&mut self, id: i64, message: &MessageSummary) {
        if let Some(row) = self.messages.iter_mut().find(|row| row.id == id) {
            row.flags |= FLAG_SEEN;
        }
        if let Some(detail) = self.detail.as_mut()
            && detail.summary.id == id
        {
            detail.summary.flags |= FLAG_SEEN;
        }
        if let Some(folder) = self
            .folders
            .iter_mut()
            .find(|folder| folder.id == message.folder_id)
        {
            folder.unread = (folder.unread - 1).max(0);
        }
        if let Some(account) = self
            .accounts
            .iter_mut()
            .find(|status| status.account.id == message.account_id)
        {
            account.unread_total = (account.unread_total - 1).max(0);
        }
    }

    /// Runs one blocking message action off the UI thread. `reload` drops
    /// the selection and refreshes afterwards (the message left the list).
    fn message_action(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&EmailService) -> Result<(), String> + Send + 'static,
        reload: bool,
    ) {
        if self.acting {
            return;
        }
        let Some(service) = self.service() else {
            return;
        };
        if self.selected.is_none() {
            return;
        }
        self.acting = true;
        self.confirm_delete = false;
        self.detail_error = None;
        let task = cx
            .background_executor()
            .spawn(async move { work(&service) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.acting = false;
                match result {
                    Ok(()) => {
                        if reload {
                            this.selected = None;
                            this.detail = None;
                        }
                        // Reconcile folders, counters, smart lists and the
                        // selected row from SQLite after every action.
                        this.refresh(cx);
                    }
                    Err(error) => {
                        log::error!("Email message action failed: {error}");
                        this.detail_error = Some(error);
                        this.refresh(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn set_flag(&mut self, seen: Option<bool>, flagged: Option<bool>, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        // Optimistic local update; an error reloads the truth.
        if let Some(seen) = seen {
            for row in self.messages.iter_mut().filter(|row| row.id == id) {
                row.flags = if seen {
                    row.flags | FLAG_SEEN
                } else {
                    row.flags & !FLAG_SEEN
                };
            }
            if let Some(detail) = self.detail.as_mut()
                && detail.summary.id == id
            {
                detail.summary.flags = if seen {
                    detail.summary.flags | FLAG_SEEN
                } else {
                    detail.summary.flags & !FLAG_SEEN
                };
            }
        }
        if let Some(flagged) = flagged {
            for row in self.messages.iter_mut().filter(|row| row.id == id) {
                row.flags = if flagged {
                    row.flags | FLAG_FLAGGED
                } else {
                    row.flags & !FLAG_FLAGGED
                };
            }
            if let Some(detail) = self.detail.as_mut()
                && detail.summary.id == id
            {
                detail.summary.flags = if flagged {
                    detail.summary.flags | FLAG_FLAGGED
                } else {
                    detail.summary.flags & !FLAG_FLAGGED
                };
            }
        }
        self.message_action(
            cx,
            move |service| service.set_flags(id, seen, flagged),
            false,
        );
        cx.notify();
    }

    fn toggle_flagged(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.selected_summary() else {
            return;
        };
        self.set_flag(None, Some(!message.is_flagged()), cx);
    }

    fn toggle_unread(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.selected_summary() else {
            return;
        };
        self.set_flag(Some(message.is_unread()), None, cx);
    }

    fn archive(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        self.message_action(
            cx,
            move |service| service.move_to_special(id, SpecialFolder::Archive),
            true,
        );
    }

    fn trash(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        self.message_action(
            cx,
            move |service| service.move_to_special(id, SpecialFolder::Trash),
            true,
        );
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        self.confirm_delete = false;
        self.message_action(cx, move |service| service.delete_message(id), true);
    }

    /// Moves a message out of Trash back to Inbox.
    fn restore(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        self.confirm_delete = false;
        self.message_action(
            cx,
            move |service| service.move_to_special(id, SpecialFolder::Inbox),
            true,
        );
    }

    /// True when the open folder is the Trash smart entry.
    fn in_trash(&self) -> bool {
        self.selection == Selection::Smart(SmartFolder::Trash)
    }

    /// Opens the inline confirmation before permanently deleting a message
    /// that already sits in Trash.
    fn request_delete(&mut self, cx: &mut Context<Self>) {
        if self.in_trash() {
            if self.selected.is_some() {
                self.confirm_delete = true;
                cx.notify();
            }
        } else {
            self.trash(cx);
        }
    }

    fn cancel_delete(&mut self, cx: &mut Context<Self>) {
        self.confirm_delete = false;
        cx.notify();
    }

    fn move_to_folder(&mut self, folder_id: i64, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        self.move_menu_open = false;
        self.message_action(cx, move |service| service.move_message(id, folder_id), true);
    }

    /// Runs a full account sync, then reloads what it found.
    fn sync(&mut self, cx: &mut Context<Self>) {
        if self.syncing {
            return;
        }
        let Some(service) = self.service() else {
            return;
        };
        let Some(account_id) = self.account_id.clone() else {
            return;
        };
        self.syncing = true;
        self.error = None;
        let task = cx
            .background_executor()
            .spawn(async move { service.sync_account(&account_id) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.syncing = false;
                match result {
                    Ok(report) => {
                        if let Some(error) = report.error {
                            log::error!("Email sync failed: {error}");
                            this.error = Some(error);
                        } else {
                            this.notice = Some(format!(
                                "Sync complete: {} new, {} updated.",
                                report.new_messages, report.updated_flags
                            ));
                        }
                        this.refresh(cx);
                    }
                    Err(error) if error.contains("already running") => {
                        log::info!("Email sync already in flight");
                        this.notice = Some("A sync is already in progress.".into());
                        this.refresh(cx);
                    }
                    Err(error) => {
                        log::error!("Email sync failed: {error}");
                        this.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Downloads one attachment and reports where it landed.
    fn download_attachment(&mut self, attachment_id: i64, cx: &mut Context<Self>) {
        let Some(service) = self.service() else {
            return;
        };
        self.acting = true;
        let task = cx
            .background_executor()
            .spawn(async move { service.download_attachment(attachment_id) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.acting = false;
                match result {
                    Ok(path) => this.notice = Some(format!("Saved to {}", path.to_string_lossy())),
                    Err(error) => {
                        log::error!("Email attachment download failed: {error}");
                        this.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Downloads the remote images of the open message and patches the local
    /// render model with the returned url → path mapping (no DB round trip).
    /// The choice is persisted so the message keeps showing images after a
    /// restart.
    fn show_remote_images(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        if self.images_loading.contains(&id) {
            return;
        }
        let Some(service) = self.service() else {
            return;
        };
        self.images_loading.insert(id);
        // Persist the per-message choice immediately.
        let _ = service.set_images_allowed_for_message(id, true);
        let task = cx
            .background_executor()
            .spawn(async move { service.fetch_remote_images(id) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.images_loading.remove(&id);
                match result {
                    Ok(mapping) => {
                        this.show_images.insert(id);
                        // Patch the local doc with the resolved paths instead
                        // of re-reading the message from SQLite.
                        if let Some(detail) = this.detail.as_mut()
                            && detail.summary.id == id
                            && let Some(doc) = detail.body_doc.as_mut()
                        {
                            for block in doc.blocks.iter_mut() {
                                model::patch_image_paths_block(block, &mapping);
                            }
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Hides remote images for the open message and persists the opt-out.
    fn hide_remote_images(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        self.show_images.remove(&id);
        if let Some(service) = self.service() {
            let _ = service.set_images_allowed_for_message(id, false);
        }
        cx.notify();
    }

    /// Trusts the current sender: their images load automatically from now
    /// on (persisted per account + sender address).
    fn trust_sender_images(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.selected_summary() else {
            return;
        };
        let Some(service) = self.service() else {
            return;
        };
        let _ =
            service.set_images_allowed_for_sender(&message.account_id, &message.from_addr, true);
        self.notice = Some(format!(
            "Images from {} will load automatically.",
            message.from_addr
        ));
        // Also show images for the currently open message right away.
        if let Some(id) = self.selected {
            self.show_images.insert(id);
            let _ = service.set_images_allowed_for_message(id, true);
            self.show_remote_images(cx);
        }
        cx.notify();
    }

    fn move_selection(&mut self, delta: i64, cx: &mut Context<Self>) {
        if self.messages.is_empty() {
            return;
        }
        let index = self
            .selected
            .and_then(|id| self.messages.iter().position(|message| message.id == id))
            .map(|index| index as i64)
            .unwrap_or(-1);
        let next = (index + delta).clamp(0, self.messages.len() as i64 - 1) as usize;
        let id = self.messages[next].id;
        self.select(id, cx);
        self.list.scroll_to_reveal_item(next);
        cx.notify();
    }

    fn on_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if let Some(compose) = self.compose.as_mut() {
            if key == "escape" {
                if compose.confirming {
                    compose.confirming = false;
                } else {
                    self.close_compose(cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        // While a field holds the focus, character keys belong to it.
        let typing = self.search.focus_handle(cx).is_focused(window);
        match key {
            "escape" => {
                if self.confirm_delete {
                    self.confirm_delete = false;
                } else if self.move_menu_open {
                    self.move_menu_open = false;
                } else {
                    cx.emit(Event::Close);
                }
            }
            "j" if !typing => self.move_selection(1, cx),
            "k" if !typing => self.move_selection(-1, cx),
            "enter" if !typing => self.open_selected(cx),
            "r" if !typing => self.reply(false, cx),
            "a" if !typing => self.reply(true, cx),
            "f" if !typing => self.forward(cx),
            "e" if !typing => self.archive(cx),
            "#" | "delete" if !typing => self.request_delete(cx),
            "s" if !typing => self.toggle_flagged(cx),
            "u" if !typing => self.toggle_unread(cx),
            "c" if !typing => self.new_message(cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Enter opens the selected message; a draft opens in the composer.
    fn open_selected(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.selected_summary() else {
            return;
        };
        if message.is_draft() {
            self.edit_draft(cx);
        } else {
            self.select(message.id, cx);
        }
    }
}
