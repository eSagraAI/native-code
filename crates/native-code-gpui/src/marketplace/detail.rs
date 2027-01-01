//! Marketplace → Apps detail view: hero, connection controls (accounts,
//! backend preference, test/disconnect), app metadata, how agents use it and
//! related apps from the same category. Actions reuse the same service handlers
//! as the catalog cards.
use super::*;

impl Marketplace {
    pub(crate) fn start_app_detail(&mut self, id: String, cx: &mut Context<Self>) {
        self.tab = MarketplaceTab::Apps;
        self.detail = Some(MarketplaceDetail::App(id));
        self.connectors.open_menu = None;
        self.scroll_to_top();
        cx.notify();
    }

    pub(crate) fn app_detail(
        &mut self,
        app: &AppView,
        related: &[AppView],
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app_id = app.id.clone();
        let busy_here = busy && self.connectors.busy_app.as_deref() == Some(app.id.as_str());
        let crumbs = vec![
            "Apps".to_owned(),
            app.category_label.clone(),
            app.name.clone(),
        ];
        let detail_error = self
            .connectors
            .card_error
            .as_ref()
            .filter(|(id, _)| id == &app.id)
            .map(|(_, message)| message.clone());

        // Primary action: Connect when disconnected, Test once connected.
        let primary_label = if busy_here {
            if app.connected {
                "Testing…"
            } else {
                "Connecting…"
            }
        } else if app.connected {
            "Test connection"
        } else {
            "Connect"
        };
        let leading = if busy_here {
            spinner_icon(
                SharedString::from(format!("marketplace-detail-spin-{}", app.id)),
                primary_ink(),
                13.,
            )
            .into_any_element()
        } else {
            icon(if app.connected { "test-tube" } else { "plus" }, 13.)
                .text_color(primary_ink())
                .into_any_element()
        };
        let primary =
            primary_button_with_leading("marketplace-app-primary", primary_label, leading, busy)
                .debug_selector(|| "marketplace-detail-primary".into());
        let primary = if busy {
            primary
        } else {
            activate_on_key(primary, cx, {
                let id = app_id.clone();
                let connected = app.connected;
                move |this, cx| {
                    if connected {
                        this.connectors_test_app(id.clone(), cx)
                    } else {
                        this.connectors_connect(id.clone(), cx)
                    }
                }
            })
        };
        let mut actions: Vec<AnyElement> = vec![primary.into_any_element()];
        let show_disconnect = app.connected
            && (app.effective_backend == Some(Backend::Composio) || app.composio_connected);
        if show_disconnect {
            let label = if app.effective_backend == Some(Backend::Composio) {
                "Disconnect"
            } else {
                "Disconnect Composio"
            };
            let disconnect = secondary_button("marketplace-detail-disconnect", label, true, busy)
                .debug_selector(|| "marketplace-detail-disconnect".into());
            let disconnect = if busy {
                disconnect.opacity(0.4)
            } else {
                activate_on_key(disconnect, cx, {
                    let id = app_id.clone();
                    move |this, cx| this.connectors_disconnect(id.clone(), cx)
                })
            };
            actions.push(disconnect.into_any_element());
        }
        let mcp = secondary_button("marketplace-detail-mcp", "MCP settings", false, false)
            .debug_selector(|| "marketplace-detail-mcp".into());
        let mcp = activate_on_key(mcp, cx, |this, cx| {
            this.connectors_open_section(Section::Mcp, cx)
        });
        actions.push(mcp.into_any_element());

        let status = if app.connected {
            status_badge(app.status_label(), ok_ink(), true)
        } else {
            status_badge("Not connected", content(0.66), false)
        };
        let catalog_origin = if app.featured {
            "Curated"
        } else {
            "Remote catalog"
        };
        let meta_line = format!("{} · {}", app.category_label, catalog_origin);

        let mut body: Vec<AnyElement> = Vec::new();
        body.push(self.detail_back(&crumbs, cx));
        body.push(
            div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap_5()
                .pt_5()
                .pb_5()
                .child(app_icon_sized(app, 64., 32.))
                .child(
                    div()
                        .min_w(px(240.))
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .debug_selector(|| "marketplace-detail-title".into())
                                        .text_size(px(26.))
                                        .line_height(px(32.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(content(1.))
                                        .child(app.name.clone()),
                                )
                                .child(status),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.66))
                                .child(meta_line),
                        )
                        .child(
                            div()
                                .max_w(px(640.))
                                .text_size(px(14.))
                                .line_height(px(21.))
                                .text_color(content(0.71))
                                .child(app.description.clone()),
                        )
                        .child(
                            div()
                                .pt_2()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .children(actions),
                        ),
                )
                .into_any_element(),
        );
        if let Some(error) = detail_error {
            body.push(
                div()
                    .id("marketplace-detail-error")
                    .debug_selector(|| "marketplace-detail-error".into())
                    .role(gpui::Role::Alert)
                    .mb_5()
                    .rounded_lg()
                    .border_1()
                    .border_color(status_fail().opacity(0.35))
                    .bg(status_fail().opacity(0.08))
                    .px_3()
                    .py_2()
                    .flex()
                    .items_start()
                    .gap_2()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(status_fail())
                    .child(icon("alert-circle", 14.).text_color(status_fail()))
                    .child(div().min_w(px(0.)).flex_1().child(error))
                    .into_any_element(),
            );
        }

        // Connection section: status/backend info rows.
        let direct_value = if !app.direct_supported {
            "Not available for this app".to_owned()
        } else if app.direct_ready {
            app.direct_detail.clone()
        } else if app.direct_detail.trim().is_empty() {
            "Not detected".to_owned()
        } else {
            format!("Not detected · {}", app.direct_detail)
        };
        let backend_value = match app.effective_backend {
            Some(Backend::Direct) => "Direct MCP".to_owned(),
            Some(Backend::Composio) if app.fallback => {
                "Composio (automatic fallback from Direct MCP)".to_owned()
            }
            Some(Backend::Composio) => "Composio".to_owned(),
            None => "Available after connecting".to_owned(),
        };
        let mut info_rows = vec![
            self.detail_info_row("Status", app.status_label().to_owned()),
            self.detail_info_row("Backend", backend_value),
        ];
        if app.effective_backend == Some(Backend::Composio)
            && app.composio_connected
            && let Some(account) = app
                .composio_account
                .clone()
                .filter(|account| !account.is_empty())
        {
            info_rows.push(self.detail_info_row("Account", account));
        }
        info_rows.push(self.detail_info_row("Direct MCP", direct_value));

        let mut connection_children: Vec<AnyElement> = vec![
            div()
                .overflow_hidden()
                .rounded_xl()
                .border_1()
                .border_color(content(0.09))
                .bg(content(0.02))
                .children(info_rows)
                .into_any_element(),
        ];
        if app.id == "cloudflare" {
            connection_children.push(
                div()
                    .overflow_hidden()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.09))
                    .bg(content(0.02))
                    .child(self.cloudflare_token_block(cx))
                    .into_any_element(),
            );
        }

        if !app.composio_accounts.is_empty() {
            let mut account_rows: Vec<AnyElement> = Vec::new();
            for account in &app.composio_accounts {
                let selector = format!("marketplace-detail-account-{}-{}", app.id, account.id);
                let active_selector = format!(
                    "marketplace-detail-account-active-{}-{}",
                    app.id, account.id
                );
                let active = account.active;
                let can_select = !active
                    && account.status.eq_ignore_ascii_case("ACTIVE")
                    && !account.disabled
                    && !busy;
                let detail = if let Some(display) = account
                    .display_name
                    .as_ref()
                    .filter(|display| !display.is_empty() && **display != account.label)
                {
                    Some(display.clone())
                } else if !account.status.eq_ignore_ascii_case("ACTIVE") {
                    Some(account.status.clone())
                } else if account.disabled {
                    Some("Disabled".to_owned())
                } else {
                    None
                };
                let row =
                    div()
                        .id(SharedString::from(format!(
                            "detail-account-{}-{}",
                            app.id, account.id
                        )))
                        .debug_selector(move || selector.clone())
                        .role(gpui::Role::Button)
                        .aria_label(format!("Use account {} for {}", account.label, app.name))
                        .aria_selected(active)
                        .flex()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .min_h(px(34.))
                        .px_4()
                        .py_2()
                        .border_t_1()
                        .border_color(content(0.05))
                        .when(active, |d| d.bg(content(0.035)))
                        .when(can_select, |d| {
                            d.cursor_pointer().hover(|s| s.bg(content(0.05)))
                        })
                        .when(!can_select && !active, |d| d.opacity(0.55))
                        .child(
                            icon(if active { "check" } else { "circle" }, 13.)
                                .text_color(if active { ok_ink() } else { content(0.35) }),
                        )
                        .child(
                            div()
                                .min_w(px(0.))
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .text_color(content(if active { 0.95 } else { 0.72 }))
                                        .font_weight(if active {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .child(account.label.clone()),
                                )
                                .when_some(detail, |d, detail| {
                                    d.child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.5))
                                            .line_height(px(14.))
                                            .text_color(content(0.62))
                                            .child(detail),
                                    )
                                }),
                        )
                        .when(active, |d| {
                            d.child(
                                div()
                                    .debug_selector(move || active_selector.clone())
                                    .flex_shrink_0()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(ok_ink())
                                    .child("Active"),
                            )
                        });
                let row = if can_select {
                    let id = app.id.clone();
                    let account_id = account.id.clone();
                    activate_on_key(row, cx, move |this, cx| {
                        this.connectors_set_active_account(id.clone(), account_id.clone(), cx)
                    })
                } else {
                    row
                };
                account_rows.push(row.into_any_element());
            }
            connection_children.push(
                div()
                    .overflow_hidden()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.09))
                    .bg(content(0.02))
                    .child(
                        div()
                            .px_4()
                            .py_2()
                            .text_size(px(10.5))
                            .line_height(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.66))
                            .child(format!("Accounts ({})", app.composio_accounts.len())),
                    )
                    .children(account_rows)
                    .into_any_element(),
            );
        }
        if app.effective_backend != Some(Backend::Direct) {
            let alias_input = self.connectors_alias_input(&app.id, cx);
            let alias_selector = format!("marketplace-detail-alias-{}", app.id);
            connection_children.push(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.09))
                    .bg(content(0.02))
                    .p(px(12.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w(px(120.))
                            .flex_1()
                            .debug_selector(move || alias_selector.clone())
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .rounded_lg()
                            .border_1()
                            .border_color(content(0.12))
                            .bg(content(0.03))
                            .px(px(8.))
                            .child(alias_input),
                    )
                    .child(
                        secondary_button_with_leading(
                            "marketplace-detail-connect-another-row",
                            "Connect another account",
                            icon("plus", 12.),
                            false,
                            busy,
                        )
                        .debug_selector(|| "marketplace-detail-connect-another-row".into())
                        .on_click(cx.listener({
                            let id = app.id.clone();
                            move |this, _, _, cx| this.connectors_connect_another(id.clone(), cx)
                        })),
                    )
                    .into_any_element(),
            );
        }
        if app.direct_supported {
            let mut choices: Vec<AnyElement> = Vec::new();
            for preference in BackendPreference::ALL {
                let selected = app.preference == preference;
                let option = backend_option(&app.id, preference, selected, busy);
                let option = if busy {
                    option
                } else {
                    let id = app.id.clone();
                    activate_on_key(option, cx, move |this, cx| {
                        this.connectors_set_backend(id.clone(), preference, cx)
                    })
                };
                choices.push(option.into_any_element());
            }
            connection_children.push(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.09))
                    .bg(content(0.02))
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.63))
                            .child("Backend preference"),
                    )
                    .child(div().flex().items_center().gap_1().children(choices))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(16.5))
                            .text_color(content(0.65))
                            .child(
                                "Auto prefers direct MCP when local credentials are ready and falls back to Composio automatically.",
                            ),
                    )
                    .into_any_element(),
            );
        }
        body.push(
            div()
                .debug_selector(|| "marketplace-detail-connection".into())
                .mb_6()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.9))
                        .child("Connection"),
                )
                .children(connection_children)
                .into_any_element(),
        );

        // About section.
        let about_rows: Vec<AnyElement> = [
            ("Category", app.category_label.clone()),
            ("Catalog", catalog_origin.to_owned()),
            ("Toolkit slug", app.composio_slug.clone()),
            (
                "Direct MCP",
                if app.id == "cloudflare" {
                    "Supported · API token (https://mcp.cloudflare.com/mcp)".to_owned()
                } else if app.direct_supported {
                    "Supported · local credentials".to_owned()
                } else {
                    "Not available for this app".to_owned()
                },
            ),
        ]
        .into_iter()
        .map(|(label, value)| {
            let is_mono = label == "Toolkit slug";
            let mut value_div = div()
                .min_w(px(0.))
                .flex_1()
                .text_right()
                .truncate()
                .text_size(px(12.))
                .text_color(content(0.74));
            if is_mono {
                value_div = value_div
                    .font_family(crate::fonts::mono())
                    .text_size(px(11.));
            }
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap_4()
                .px_4()
                .py_2p5()
                .border_t_1()
                .border_color(content(0.05))
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(96.))
                        .text_size(px(11.5))
                        .text_color(content(0.68))
                        .child(label),
                )
                .child(value_div.child(value))
                .into_any_element()
        })
        .collect();
        body.push(
            div()
                .debug_selector(|| "marketplace-detail-about".into())
                .mb_6()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.9))
                        .child("About this app"),
                )
                .child(
                    div()
                        .overflow_hidden()
                        .rounded_xl()
                        .border_1()
                        .border_color(content(0.09))
                        .bg(content(0.02))
                        .children(about_rows),
                )
                .into_any_element(),
        );

        // How agents use it.
        let mut usage_lines: Vec<&str> = vec![
            "Available to every thread and Bot with the Connected apps capability enabled.",
            "Connection tokens stay on this computer and are never shown in the chat.",
        ];
        if app.id == "cloudflare" {
            usage_lines.push(
                "Direct MCP uses your Cloudflare API token with the official remote Cloudflare MCP server; no Composio API key is needed.",
            );
        } else if app.direct_supported {
            usage_lines.push(
                "Direct MCP uses local credentials such as gh or workspace-mcp; when they are missing, Auto falls back to Composio.",
            );
        } else {
            usage_lines.push(
                "Uses Composio for sign-in and tool calls; connect an account to start using it.",
            );
        }
        body.push(
            div()
                .debug_selector(|| "marketplace-detail-how".into())
                .mb_6()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.9))
                        .child("How agents use it"),
                )
                .child(
                    div()
                        .rounded_xl()
                        .border_1()
                        .border_color(content(0.09))
                        .bg(content(0.02))
                        .p(px(14.))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(usage_lines.into_iter().map(|line| {
                            div()
                                .flex()
                                .items_start()
                                .gap_2()
                                .child(
                                    div()
                                        .mt(px(6.))
                                        .size(px(4.))
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .bg(content(0.35)),
                                )
                                .child(
                                    div()
                                        .min_w(px(0.))
                                        .flex_1()
                                        .text_size(px(12.))
                                        .line_height(px(18.))
                                        .text_color(content(0.66))
                                        .child(line),
                                )
                                .into_any_element()
                        })),
                )
                .into_any_element(),
        );

        if !related.is_empty() {
            let cards: Vec<AnyElement> = related
                .iter()
                .map(|other| {
                    let selector = format!("marketplace-detail-related-{}", other.id);
                    let card = div()
                        .id(SharedString::from(format!("detail-related-{}", other.id)))
                        .debug_selector(move || selector.clone())
                        .role(gpui::Role::Button)
                        .aria_label(format!("Open {}", other.name))
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w(px(180.))
                        .flex_1()
                        .rounded_lg()
                        .border_1()
                        .border_color(content(0.08))
                        .bg(content(0.02))
                        .px_3()
                        .py_2()
                        .hover(|s| s.border_color(content(0.18)).bg(content(0.045)))
                        .child(app_icon_sized(other, 30., 17.))
                        .child(
                            div()
                                .min_w(px(0.))
                                .flex_1()
                                .truncate()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(content(0.82))
                                .child(other.name.clone()),
                        )
                        .child(icon("chevron-right", 12.).text_color(content(0.35)));
                    let card = activate_on_key(card, cx, {
                        let id = other.id.clone();
                        move |this, cx| this.start_app_detail(id.clone(), cx)
                    });
                    card.into_any_element()
                })
                .collect();
            body.push(
                div()
                    .debug_selector(|| "marketplace-detail-related".into())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.9))
                            .child(format!("More in {}", app.category_label)),
                    )
                    .child(div().flex().flex_wrap().gap_2().children(cards))
                    .into_any_element(),
            );
        }
        div()
            .id("marketplace-detail-app")
            .debug_selector(|| "marketplace-detail".into())
            .role(Role::Region)
            .aria_label("App details")
            .flex()
            .flex_col()
            .min_w(px(0.))
            .children(body)
            .into_any_element()
    }

    fn detail_info_row(&self, label: &'static str, value: String) -> AnyElement {
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap_4()
            .px_4()
            .py_2p5()
            .border_t_1()
            .border_color(content(0.05))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(96.))
                    .text_size(px(11.5))
                    .text_color(content(0.68))
                    .child(label),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .flex_1()
                    .text_right()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(content(0.74))
                    .child(value),
            )
            .into_any_element()
    }
}
