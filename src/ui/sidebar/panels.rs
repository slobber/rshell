use super::*;

pub(super) fn draw_tunnels(app: &mut ShellCoreApp, ui: &mut Ui, palette: Palette) {
    let mut add_tunnel = false;
    let mut stop_tunnel = None;
    let mut start_profile = None;
    let mut delete_profile = None;
    let mut toggle_auto_start = None;

    ui.add_space(4.0);
    if !app.tunnels.is_empty() {
        for tunnel in &app.tunnels {
            Frame::new()
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.border))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        status_dot(
                            ui,
                            match tunnel.state {
                                TunnelState::Connecting | TunnelState::Reconnecting => {
                                    palette.amber
                                }
                                TunnelState::Online => palette.green,
                                TunnelState::Error | TunnelState::Stopped => palette.red,
                            },
                            3.0,
                        );
                        ui.label(
                            RichText::new(&tunnel.kind)
                                .size(12.0)
                                .monospace()
                                .color(palette.text_soft),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, palette, Icon::X, 11.0, app.t("stop"), false)
                                .clicked()
                            {
                                stop_tunnel = Some(tunnel.id);
                            }
                            ui.label(
                                RichText::new(&tunnel.traffic)
                                    .size(12.0)
                                    .monospace()
                                    .color(palette.muted),
                            );
                        });
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{} → {}", tunnel.local, tunnel.remote))
                                .size(12.0)
                                .monospace()
                                .color(palette.cyan),
                        )
                        .wrap(),
                    );
                });
            ui.add_space(3.0);
        }
    }

    if !app.tunnel_profiles.is_empty() {
        if !app.tunnels.is_empty() {
            ui.add_space(8.0);
        }
        let profiles = app.tunnel_profiles.clone();
        for profile in &profiles {
            Frame::new()
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.border))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(6))
                .show(ui, |ui| {
                    let host_name = crate::domain::find_host(&app.hosts, profile.host_id)
                        .map(|host| host.name.clone())
                        .unwrap_or_else(|| format!("#{}", profile.host_id));
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{host_name} · {}", profile.display_name()))
                                .size(12.0)
                                .monospace()
                                .color(palette.text_soft),
                        )
                        .wrap(),
                    );
                    ui.horizontal(|ui| {
                        let mut auto_start = profile.auto_start;
                        if ui
                            .checkbox(
                                &mut auto_start,
                                RichText::new(app.t("auto_start")).size(11.0),
                            )
                            .on_hover_text(app.t("tunnel_auto_start_hint"))
                            .changed()
                        {
                            toggle_auto_start = Some((profile.id, auto_start));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, palette, Icon::Trash, 11.0, app.t("delete"), false)
                                .clicked()
                            {
                                delete_profile = Some(profile.id);
                            }
                            if icon_button(
                                ui,
                                palette,
                                Icon::Bolt,
                                11.0,
                                app.t("start_tunnel"),
                                false,
                            )
                            .clicked()
                            {
                                start_profile = Some(profile.id);
                            }
                        });
                    });
                });
            ui.add_space(3.0);
        }
    }

    if app.tunnels.is_empty() && app.tunnel_profiles.is_empty() {
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            crate::icons::image(ui, Icon::Network, 26.0, palette.muted);
            ui.label(
                RichText::new(app.t("tunnel_sidebar_hint"))
                    .size(12.0)
                    .color(palette.muted),
            );
        });
    }
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let width = (ui.available_width() - 8.0).max(80.0);
        if ui
            .add_sized(
                [width, 30.0],
                egui::Button::new(
                    RichText::new(format!("+ {}", app.t("add_tunnel")))
                        .size(13.0)
                        .color(palette.text_soft),
                )
                .fill(palette.raised)
                .stroke(Stroke::new(1.0, palette.border))
                .corner_radius(CornerRadius::same(4)),
            )
            .clicked()
        {
            add_tunnel = true;
        }
    });

    if add_tunnel {
        app.tunnel_dialog_open = true;
    }
    if let Some(tunnel_id) = stop_tunnel {
        app.stop_tunnel(tunnel_id);
    }
    if let Some(profile_id) = start_profile {
        app.start_tunnel_profile(profile_id);
    }
    if let Some(profile_id) = delete_profile {
        app.delete_tunnel_profile(profile_id);
    }
    if let Some((profile_id, enabled)) = toggle_auto_start {
        app.set_tunnel_profile_auto_start(profile_id, enabled);
    }
}

