use super::*;
use crate::app::HostDialogTab;
use crate::domain::BastionKind;
use crate::ui::text_input::TextInput;

pub(super) fn host_window(
    app: &mut ShellCoreApp,
    ctx: &egui::Context,
    palette: Palette,
    lang: Language,
) {
    let Some(mut draft) = app.host_dialog.take() else {
        return;
    };
    let editing = draft.editing_id.is_some();
    let mut save = false;
    let mut close_requested = false;
    let mut folders = Vec::new();
    flatten_folders(&app.hosts, "", &mut folders);
    let mut jump_candidates = Vec::new();
    if draft.backend == ConnectionBackend::Ssh {
        let mut hosts = Vec::new();
        crate::domain::flatten_hosts(&app.hosts, "", &mut hosts);
        for (id, label) in hosts {
            if Some(id) == draft.editing_id {
                continue;
            }
            if let Some(host) = crate::domain::find_host(&app.hosts, id) {
                if host.backend == ConnectionBackend::Ssh && host.jump_host_id.is_none() {
                    jump_candidates.push((id, format!("{label} · {}", host.address())));
                }
            }
        }
    }
    let mut bastion_candidates = Vec::new();
    if draft.backend == ConnectionBackend::Ssh {
        let mut hosts = Vec::new();
        crate::domain::flatten_hosts(&app.hosts, "", &mut hosts);
        for (id, label) in hosts {
            if Some(id) == draft.editing_id {
                continue;
            }
            if let Some(host) = crate::domain::find_host(&app.hosts, id) {
                if host.backend == ConnectionBackend::Ssh
                    && host.bastion_kind.is_enabled()
                    && host.bastion_id.is_none()
                {
                    bastion_candidates.push((id, format!("{label} · {}", host.address())));
                }
            }
        }
    }
    if draft.auth == crate::domain::AuthKind::Key
        && draft.key_source == crate::domain::KeySource::Managed
        && !app
            .saved_keys
            .iter()
            .any(|key| Some(key.id) == draft.key_id)
    {
        draft.key_id = app.saved_keys.first().map(|key| key.id);
    }
    let window_title = if draft.title.is_empty() {
        tr(lang, "new_session_title").to_owned()
    } else {
        draft.title.clone()
    };

    let (header_close, _) = dialog_window(
        ctx,
        "host_dialog",
        &window_title,
        if editing { Icon::Pencil } else { Icon::Server2 },
        460.0,
        Some(610.0),
        false,
        palette,
        |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut draft.tab,
                    HostDialogTab::Basic,
                    tr(lang, "host_tab_basic"),
                );
                ui.selectable_value(
                    &mut draft.tab,
                    HostDialogTab::Advanced,
                    tr(lang, "host_tab_advanced"),
                );
            });
            ui.add_space(2.0);
            ui.separator();
            ui.add_space(4.0);
            let scroll_height = (ui.available_height() - 72.0).max(160.0);
            egui::ScrollArea::vertical()
                .id_salt("host_dialog_tab_scroll")
                .auto_shrink([false, false])
                .scroll_bar_visibility(
                    egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                )
                .max_height(scroll_height)
                .show(ui, |ui| {
            if draft.tab == HostDialogTab::Basic {
            field(ui, palette, lang, tr(lang, "name_label"), &mut draft.name);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "host_color"))
                        .size(13.0)
                        .color(palette.muted),
                );
                let mut color = draft.color.unwrap_or([137, 180, 250]);
                if ui.color_edit_button_srgb(&mut color).changed() {
                    draft.color = Some(color);
                }
                if draft.color.is_some()
                    && secondary_button(ui, palette, tr(lang, "clear")).clicked()
                {
                    draft.color = None;
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let previous_backend = draft.backend;
                    ui.label(
                        RichText::new(tr(lang, "connection_type"))
                            .size(13.0)
                            .color(palette.muted),
                    );
                    ComboBox::from_id_salt("host_backend")
                        .icon(combo_icon)
                        .selected_text(match draft.backend {
                            ConnectionBackend::Ssh => tr(lang, "backend_ssh"),
                            ConnectionBackend::LocalWsl => tr(lang, "backend_wsl"),
                            ConnectionBackend::Rdp => tr(lang, "backend_rdp"),
                        })
                        .width(130.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut draft.backend,
                                ConnectionBackend::Ssh,
                                tr(lang, "backend_ssh"),
                            );
                            if cfg!(windows) {
                                ui.selectable_value(
                                    &mut draft.backend,
                                    ConnectionBackend::LocalWsl,
                                    tr(lang, "backend_wsl"),
                                );
                            }
                            ui.selectable_value(
                                &mut draft.backend,
                                ConnectionBackend::Rdp,
                                tr(lang, "backend_rdp"),
                            );
                        });
                    if draft.backend != previous_backend {
                        match draft.backend {
                            ConnectionBackend::Rdp if draft.port == "22" => {
                                draft.port = "3389".to_owned();
                            }
                            ConnectionBackend::Ssh
                                if draft.port == "3389" || draft.port == "5986" =>
                            {
                                draft.port = "22".to_owned();
                            }
                            _ => {}
                        }
                        if draft.backend == ConnectionBackend::Rdp && draft.gateway == "direct" {
                            draft.gateway.clear();
                        } else if draft.backend != ConnectionBackend::Rdp
                            && draft.gateway.is_empty()
                        {
                            draft.gateway = "direct".to_owned();
                        }
                        if draft.backend == ConnectionBackend::Rdp {
                            draft.auth = crate::domain::AuthKind::Password;
                            if draft.secret == "~/.ssh/id_ed25519" {
                                draft.secret.clear();
                            }
                        }
                    }
                });
                if draft.backend != ConnectionBackend::LocalWsl {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(tr(lang, "ip_label"))
                                .size(13.0)
                                .color(palette.muted),
                        );
                        singleline_input(ui, palette, lang, &mut draft.ip, 190.0, false, None);
                    });
                    if !(draft.backend == ConnectionBackend::Ssh
                        && draft.bastion_id.is_some())
                    {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(tr(lang, "port_label"))
                                    .size(13.0)
                                    .color(palette.muted),
                            );
                            singleline_input(ui, palette, lang, &mut draft.port, 60.0, false, None);
                        });
                    }
                }
            });
            if draft.backend == ConnectionBackend::Ssh {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(tr(lang, "user_label"))
                                .size(13.0)
                                .color(palette.muted),
                        );
                        singleline_input(ui, palette, lang, &mut draft.user, 210.0, false, None);
                    });
                    if draft.bastion_id.is_some() {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(tr(lang, "secret_label"))
                                    .size(13.0)
                                    .color(palette.muted),
                            );
                            singleline_input(
                                ui,
                                palette,
                                lang,
                                &mut draft.secret,
                                210.0,
                                true,
                                None,
                            );
                        });
                    } else {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(tr(lang, "auth_label"))
                                    .size(13.0)
                                    .color(palette.muted),
                            );
                            let previous_auth = draft.auth;
                            ComboBox::from_id_salt("host_auth")
                                .icon(combo_icon)
                                .selected_text(draft.auth.label())
                                .width(150.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut draft.auth,
                                        crate::domain::AuthKind::Key,
                                        tr(lang, "public_key"),
                                    );
                                    ui.selectable_value(
                                        &mut draft.auth,
                                        crate::domain::AuthKind::Password,
                                        tr(lang, "password"),
                                    );
                                    ui.selectable_value(
                                        &mut draft.auth,
                                        crate::domain::AuthKind::Agent,
                                        tr(lang, "ssh_agent"),
                                    );
                                });
                            if draft.auth != previous_auth {
                                draft.secret.clear();
                                if draft.auth == crate::domain::AuthKind::Key
                                    && draft.key_source == crate::domain::KeySource::FileSystem
                                {
                                    draft.secret = "~/.ssh/id_ed25519".to_owned();
                                }
                            }
                        });
                    }
                });
                if draft.bastion_id.is_some() {
                    ui.label(
                        RichText::new(tr(lang, "bastion_target_hint"))
                            .size(11.0)
                            .color(palette.amber),
                    );
                } else {
                ui.add_space(4.0);
                match draft.auth {
                    crate::domain::AuthKind::Key => {
                        ui.label(
                            RichText::new(tr(lang, "key_source"))
                                .size(13.0)
                                .color(palette.muted),
                        );
                        ui.horizontal(|ui| {
                            let previous_source = draft.key_source;
                            ui.selectable_value(
                                &mut draft.key_source,
                                crate::domain::KeySource::Managed,
                                tr(lang, "managed_key"),
                            );
                            ui.selectable_value(
                                &mut draft.key_source,
                                crate::domain::KeySource::FileSystem,
                                tr(lang, "filesystem_key"),
                            );
                            if draft.key_source != previous_source {
                                draft.secret.clear();
                                if draft.key_source == crate::domain::KeySource::FileSystem {
                                    draft.secret = "~/.ssh/id_ed25519".to_owned();
                                }
                            }
                        });
                        match draft.key_source {
                            crate::domain::KeySource::Managed => {
                                if app.saved_keys.is_empty() {
                                    ui.colored_label(
                                        palette.amber,
                                        RichText::new(tr(lang, "no_managed_keys")).size(13.0),
                                    );
                                } else {
                                    ComboBox::from_id_salt("host_managed_key")
                                        .icon(combo_icon)
                                        .selected_text(
                                            draft
                                                .key_id
                                                .and_then(|id| {
                                                    app.saved_keys.iter().find(|key| key.id == id)
                                                })
                                                .map(|key| key.name.as_str())
                                                .unwrap_or(tr(lang, "select_key")),
                                        )
                                        .width(260.0)
                                        .show_ui(ui, |ui| {
                                            for key in &app.saved_keys {
                                                ui.selectable_value(
                                                    &mut draft.key_id,
                                                    Some(key.id),
                                                    format!("{} · {}", key.name, key.fingerprint),
                                                );
                                            }
                                        });
                                }
                                if ui.small_button(tr(lang, "manage_keys")).clicked() {
                                    app.keyring_open = true;
                                }
                            }
                            crate::domain::KeySource::FileSystem => {
                                ui.label(
                                    RichText::new(tr(lang, "private_key_path"))
                                        .size(13.0)
                                        .color(palette.muted),
                                );
                                path_input_with_browse(
                                    ui,
                                    palette,
                                    lang,
                                    &mut draft.secret,
                                    "Select SSH private key",
                                    "~/.ssh/id_ed25519",
                                );
                                ui.colored_label(
                                    palette.amber,
                                    RichText::new(tr(lang, "external_key_warning")).size(13.0),
                                );
                            }
                        }
                    }
                    crate::domain::AuthKind::Password => {
                        ui.label(
                            RichText::new(tr(lang, "secret_label"))
                                .size(13.0)
                                .color(palette.muted),
                        );
                        singleline_input(
                            ui,
                            palette,
                            lang,
                            &mut draft.secret,
                            ui.available_width(),
                            true,
                            None,
                        );
                    }
                    crate::domain::AuthKind::Agent => {
                        ui.label(
                            RichText::new(tr(lang, "ssh_agent_hint"))
                                .size(13.0)
                                .color(palette.muted),
                        );
                    }
                }
                }
            } else if draft.backend == ConnectionBackend::LocalWsl {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(tr(lang, "wsl_distro"))
                        .size(13.0)
                        .color(palette.muted),
                );
                singleline_input(
                    ui,
                    palette,
                    lang,
                    &mut draft.wsl_distro,
                    ui.available_width(),
                    false,
                    None,
                );
                ui.label(
                    RichText::new(tr(lang, "wsl_distro_hint"))
                        .size(13.0)
                        .color(palette.muted),
                );
            } else {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(tr(lang, "user_label"))
                                .size(13.0)
                                .color(palette.muted),
                        );
                        singleline_input(ui, palette, lang, &mut draft.user, 210.0, false, None);
                    });
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(tr(lang, "rdp_password"))
                                .size(13.0)
                                .color(palette.muted),
                        );
                        singleline_input(ui, palette, lang, &mut draft.secret, 210.0, true, None);
                    });
                });
                ui.label(
                    RichText::new(tr(lang, "rdp_domain"))
                        .size(13.0)
                        .color(palette.muted),
                );
                singleline_input(
                    ui,
                    palette,
                    lang,
                    &mut draft.gateway,
                    ui.available_width(),
                    false,
                    None,
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(tr(lang, "rdp_target_os"))
                        .size(13.0)
                        .color(palette.muted),
                );
                ComboBox::from_id_salt("rdp_target_os")
                    .icon(combo_icon)
                    .selected_text(match draft.os {
                        crate::domain::HostOs::Windows => tr(lang, "rdp_target_windows"),
                        crate::domain::HostOs::Unknown => tr(lang, "rdp_target_auto"),
                        _ => tr(lang, "rdp_target_linux"),
                    })
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut draft.os,
                            crate::domain::HostOs::Unknown,
                            tr(lang, "rdp_target_auto"),
                        );
                        ui.selectable_value(
                            &mut draft.os,
                            crate::domain::HostOs::Windows,
                            tr(lang, "rdp_target_windows"),
                        );
                        ui.selectable_value(
                            &mut draft.os,
                            crate::domain::HostOs::Linux,
                            tr(lang, "rdp_target_linux"),
                        );
                    });
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(tr(lang, "folder_label"))
                            .size(13.0)
                            .color(palette.muted),
                    );
                    ComboBox::from_id_salt("host_folder")
                        .icon(combo_icon)
                        .selected_text(
                            draft
                                .folder_id
                                .and_then(|id| {
                                    folders.iter().find(|(folder_id, _)| *folder_id == id)
                                })
                                .map(|(_, label)| label.as_str())
                                .unwrap_or(tr(lang, "sessions_auto")),
                        )
                        .width(260.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut draft.folder_id,
                                None,
                                tr(lang, "sessions_auto"),
                            );
                            for (id, label) in &folders {
                                ui.selectable_value(&mut draft.folder_id, Some(*id), label);
                            }
                        });
                });
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(tr(lang, "environment"))
                            .size(13.0)
                            .color(palette.muted),
                    );
                    singleline_input(
                        ui,
                        palette,
                        lang,
                        &mut draft.environment,
                        130.0,
                        false,
                        None,
                    );
                });
            });
            } else {
                ui.label(
                    RichText::new(tr(lang, "note"))
                        .size(13.0)
                        .color(palette.muted),
                );
                TextInput::multiline(&mut draft.note)
                    .desired_size([ui.available_width(), 72.0])
                    .hint_text(tr(lang, "note_hint"))
                    .show(ui, palette, lang);
                ui.label(
                    RichText::new(tr(lang, "startup_command"))
                        .size(13.0)
                        .color(palette.muted),
                );
                TextInput::multiline(&mut draft.startup_command)
                    .desired_size([ui.available_width(), 84.0])
                    .hint_text(tr(lang, "startup_command_hint"))
                    .show(ui, palette, lang);
                ui.label(
                    RichText::new(tr(lang, "env_vars"))
                        .size(13.0)
                        .color(palette.muted),
                );
                TextInput::multiline(&mut draft.env_vars)
                    .desired_size([ui.available_width(), 60.0])
                    .hint_text(tr(lang, "env_vars_hint"))
                    .show(ui, palette, lang);
                ui.add_space(4.0);
                if draft.backend == ConnectionBackend::Ssh {
                    if draft.bastion_id.is_none() {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(tr(lang, "gateway"))
                                        .size(13.0)
                                        .color(palette.muted),
                                );
                                singleline_input(
                                    ui,
                                    palette,
                                    lang,
                                    &mut draft.gateway,
                                    300.0,
                                    false,
                                    None,
                                );
                            });
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(tr(lang, "keep_alive"))
                                        .size(13.0)
                                        .color(palette.muted),
                                );
                                singleline_input(
                                    ui,
                                    palette,
                                    lang,
                                    &mut draft.keep_alive,
                                    70.0,
                                    false,
                                    None,
                                );
                            });
                        });
                        ui.label(
                            RichText::new(tr(lang, "keep_alive_hint"))
                                .size(11.0)
                                .color(palette.muted),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(tr(lang, "jump_host"))
                                .size(13.0)
                                .color(palette.muted),
                        );
                        let jump_label = draft
                            .jump_host_id
                            .and_then(|id| {
                                jump_candidates
                                    .iter()
                                    .find(|(candidate_id, _)| *candidate_id == id)
                                    .map(|(_, label)| label.clone())
                            })
                            .unwrap_or_else(|| tr(lang, "jump_none").to_owned());
                        ComboBox::from_id_salt("host_jump_host")
                            .icon(combo_icon)
                            .selected_text(jump_label)
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut draft.jump_host_id,
                                    None,
                                    tr(lang, "jump_none"),
                                );
                                for (id, label) in &jump_candidates {
                                    ui.selectable_value(
                                        &mut draft.jump_host_id,
                                        Some(*id),
                                        label,
                                    );
                                }
                            });
                        if draft.jump_host_id.is_some() {
                            ui.label(
                                RichText::new(tr(lang, "jump_host_hint"))
                                    .size(12.0)
                                    .color(palette.muted),
                            );
                        }
                    }
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(4.0);
                    let mut via_bastion = draft.bastion_id.is_some();
                    let toggle = ui.add_enabled(
                        !bastion_candidates.is_empty() || via_bastion,
                        egui::Checkbox::new(
                            &mut via_bastion,
                            RichText::new(tr(lang, "via_bastion")).size(13.0),
                        ),
                    );
                    if toggle.changed() {
                        if via_bastion {
                            draft.bastion_id =
                                bastion_candidates.first().map(|(id, _)| *id);
                            if draft.bastion_id.is_some() {
                                if draft.auth != crate::domain::AuthKind::Password {
                                    draft.secret.clear();
                                }
                                draft.auth = crate::domain::AuthKind::Password;
                                draft.key_id = None;
                                draft.bastion_kind = BastionKind::Disabled;
                                draft.jump_host_id = None;
                            }
                        } else {
                            draft.bastion_id = None;
                        }
                    }
                    if draft.bastion_id.is_some() {
                        ui.label(
                            RichText::new(tr(lang, "bastion_host"))
                                .size(13.0)
                                .color(palette.muted),
                        );
                        let selected = draft
                            .bastion_id
                            .and_then(|id| {
                                bastion_candidates
                                    .iter()
                                    .find(|(candidate_id, _)| *candidate_id == id)
                                    .map(|(_, label)| label.clone())
                            })
                            .unwrap_or_else(|| tr(lang, "bastion_none").to_owned());
                        ComboBox::from_id_salt("host_bastion")
                            .icon(combo_icon)
                            .selected_text(selected)
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                for (id, label) in &bastion_candidates {
                                    ui.selectable_value(&mut draft.bastion_id, Some(*id), label);
                                }
                            });
                        ui.label(
                            RichText::new(tr(lang, "bastion_asset_selector"))
                                .size(13.0)
                                .color(palette.muted),
                        );
                        singleline_input(
                            ui,
                            palette,
                            lang,
                            &mut draft.asset_selector,
                            ui.available_width(),
                            false,
                            None,
                        );
                        ui.label(
                            RichText::new(tr(lang, "bastion_asset_selector_hint"))
                                .size(11.0)
                                .color(palette.muted),
                        );
                        ui.label(
                            RichText::new(tr(lang, "bastion_ready_pattern"))
                                .size(13.0)
                                .color(palette.muted),
                        );
                        singleline_input(
                            ui,
                            palette,
                            lang,
                            &mut draft.ready_pattern,
                            ui.available_width(),
                            false,
                            None,
                        );
                        ui.label(
                            RichText::new(tr(lang, "bastion_ready_pattern_hint"))
                                .size(11.0)
                                .color(palette.muted),
                        );
                    } else {
                        ui.label(
                            RichText::new(tr(lang, "bastion_kind"))
                                .size(13.0)
                                .color(palette.muted),
                        );
                        ComboBox::from_id_salt("host_bastion_kind")
                            .icon(combo_icon)
                            .selected_text(bastion_kind_label(draft.bastion_kind, lang))
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut draft.bastion_kind,
                                    BastionKind::Disabled,
                                    tr(lang, "bastion_kind_disabled"),
                                );
                                ui.selectable_value(
                                    &mut draft.bastion_kind,
                                    BastionKind::Manual,
                                    tr(lang, "bastion_kind_manual"),
                                );
                                ui.selectable_value(
                                    &mut draft.bastion_kind,
                                    BastionKind::Sangfor,
                                    tr(lang, "bastion_kind_sangfor"),
                                );
                                ui.selectable_value(
                                    &mut draft.bastion_kind,
                                    BastionKind::QiAnXin,
                                    tr(lang, "bastion_kind_qianxin"),
                                );
                                ui.selectable_value(
                                    &mut draft.bastion_kind,
                                    BastionKind::H3c,
                                    tr(lang, "bastion_kind_h3c"),
                                );
                            });
                        ui.label(
                            RichText::new(tr(lang, "bastion_kind_hint"))
                                .size(11.0)
                                .color(palette.muted),
                        );
                        if matches!(
                            draft.bastion_kind,
                            BastionKind::Manual | BastionKind::QiAnXin | BastionKind::H3c
                        ) {
                            ui.label(
                                RichText::new(tr(lang, "bastion_manual_mode_note"))
                                    .size(11.0)
                                    .color(palette.amber),
                            );
                        }
                        if bastion_candidates.is_empty() {
                            ui.label(
                                RichText::new(tr(lang, "bastion_no_candidates"))
                                    .size(11.0)
                                    .color(palette.amber),
                            );
                        }
                    }
                }
            }
                });
            ui.add_space(4.0);
            if !editing {
                ui.checkbox(
                    &mut draft.connect_after_save,
                    RichText::new(tr(lang, "connect_after_save")).size(13.0),
                );
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let key_ready = if draft.bastion_id.is_some() {
                    true
                } else {
                    match draft.auth {
                        crate::domain::AuthKind::Key => match draft.key_source {
                            crate::domain::KeySource::Managed => draft.key_id.is_some(),
                            crate::domain::KeySource::FileSystem => !draft.secret.trim().is_empty(),
                        },
                        crate::domain::AuthKind::Password => !draft.secret.is_empty(),
                        crate::domain::AuthKind::Agent => true,
                    }
                };
                let pattern_ready = draft.ready_pattern.trim().is_empty()
                    || regex::Regex::new(draft.ready_pattern.trim()).is_ok();
                let valid = !draft.name.trim().is_empty()
                    && pattern_ready
                    && match draft.backend {
                        ConnectionBackend::Ssh => !draft.ip.trim().is_empty() && key_ready,
                        ConnectionBackend::LocalWsl => true,
                        ConnectionBackend::Rdp => {
                            !draft.ip.trim().is_empty() && !draft.user.trim().is_empty()
                        }
                    };
                if ui
                    .add_enabled(
                        valid,
                        egui::Button::new(
                            RichText::new(tr(lang, "save"))
                                .size(13.0)
                                .color(palette.on_accent),
                        )
                        .fill(palette.accent)
                        .stroke(Stroke::NONE)
                        .min_size(Vec2::new(100.0, 30.0)),
                    )
                    .clicked()
                {
                    save = true;
                }
                if secondary_button(ui, palette, tr(lang, "cancel")).clicked() {
                    close_requested = true;
                }
            });
        },
    );

    if close_requested || header_close {
        return;
    }
    if save {
        app.save_host(draft);
    } else {
        app.host_dialog = Some(draft);
    }
}

