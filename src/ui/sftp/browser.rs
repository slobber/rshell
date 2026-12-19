use std::time::{Duration, Instant};

use super::*;
use crate::domain::{
    Host, SftpColumnWidths, SftpRename, SftpSort, SftpSortColumn, SftpSortDirection,
    TransferDirection,
};
use crate::ui::components::{
    context_menu_item, context_menu_separator, host_icon, local_platform_icon, prepare_context_menu,
};
use crate::ui::text_input::TextInput;

#[derive(Default)]
pub(super) struct BrowserAction {
    pub(super) open_dir: Option<String>,
    pub(super) open_file: Option<String>,
    pub(super) go_up: bool,
    pub(super) refresh: bool,
    pub(super) navigate: Option<String>,
    pub(super) source_change: Option<Option<u64>>,
    pub(super) copy: Option<Vec<String>>,
    pub(super) paste: bool,
    pub(super) select_all: bool,
    pub(super) drop_files: Option<SftpDragPayload>,
    pub(super) transfer: Option<(TransferDirection, Vec<String>)>,
    pub(super) new_folder: bool,
    pub(super) rename: Option<String>,
    pub(super) rename_inline: Option<(String, String)>,
    pub(super) delete: Option<(String, bool)>,
    pub(super) chmod: Option<String>,
    pub(super) hash: Option<String>,
}

