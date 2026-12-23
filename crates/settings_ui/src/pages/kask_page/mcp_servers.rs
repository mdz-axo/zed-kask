//! MCP Servers sub-page — toggle which of the built-in kask MCP servers
//! are loaded, plus a master `load_default` toggle.

use super::*;

pub(crate) fn render_mcp_servers_page(
    _settings_window: &SettingsWindow,
    scroll_handle: &ScrollHandle,
    _window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let mcp = effective_kask_mcp_settings(cx);
    let load_default = mcp.load_default;

    let master_toggle = kask_toggle(
        "kask-mcp-load-default",
        Some("Load Default MCP Servers"),
        Some(
            "When enabled, default-loading built-in kask MCP servers are loaded unless \
             individually overridden below. Ardia requires explicit opt-in. Disable to load no kask MCP servers."
                .into(),
        ),
        load_default,
        0,
        move |enabled, settings| {
            settings
                .kask
                .get_or_insert_default()
                .mcp
                .get_or_insert_default()
                .load_default = Some(enabled);
        },
    );

    let mut server_rows: Vec<AnyElement> = Vec::new();
    for (server_id, description) in builtin_mcp_servers() {
        let loaded = mcp.server_loaded(server_id);
        server_rows.push(render_mcp_server_toggle(
            server_id,
            description,
            loaded,
            load_default,
        ));
    }

    v_flex()
        .id("kask-mcp-servers-page")
        .size_full()
        .pt_2p5()
        .px_8()
        .pb_16()
        .gap_4()
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .child(
            v_flex()
                .gap_1()
                .child(SettingsSectionHeader::new("MCP Servers"))
                .child(
                    Label::new(
                        "Toggle which of the built-in kask MCP servers are loaded. \
                         The master toggle gates every server; individual overrides apply when it is enabled.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                ),
        )
        .child(Divider::horizontal())
        .child(master_toggle)
        .child(Divider::horizontal())
        .child(v_flex().gap_4().children(server_rows))
        .into_any_element()
}

fn render_mcp_server_toggle(
    server_id: &'static str,
    description: &'static str,
    loaded: bool,
    load_default: bool,
) -> AnyElement {
    let server_id_for_write = server_id.to_string();
    kask_toggle(
        format!("kask-mcp-{server_id}"),
        Some(server_id),
        Some((*description).into()),
        loaded,
        0,
        move |enabled, settings| {
            settings
                .kask
                .get_or_insert_default()
                .mcp
                .get_or_insert_default()
                .overrides
                .insert(server_id_for_write.clone(), enabled);
        },
    )
    .when(!load_default, |this| {
        this.tooltip(ui::Tooltip::text(
            "The master \"Load Default MCP Servers\" toggle is off — \
             enable it for this override to take effect.",
        ))
    })
    .tab_index(0)
    .into_any_element()
}