fn bastion_kind_label(kind: BastionKind, lang: Language) -> &'static str {
    match kind {
        BastionKind::Disabled => tr(lang, "bastion_kind_disabled"),
        BastionKind::Manual => tr(lang, "bastion_kind_manual"),
        BastionKind::Sangfor => tr(lang, "bastion_kind_sangfor"),
        BastionKind::QiAnXin => tr(lang, "bastion_kind_qianxin"),
        BastionKind::H3c => tr(lang, "bastion_kind_h3c"),
    }
}

pub(super) fn folder_window(
    app: &mut ShellCoreApp,
    ctx: &egui::Context,
    palette: Palette,
    lang: Language,
) {
    let Some(mut draft) = app.folder_dialog.take() else {
        return;
    };
    let mut save = false;
    let mut close_requested = false;
    let mut folders = Vec::new();
    flatten_folders(&app.hosts, "", &mut folders);
    let (header_close, _) = dialog_window(
        ctx,
        "folder_dialog",
        tr(lang, "add_folder_title"),
        Icon::FolderPlus,
        420.0,
        None,
        false,
        palette,
        |ui| {
            field(ui, palette, lang, tr(lang, "folder_name"), &mut draft.name);
            ui.label(
                RichText::new(tr(lang, "parent_folder"))
                    .size(13.0)
                    .color(palette.muted),
            );
            ComboBox::from_id_salt("folder_parent")
                .icon(combo_icon)
                .selected_text(
                    draft
                        .parent_id
                        .and_then(|id| folders.iter().find(|(folder_id, _)| *folder_id == id))
                        .map(|(_, label)| label.as_str())
                        .unwrap_or(tr(lang, "top_level")),
                )
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut draft.parent_id, None, tr(lang, "top_level"));
                    for (id, label) in &folders {
                        ui.selectable_value(&mut draft.parent_id, Some(*id), label);
                    }
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !draft.name.trim().is_empty(),
                        egui::Button::new(
                            RichText::new(tr(lang, "add"))
                                .size(13.0)
                                .color(palette.on_accent),
                        )
                        .fill(palette.accent)
                        .stroke(Stroke::NONE),
                    )
                    .clicked()
                {
                    save = true;
                }
                if secondary_button(ui, palette, tr(lang, "cancel")).clicked() {
                    close_requested = true;
                }
            });
        },
    );
    if close_requested || header_close {
        return;
    }
    if save {
        app.add_folder(draft);
    } else {
        app.folder_dialog = Some(draft);
    }
}