pub(super) fn browser_pane(
    ui: &mut Ui,
    app: &ShellCoreApp,
    side: SftpPaneSide,
    path: &str,
    path_input: &mut String,
    path_suggestions: &mut Vec<String>,
    inline_rename: &mut Option<SftpRename>,
    rename_pending: &mut Option<(String, Instant)>,
    entries: &[FileEntry],
    selected: &mut Vec<String>,
    selection_anchor: &mut Option<usize>,
    columns_state: &mut SftpColumnWidths,
    sort_state: &mut SftpSort,
    remote: bool,
    header_host: Option<&Host>,
    source_choices: Option<&[(u64, String)]>,
    include_local: bool,
    loading: bool,
    error: Option<&str>,
    palette: Palette,
) -> BrowserAction {
    let mut source_change = None;
    let mut root_navigation = None;
    let can_paste = crate::ui::clipboard::clipboard_has_files();
    let width = ui.available_width();
    let (header_rect, _) = ui.allocate_exact_size(Vec2::new(width, 58.0), Sense::hover());
    ui.painter()
        .rect_filled(header_rect, CornerRadius::ZERO, palette.panel);
    ui.painter().hline(
        header_rect.x_range(),
        header_rect.bottom(),
        Stroke::new(1.0, palette.border),
    );
    let selector_width = if source_choices.is_some() { 190.0 } else { 0.0 };
    let field_top = header_rect.top() + 5.0;
    let field_height = 29.0;
    let field_center = field_top + field_height / 2.0;
    let icon = header_host
        .map(host_icon)
        .unwrap_or_else(local_platform_icon);
    let icon_rect = Rect::from_center_size(
        egui::pos2(header_rect.left() + 14.0, field_center),
        Vec2::splat(20.0),
    );
    crate::icons::paint(
        ui,
        icon,
        icon_rect,
        if header_host.is_some() {
            palette.cyan
        } else {
            palette.accent
        },
    );
    let path_left = if source_choices.is_some() {
        header_rect.left() + 25.0 + selector_width + 8.0
    } else {
        header_rect.left() + 68.0
    };
    if let Some(choices) = source_choices {
        let selected_label = header_host
            .map(|host| host.name.clone())
            .unwrap_or_else(|| app.t("local").to_owned());
        let selector_rect = Rect::from_min_size(
            egui::pos2(header_rect.left() + 25.0, field_top),
            Vec2::new(selector_width, field_height),
        );
        let response = ui.interact(
            selector_rect,
            egui::Id::unique(("sftp_source", side)),
            Sense::click(),
        );
        ui.painter().rect_filled(
            selector_rect,
            CornerRadius::same(4),
            if response.hovered() {
                palette.hover
            } else {
                palette.raised
            },
        );
        ui.painter().rect_stroke(
            selector_rect,
            CornerRadius::same(4),
            Stroke::new(1.0, palette.border),
            egui::StrokeKind::Inside,
        );
        let label_clip = Rect::from_min_max(
            egui::pos2(selector_rect.left() + 8.0, selector_rect.top()),
            egui::pos2(selector_rect.right() - 26.0, selector_rect.bottom()),
        );
        ui.painter().with_clip_rect(label_clip).text(
            egui::pos2(selector_rect.left() + 8.0, field_center),
            egui::Align2::LEFT_CENTER,
            selected_label,
            FontId::monospace(13.0),
            palette.text_soft,
        );
        crate::icons::paint(
            ui,
            Icon::ChevronDown,
            Rect::from_center_size(
                egui::pos2(selector_rect.right() - 12.0, field_center),
                Vec2::splat(12.0),
            ),
            palette.muted,
        );
        egui::Popup::menu(&response)
            .width(selector_width)
            .show(|ui| {
                ui.set_min_width(selector_width);
                if include_local {
                    for (label, target) in crate::local_fs::navigation_roots() {
                        let selected = header_host.is_none()
                            && crate::local_fs::normalize_local_path(path)
                                == crate::local_fs::normalize_local_path(&target);
                        if ui.selectable_label(selected, label).clicked() {
                            if header_host.is_some() {
                                source_change = Some(None);
                            }
                            root_navigation = Some(target);
                            ui.close();
                        }
                    }
                    if !choices.is_empty() {
                        ui.separator();
                    }
                }
                for (host_id, name) in choices {
                    if ui
                        .selectable_label(header_host.is_some_and(|host| host.id == *host_id), name)
                        .clicked()
                    {
                        source_change = Some(Some(*host_id));
                        ui.close();
                    }
                }
            });
    } else {
        ui.painter().text(
            egui::pos2(header_rect.left() + 25.0, field_center),
            egui::Align2::LEFT_CENTER,
            if remote {
                app.t("remote")
            } else {
                app.t("local")
            },
            FontId::proportional(13.0),
            palette.text,
        );
    }
    let mut action = BrowserAction {
        source_change,
        navigate: root_navigation,
        ..Default::default()
    };
    let path_rect = Rect::from_min_max(
        egui::pos2(path_left, field_top),
        egui::pos2(header_rect.right() - 76.0, field_top + field_height),
    );
    let path_response = TextInput::singleline(path_input)
        .frame(egui::Frame::NONE)
        .font(FontId::monospace(13.0))
        .text_color(palette.text_soft)
        .vertical_align(egui::Align::Center)
        .put(ui, path_rect, palette, app.settings.language);
    let navigate_requested =
        path_response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    if path_response.has_focus() {
        if path_response.changed() || path_response.gained_focus() {
            *path_suggestions = path_suggestions_for(path_input, path, entries, remote);
        }
        if !path_suggestions.is_empty() {
            let mut chosen = None;
            egui::Popup::from_response(&path_response)
                .open(true)
                .width(path_rect.width().clamp(180.0, 460.0))
                .show(|ui| {
                    ui.set_min_width(path_rect.width().clamp(180.0, 460.0));
                    for suggestion in path_suggestions.iter().take(8) {
                        if ui
                            .selectable_label(
                                false,
                                RichText::new(suggestion)
                                    .size(13.0)
                                    .monospace()
                                    .color(palette.text_soft),
                            )
                            .clicked()
                        {
                            chosen = Some(suggestion.clone());
                            ui.close();
                        }
                    }
                });
            if let Some(path) = chosen {
                action.navigate = Some(path);
            }
        }
    } else {
        path_suggestions.clear();
    }
    let up_rect = Rect::from_center_size(
        egui::pos2(header_rect.right() - 48.0, field_center),
        Vec2::splat(24.0),
    );
    let refresh_rect = Rect::from_center_size(
        egui::pos2(header_rect.right() - 18.0, field_center),
        Vec2::splat(24.0),
    );
    let up_response = ui.interact(
        up_rect,
        egui::Id::unique(("sftp_up", side, path)),
        Sense::click(),
    );
    let refresh_response = ui.interact(
        refresh_rect,
        egui::Id::unique(("sftp_refresh", side, path)),
        Sense::click(),
    );
    crate::icons::paint(
        ui,
        Icon::ArrowUp,
        up_rect.shrink(3.0),
        if up_response.hovered() {
            palette.text
        } else {
            palette.muted
        },
    );
    crate::icons::paint(
        ui,
        Icon::Refresh,
        refresh_rect.shrink(3.0),
        if refresh_response.hovered() {
            palette.text
        } else {
            palette.muted
        },
    );
    let footer = if let Some(error) = error {
        error.to_owned()
    } else if loading {
        app.t("loading").to_owned()
    } else {
        format!(
            "{} {} · {}",
            entries.len(),
            app.t("items"),
            if remote { "SFTP" } else { "LOCAL" }
        )
    };
    ui.painter().text(
        egui::pos2(header_rect.left() + 9.0, header_rect.top() + 47.0),
        egui::Align2::LEFT_CENTER,
        footer,
        FontId::monospace(13.0),
        if error.is_some() {
            palette.red
        } else {
            palette.muted
        },
    );

    let (table_header_response, sort_changed) = table_header(
        ui,
        width,
        side,
        remote,
        palette,
        app.settings.language,
        columns_state,
        sort_state,
    );
    if sort_changed {
        *selection_anchor = None;
        *inline_rename = None;
        *rename_pending = None;
    }
    let mut sorted_entries = entries.to_vec();
    sort_entries(&mut sorted_entries, *sort_state);
    let entries = sorted_entries.as_slice();
    let table_columns = columns(width, remote, *columns_state);
    if let Some((name, at)) = rename_pending.clone() {
        let now = Instant::now();
        if now >= at {
            *rename_pending = None;
            if inline_rename.is_none() {
                *inline_rename = Some(SftpRename {
                    name: name.clone(),
                    input: name,
                    focus_pending: true,
                });
            }
        } else {
            ui.ctx()
                .request_repaint_after(at.saturating_duration_since(now));
        }
    }
    let pointer_over = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|pointer| ui.max_rect().contains(pointer));
    if inline_rename.is_none()
        && pointer_over
        && !path_response.has_focus()
        && ui.input(|input| {
            (input.modifiers.ctrl || input.modifiers.command)
                && input.key_pressed(egui::Key::A)
        })
    {
        *rename_pending = None;
        select_all_entries(entries, selected, selection_anchor);
    }
    if inline_rename.is_none()
        && pointer_over
        && selected.len() == 1
        && ui.memory(|memory| memory.focused().is_none())
        && ui.input(|input| input.key_pressed(egui::Key::F2))
    {
        let name = selected[0].clone();
        *inline_rename = Some(SftpRename {
            name: name.clone(),
            input: name,
            focus_pending: true,
        });
    }
    table_header_response.context_menu(|ui| {
        background_context_menu(ui, palette, app.settings.language, can_paste, &mut action);
    });
    if navigate_requested && !path_input.trim().is_empty() {
        action.navigate = Some(path_input.trim().to_owned());
    }
    let row_height = 28.0;
    let parent_label = if remote {
        parent_path(path, true)
    } else {
        crate::local_fs::parent(path)
    };
    let can_go_up = parent_label != path;
    let table_height = ui.available_height();
    ui.allocate_ui_with_layout(
        Vec2::new(width, table_height),
        Layout::top_down(Align::Min),
        |ui| {
            let (_, dropped) = ui.dnd_drop_zone::<SftpDragPayload, _>(
                egui::Frame::new()
                    .fill(palette.panel_alt)
                    .inner_margin(egui::Margin::ZERO),
                |ui| {
                    ScrollArea::vertical()
                        .id_salt(("file_list", side, path))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_min_width(width);
                            if entries.is_empty() {
                                ui.add_space(26.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new(app.t("empty_directory"))
                                            .size(13.0)
                                            .color(palette.muted),
                                    );
                                });
                            }
                            if can_go_up {
                                let parent_entry = FileEntry {
                                    name: "..".to_owned(),
                                    is_dir: true,
                                    size: 0,
                                    modified: String::new(),
                                    perm: String::new(),
                                    owner: String::new(),
                                    archive: false,
                                    symlink: false,
                                };
                                let response = file_row(
                                    ui,
                                    &parent_entry,
                                    false,
                                    false,
                                    remote,
                                    &table_columns,
                                    width,
                                    row_height,
                                    palette,
                                )
                                .on_hover_text(app.t("parent_folder"));
                                if response.double_clicked() {
                                    action.go_up = true;
                                }
                            }
                            for (index, entry) in entries.iter().enumerate() {
                                let selected_row = selected.iter().any(|name| name == &entry.name);
                                let renaming = inline_rename
                                    .as_ref()
                                    .is_some_and(|rename| rename.name == entry.name);
                                let response = file_row(
                                    ui,
                                    entry,
                                    selected_row,
                                    renaming,
                                    remote,
                                    &table_columns,
                                    width,
                                    row_height,
                                    palette,
                                );
                                if response.clicked() {
                                    let modifiers = ui.input(|input| input.modifiers);
                                    let plain =
                                        !modifiers.shift && !modifiers.ctrl && !modifiers.command;
                                    if inline_rename
                                        .as_ref()
                                        .is_some_and(|rename| rename.name != entry.name)
                                    {
                                        *inline_rename = None;
                                    }
                                    if response.double_clicked() {
                                        *rename_pending = None;
                                    } else if plain
                                        && selected_row
                                        && selected.len() == 1
                                        && inline_rename.is_none()
                                    {
                                        *rename_pending = Some((
                                            entry.name.clone(),
                                            Instant::now() + Duration::from_millis(350),
                                        ));
                                    } else {
                                        *rename_pending = None;
                                        update_selection(
                                            selected,
                                            selection_anchor,
                                            entries,
                                            index,
                                            modifiers.shift,
                                            modifiers.ctrl || modifiers.command,
                                        );
                                    }
                                }
                                if response.secondary_clicked() && !selected_row {
                                    selected.clear();
                                    selected.push(entry.name.clone());
                                    *selection_anchor = Some(index);
                                }
                                let drag_names = if selected.iter().any(|name| name == &entry.name)
                                {
                                    selected.clone()
                                } else {
                                    vec![entry.name.clone()]
                                };
                                response.context_menu(|ui| {
                                    entry_context_menu(
                                        ui,
                                        entry,
                                        remote,
                                        path,
                                        &drag_names,
                                        palette,
                                        app.settings.language,
                                        can_paste,
                                        &mut action,
                                    );
                                });
                                response.dnd_set_drag_payload(SftpDragPayload {
                                    source: side,
                                    names: drag_names,
                                });
                                if response.double_clicked() {
                                    *rename_pending = None;
                                    if entry.is_dir {
                                        action.open_dir = Some(entry.name.clone());
                                    } else {
                                        action.open_file = Some(entry.name.clone());
                                    }
                                }
                                if renaming {
                                    let mut cancel = false;
                                    let mut commit = None;
                                    if let Some(state) = inline_rename.as_mut() {
                                        let name_rect = Rect::from_min_size(
                                            egui::pos2(
                                                response.rect.left() + 21.0,
                                                response.rect.top() + 2.0,
                                            ),
                                            Vec2::new(
                                                (table_columns.name - 22.0).max(60.0),
                                                row_height - 4.0,
                                            ),
                                        );
                                        let edit = TextInput::singleline(&mut state.input)
                                            .desired_size(name_rect.size())
                                            .font(FontId::proportional(13.0))
                                            .put(ui, name_rect, palette, app.settings.language);
                                        if std::mem::take(&mut state.focus_pending) {
                                            edit.request_focus();
                                        }
                                        let (enter, escape) = ui.input(|input| {
                                            (
                                                input.key_pressed(egui::Key::Enter),
                                                input.key_pressed(egui::Key::Escape),
                                            )
                                        });
                                        if enter {
                                            commit = Some((
                                                state.name.clone(),
                                                state.input.trim().to_owned(),
                                            ));
                                        } else if escape {
                                            cancel = true;
                                        }
                                    }
                                    if cancel {
                                        *inline_rename = None;
                                    } else if let Some((old, new)) = commit {
                                        *inline_rename = None;
                                        if !new.is_empty() && new != old {
                                            action.rename_inline = Some((old, new));
                                        }
                                    }
                                }
                            }
                            if inline_rename.as_ref().is_some_and(|rename| {
                                !entries.iter().any(|entry| entry.name == rename.name)
                            }) {
                                *inline_rename = None;
                                *rename_pending = None;
                            }
                            let remaining_height = ui.available_height().max(0.0);
                            if remaining_height > 0.0 {
                                let (_, background) = ui.allocate_exact_size(
                                    Vec2::new(width, remaining_height),
                                    Sense::click(),
                                );
                                if background.clicked() {
                                    selected.clear();
                                    *selection_anchor = None;
                                    *inline_rename = None;
                                    *rename_pending = None;
                                }
                                background.context_menu(|ui| {
                                    background_context_menu(
                                        ui,
                                        palette,
                                        app.settings.language,
                                        can_paste,
                                        &mut action,
                                    );
                                });
                            }
                        });
                },
            );
            action.drop_files = dropped.map(|payload| (*payload).clone());
        },
    );
    if up_response.clicked() {
        action.go_up = true;
    }
    if refresh_response.clicked() {
        action.refresh = true;
    }
    if action.select_all {
        *inline_rename = None;
        *rename_pending = None;
        select_all_entries(entries, selected, selection_anchor);
    }
    action
}

