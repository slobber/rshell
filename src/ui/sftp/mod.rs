use eframe::egui::{
    self, Align, CornerRadius, FontId, Frame, Layout, Margin, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, Vec2,
};

use crate::app::{SftpFileDialog, SftpFileOperation, ShellCoreApp};
use crate::domain::{find_host, FileEntry, SessionTab, TransferDestination, TransferDirection};
use crate::icons::Icon;
use crate::theme::Palette;
use crate::ui::components::icon_button;

mod actions;
mod browser;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SftpPaneSide {
    Left,
    Right,
}

#[derive(Clone, Debug)]
pub(super) struct SftpDragPayload {
    pub(super) source: SftpPaneSide,
    pub(super) names: Vec<String>,
}

pub fn drag_ghost(app: &ShellCoreApp, ctx: &egui::Context) {
    let Some(payload) = egui::DragAndDrop::payload::<SftpDragPayload>(ctx) else {
        return;
    };
    let Some(pointer) = ctx.pointer_hover_pos() else {
        return;
    };
    let Some(first) = payload.names.first() else {
        return;
    };
    let palette = Palette::for_mode(app.settings.theme);
    egui::Area::new(egui::Id::unique("sftp_drag_ghost"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pointer + Vec2::new(16.0, 12.0))
        .interactable(false)
        .show(ctx, |ui| {
            Frame::new()
                .fill(palette.panel_alt)
                .stroke(Stroke::new(1.0, palette.accent))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        crate::icons::image(ui, Icon::File, 14.0, palette.accent);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(first).size(13.0).color(palette.text));
                            if payload.names.len() > 1 {
                                let more = app
                                    .t("drag_files_total")
                                    .replace("{count}", &payload.names.len().to_string());
                                ui.label(RichText::new(more).size(11.0).color(palette.muted));
                            }
                        });
                    });
                });
        });
}