pub(super) fn delete_folder_window(
    app: &mut ShellCoreApp,
    ctx: &egui::Context,
    palette: Palette,
    lang: Language,
) {
    let Some(folder_id) = app.folder_delete else {
        return;
    };
    let Some(folder) = crate::domain::find_folder(&app.hosts, folder_id).cloned() else {
        app.folder_delete = None;
        return;
    };
    let mut confirm = false;
    let mut close_requested = false;
    let warning = tr(lang, "delete_folder_warning")
        .replace("{name}", &folder.title)
        .replace("{hosts}", &folder.host_count().to_string())
        .replace("{folders}", &folder.folder_count().to_string());

    let (header_close, _) = dialog_window(
        ctx,
        "folder_delete_dialog",
        tr(lang, "delete_folder"),
        Icon::Trash,
        460.0,
        None,
        false,
        palette,
        |ui| {
            ui.label(
                RichText::new(&folder.title)
                    .size(16.0)
                    .strong()
                    .color(palette.text),
            );
            ui.add_space(6.0);
            ui.label(RichText::new(warning).size(13.0).color(palette.text_soft));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(tr(lang, "delete"))
                                .size(13.0)
                                .color(Color32::WHITE),
                        )
                        .fill(palette.red)
                        .stroke(Stroke::NONE)
                        .min_size(Vec2::new(100.0, 30.0)),
                    )
                    .clicked()
                {
                    confirm = true;
                }
                if secondary_button(ui, palette, tr(lang, "cancel")).clicked() {
                    close_requested = true;
                }
            });
        },
    );

    if close_requested || header_close {
        app.folder_delete = None;
        return;
    }
    if confirm {
        app.delete_folder(folder_id);
        app.folder_delete = None;
    }
}