fn table_header(
    ui: &mut Ui,
    width: f32,
    side: SftpPaneSide,
    remote: bool,
    palette: Palette,
    language: crate::i18n::Language,
    columns_state: &mut SftpColumnWidths,
    sort_state: &mut SftpSort,
) -> (egui::Response, bool) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click());
    let mut sort_changed = false;
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, palette.canvas);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        Stroke::new(1.0, palette.border),
    );
    let columns = columns(width, remote, *columns_state);
    let header_font = FontId::monospace(13.0);
    let mut x = rect.left() + 7.0;
    if paint_sortable_header(
        ui,
        Rect::from_min_max(
            egui::pos2(x, rect.top()),
            egui::pos2(x + columns.name - 5.0, rect.bottom()),
        ),
        crate::i18n::tr(language, "name"),
        egui::Id::unique(("sftp_sort", side, 0_u8)),
        header_font.clone(),
        palette,
        false,
        *sort_state,
        SftpSortColumn::Name,
    ) {
        sort_state.toggle(SftpSortColumn::Name);
        sort_changed = true;
    }
    x += columns.name;
    if remote {
        paint_ellipsized(
            ui,
            Rect::from_min_max(
                egui::pos2(x, rect.top()),
                egui::pos2(x + columns.perm - 5.0, rect.bottom()),
            ),
            crate::i18n::tr(language, "perm"),
            header_font.clone(),
            palette.muted,
            false,
        );
        x += columns.perm;
        if columns.owner > 0.0 {
            paint_ellipsized(
                ui,
                Rect::from_min_max(
                    egui::pos2(x, rect.top()),
                    egui::pos2(x + columns.owner - 5.0, rect.bottom()),
                ),
                crate::i18n::tr(language, "owner"),
                header_font.clone(),
                palette.muted,
                false,
            );
            x += columns.owner;
        }
    }
    if paint_sortable_header(
        ui,
        Rect::from_min_max(
            egui::pos2(x, rect.top()),
            egui::pos2(x + columns.size - 4.0, rect.bottom()),
        ),
        crate::i18n::tr(language, "size"),
        egui::Id::unique(("sftp_sort", side, 1_u8)),
        header_font.clone(),
        palette,
        true,
        *sort_state,
        SftpSortColumn::Size,
    ) {
        sort_state.toggle(SftpSortColumn::Size);
        sort_changed = true;
    }
    x += columns.size;
    if columns.date > 0.0
        && paint_sortable_header(
            ui,
            Rect::from_min_max(
                egui::pos2(x + 4.0, rect.top()),
                egui::pos2(x + columns.date - 4.0, rect.bottom()),
            ),
            crate::i18n::tr(language, "modified"),
            egui::Id::unique(("sftp_sort", side, 2_u8)),
            header_font,
            palette,
            false,
            *sort_state,
            SftpSortColumn::Modified,
        )
    {
        sort_state.toggle(SftpSortColumn::Modified);
        sort_changed = true;
    }

    let resize = |x: f32, id: u8, adjust: &mut dyn FnMut(f32)| {
        let handle = Rect::from_center_size(
            egui::pos2(x, rect.center().y),
            Vec2::new(7.0, rect.height()),
        );
        let response = ui.interact(
            handle,
            egui::Id::unique(("sftp_col_resize", side, id)),
            Sense::drag(),
        );
        if response.hovered() || response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            ui.painter()
                .vline(x, rect.y_range(), Stroke::new(2.0, palette.accent));
        }
        if response.dragged() {
            adjust(ui.input(|input| input.pointer.delta().x));
        }
    };

    if remote {
        let name_end = rect.left() + 7.0 + columns.name;
        resize(name_end, 0, &mut |delta| {
            columns_state.perm = (columns_state.perm - delta).clamp(50.0, 180.0);
        });
        if columns.owner > 0.0 {
            let owner_end = name_end + columns.perm + columns.owner;
            resize(owner_end, 1, &mut |delta| {
                columns_state.owner = (columns_state.owner + delta).clamp(50.0, 180.0);
            });
        }
        if columns.date > 0.0 {
            let size_end = name_end + columns.perm + columns.owner + columns.size;
            resize(size_end, 2, &mut |delta| {
                columns_state.size = (columns_state.size + delta).clamp(50.0, 140.0);
            });
        }
    } else if columns.date > 0.0 {
        let size_end = rect.left() + 7.0 + columns.name + columns.size;
        resize(size_end, 0, &mut |delta| {
            columns_state.size = (columns_state.size + delta).clamp(50.0, 140.0);
        });
    }
    (response, sort_changed)
}