pub fn draw(app: &mut ShellCoreApp, ui: &mut Ui, tab: &mut SessionTab, palette: Palette) {
    let Some(host) = find_host(&app.hosts, tab.host_id).cloned() else {
        return;
    };
    let mut connected_hosts = app.connected_ssh_hosts();
    let left_host = tab
        .left_host_id
        .and_then(|host_id| find_host(&app.hosts, host_id).cloned());
    let left_remote = tab.left_host_id.is_some();
    if let Some(source) = &left_host {
        if !connected_hosts.iter().any(|(id, _)| *id == source.id) {
            connected_hosts.push((source.id, source.name.clone()));
        }
    }
    let mut right_choices = connected_hosts.clone();
    if !right_choices.iter().any(|(id, _)| *id == host.id) {
        right_choices.push((host.id, host.name.clone()));
    }
    let available = ui.available_size();
    let bottom_height = 34.0;
    let content_height = (available.y - bottom_height).max(80.0);

    ui.allocate_ui_with_layout(
        Vec2::new(available.x, content_height),
        Layout::top_down(Align::Min),
        |ui| {
            let body_height = ui.available_height();
            let total_width = ui.available_width();
            let center_width = 43.0;
            let pane_width = ((total_width - center_width) * 0.5).max(120.0);
            let mut local_action = browser::BrowserAction::default();
            let mut remote_action = browser::BrowserAction::default();
            let mut upload = false;
            let mut download = false;
            let mut left_rect = Rect::NOTHING;
            let mut right_rect = Rect::NOTHING;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                left_rect = ui
                    .allocate_ui_with_layout(
                        Vec2::new(pane_width, body_height),
                        Layout::top_down(Align::Min),
                        |ui| {
                            local_action = browser::browser_pane(
                                ui,
                                app,
                                SftpPaneSide::Left,
                                &tab.local_cwd,
                                &mut tab.local_path_input,
                                &mut tab.local_path_suggestions,
                                &mut tab.local_rename,
                                &mut tab.local_rename_pending,
                                &tab.local_entries,
                                &mut tab.local_selected,
                                &mut tab.local_anchor,
                                &mut tab.local_columns,
                                &mut tab.local_sort,
                                left_remote,
                                left_host.as_ref(),
                                Some(&connected_hosts),
                                true,
                                tab.left_loading,
                                tab.local_error.as_deref(),
                                palette,
                            );
                        },
                    )
                    .response
                    .rect;
                ui.allocate_ui_with_layout(
                    Vec2::new(center_width, body_height),
                    Layout::top_down(Align::Center),
                    |ui| {
                        ui.set_min_size(Vec2::new(center_width, body_height));
                        ui.set_max_size(Vec2::new(center_width, body_height));
                        let rect = ui.max_rect();
                        ui.painter()
                            .rect_filled(rect, CornerRadius::ZERO, palette.panel);
                        ui.painter().vline(
                            rect.left(),
                            rect.y_range(),
                            Stroke::new(1.0, palette.border),
                        );
                        ui.painter().vline(
                            rect.right(),
                            rect.y_range(),
                            Stroke::new(1.0, palette.border),
                        );
                        ui.add_space((body_height * 0.33).max(40.0));
                        if icon_button(
                            ui,
                            palette,
                            Icon::ChevronsRight,
                            18.0,
                            app.t("upload"),
                            !tab.local_selected.is_empty(),
                        )
                        .clicked()
                        {
                            upload = true;
                        }
                        ui.add_space(4.0);
                        if icon_button(
                            ui,
                            palette,
                            Icon::ChevronsLeft,
                            18.0,
                            app.t("download"),
                            !tab.remote_selected.is_empty(),
                        )
                        .clicked()
                        {
                            download = true;
                        }
                        ui.add_space(8.0);
                        if icon_button(
                            ui,
                            palette,
                            Icon::CirclesRelation,
                            16.0,
                            app.t("sync_browse"),
                            tab.sync_browse,
                        )
                        .clicked()
                        {
                            tab.sync_browse = !tab.sync_browse;
                        }
                        ui.add_space(8.0);
                        if icon_button(
                            ui,
                            palette,
                            Icon::Terminal,
                            16.0,
                            app.t("follow_terminal"),
                            tab.follow_terminal,
                        )
                        .clicked()
                        {
                            tab.follow_terminal = !tab.follow_terminal;
                            if tab.follow_terminal {
                                tab.followed_cwd.clear();
                            }
                        }
                    },
                );
                right_rect = ui
                    .allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), body_height),
                        Layout::top_down(Align::Min),
                        |ui| {
                            remote_action = browser::browser_pane(
                                ui,
                                app,
                                SftpPaneSide::Right,
                                &tab.remote_cwd,
                                &mut tab.remote_path_input,
                                &mut tab.remote_path_suggestions,
                                &mut tab.remote_rename,
                                &mut tab.remote_rename_pending,
                                &tab.remote_entries,
                                &mut tab.remote_selected,
                                &mut tab.remote_anchor,
                                &mut tab.remote_columns,
                                &mut tab.remote_sort,
                                true,
                                Some(&host),
                                Some(&right_choices),
                                false,
                                tab.remote_loading,
                                tab.remote_error.as_deref(),
                                palette,
                            );
                        },
                    )
                    .response
                    .rect;
            });

            let hovered_external = ui.ctx().input(|input| !input.raw.hovered_files.is_empty());
            let dropped_external = ui.ctx().input(|input| input.raw.dropped_files.clone());
            let drop_target = ui.ctx().pointer_latest_pos().and_then(|pointer| {
                if right_rect.contains(pointer) {
                    Some((
                        tab.id,
                        tab.remote_cwd.clone(),
                        TransferDestination::RightRemote,
                        right_rect,
                    ))
                } else if left_rect.contains(pointer) && left_remote {
                    tab.left_session_id.map(|session_id| {
                        (
                            session_id,
                            tab.local_cwd.clone(),
                            TransferDestination::LeftRemote,
                            left_rect,
                        )
                    })
                } else {
                    None
                }
            });
            if hovered_external {
                if let Some((_, _, _, rect)) = &drop_target {
                    paint_drop_overlay(ui, *rect, app, palette);
                }
            }
            if !dropped_external.is_empty() {
                if let Some((session_id, directory, destination, _)) = drop_target {
                    let paths = dropped_external
                        .iter()
                        .map(|file| file.path().to_path_buf())
                        .collect::<Vec<_>>();
                    app.queue_upload_paths(tab, session_id, &directory, destination, &paths);
                }
            }

            if let Some(source) = local_action.source_change {
                tab.local_path_suggestions.clear();
                tab.local_rename = None;
                tab.local_rename_pending = None;
                app.set_sftp_left_source(tab, source);
            }
            let left_remote_now = tab.left_host_id.is_some();
            {
                if local_action.go_up {
                    tab.local_path_suggestions.clear();
                    tab.local_rename = None;
                    tab.local_rename_pending = None;
                    if left_remote_now {
                        tab.local_cwd = browser::parent_path(&tab.local_cwd, true);
                        tab.local_selected.clear();
                        tab.local_anchor = None;
                        request_left_directory(app, tab);
                    } else {
                        tab.local_cwd = crate::local_fs::parent(&tab.local_cwd);
                        tab.local_selected.clear();
                        tab.local_anchor = None;
                        crate::app::sessions::refresh_local_directory(tab);
                    }
                }
                if let Some(path) = local_action.navigate {
                    tab.local_path_suggestions.clear();
                    tab.local_rename = None;
                    tab.local_rename_pending = None;
                    tab.local_cwd = if left_remote_now {
                        path
                    } else {
                        crate::local_fs::normalize_local_path(&path)
                    };
                    tab.local_selected.clear();
                    tab.local_anchor = None;
                    if left_remote_now {
                        request_left_directory(app, tab);
                    } else {
                        crate::app::sessions::refresh_local_directory(tab);
                    }
                }
                if let Some(dir) = local_action.open_dir {
                    tab.local_path_suggestions.clear();
                    tab.local_rename = None;
                    tab.local_rename_pending = None;
                    tab.local_cwd = if left_remote_now {
                        browser::join_path(&tab.local_cwd, &dir)
                    } else {
                        crate::local_fs::join(&tab.local_cwd, &dir)
                    };
                    tab.local_selected.clear();
                    tab.local_anchor = None;
                    if left_remote_now {
                        request_left_directory(app, tab);
                    } else {
                        crate::app::sessions::refresh_local_directory(tab);
                    }
                }
                if let Some((old_name, new_name)) = local_action.rename_inline {
                    tab.local_rename = None;
                    tab.local_rename_pending = None;
                    tab.local_selected.clear();
                    tab.local_anchor = None;
                    if left_remote_now {
                        if let Some(session_id) = tab.left_session_id {
                            let old_path = browser::join_path(&tab.local_cwd, &old_name);
                            let new_path = browser::join_path(&tab.local_cwd, &new_name);
                            if !app.ssh.rename_remote_entry(session_id, old_path, new_path) {
                                app.toast(app.t("sftp_channel_unavailable"));
                            }
                        }
                    } else {
                        let old_path = crate::local_fs::resolve(&crate::local_fs::join(
                            &tab.local_cwd,
                            &old_name,
                        ));
                        let new_path = crate::local_fs::resolve(&crate::local_fs::join(
                            &tab.local_cwd,
                            &new_name,
                        ));
                        match std::fs::rename(&old_path, &new_path) {
                            Ok(()) => crate::app::sessions::refresh_local_directory(tab),
                            Err(error) => app.log(
                                crate::domain::LogLevel::Error,
                                format!("Could not rename {}: {error}", old_path.display()),
                            ),
                        }
                    }
                }
                if local_action.refresh {
                    if left_remote_now {
                        request_left_directory(app, tab);
                    } else {
                        crate::app::sessions::refresh_local_directory(tab);
                    }
                }
                if let Some(name) = local_action.open_file {
                    tab.local_selected.clear();
                    tab.local_selected.push(name.clone());
                    tab.local_anchor = None;
                    let path = if left_remote_now {
                        browser::join_path(&tab.local_cwd, &name)
                    } else {
                        crate::local_fs::join(&tab.local_cwd, &name)
                    };
                    if left_remote_now {
                        if let Some(session_id) = tab.left_session_id {
                            app.editor_dialog = Some(crate::app::EditorDialog {
                                path: path.clone(),
                                remote: true,
                                tab_id: Some(session_id),
                                content: "Loading remote file…".to_owned(),
                                truncated: false,
                            });
                            app.ssh.read_remote_file(session_id, path);
                        }
                    } else {
                        match crate::local_fs::read_text(&path, 1024 * 1024) {
                            Ok((content, truncated)) => {
                                app.editor_dialog = Some(crate::app::EditorDialog {
                                    path,
                                    remote: false,
                                    tab_id: Some(tab.id),
                                    content,
                                    truncated,
                                });
                            }
                            Err(error) => app.log(crate::domain::LogLevel::Error, error),
                        }
                    }
                }
            }
            if let Some(names) = local_action.copy {
                if left_remote_now {
                    if let Some(session_id) = tab.left_session_id {
                        let paths = names
                            .iter()
                            .map(|name| browser::join_path(&tab.local_cwd, name))
                            .collect::<Vec<_>>();
                        app.copy_remote_paths_to_clipboard(session_id, &paths);
                    }
                } else {
                    let paths = names
                        .iter()
                        .map(|name| {
                            crate::local_fs::resolve(&crate::local_fs::join(&tab.local_cwd, name))
                        })
                        .collect::<Vec<_>>();
                    app.copy_local_paths_to_clipboard(&paths);
                }
            }
            if local_action.paste {
                if left_remote_now {
                    let paths = crate::ui::clipboard::clipboard_files();
                    if paths.is_empty() {
                        app.toast(app.t("clipboard_no_files"));
                    } else if let Some(session_id) = tab.left_session_id {
                        app.queue_upload_paths(
                            tab,
                            session_id,
                            &tab.local_cwd,
                            TransferDestination::LeftRemote,
                            &paths,
                        );
                    }
                } else {
                    app.paste_clipboard_to_local(tab.id);
                }
            }
            if let Some((direction, names)) = local_action.transfer {
                app.queue_transfers_for_tab(tab, direction, &names);
            }
            if local_action.new_folder {
                app.sftp_file_dialog = Some(sftp_file_dialog(
                    tab,
                    left_remote,
                    tab.left_session_id,
                    SftpFileOperation::NewFolder,
                    &tab.local_cwd,
                    "",
                    "",
                    false,
                ));
            }
            if let Some(name) = local_action.rename {
                app.sftp_file_dialog = Some(sftp_file_dialog(
                    tab,
                    left_remote,
                    tab.left_session_id,
                    SftpFileOperation::Rename,
                    &tab.local_cwd,
                    &name,
                    &name,
                    false,
                ));
            }
            if let Some((name, is_dir)) = local_action.delete {
                app.sftp_file_dialog = Some(sftp_file_dialog(
                    tab,
                    left_remote,
                    tab.left_session_id,
                    SftpFileOperation::Delete,
                    &tab.local_cwd,
                    &name,
                    "",
                    is_dir,
                ));
            }
            if let Some(name) = local_action.chmod {
                if let Some(session_id) = tab.left_session_id.filter(|_| left_remote) {
                    app.chmod_dialog = Some(crate::app::ChmodDialog {
                        path: browser::join_path(&tab.local_cwd, &name),
                        mode: "644".to_owned(),
                        tab_id: Some(session_id),
                    });
                }
            }
            if let Some(name) = local_action.hash {
                let path = if left_remote {
                    browser::join_path(&tab.local_cwd, &name)
                } else {
                    crate::local_fs::join(&tab.local_cwd, &name)
                };
                if left_remote {
                    if let Some(session_id) = tab.left_session_id {
                        app.hash_dialog = Some(crate::app::HashDialog {
                            path: path.clone(),
                            hashes: None,
                            copied: None,
                        });
                        app.ssh.hash_remote(session_id, path);
                    }
                } else {
                    match crate::ssh::hash_local(&path) {
                        Ok(hashes) => {
                            app.hash_dialog = Some(crate::app::HashDialog {
                                path,
                                hashes: Some(hashes),
                                copied: None,
                            });
                        }
                        Err(error) => app.log(crate::domain::LogLevel::Error, error),
                    }
                }
            }
            if let Some(host_id) = remote_action.source_change.flatten() {
                app.set_sftp_right_host(tab, host_id);
            }
            if remote_action.go_up {
                tab.remote_path_suggestions.clear();
                tab.remote_rename = None;
                tab.remote_rename_pending = None;
                tab.remote_cwd = browser::parent_path(&tab.remote_cwd, true);
                tab.remote_selected.clear();
                tab.remote_anchor = None;
                request_remote_directory(app, tab);
            }
            if let Some(path) = remote_action.navigate {
                tab.remote_path_suggestions.clear();
                tab.remote_rename = None;
                tab.remote_rename_pending = None;
                tab.remote_cwd = path;
                tab.remote_selected.clear();
                tab.remote_anchor = None;
                request_remote_directory(app, tab);
            }
            if let Some(dir) = remote_action.open_dir {
                tab.remote_path_suggestions.clear();
                tab.remote_rename = None;
                tab.remote_rename_pending = None;
                tab.remote_cwd = browser::join_path(&tab.remote_cwd, &dir);
                tab.remote_selected.clear();
                tab.remote_anchor = None;
                request_remote_directory(app, tab);
            }
            if let Some((old_name, new_name)) = remote_action.rename_inline {
                tab.remote_rename = None;
                tab.remote_rename_pending = None;
                tab.remote_selected.clear();
                tab.remote_anchor = None;
                let old_path = browser::join_path(&tab.remote_cwd, &old_name);
                let new_path = browser::join_path(&tab.remote_cwd, &new_name);
                if !app.ssh.rename_remote_entry(tab.id, old_path, new_path) {
                    app.toast(app.t("sftp_channel_unavailable"));
                }
            }
            if remote_action.refresh {
                request_remote_directory(app, tab);
            }
            if let Some(name) = remote_action.open_file {
                tab.remote_selected.clear();
                tab.remote_selected.push(name.clone());
                tab.remote_anchor = None;
                app.editor_dialog = Some(crate::app::EditorDialog {
                    path: browser::join_path(&tab.remote_cwd, &name),
                    remote: true,
                    tab_id: Some(tab.id),
                    content: "Loading remote file…".to_owned(),
                    truncated: false,
                });
                app.ssh
                    .read_remote_file(tab.id, browser::join_path(&tab.remote_cwd, &name));
            }
            if let Some((direction, names)) = remote_action.transfer {
                app.queue_transfers_for_tab(tab, direction, &names);
            }
            if remote_action.new_folder {
                app.sftp_file_dialog = Some(sftp_file_dialog(
                    tab,
                    true,
                    Some(tab.id),
                    SftpFileOperation::NewFolder,
                    &tab.remote_cwd,
                    "",
                    "",
                    false,
                ));
            }
            if let Some(name) = remote_action.rename {
                app.sftp_file_dialog = Some(sftp_file_dialog(
                    tab,
                    true,
                    Some(tab.id),
                    SftpFileOperation::Rename,
                    &tab.remote_cwd,
                    &name,
                    &name,
                    false,
                ));
            }
            if let Some((name, is_dir)) = remote_action.delete {
                app.sftp_file_dialog = Some(sftp_file_dialog(
                    tab,
                    true,
                    Some(tab.id),
                    SftpFileOperation::Delete,
                    &tab.remote_cwd,
                    &name,
                    "",
                    is_dir,
                ));
            }
            if let Some(name) = remote_action.chmod {
                app.chmod_dialog = Some(crate::app::ChmodDialog {
                    path: browser::join_path(&tab.remote_cwd, &name),
                    mode: "644".to_owned(),
                    tab_id: Some(tab.id),
                });
            }
            if let Some(name) = remote_action.hash {
                let path = browser::join_path(&tab.remote_cwd, &name);
                app.hash_dialog = Some(crate::app::HashDialog {
                    path: path.clone(),
                    hashes: None,
                    copied: None,
                });
                app.ssh.hash_remote(tab.id, path);
            }
            if let Some(names) = remote_action.copy {
                let paths = names
                    .iter()
                    .map(|name| browser::join_path(&tab.remote_cwd, name))
                    .collect::<Vec<_>>();
                app.copy_remote_paths_to_clipboard(tab.id, &paths);
            }
            if remote_action.paste {
                let paths = crate::ui::clipboard::clipboard_files();
                if paths.is_empty() {
                    app.toast(app.t("clipboard_no_files"));
                } else {
                    app.queue_upload_paths(
                        tab,
                        tab.id,
                        &tab.remote_cwd,
                        TransferDestination::RightRemote,
                        &paths,
                    );
                }
            }
            if let Some(payload) = local_action.drop_files {
                if payload.source == SftpPaneSide::Right {
                    app.queue_transfers_for_tab(tab, TransferDirection::Download, &payload.names);
                }
            }
            if let Some(payload) = remote_action.drop_files {
                if payload.source == SftpPaneSide::Left {
                    app.queue_transfers_for_tab(tab, TransferDirection::Upload, &payload.names);
                }
            }
            if upload {
                app.queue_transfer_for_tab(tab, TransferDirection::Upload);
            }
            if download {
                app.queue_transfer_for_tab(tab, TransferDirection::Download);
            }
        },
    );

    actions::action_bar(app, ui, tab, palette);
}