pub(super) fn delete_host_window(
    app: &mut ShellCoreApp,
    ctx: &egui::Context,
    palette: Palette,
    lang: Language,
) {
    let Some(host_id) = app.host_delete else {
        return;
    };
    let Some(host) = crate::domain::find_host(&app.hosts, host_id).cloned() else {
        app.host_delete = None;
        return;
    };
    let mut confirm = false;
    let mut close_requested = false;
    let warning = tr(lang, "delete_host_warning")
        .replace("{name}", &host.name)
        .replace("{address}", &host.address());

    let (header_close, _) = dialog_window(
        ctx,
        "host_delete_dialog",
        tr(lang, "delete_host"),
        Icon::Trash,
        460.0,
        None,
        false,
        palette,
        |ui| {
            ui.label(
                RichText::new(&host.name)
                    .size(16.0)
                    .strong()
                    .color(palette.text),
            );
            ui.add_space(6.0);
            ui.label(RichText::new(warning).size(13.0).color(palette.text_soft));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(tr(lang, "delete"))
                                .size(13.0)
                                .color(Color32::WHITE),
                        )
                        .fill(palette.red)
                        .stroke(Stroke::NONE)
                        .min_size(Vec2::new(100.0, 30.0)),
                    )
                    .clicked()
                {
                    confirm = true;
                }
                if secondary_button(ui, palette, tr(lang, "cancel")).clicked() {
                    close_requested = true;
                }
            });
        },
    );

    if close_requested || header_close {
        app.host_delete = None;
        return;
    }
    if confirm {
        app.delete_host(host_id);
        app.host_delete = None;
    }
}