fn background_context_menu(
    ui: &mut Ui,
    palette: Palette,
    language: crate::i18n::Language,
    can_paste: bool,
    action: &mut BrowserAction,
) {
    prepare_context_menu(ui, palette);
    if context_menu_item(
        ui,
        palette,
        Icon::Clipboard,
        crate::i18n::tr(language, "paste"),
        "",
        can_paste,
        false,
    ) {
        action.paste = true;
        ui.close();
    }
    if context_menu_item(
        ui,
        palette,
        Icon::SelectAll,
        crate::i18n::tr(language, "select_all"),
        "Ctrl+A",
        true,
        false,
    ) {
        action.select_all = true;
        ui.close();
    }
    context_menu_separator(ui, palette);
    if context_menu_item(
        ui,
        palette,
        Icon::FolderPlus,
        crate::i18n::tr(language, "new_folder"),
        "",
        true,
        false,
    ) {
        action.new_folder = true;
        ui.close();
    }
    context_menu_separator(ui, palette);
    if context_menu_item(
        ui,
        palette,
        Icon::Refresh,
        crate::i18n::tr(language, "refresh"),
        "",
        true,
        false,
    ) {
        action.refresh = true;
        ui.close();
    }
}

fn entry_context_menu(
    ui: &mut Ui,
    entry: &FileEntry,
    remote: bool,
    directory: &str,
    selected_names: &[String],
    palette: Palette,
    language: crate::i18n::Language,
    can_paste: bool,
    action: &mut BrowserAction,
) {
    prepare_context_menu(ui, palette);
    if context_menu_item(
        ui,
        palette,
        if entry.is_dir {
            Icon::FolderOpen
        } else {
            Icon::Eye
        },
        crate::i18n::tr(language, "open"),
        "",
        true,
        false,
    ) {
        if entry.is_dir {
            action.open_dir = Some(entry.name.clone());
        } else {
            action.open_file = Some(entry.name.clone());
        }
        ui.close();
    }
    context_menu_separator(ui, palette);
    if context_menu_item(
        ui,
        palette,
        Icon::Copy,
        crate::i18n::tr(language, "copy"),
        "",
        true,
        false,
    ) {
        action.copy = Some(selected_names.to_vec());
        ui.close();
    }
    if context_menu_item(
        ui,
        palette,
        Icon::Clipboard,
        crate::i18n::tr(language, "paste"),
        "",
        can_paste,
        false,
    ) {
        action.paste = true;
        ui.close();
    }
    if context_menu_item(
        ui,
        palette,
        Icon::SelectAll,
        crate::i18n::tr(language, "select_all"),
        "Ctrl+A",
        true,
        false,
    ) {
        action.select_all = true;
        ui.close();
    }
    context_menu_separator(ui, palette);
    let (transfer_icon, transfer_label, direction) = if remote {
        (
            Icon::CloudDownload,
            crate::i18n::tr(language, "download"),
            TransferDirection::Download,
        )
    } else {
        (
            Icon::CloudUpload,
            crate::i18n::tr(language, "upload"),
            TransferDirection::Upload,
        )
    };
    if context_menu_item(
        ui,
        palette,
        transfer_icon,
        transfer_label,
        "",
        !entry.is_dir,
        false,
    ) {
        action.transfer = Some((direction, selected_names.to_vec()));
        ui.close();
    }
    if context_menu_item(
        ui,
        palette,
        Icon::Pencil,
        crate::i18n::tr(language, "rename"),
        "",
        true,
        false,
    ) {
        action.rename = Some(entry.name.clone());
        ui.close();
    }
    if context_menu_item(
        ui,
        palette,
        Icon::Trash,
        crate::i18n::tr(language, "delete"),
        "",
        true,
        true,
    ) {
        action.delete = Some((entry.name.clone(), entry.is_dir && !entry.symlink));
        ui.close();
    }
    context_menu_separator(ui, palette);
    if remote
        && context_menu_item(
            ui,
            palette,
            Icon::ShieldLock,
            crate::i18n::tr(language, "chmod"),
            "",
            true,
            false,
        )
    {
        action.chmod = Some(entry.name.clone());
        ui.close();
    }
    if context_menu_item(
        ui,
        palette,
        Icon::ShieldLock,
        crate::i18n::tr(language, "hash"),
        "",
        !entry.is_dir,
        false,
    ) {
        action.hash = Some(entry.name.clone());
        ui.close();
    }
    if context_menu_item(
        ui,
        palette,
        Icon::Copy,
        crate::i18n::tr(language, "copy_path"),
        "",
        true,
        false,
    ) {
        let path = if remote {
            join_path(directory, &entry.name)
        } else {
            crate::local_fs::join(directory, &entry.name)
        };
        ui.ctx().copy_text(path);
        ui.close();
    }
    context_menu_separator(ui, palette);
    if context_menu_item(
        ui,
        palette,
        Icon::Refresh,
        crate::i18n::tr(language, "refresh"),
        "",
        true,
        false,
    ) {
        action.refresh = true;
        ui.close();
    }
}