fn paint_drop_overlay(ui: &Ui, rect: Rect, app: &ShellCoreApp, palette: Palette) {
    let overlay = rect.shrink(3.0);
    ui.painter().rect_filled(
        overlay,
        CornerRadius::same(5),
        egui::Color32::from_rgba_unmultiplied(
            palette.accent.r(),
            palette.accent.g(),
            palette.accent.b(),
            28,
        ),
    );
    ui.painter().rect_stroke(
        overlay,
        CornerRadius::same(5),
        Stroke::new(2.0, palette.accent),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        overlay.center(),
        egui::Align2::CENTER_CENTER,
        app.t("drop_to_upload"),
        FontId::proportional(14.0),
        palette.text,
    );
}

fn request_remote_directory(app: &mut ShellCoreApp, tab: &mut SessionTab) {
    tab.remote_loading = true;
    tab.remote_error = None;
    tab.remote_request_path = tab.remote_cwd.clone();
    if !app.ssh.list_remote(tab.id, tab.remote_cwd.clone()) {
        tab.remote_loading = false;
        tab.remote_error = Some("SFTP channel is not available".to_owned());
    }
}

fn request_left_directory(app: &mut ShellCoreApp, tab: &mut SessionTab) {
    let Some(session_id) = tab.left_session_id else {
        return;
    };
    tab.left_loading = true;
    tab.local_error = None;
    tab.left_request_path = tab.local_cwd.clone();
    if !app.ssh.list_remote(session_id, tab.local_cwd.clone()) {
        tab.left_loading = false;
        tab.local_error = Some("SFTP channel is not available".to_owned());
    }
}

fn sftp_file_dialog(
    tab: &SessionTab,
    remote: bool,
    session_id: Option<u64>,
    operation: SftpFileOperation,
    directory: &str,
    item_name: &str,
    name_input: &str,
    is_dir: bool,
) -> SftpFileDialog {
    SftpFileDialog {
        tab_id: tab.id,
        session_id,
        remote,
        operation,
        directory: directory.to_owned(),
        item_name: item_name.to_owned(),
        name_input: name_input.to_owned(),
        is_dir,
        error: None,
    }
}
