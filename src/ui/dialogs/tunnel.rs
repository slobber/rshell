use super::*;

use crate::ssh::TunnelMode;

pub(super) fn tunnel_window(
    app: &mut ShellCoreApp,
    ctx: &egui::Context,
    palette: Palette,
    lang: Language,
) {
    let mut start = false;
    let mut save = false;
    let mut ssh_hosts = Vec::new();
    let mut all_hosts = Vec::new();
    crate::domain::flatten_hosts(&app.hosts, "", &mut all_hosts);
    for (id, label) in all_hosts {
        if crate::domain::find_host(&app.hosts, id)
            .is_some_and(|host| host.backend == ConnectionBackend::Ssh)
        {
            ssh_hosts.push((id, label));
        }
    }
    if !ssh_hosts
        .iter()
        .any(|(id, _)| Some(*id) == app.tunnel_profile_host_id)
    {
        app.tunnel_profile_host_id = ssh_hosts.first().map(|(id, _)| *id);
    }
    let host_label = app
        .tunnel_profile_host_id
        .and_then(|id| {
            ssh_hosts
                .iter()
                .find(|(host_id, _)| *host_id == id)
                .map(|(_, label)| label.clone())
        })
        .unwrap_or_else(|| tr(lang, "tunnel_no_host").to_owned());
    let host_connected = app
        .tunnel_profile_host_id
        .is_some_and(|id| app.connected_hosts.contains(&id));
    let local_label = tr(lang, "tunnel_mode_local");
    let remote_label = tr(lang, "tunnel_mode_remote");
    let dynamic_label = tr(lang, "tunnel_mode_dynamic");
    let hint = match app.tunnel_mode {
        TunnelMode::Local => tr(lang, "tunnel_hint_local"),
        TunnelMode::Remote => tr(lang, "tunnel_hint_remote"),
        TunnelMode::Dynamic => tr(lang, "tunnel_hint_dynamic"),
    };
    let (close_requested, _) = dialog_window(
        ctx,
        "tunnel_dialog",
        tr(lang, "add_tunnel"),
        Icon::Network,
        440.0,
        None,
        false,
        palette,
        |ui| {
            ui.label(
                RichText::new(tr(lang, "host"))
                    .size(13.0)
                    .color(palette.muted),
            );
            ComboBox::from_id_salt("tunnel_dialog_host")
                .icon(combo_icon)
                .selected_text(host_label)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for (id, label) in &ssh_hosts {
                        ui.selectable_value(&mut app.tunnel_profile_host_id, Some(*id), label);
                    }
                });
            if ssh_hosts.is_empty() {
                ui.label(
                    RichText::new(tr(lang, "tunnel_no_host"))
                        .size(11.0)
                        .color(palette.amber),
                );
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new(tr(lang, "tunnel_mode"))
                    .size(13.0)
                    .color(palette.muted),
            );
            ComboBox::from_id_salt("tunnel_dialog_mode")
                .icon(combo_icon)
                .selected_text(match app.tunnel_mode {
                    TunnelMode::Local => local_label,
                    TunnelMode::Remote => remote_label,
                    TunnelMode::Dynamic => dynamic_label,
                })
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut app.tunnel_mode, TunnelMode::Local, local_label);
                    ui.selectable_value(&mut app.tunnel_mode, TunnelMode::Remote, remote_label);
                    ui.selectable_value(&mut app.tunnel_mode, TunnelMode::Dynamic, dynamic_label);
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "tunnel_listen"))
                        .size(13.0)
                        .color(palette.muted),
                );
                singleline_input(
                    ui,
                    palette,
                    lang,
                    &mut app.tunnel_bind_address,
                    166.0,
                    false,
                    None,
                );
                ui.label(RichText::new(":").size(12.0).color(palette.muted));
                singleline_input(
                    ui,
                    palette,
                    lang,
                    &mut app.tunnel_bind_port,
                    64.0,
                    false,
                    None,
                );
            });
            if app.tunnel_mode != TunnelMode::Dynamic {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr(lang, "tunnel_target"))
                            .size(13.0)
                            .color(palette.muted),
                    );
                    singleline_input(
                        ui,
                        palette,
                        lang,
                        &mut app.tunnel_target_host,
                        166.0,
                        false,
                        None,
                    );
                    ui.label(RichText::new(":").size(12.0).color(palette.muted));
                    singleline_input(
                        ui,
                        palette,
                        lang,
                        &mut app.tunnel_target_port,
                        64.0,
                        false,
                        None,
                    );
                });
            }
            ui.add_space(2.0);
            ui.label(RichText::new(hint).size(11.0).color(palette.muted));
            ui.add_space(4.0);
            ui.checkbox(
                &mut app.tunnel_auto_start,
                RichText::new(tr(lang, "auto_start")).size(13.0),
            );
            ui.label(
                RichText::new(tr(lang, "tunnel_auto_start_hint"))
                    .size(11.0)
                    .color(palette.muted),
            );
            if !host_connected && !ssh_hosts.is_empty() {
                ui.label(
                    RichText::new(tr(lang, "tunnel_no_session"))
                        .size(11.0)
                        .color(palette.amber),
                );
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if primary_button(ui, palette, tr(lang, "start_tunnel")).clicked() {
                    start = true;
                }
                if secondary_button(ui, palette, tr(lang, "save_tunnel_profile")).clicked() {
                    save = true;
                }
            });
        },
    );
    if close_requested {
        app.tunnel_dialog_open = false;
    }
    if start {
        app.tunnel_dialog_open = false;
        app.start_tunnel();
    } else if save {
        app.tunnel_dialog_open = false;
        app.save_tunnel_profile();
    }
}