struct Columns {
    name: f32,
    perm: f32,
    owner: f32,
    size: f32,
    date: f32,
}

fn paint_sortable_header(
    ui: &mut Ui,
    rect: Rect,
    label: &str,
    id: egui::Id,
    font: FontId,
    palette: Palette,
    right_aligned: bool,
    sort_state: SftpSort,
    column: SftpSortColumn,
) -> bool {
    let response = ui.interact(rect, id, Sense::click());
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let active = sort_state.column == column;
    let display = if active {
        format!(
            "{label} {}",
            match sort_state.direction {
                SftpSortDirection::Ascending => "↑",
                SftpSortDirection::Descending => "↓",
            }
        )
    } else {
        label.to_owned()
    };
    paint_ellipsized(
        ui,
        rect,
        &display,
        font,
        if active {
            palette.accent
        } else if response.hovered() {
            palette.text
        } else {
            palette.muted
        },
        right_aligned,
    );
    response.clicked()
}

fn sort_entries(entries: &mut [FileEntry], sort: SftpSort) {
    entries.sort_by(|left, right| {
        right
            .is_dir
            .cmp(&left.is_dir)
            .then_with(|| {
                let ordering = match sort.column {
                    SftpSortColumn::Name => compare_names(&left.name, &right.name),
                    SftpSortColumn::Size => left.size.cmp(&right.size),
                    SftpSortColumn::Modified => left.modified.cmp(&right.modified),
                };
                match sort.direction {
                    SftpSortDirection::Ascending => ordering,
                    SftpSortDirection::Descending => ordering.reverse(),
                }
            })
            .then_with(|| compare_names(&left.name, &right.name))
    });
}