pub(super) fn properties(app: &mut ShellCoreApp, ui: &mut Ui, palette: Palette) {
    if app.active_host().is_none() {
        return;
    }
    let mut edit_host_id = None;
    ui.with_layout(Layout::top_down(Align::Min), |ui| {
        ui.set_width(ui.available_width());
        Frame::new()
            .fill(palette.panel)
            .inner_margin(Margin::ZERO)
            .show(ui, |ui| {
                Frame::new()
                    .fill(palette.raised)
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(app.t("properties"))
                                    .size(13.0)
                                    .monospace()
                                    .color(palette.text_soft),
                            );
                            if let Some(host) = app.active_host() {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if icon_button(
                                        ui,
                                        palette,
                                        Icon::Pencil,
                                        14.0,
                                        app.t("edit_connection"),
                                        false,
                                    )
                                    .clicked()
                                    {
                                        edit_host_id = Some(host.id);
                                    }
                                    ui.label(
                                        RichText::new(if app.connected_hosts.contains(&host.id) {
                                            app.t("connected")
                                        } else {
                                            app.t("not_connected")
                                        })
                                        .size(13.0)
                                        .monospace()
                                        .color(
                                            if app.connected_hosts.contains(&host.id) {
                                                palette.green
                                            } else {
                                                palette.muted
                                            },
                                        ),
                                    );
                                });
                            }
                        });
                    });
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    ui.cursor().top(),
                    Stroke::new(1.0, palette.border),
                );
                Frame::new()
                    .inner_margin(Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.spacing_mut().interact_size.y = 17.0;
                        if let Some(host) = app.active_host_clone() {
                            if host.backend == crate::domain::ConnectionBackend::LocalWsl {
                                property_row(ui, palette, app.t("host"), &host.name);
                                property_row(
                                    ui,
                                    palette,
                                    app.t("connection_type"),
                                    app.t("backend_wsl"),
                                );
                                property_row(
                                    ui,
                                    palette,
                                    app.t("wsl_distro"),
                                    host.wsl_distro.as_deref().unwrap_or("default"),
                                );
                                property_row(ui, palette, app.t("environment"), &host.environment);
                            } else if host.backend == crate::domain::ConnectionBackend::Rdp {
                                property_row(ui, palette, app.t("host"), &host.ip);
                                property_row(
                                    ui,
                                    palette,
                                    app.t("port"),
                                    &format!("{} (RDP)", host.port),
                                );
                                property_row(
                                    ui,
                                    palette,
                                    app.t("user"),
                                    if host.user.is_empty() {
                                        "—"
                                    } else {
                                        host.user.as_str()
                                    },
                                );
                                property_row(
                                    ui,
                                    palette,
                                    app.t("rdp_domain"),
                                    if host.gateway.is_empty() {
                                        "—"
                                    } else {
                                        host.gateway.as_str()
                                    },
                                );
                                property_row(
                                    ui,
                                    palette,
                                    app.t("rdp_mode"),
                                    match host.rdp_mode {
                                        crate::domain::RdpConnectionMode::Auto => {
                                            app.t("rdp_mode_auto")
                                        }
                                        crate::domain::RdpConnectionMode::GraphicsPipeline => {
                                            app.t("rdp_mode_graphics")
                                        }
                                        crate::domain::RdpConnectionMode::Compatibility => {
                                            app.t("rdp_mode_compat")
                                        }
                                    },
                                );
                                property_row(ui, palette, app.t("environment"), &host.environment);
                            } else {
                                property_row(ui, palette, app.t("host"), &host.ip);
                                property_row(
                                    ui,
                                    palette,
                                    app.t("port"),
                                    &format!("{} (SSH-2)", host.port),
                                );
                                let jitter = app
                                    .latency_samples
                                    .get(&host.id)
                                    .map_or(0, |sample| sample.jitter_ms);
                                property_latency(ui, palette, app, host.latency_ms, jitter);
                                property_row(
                                    ui,
                                    palette,
                                    app.t("user"),
                                    if host.user.is_empty() {
                                        "—"
                                    } else {
                                        host.user.as_str()
                                    },
                                );
                                let credential = match host.auth {
                                    crate::domain::AuthKind::Password => "••••••••".to_owned(),
                                    crate::domain::AuthKind::Agent => app.t("ssh_agent").to_owned(),
                                    crate::domain::AuthKind::Key => match host.key_source {
                                        crate::domain::KeySource::Managed => host
                                            .key_id
                                            .and_then(|id| {
                                                app.saved_keys.iter().find(|key| key.id == id)
                                            })
                                            .map(|key| key.name.clone())
                                            .unwrap_or_else(|| {
                                                app.t("missing_managed_key").to_owned()
                                            }),
                                        crate::domain::KeySource::FileSystem => {
                                            if host.secret.is_empty() {
                                                "—".to_owned()
                                            } else {
                                                host.secret.clone()
                                            }
                                        }
                                    },
                                };
                                property_row(ui, palette, app.t("auth_key"), &credential);
                                if host.via_bastion() {
                                    let bastion_name = host
                                        .bastion_id
                                        .and_then(|id| crate::domain::find_host(&app.hosts, id))
                                        .map(|bastion| bastion.name.clone())
                                        .unwrap_or_else(|| "—".to_owned());
                                    property_row(ui, palette, app.t("bastion_host"), &bastion_name);
                                    property_row(
                                        ui,
                                        palette,
                                        app.t("bastion_asset_selector"),
                                        if host.asset_selector.trim().is_empty() {
                                            &host.ip
                                        } else {
                                            &host.asset_selector
                                        },
                                    );
                                }
                                property_row(ui, palette, app.t("gateway"), &host.gateway);
                                property_row(
                                    ui,
                                    palette,
                                    app.t("keep_alive"),
                                    &if host.keep_alive == 0 {
                                        app.t("keep_alive_off").to_owned()
                                    } else {
                                        format!("{}s", host.keep_alive)
                                    },
                                );
                                if host.credentials_unavailable {
                                    ui.label(
                                        RichText::new(app.t("credentials_unavailable"))
                                            .size(13.0)
                                            .color(palette.red),
                                    );
                                }
                            }
                            if !host.note.trim().is_empty() {
                                let preview = host.note.lines().next().unwrap_or("").trim();
                                property_row(ui, palette, app.t("note"), preview);
                            }
                        }
                    });
            });
    });
    if let Some(host_id) = edit_host_id {
        app.open_edit_host(host_id);
    }
}