fn compare_names(left: &str, right: &str) -> std::cmp::Ordering {
    left.to_lowercase()
        .cmp(&right.to_lowercase())
        .then_with(|| left.cmp(right))
}

fn columns(width: f32, remote: bool, state: SftpColumnWidths) -> Columns {
    if remote {
        let perm = if width > 360.0 { state.perm } else { 0.0 };
        let owner = if width > 450.0 { state.owner } else { 0.0 };
        let size = state.size;
        let date = if width > 480.0 { state.date } else { 0.0 };
        Columns {
            name: (width - perm - owner - size - date - 12.0).max(65.0),
            perm,
            owner,
            size,
            date,
        }
    } else {
        let size = state.size;
        let date = if width > 440.0 { state.date } else { 0.0 };
        Columns {
            name: (width - size - date - 12.0).max(65.0),
            perm: 0.0,
            owner: 0.0,
            size,
            date,
        }
    }
}

fn update_selection(
    selected: &mut Vec<String>,
    anchor: &mut Option<usize>,
    entries: &[FileEntry],
    index: usize,
    extend_range: bool,
    toggle: bool,
) {
    let Some(entry) = entries.get(index) else {
        return;
    };
    if extend_range {
        if let Some(anchor) = *anchor {
            let start = anchor.min(index);
            let end = anchor.max(index);
            selected.clear();
            selected.extend(entries[start..=end].iter().map(|entry| entry.name.clone()));
            return;
        }
    }
    if toggle {
        if let Some(position) = selected.iter().position(|name| name == &entry.name) {
            selected.remove(position);
        } else {
            selected.push(entry.name.clone());
        }
    } else {
        selected.clear();
        selected.push(entry.name.clone());
    }
    *anchor = Some(index);
}

fn select_all_entries(
    entries: &[FileEntry],
    selected: &mut Vec<String>,
    anchor: &mut Option<usize>,
) {
    selected.clear();
    selected.extend(entries.iter().map(|entry| entry.name.clone()));
    *anchor = (!entries.is_empty()).then_some(0);
}

fn paint_ellipsized(
    ui: &Ui,
    rect: Rect,
    text: &str,
    font: FontId,
    color: egui::Color32,
    right_aligned: bool,
) {
    let max_width = rect.width().max(0.0);
    if max_width < 1.0 {
        return;
    }
    let full = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), color);
    let galley = if full.size().x <= max_width {
        full
    } else {
        let chars = text.chars().collect::<Vec<_>>();
        let mut low = 0;
        let mut high = chars.len();
        while low < high {
            let mid = (low + high).div_ceil(2);
            let candidate = format!("{}…", chars.iter().take(mid).collect::<String>());
            if ui
                .painter()
                .layout_no_wrap(candidate, font.clone(), color)
                .size()
                .x
                <= max_width
            {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        let candidate = format!("{}…", chars.iter().take(low).collect::<String>());
        ui.painter().layout_no_wrap(candidate, font, color)
    };
    let x = if right_aligned {
        rect.right() - galley.size().x
    } else {
        rect.left()
    };
    ui.painter().with_clip_rect(rect).galley(
        egui::pos2(x, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
}

fn file_row(
    ui: &mut Ui,
    entry: &FileEntry,
    selected: bool,
    renaming: bool,
    remote: bool,
    columns: &Columns,
    width: f32,
    height: f32,
    palette: Palette,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    if selected {
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, palette.selection);
        ui.painter().rect_filled(
            Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
            CornerRadius::ZERO,
            palette.accent,
        );
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, palette.hover);
    }
    let icon = if entry.is_dir {
        Icon::Folder
    } else if entry.archive {
        Icon::FileZip
    } else if entry.name.ends_with(".conf") || entry.name.ends_with(".yaml") {
        Icon::FileCode
    } else {
        Icon::FileText
    };
    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.left() + 15.0, rect.center().y),
        Vec2::splat(18.0),
    );
    crate::icons::paint(
        ui,
        icon,
        icon_rect,
        if entry.is_dir {
            palette.purple
        } else {
            palette.accent
        },
    );
    if !renaming {
        paint_ellipsized(
            ui,
            Rect::from_min_max(
                egui::pos2(rect.left() + 23.0, rect.top()),
                egui::pos2(rect.left() + 7.0 + columns.name - 5.0, rect.bottom()),
            ),
            &entry.name,
            FontId::proportional(13.0),
            if selected {
                palette.accent
            } else {
                palette.text
            },
            false,
        );
    }
    let mut x = rect.left() + 7.0 + columns.name;
    let mono = FontId::monospace(13.0);
    if remote {
        if columns.perm > 0.0 {
            paint_ellipsized(
                ui,
                Rect::from_min_max(
                    egui::pos2(x, rect.top()),
                    egui::pos2(x + columns.perm - 5.0, rect.bottom()),
                ),
                &entry.perm,
                mono.clone(),
                palette.text_soft,
                false,
            );
            x += columns.perm;
        }
        if columns.owner > 0.0 {
            paint_ellipsized(
                ui,
                Rect::from_min_max(
                    egui::pos2(x, rect.top()),
                    egui::pos2(x + columns.owner - 5.0, rect.bottom()),
                ),
                &entry.owner,
                mono.clone(),
                palette.muted,
                false,
            );
            x += columns.owner;
        }
    }
    paint_ellipsized(
        ui,
        Rect::from_min_max(
            egui::pos2(x, rect.top()),
            egui::pos2(x + columns.size - 4.0, rect.bottom()),
        ),
        &entry.size_label(),
        mono.clone(),
        palette.muted,
        true,
    );
    x += columns.size;
    if columns.date > 0.0 {
        paint_ellipsized(
            ui,
            Rect::from_min_max(
                egui::pos2(x + 4.0, rect.top()),
                egui::pos2(x + columns.date - 4.0, rect.bottom()),
            ),
            &entry.modified,
            mono,
            palette.muted,
            false,
        );
    }
    response
}