pub(super) fn properties_height(app: &ShellCoreApp) -> f32 {
    const HEADER_HEIGHT: f32 = 34.0;
    const CONTENT_PADDING: f32 = 13.0;
    const ROW_HEIGHT: f32 = 18.0;

    let Some(host) = app.active_host() else {
        return 0.0;
    };
    let mut rows = match host.backend {
        crate::domain::ConnectionBackend::LocalWsl => 4,
        crate::domain::ConnectionBackend::Rdp => 6,
        crate::domain::ConnectionBackend::Ssh => 7,
    };
    if host.via_bastion() {
        rows += 2;
    }
    if !host.note.trim().is_empty() {
        rows += 1;
    }
    let notice =
        if host.backend == crate::domain::ConnectionBackend::Ssh && host.credentials_unavailable {
            ROW_HEIGHT
        } else {
            0.0
        };
    HEADER_HEIGHT + CONTENT_PADDING + rows as f32 * ROW_HEIGHT + notice
}

fn property_latency(
    ui: &mut Ui,
    palette: Palette,
    app: &ShellCoreApp,
    latency_ms: Option<u32>,
    jitter_ms: u32,
) {
    let (text, color) = match latency_ms {
        Some(ms) => {
            let text = if jitter_ms > 0 {
                format!("{ms} ms · ±{jitter_ms} ms")
            } else {
                format!("{ms} ms")
            };
            let color = if ms > 400 || jitter_ms > 200 {
                palette.red
            } else if ms > 150 || jitter_ms > 80 {
                palette.amber
            } else {
                palette.green
            };
            (text, color)
        }
        None => ("—".to_owned(), palette.muted),
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(app.t("latency")).size(13.0).color(palette.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(text).size(13.0).monospace().color(color));
        });
    });
}

fn property_row(ui: &mut Ui, palette: Palette, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.label(RichText::new(key).size(13.0).color(palette.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .size(13.0)
                    .monospace()
                    .color(palette.text_soft),
            );
        });
    });
}