fn path_suggestions_for(
    input: &str,
    current: &str,
    entries: &[FileEntry],
    remote: bool,
) -> Vec<String> {
    let input = input.trim();
    if input.is_empty() {
        return Vec::new();
    }
    let (mut parent, prefix) = split_typed_path(input, remote);
    if parent.is_empty() {
        parent = current.to_owned();
    }
    let names = if remote {
        if normalize_remote(&parent) == normalize_remote(current) {
            entries
                .iter()
                .filter(|entry| entry.is_dir)
                .map(|entry| entry.name.clone())
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        }
    } else {
        crate::local_fs::list(&parent)
            .map(|(_, entries)| {
                entries
                    .into_iter()
                    .filter(|entry| entry.is_dir)
                    .map(|entry| entry.name)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let prefix = prefix.to_lowercase();
    let mut suggestions = names
        .into_iter()
        .filter(|name| name != "." && name != "..")
        .filter(|name| name.to_lowercase().starts_with(&prefix))
        .map(|name| {
            if remote {
                join_path(&parent, &name)
            } else {
                crate::local_fs::join(&parent, &name)
            }
        })
        .filter(|candidate| !same_path(candidate, current, remote))
        .collect::<Vec<_>>();
    suggestions.sort();
    suggestions.dedup();
    suggestions.truncate(8);
    suggestions
}

fn split_typed_path(input: &str, remote: bool) -> (String, String) {
    if remote {
        if input.ends_with('/') {
            (input.to_owned(), String::new())
        } else if let Some((parent, prefix)) = input.rsplit_once('/') {
            let parent = if parent.is_empty() {
                "/".to_owned()
            } else {
                format!("{parent}/")
            };
            (parent, prefix.to_owned())
        } else {
            (String::new(), input.to_owned())
        }
    } else if cfg!(windows)
        && input.len() == 2
        && input.as_bytes()[0].is_ascii_alphabetic()
        && input.as_bytes()[1] == b':'
    {
        (format!("{input}\\"), String::new())
    } else if let Some(index) = input.rfind(['/', '\\']) {
        (
            crate::local_fs::normalize_local_path(&input[..=index]),
            input[index + 1..].to_owned(),
        )
    } else {
        (String::new(), input.to_owned())
    }
}

fn normalize_remote(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn same_path(candidate: &str, current: &str, remote: bool) -> bool {
    if remote {
        normalize_remote(candidate) == normalize_remote(current)
    } else {
        let normalize = |path: &str| {
            crate::local_fs::normalize_local_path(path)
                .trim_end_matches(['/', '\\'])
                .to_lowercase()
        };
        normalize(candidate) == normalize(current)
    }
}

pub(super) fn parent_path(path: &str, remote: bool) -> String {
    if path == "~" || path == "/" {
        return path.to_owned();
    }
    if remote {
        let trimmed = path.trim_end_matches('/');
        if let Some((parent, _)) = trimmed.rsplit_once('/') {
            if parent.is_empty() {
                "/".to_owned()
            } else {
                format!("{parent}/")
            }
        } else {
            "/".to_owned()
        }
    } else if let Some((parent, _)) = path.rsplit_once('\\') {
        if parent.is_empty() {
            "~".to_owned()
        } else {
            parent.to_owned()
        }
    } else {
        "~".to_owned()
    }
}

pub(super) fn join_path(parent: &str, name: &str) -> String {
    if parent.ends_with('/') || parent.ends_with('\\') {
        format!("{parent}{name}")
    } else if parent.contains('\\') {
        format!("{parent}\\{name}")
    } else {
        format!("{parent}/{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::{select_all_entries, sort_entries, update_selection};
    use crate::domain::{FileEntry, SftpSort, SftpSortColumn, SftpSortDirection};

    fn entry(name: &str) -> FileEntry {
        FileEntry {
            name: name.to_owned(),
            is_dir: false,
            size: 0,
            modified: String::new(),
            perm: String::new(),
            owner: String::new(),
            archive: false,
            symlink: false,
        }
    }

    fn dir_entry(name: &str) -> FileEntry {
        FileEntry {
            is_dir: true,
            ..entry(name)
        }
    }

    #[test]
    fn typed_path_splits_parent_and_prefix() {
        assert_eq!(
            super::split_typed_path("/var/lo", true),
            ("/var/".to_owned(), "lo".to_owned())
        );
        assert_eq!(
            super::split_typed_path("/var/", true),
            ("/var/".to_owned(), String::new())
        );
        assert_eq!(
            super::split_typed_path("var", true),
            (String::new(), "var".to_owned())
        );
    }

    #[test]
    fn remote_path_suggestions_filter_to_matching_directories() {
        let entries = vec![dir_entry("var"), dir_entry("vagrant"), entry("values")];
        assert_eq!(
            super::path_suggestions_for("/va", "/", &entries, true),
            vec!["/vagrant".to_owned(), "/var".to_owned()]
        );
    }

    #[test]
    fn remote_path_suggestions_need_the_parent_listing() {
        let entries = vec![dir_entry("log")];
        assert!(super::path_suggestions_for("/etc/lo", "/var/", &entries, true).is_empty());
    }

    #[test]
    fn path_join_does_not_double_a_trailing_windows_separator() {
        assert_eq!(super::join_path(r"D:\", "abc"), r"D:\abc");
        assert_eq!(super::join_path(r"D:\abc\", "bcd"), r"D:\abc\bcd");
    }

    #[cfg(windows)]
    #[test]
    fn drive_root_input_is_split_for_local_suggestions() {
        assert_eq!(
            super::split_typed_path(r"D:\\\", false),
            (r"D:\".to_owned(), String::new())
        );
    }

    #[test]
    fn selection_supports_toggle_and_range() {
        let entries = vec![entry("a"), entry("b"), entry("c"), entry("d")];
        let mut selected = Vec::new();
        let mut anchor = None;

        update_selection(&mut selected, &mut anchor, &entries, 0, false, false);
        assert_eq!(selected, ["a"]);

        update_selection(&mut selected, &mut anchor, &entries, 2, false, true);
        assert_eq!(selected, ["a", "c"]);

        update_selection(&mut selected, &mut anchor, &entries, 0, true, false);
        assert_eq!(selected, ["a", "b", "c"]);

        update_selection(&mut selected, &mut anchor, &entries, 1, false, true);
        assert_eq!(selected, ["a", "c"]);

        update_selection(&mut selected, &mut anchor, &entries, 3, false, false);
        assert_eq!(selected, ["d"]);
        assert_eq!(anchor, Some(3));
    }

    #[test]
    fn select_all_populates_every_entry_and_resets_the_anchor() {
        let entries = vec![entry("a"), dir_entry("b"), entry("c")];
        let mut selected = vec!["old".to_owned()];
        let mut anchor = Some(2);

        select_all_entries(&entries, &mut selected, &mut anchor);

        assert_eq!(selected, ["a", "b", "c"]);
        assert_eq!(anchor, Some(0));
    }

    #[test]
    fn sorting_keeps_directories_first_and_uses_the_selected_column() {
        let mut entries = vec![
            FileEntry {
                name: "zeta.txt".to_owned(),
                size: 5,
                modified: "2026-01-02 10:00".to_owned(),
                ..entry("zeta.txt")
            },
            dir_entry("folder"),
            FileEntry {
                name: "alpha.txt".to_owned(),
                size: 20,
                modified: "2026-01-03 10:00".to_owned(),
                ..entry("alpha.txt")
            },
        ];

        sort_entries(
            &mut entries,
            SftpSort {
                column: SftpSortColumn::Size,
                direction: SftpSortDirection::Descending,
            },
        );
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            vec!["folder", "alpha.txt", "zeta.txt"]
        );

        let mut sort = SftpSort::default();
        sort.toggle(SftpSortColumn::Size);
        assert_eq!(sort.column, SftpSortColumn::Size);
        assert_eq!(sort.direction, SftpSortDirection::Ascending);
        sort.toggle(SftpSortColumn::Size);
        assert_eq!(sort.direction, SftpSortDirection::Descending);
        sort.toggle(SftpSortColumn::Modified);
        assert_eq!(sort.column, SftpSortColumn::Modified);
        assert_eq!(sort.direction, SftpSortDirection::Ascending);
    }
}
