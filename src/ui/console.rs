use eframe::egui::{
    self, Align, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, Vec2,
};

use crate::app::{ConsoleTab, LogSelection, ShellCoreApp};
use crate::domain::{format_bytes, LogEntry, LogLevel, TransferStatus};
use crate::icons::Icon;
use crate::theme::Palette;
use crate::ui::clipboard::copy_text;
use crate::ui::components::{
    context_menu_item, context_menu_separator, icon_button, prepare_context_menu, progress_bar,
};

pub fn draw(app: &mut ShellCoreApp, ui: &mut Ui) {
    let palette = Palette::for_mode(app.settings.theme);
    let height_id = egui::Id::unique("output_console_height");
    let height = ui
        .data(|data| data.get_temp::<f32>(height_id))
        .unwrap_or(200.0)
        .clamp(120.0, 700.0);
    let panel = if app.settings.console_collapsed {
        egui::Panel::bottom("output_console_collapsed")
            .exact_size(30.0)
            .resizable(false)
    } else {
        egui::Panel::bottom("output_console")
            .exact_size(height)
            .resizable(false)
    };
    panel
        .frame(Frame::new().fill(palette.canvas).inner_margin(Margin::ZERO))
        .show(ui, |ui| {
            header(app, ui, palette);
            if !app.settings.console_collapsed {
                let body_height = ui.available_height();
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), body_height),
                    Layout::top_down(Align::Min),
                    |ui| match app.console_tab {
                        ConsoleTab::Logs => logs(app, ui, palette),
                        ConsoleTab::Transfers => transfers(app, ui, palette),
                    },
                );
                console_edge_drag(ui, height_id, height);
            }
        });
}

fn console_edge_drag(ui: &mut Ui, height_id: egui::Id, height: f32) {
    let top = ui.max_rect();
    let rect = egui::Rect::from_min_size(
        top.min,
        Vec2::new(top.width(), 6.0),
    );
    let rect = egui::Rect::from_min_size(rect.min, Vec2::new(rect.width(), 8.0));
    let response = ui.interact(
        rect,
        ui.scope_id().with("console_height_drag"),
        Sense::drag(),
    );
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    let delta = response.drag_delta().y;
    if response.dragged() && delta != 0.0 {
        let next = (height - delta).clamp(120.0, 700.0);
        ui.data_mut(|data| data.insert_temp(height_id, next));
    }
}

fn header(app: &mut ShellCoreApp, ui: &mut Ui, palette: Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, palette.panel);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        Stroke::new(1.0, palette.border),
    );
    let active_transfers = app
        .transfers
        .iter()
        .filter(|transfer| transfer.status == TransferStatus::Active)
        .count();
    let log_width = 225.0_f32.min(rect.width() * 0.3);
    let transfer_width = 196.0_f32.min(rect.width() * 0.27);
    let mut x = rect.left() + 4.0;
    let tabs = [
        (
            ConsoleTab::Logs,
            format!("{} ({})", app.t("connection_log"), app.logs.len()),
            log_width,
            Icon::Terminal,
        ),
        (
            ConsoleTab::Transfers,
            format!(
                "{} ({} {})",
                app.t("transfer_queue"),
                active_transfers,
                app.t("queue_active")
            ),
            transfer_width,
            Icon::CloudUpload,
        ),
    ];
    for (index, (tab, label, width, icon)) in tabs.into_iter().enumerate() {
        let tab_rect = egui::Rect::from_min_size(
            egui::pos2(x, rect.top() + 1.0),
            Vec2::new(width, rect.height() - 2.0),
        );
        let response = ui.interact(
            tab_rect,
            egui::Id::unique(("console_tab", index)),
            Sense::click(),
        );
        let active = app.console_tab == tab;
        if active {
            ui.painter()
                .rect_filled(tab_rect, CornerRadius::same(3), palette.panel_alt);
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(tab_rect.left() + 3.0, tab_rect.bottom() - 2.0),
                    egui::pos2(tab_rect.right() - 3.0, tab_rect.bottom()),
                ),
                CornerRadius::same(1),
                palette.accent,
            );
        } else if response.hovered() {
            ui.painter()
                .rect_filled(tab_rect, CornerRadius::same(3), palette.hover);
        }
        crate::icons::paint(
            ui,
            icon,
            egui::Rect::from_center_size(
                egui::pos2(tab_rect.left() + 12.0, tab_rect.center().y),
                Vec2::splat(13.0),
            ),
            if active {
                palette.accent
            } else {
                palette.muted
            },
        );
        ui.painter()
            .with_clip_rect(tab_rect.shrink2(Vec2::new(20.0, 0.0)))
            .text(
                egui::pos2(tab_rect.left() + 21.0, tab_rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(13.0),
                if active { palette.text } else { palette.muted },
            );
        if response.clicked() {
            app.console_tab = tab;
        }
        x += width;
    }

    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(
                egui::pos2(rect.right() - 168.0, rect.top()),
                egui::pos2(rect.right() - 8.0, rect.bottom()),
            ))
            .layout(Layout::right_to_left(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if icon_button(
                ui,
                palette,
                if app.settings.console_collapsed {
                    Icon::ChevronUp
                } else {
                    Icon::ChevronDown
                },
                13.0,
                if app.settings.console_collapsed {
                    app.t("expand_console")
                } else {
                    app.t("collapse_console")
                },
                false,
            )
            .clicked()
            {
                app.settings.console_collapsed = !app.settings.console_collapsed;
                app.persist_settings();
            }
            if icon_button(ui, palette, Icon::Trash, 13.0, app.t("clear"), false).clicked() {
                match app.console_tab {
                    ConsoleTab::Logs => {
                        app.logs.clear();
                        app.log_selection = None;
                    }
                    ConsoleTab::Transfers => app.transfers.retain(|transfer| {
                        matches!(
                            transfer.status,
                            TransferStatus::Queued
                                | TransferStatus::Active
                                | TransferStatus::Paused
                        )
                    }),
                }
            }
            let mut auto_scroll = app.settings.auto_scroll;
            if ui
                .checkbox(
                    &mut auto_scroll,
                    RichText::new(app.t("auto_scroll")).size(13.0),
                )
                .changed()
            {
                app.settings.auto_scroll = auto_scroll;
                app.persist_settings();
            }
        },
    );
}

fn logs(app: &mut ShellCoreApp, ui: &mut Ui, palette: Palette) {
    Frame::new()
        .fill(palette.canvas)
        .inner_margin(Margin::symmetric(7, 3))
        .show(ui, |ui| {
            let font = egui::FontId::monospace(13.0);
            let (char_width, row_height) = ui
                .ctx()
                .fonts_mut(|fonts| (fonts.glyph_width(&font, ' '), fonts.row_height(&font)));
            let row_height = row_height.max(10.0);
            ScrollArea::vertical()
                .id_salt("console_logs")
                .stick_to_bottom(app.settings.auto_scroll)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_width(ui.available_width());
                    if app.logs.is_empty() {
                        app.log_selection = None;
                        return;
                    }
                    if app.log_selection.is_some_and(|selection| {
                        selection.anchor_row >= app.logs.len()
                            || selection.cursor_row >= app.logs.len()
                    }) {
                        app.log_selection = None;
                    }

                    let row_count = app.logs.len();
                    let (content_rect, response) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), row_height * row_count as f32),
                        Sense::click_and_drag(),
                    );
                    let row_at = |position: egui::Pos2| {
                        ((position.y - content_rect.top()) / row_height)
                            .floor()
                            .clamp(0.0, row_count.saturating_sub(1) as f32)
                            as usize
                    };
                    let hovered_row = if response.hovered() {
                        ui.ctx().pointer_hover_pos().map(row_at)
                    } else {
                        None
                    };
                    let mut select_all = false;
                    let mut copy_requested = false;

                    if response.drag_started() {
                        let pointer = ui
                            .input(|input| input.pointer.press_origin())
                            .or_else(|| response.interact_pointer_pos());
                        if let Some(pointer) = pointer {
                            let anchor_row = row_at(pointer);
                            let cursor_row = response
                                .interact_pointer_pos()
                                .map(row_at)
                                .unwrap_or(anchor_row);
                            app.log_selection = Some(LogSelection {
                                anchor_row,
                                cursor_row,
                            });
                            response.request_focus();
                        }
                    } else if response.dragged() {
                        if let Some(pointer) = response.interact_pointer_pos() {
                            let row = row_at(pointer);
                            if let Some(selection) = &mut app.log_selection {
                                selection.cursor_row = row;
                            }
                        }
                    } else if response.clicked() {
                        if let Some(pointer) = response.interact_pointer_pos() {
                            let row = row_at(pointer);
                            app.log_selection = Some(LogSelection {
                                anchor_row: row,
                                cursor_row: row,
                            });
                            response.request_focus();
                        }
                    }

                    let copy_label = app.t("copy");
                    let select_all_label = app.t("select_all");
                    let has_selection = app.log_selection.is_some();
                    response.context_menu(|ui| {
                        prepare_context_menu(ui, palette);
                        if context_menu_item(
                            ui,
                            palette,
                            Icon::Copy,
                            copy_label,
                            "Ctrl+C",
                            has_selection,
                            false,
                        ) {
                            copy_requested = true;
                            ui.close();
                        }
                        context_menu_separator(ui, palette);
                        if context_menu_item(
                            ui,
                            palette,
                            Icon::SelectAll,
                            select_all_label,
                            "Ctrl+A",
                            true,
                            false,
                        ) {
                            select_all = true;
                            ui.close();
                        }
                    });

                    if response.has_focus() {
                        if ui.input_mut(|input| {
                            input.consume_key(egui::Modifiers::COMMAND, egui::Key::A)
                        }) {
                            select_all = true;
                        }
                        if ui.input(|input| {
                            input.events.iter().any(|event| {
                                matches!(event, egui::Event::Copy)
                                    || matches!(
                                        event,
                                        egui::Event::Key {
                                            key: egui::Key::C,
                                            pressed: true,
                                            modifiers,
                                            ..
                                        } if modifiers.ctrl || modifiers.command
                                    )
                            })
                        }) {
                            copy_requested = true;
                        }
                    }

                    if select_all {
                        app.log_selection = Some(LogSelection {
                            anchor_row: 0,
                            cursor_row: row_count - 1,
                        });
                        response.request_focus();
                    }
                    if copy_requested {
                        if let Some(selection) = app.log_selection {
                            copy_text(ui.ctx(), selected_log_text(&app.logs, selection));
                        }
                    }
                    if response.secondary_clicked() {
                        response.request_focus();
                    }

                    let selected_rows = app.log_selection.map(LogSelection::ordered);
                    for (index, entry) in app.logs.iter().enumerate() {
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(
                                content_rect.left(),
                                content_rect.top() + index as f32 * row_height,
                            ),
                            Vec2::new(content_rect.width(), row_height),
                        );
                        let row_selected = selected_rows
                            .is_some_and(|(start, end)| (start..=end).contains(&index));
                        if row_selected {
                            ui.painter()
                                .rect_filled(rect, CornerRadius::ZERO, palette.selection);
                        } else if hovered_row == Some(index) {
                            ui.painter()
                                .rect_filled(rect, CornerRadius::ZERO, palette.hover);
                        }

                        let level = log_level_label(entry.level);
                        let painter = ui.painter().with_clip_rect(rect);
                        painter.text(
                            egui::pos2(rect.left(), rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            format!("[{}]", entry.time),
                            font.clone(),
                            palette.muted,
                        );
                        let level_x = rect.left() + char_width * 14.0;
                        paint_without_ligatures(
                            &painter,
                            egui::pos2(level_x, rect.center().y),
                            &format!("[{level}]"),
                            &font,
                            char_width,
                            palette.log_color(entry.level),
                        );
                        painter.text(
                            egui::pos2(level_x + char_width * 6.0 + 4.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            &entry.message,
                            font.clone(),
                            if entry.level == LogLevel::Error {
                                palette.red
                            } else {
                                palette.text_soft
                            },
                        );
                    }

                    if let Some(row) = hovered_row {
                        response.on_hover_text(&app.logs[row].message);
                    }
                });
        });
}

fn log_level_label(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Info => "INFO",
        LogLevel::Success => " OK ",
        LogLevel::Warning => "WARN",
        LogLevel::Error => "ERR ",
        LogLevel::Transfer => "XFR ",
    }
}

fn selected_log_text(logs: &[LogEntry], selection: LogSelection) -> String {
    let (start, end) = selection.ordered();
    let end = end.min(logs.len().saturating_sub(1));
    logs.get(start..=end)
        .map(|entries| {
            entries
                .iter()
                .map(|entry| {
                    format!(
                        "[{}] [{}] {}",
                        entry.time,
                        log_level_label(entry.level),
                        entry.message
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn paint_without_ligatures(
    painter: &egui::Painter,
    start: egui::Pos2,
    text: &str,
    font: &egui::FontId,
    char_width: f32,
    color: egui::Color32,
) {
    for (index, character) in text.chars().enumerate() {
        painter.text(
            egui::pos2(start.x + index as f32 * char_width, start.y),
            egui::Align2::LEFT_CENTER,
            character,
            font.clone(),
            color,
        );
    }
}

const TRANSFER_ACTION_WIDTH: f32 = 104.0;
const TRANSFER_PROGRESS_WIDTH: f32 = 100.0;
const TRANSFER_PROGRESS_HEIGHT: f32 = 6.0;
const TRANSFER_ROW_HEIGHT: f32 = 24.0;

#[derive(Clone, Copy, Default)]
struct TransferAggregate {
    progress: f32,
    speed_bps: f64,
    active: bool,
    failed: bool,
    paused: bool,
    all_done: bool,
}

fn transfer_folder_key(group_id: u64, folder: &str) -> String {
    format!("{group_id}\0{folder}")
}

fn transfer_in_folder(task: &crate::domain::TransferTask, folder: &str) -> bool {
    task.relative_path == folder
        || task
            .relative_path
            .strip_prefix(folder)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn aggregate_transfers(
    tasks: &[crate::domain::TransferTask],
    folder: Option<&str>,
) -> TransferAggregate {
    let mut aggregate = TransferAggregate {
        all_done: true,
        ..Default::default()
    };
    let mut total_bytes = 0.0_f64;
    let mut transferred_bytes = 0.0_f64;
    let mut task_count = 0_usize;
    for task in tasks
        .iter()
        .filter(|task| folder.is_none_or(|folder| transfer_in_folder(task, folder)))
    {
        task_count += 1;
        let total = task.total_bytes.max(1.0);
        total_bytes += total;
        transferred_bytes += if task.status == TransferStatus::Done {
            total
        } else {
            task.transferred_bytes.clamp(0.0, total)
        };
        aggregate.active |= task.status == TransferStatus::Active;
        aggregate.failed |= task.status == TransferStatus::Failed;
        aggregate.paused |= task.status == TransferStatus::Paused;
        aggregate.all_done &= task.status == TransferStatus::Done;
        if task.status == TransferStatus::Active {
            aggregate.speed_bps += task.speed_bps;
        }
    }
    aggregate.progress = if total_bytes > 0.0 {
        (transferred_bytes / total_bytes).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    aggregate.all_done &= task_count > 0;
    aggregate
}

fn folder_progress_summary(ui: &mut Ui, aggregate: TransferAggregate, palette: Palette) {
    ui.allocate_ui_with_layout(
        Vec2::new(220.0, TRANSFER_ROW_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            let color = if aggregate.active {
                palette.cyan
            } else if aggregate.failed {
                palette.red
            } else if aggregate.paused {
                palette.amber
            } else if aggregate.all_done {
                palette.green
            } else {
                palette.muted
            };
            progress_bar(
                ui,
                aggregate.progress,
                TRANSFER_PROGRESS_WIDTH,
                TRANSFER_PROGRESS_HEIGHT,
                color,
                palette.raised,
            );
            ui.add_space(6.0);
            let text = if aggregate.active {
                format!(
                    "{:.0}% · {:.1} MB/s",
                    aggregate.progress * 100.0,
                    aggregate.speed_bps / (1024.0 * 1024.0)
                )
            } else {
                format!("{:.0}%", aggregate.progress * 100.0)
            };
            ui.label(
                RichText::new(text)
                    .size(12.0)
                    .monospace()
                    .color(if aggregate.all_done {
                        palette.green
                    } else {
                        palette.text_soft
                    }),
            );
        },
    );
}

fn file_progress_summary(
    ui: &mut Ui,
    transfer: &crate::domain::TransferTask,
    palette: Palette,
    language: crate::i18n::Language,
) {
    ui.allocate_ui_with_layout(
        Vec2::new(310.0, TRANSFER_ROW_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            let bar_color = match transfer.status {
                TransferStatus::Done => palette.green,
                TransferStatus::Failed => palette.red,
                TransferStatus::Skipped | TransferStatus::Paused => palette.amber,
                TransferStatus::Queued => palette.muted,
                TransferStatus::Active => palette.cyan,
            };
            progress_bar(
                ui,
                transfer.progress(),
                TRANSFER_PROGRESS_WIDTH,
                TRANSFER_PROGRESS_HEIGHT,
                bar_color,
                palette.raised,
            );
            ui.add_space(6.0);
            let (status_text, status_color) = transfer_status(transfer, palette, language);
            ui.label(
                RichText::new(status_text)
                    .size(12.0)
                    .monospace()
                    .color(status_color),
            );
        },
    );
}

fn transfers(app: &mut ShellCoreApp, ui: &mut Ui, palette: Palette) {
    #[derive(Clone)]
    enum Action {
        Pause(u64),
        Resume(u64),
        Promote(u64),
        Remove(u64),
        PauseGroup(u64),
        ResumeGroup(u64),
        PromoteGroup(u64),
        RemoveGroup(u64),
        PauseFolder(u64, String),
        ResumeFolder(u64, String),
        PromoteFolder(u64, String),
        RemoveFolder(u64, String),
        ToggleFolder(String),
    }

    let tasks = app.transfers.clone();
    let collapsed_folders = app.collapsed_transfer_folders.clone();
    Frame::new()
        .fill(palette.canvas)
        .inner_margin(Margin::symmetric(7, 5))
        .show(ui, |ui| {
            if tasks.is_empty() {
                empty_console(ui, palette, Icon::CloudUpload, app.t("no_transfer_tasks"));
                return;
            }
            let mut groups: Vec<(u64, String, Vec<crate::domain::TransferTask>)> = Vec::new();
            for task in tasks {
                if let Some((_, _, group_tasks)) =
                    groups.iter_mut().find(|(id, _, _)| *id == task.group_id)
                {
                    group_tasks.push(task);
                } else {
                    groups.push((task.group_id, task.group_name.clone(), vec![task]));
                }
            }
            for (_, _, group_tasks) in &mut groups {
                group_tasks.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
            }
            let pause = app.t("pause").to_owned();
            let resume = app.t("resume").to_owned();
            let resume_transfer = app.t("resume_transfer").to_owned();
            let promote = app.t("promote_priority").to_owned();
            let remove = app.t("remove_from_queue").to_owned();
            let collapse = app.t("collapse_folder").to_owned();
            let expand = app.t("expand_folder").to_owned();
            let mut actions = Vec::new();
            ScrollArea::vertical()
                .id_salt("console_transfers")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (group_id, group_name, group_tasks) in &groups {
                        let root_key = transfer_folder_key(*group_id, "");
                        let root_collapsed = collapsed_folders.contains(&root_key);
                        let root_aggregate = aggregate_transfers(group_tasks, None);
                        Frame::new()
                            .fill(palette.panel)
                            .stroke(Stroke::new(1.0, palette.border))
                            .corner_radius(CornerRadius::same(3))
                            .inner_margin(Margin::symmetric(7, 3))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.set_min_height(TRANSFER_ROW_HEIGHT);
                                    if icon_button(
                                        ui,
                                        palette,
                                        if root_collapsed {
                                            Icon::ChevronRight
                                        } else {
                                            Icon::ChevronDown
                                        },
                                        12.0,
                                        if root_collapsed { &expand } else { &collapse },
                                        false,
                                    )
                                    .clicked()
                                    {
                                        actions.push(Action::ToggleFolder(root_key.clone()));
                                    }
                                    crate::icons::image(
                                        ui,
                                        if root_collapsed {
                                            Icon::Folder
                                        } else {
                                            Icon::FolderOpen
                                        },
                                        14.0,
                                        palette.amber,
                                    );
                                    ui.label(
                                        RichText::new(group_name)
                                            .size(13.0)
                                            .strong()
                                            .color(palette.text),
                                    );
                                    ui.label(
                                        RichText::new(format!("({})", group_tasks.len()))
                                            .size(12.0)
                                            .monospace()
                                            .color(palette.muted),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(TRANSFER_ACTION_WIDTH, TRANSFER_ROW_HEIGHT),
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                        if icon_button(
                                            ui,
                                            palette,
                                            Icon::Trash,
                                            12.0,
                                            &remove,
                                            false,
                                        )
                                        .clicked()
                                        {
                                            actions.push(Action::RemoveGroup(*group_id));
                                        }
                                        if icon_button(
                                            ui,
                                            palette,
                                            Icon::ArrowUp,
                                            12.0,
                                            &promote,
                                            false,
                                        )
                                        .clicked()
                                        {
                                            actions.push(Action::PromoteGroup(*group_id));
                                        }
                                        if group_tasks
                                            .iter()
                                            .any(|task| {
                                                matches!(
                                                    task.status,
                                                    TransferStatus::Paused
                                                        | TransferStatus::Failed
                                                )
                                            })
                                            && icon_button(
                                                ui,
                                                palette,
                                                Icon::Play,
                                                12.0,
                                                &resume,
                                                false,
                                            )
                                            .clicked()
                                        {
                                            actions.push(Action::ResumeGroup(*group_id));
                                        }
                                        if group_tasks.iter().any(|task| {
                                            matches!(
                                                task.status,
                                                TransferStatus::Queued | TransferStatus::Active
                                            )
                                        }) && icon_button(
                                            ui,
                                            palette,
                                            Icon::Pause,
                                            12.0,
                                            &pause,
                                            false,
                                        )
                                        .clicked()
                                        {
                                            actions.push(Action::PauseGroup(*group_id));
                                        }
                                            },
                                        );
                                        folder_progress_summary(ui, root_aggregate, palette);
                                    });
                                });
                                let mut rendered_directories = std::collections::HashSet::new();
                                let visible_tasks = if root_collapsed {
                                    &group_tasks[..0]
                                } else {
                                    group_tasks.as_slice()
                                };
                                for transfer in visible_tasks {
                                    let components = transfer
                                        .relative_path
                                        .split('/')
                                        .filter(|part| !part.is_empty())
                                        .collect::<Vec<_>>();
                                    let file_name = components.last().copied().unwrap_or(&transfer.name);
                                    for depth in 0..components.len().saturating_sub(1) {
                                        let ancestor_collapsed = (0..depth).any(|ancestor| {
                                            let prefix = components[..=ancestor].join("/");
                                            collapsed_folders.contains(&transfer_folder_key(
                                                *group_id,
                                                &prefix,
                                            ))
                                        });
                                        if ancestor_collapsed {
                                            continue;
                                        }
                                        let directory = components[..=depth].join("/");
                                        if rendered_directories.insert(directory.clone()) {
                                            let directory_key =
                                                transfer_folder_key(*group_id, &directory);
                                            let directory_collapsed =
                                                collapsed_folders.contains(&directory_key);
                                            let directory_progress =
                                                aggregate_transfers(group_tasks, Some(&directory));
                                            ui.horizontal(|ui| {
                                                ui.set_min_height(TRANSFER_ROW_HEIGHT);
                                                ui.add_space(12.0 + depth as f32 * 15.0);
                                                if icon_button(
                                                    ui,
                                                    palette,
                                                    if directory_collapsed {
                                                        Icon::ChevronRight
                                                    } else {
                                                        Icon::ChevronDown
                                                    },
                                                    11.0,
                                                    if directory_collapsed {
                                                        &expand
                                                    } else {
                                                        &collapse
                                                    },
                                                    false,
                                                )
                                                .clicked()
                                                {
                                                    actions.push(Action::ToggleFolder(
                                                        directory_key.clone(),
                                                    ));
                                                }
                                                crate::icons::image(
                                                    ui,
                                                    if directory_collapsed {
                                                        Icon::Folder
                                                    } else {
                                                        Icon::FolderOpen
                                                    },
                                                    12.0,
                                                    palette.muted,
                                                );
                                                ui.label(
                                                    RichText::new(&directory)
                                                        .size(12.0)
                                                        .color(palette.text_soft),
                                                );
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        ui.allocate_ui_with_layout(
                                                            Vec2::new(
                                                                TRANSFER_ACTION_WIDTH,
                                                                TRANSFER_ROW_HEIGHT,
                                                            ),
                                                            Layout::right_to_left(Align::Center),
                                                            |ui| {
                                                        if icon_button(
                                                            ui,
                                                            palette,
                                                            Icon::Trash,
                                                            11.0,
                                                            &remove,
                                                            false,
                                                        )
                                                        .clicked()
                                                        {
                                                            actions.push(Action::RemoveFolder(
                                                                *group_id,
                                                                directory.clone(),
                                                            ));
                                                        }
                                                        let in_folder = |task: &&crate::domain::TransferTask| {
                                                            task.relative_path == directory
                                                                || task
                                                                    .relative_path
                                                                    .strip_prefix(&directory)
                                                                    .is_some_and(|suffix| {
                                                                        suffix.starts_with('/')
                                                                    })
                                                        };
                                                        if group_tasks
                                                            .iter()
                                                            .filter(in_folder)
                                                            .any(|task| {
                                                                matches!(
                                                                    task.status,
                                                                    TransferStatus::Queued
                                                                        | TransferStatus::Paused
                                                                ) && !task.worker_started
                                                            })
                                                            && icon_button(
                                                                ui,
                                                                palette,
                                                                Icon::ArrowUp,
                                                                11.0,
                                                                &promote,
                                                                false,
                                                            )
                                                            .clicked()
                                                        {
                                                            actions.push(Action::PromoteFolder(
                                                                *group_id,
                                                                directory.clone(),
                                                            ));
                                                        }
                                                        if group_tasks
                                                            .iter()
                                                            .filter(in_folder)
                                                            .any(|task| {
                                                                matches!(
                                                                    task.status,
                                                                    TransferStatus::Paused
                                                                        | TransferStatus::Failed
                                                                )
                                                            })
                                                            && icon_button(
                                                                ui,
                                                                palette,
                                                                Icon::Play,
                                                                11.0,
                                                                &resume,
                                                                false,
                                                            )
                                                            .clicked()
                                                        {
                                                            actions.push(Action::ResumeFolder(
                                                                *group_id,
                                                                directory.clone(),
                                                            ));
                                                        }
                                                        if group_tasks
                                                            .iter()
                                                            .filter(in_folder)
                                                            .any(|task| {
                                                                matches!(
                                                                    task.status,
                                                                    TransferStatus::Queued
                                                                        | TransferStatus::Active
                                                                )
                                                            })
                                                            && icon_button(
                                                                ui,
                                                                palette,
                                                                Icon::Pause,
                                                                11.0,
                                                                &pause,
                                                                false,
                                                            )
                                                            .clicked()
                                                        {
                                                            actions.push(Action::PauseFolder(
                                                                *group_id,
                                                                directory.clone(),
                                                            ));
                                                        }
                                                            },
                                                        );
                                                        folder_progress_summary(
                                                            ui,
                                                            directory_progress,
                                                            palette,
                                                        );
                                                    },
                                                );
                                            });
                                        }
                                    }
                                    let file_hidden =
                                        (0..components.len().saturating_sub(1)).any(|depth| {
                                            let prefix = components[..=depth].join("/");
                                            collapsed_folders.contains(&transfer_folder_key(
                                                *group_id,
                                                &prefix,
                                            ))
                                        });
                                    if file_hidden {
                                        continue;
                                    }
                                    let depth = components.len().saturating_sub(1);
                                    Frame::new()
                                        .fill(palette.canvas)
                                        .corner_radius(CornerRadius::same(2))
                                        .inner_margin(Margin::symmetric(4, 2))
                                        .show(ui, |ui| {
                                            ui.set_min_height(TRANSFER_ROW_HEIGHT);
                                            ui.horizontal(|ui| {
                                                ui.add_space(12.0 + depth as f32 * 15.0);
                                                let icon = match transfer.direction {
                                                    crate::domain::TransferDirection::Upload => {
                                                        Icon::CloudUpload
                                                    }
                                                    crate::domain::TransferDirection::Download => {
                                                        Icon::CloudDownload
                                                    }
                                                    crate::domain::TransferDirection::RemoteToRemote => {
                                                        Icon::ArrowsExchange
                                                    }
                                                };
                                                crate::icons::image(
                                                    ui,
                                                    icon,
                                                    12.0,
                                                    palette.cyan,
                                                );
                                                ui.label(
                                                    RichText::new(file_name)
                                                        .size(12.0)
                                                        .color(palette.text),
                                                );
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        ui.allocate_ui_with_layout(
                                                            Vec2::new(
                                                                TRANSFER_ACTION_WIDTH,
                                                                TRANSFER_ROW_HEIGHT,
                                                            ),
                                                            Layout::right_to_left(Align::Center),
                                                            |ui| {
                                                        if icon_button(
                                                            ui,
                                                            palette,
                                                            Icon::Trash,
                                                            11.0,
                                                            &remove,
                                                            false,
                                                        )
                                                        .clicked()
                                                        {
                                                            actions.push(Action::Remove(
                                                                transfer.id,
                                                            ));
                                                        }
                                                        if matches!(
                                                            transfer.status,
                                                            TransferStatus::Queued
                                                                | TransferStatus::Paused
                                                        ) && !transfer.worker_started
                                                            && icon_button(
                                                                ui,
                                                                palette,
                                                                Icon::ArrowUp,
                                                                11.0,
                                                                &promote,
                                                                false,
                                                            )
                                                            .clicked()
                                                        {
                                                            actions.push(Action::Promote(
                                                                transfer.id,
                                                            ));
                                                        }
                                                        match transfer.status {
                                                            TransferStatus::Paused => {
                                                                if icon_button(
                                                                    ui,
                                                                    palette,
                                                                    Icon::Play,
                                                                    11.0,
                                                                    &resume,
                                                                    false,
                                                                )
                                                                .clicked()
                                                                {
                                                                    actions.push(Action::Resume(
                                                                        transfer.id,
                                                                    ));
                                                                }
                                                            }
                                                            TransferStatus::Failed => {
                                                                if icon_button(
                                                                    ui,
                                                                    palette,
                                                                    Icon::Play,
                                                                    11.0,
                                                                    &resume_transfer,
                                                                    false,
                                                                )
                                                                .clicked()
                                                                {
                                                                    actions.push(Action::Resume(
                                                                        transfer.id,
                                                                    ));
                                                                }
                                                            }
                                                            TransferStatus::Queued
                                                            | TransferStatus::Active
                                                                if icon_button(
                                                                    ui,
                                                                    palette,
                                                                    Icon::Pause,
                                                                    11.0,
                                                                    &pause,
                                                                    false,
                                                                )
                                                                .clicked() =>
                                                            {
                                                                actions.push(Action::Pause(
                                                                    transfer.id,
                                                                ));
                                                            }
                                                            _ => {}
                                                        }
                                                            },
                                                        );
                                                        file_progress_summary(
                                                            ui,
                                                            transfer,
                                                            palette,
                                                            app.settings.language,
                                                        );
                                                    },
                                                );
                                            });
                                        });
                                }
                            });
                    }
                });
            for action in actions {
                match action {
                    Action::Pause(id) => app.pause_transfer(id),
                    Action::Resume(id) => app.resume_transfer(id),
                    Action::Promote(id) => app.promote_transfer(id),
                    Action::Remove(id) => app.remove_transfer(id),
                    Action::PauseGroup(id) => app.pause_transfer_group(id),
                    Action::ResumeGroup(id) => app.resume_transfer_group(id),
                    Action::PromoteGroup(id) => app.promote_transfer_group(id),
                    Action::RemoveGroup(id) => app.remove_transfer_group(id),
                    Action::PauseFolder(group_id, folder) => {
                        app.pause_transfer_folder(group_id, &folder)
                    }
                    Action::ResumeFolder(group_id, folder) => {
                        app.resume_transfer_folder(group_id, &folder)
                    }
                    Action::PromoteFolder(group_id, folder) => {
                        app.promote_transfer_folder(group_id, &folder)
                    }
                    Action::RemoveFolder(group_id, folder) => {
                        app.remove_transfer_folder(group_id, &folder)
                    }
                    Action::ToggleFolder(key) => {
                        if !app.collapsed_transfer_folders.remove(&key) {
                            app.collapsed_transfer_folders.insert(key);
                        }
                    }
                }
            }
        });
}

fn transfer_status(
    transfer: &crate::domain::TransferTask,
    palette: Palette,
    language: crate::i18n::Language,
) -> (String, egui::Color32) {
    let tr = |key| crate::i18n::tr(language, key);
    match transfer.status {
        TransferStatus::Queued => (tr("queued").to_owned(), palette.muted),
        TransferStatus::Paused => (tr("paused").to_owned(), palette.amber),
        TransferStatus::Done => (
            format!(
                "{} · {}",
                tr("done"),
                format_bytes(transfer.total_bytes as u64)
            ),
            palette.green,
        ),
        TransferStatus::Failed => (tr("failed").to_owned(), palette.red),
        TransferStatus::Skipped => (tr("skipped").to_owned(), palette.amber),
        TransferStatus::Active => (
            format!(
                "{:.0}% · {:.1} MB/s · {} {}",
                transfer.progress() * 100.0,
                transfer.speed_bps / (1024.0 * 1024.0),
                tr("eta"),
                transfer.eta()
            ),
            palette.text_soft,
        ),
    }
}

fn empty_console(ui: &mut Ui, palette: Palette, icon: Icon, text: &str) {
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        ui.add_space(18.0);
        crate::icons::image(ui, icon, 24.0, palette.muted);
        ui.label(RichText::new(text).size(13.0).color(palette.muted));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        ThemeMode, TransferDestination, TransferDirection, TransferRoute, TransferStatus,
        TransferTask,
    };
    use crate::i18n::Language;

    fn transfer(
        id: u64,
        status: TransferStatus,
        total_bytes: f64,
        transferred_bytes: f64,
        relative_path: &str,
    ) -> TransferTask {
        TransferTask {
            id,
            tab_id: 1,
            name: relative_path.to_owned(),
            direction: TransferDirection::Upload,
            destination_side: TransferDestination::RightRemote,
            source: String::new(),
            destination: String::new(),
            route: TransferRoute::Upload {
                destination_session_id: 1,
            },
            group_id: 1,
            group_name: r"D:\Source".to_owned(),
            relative_path: relative_path.to_owned(),
            worker_started: status == TransferStatus::Active,
            resume_requested: false,
            total_bytes,
            transferred_bytes,
            speed_bps: 0.0,
            status,
            logged_done: false,
        }
    }

    #[test]
    fn selected_logs_copy_in_display_order() {
        let logs = vec![
            LogEntry {
                time: "10:00:00.000".to_owned(),
                level: LogLevel::Info,
                message: "first".to_owned(),
            },
            LogEntry {
                time: "10:00:01.000".to_owned(),
                level: LogLevel::Success,
                message: "second".to_owned(),
            },
            LogEntry {
                time: "10:00:02.000".to_owned(),
                level: LogLevel::Warning,
                message: "third".to_owned(),
            },
        ];
        let selection = LogSelection {
            anchor_row: 2,
            cursor_row: 1,
        };

        assert_eq!(
            selected_log_text(&logs, selection),
            "[10:00:01.000] [ OK ] second\n[10:00:02.000] [WARN] third"
        );
    }

    #[test]
    fn selected_logs_ignore_out_of_range_rows() {
        let logs = vec![LogEntry {
            time: "10:00:00.000".to_owned(),
            level: LogLevel::Info,
            message: "only".to_owned(),
        }];
        let selection = LogSelection {
            anchor_row: 4,
            cursor_row: 0,
        };

        assert_eq!(
            selected_log_text(&logs, selection),
            "[10:00:00.000] [INFO] only"
        );
    }

    #[test]
    fn folder_progress_aggregates_nested_files_only() {
        let tasks = vec![
            transfer(
                1,
                TransferStatus::Active,
                100.0,
                50.0,
                "nested/a.bin",
            ),
            transfer(2, TransferStatus::Queued, 100.0, 0.0, "nested/b.bin"),
            transfer(3, TransferStatus::Done, 100.0, 100.0, "other.bin"),
        ];

        assert!((aggregate_transfers(&tasks, None).progress - 0.5).abs() < 0.001);
        assert!((aggregate_transfers(&tasks, Some("nested")).progress - 0.25).abs() < 0.001);
        assert!(aggregate_transfers(&tasks, Some("nested")).active);
    }

    #[test]
    fn transfer_status_localizes_queue_and_eta_labels() {
        let queued = transfer(1, TransferStatus::Queued, 100.0, 0.0, "a.bin");
        assert_eq!(
            transfer_status(&queued, Palette::for_mode(ThemeMode::Dark), Language::ZhCn).0,
            "排队中"
        );

        let active = transfer(2, TransferStatus::Active, 100.0, 50.0, "b.bin");
        let status =
            transfer_status(&active, Palette::for_mode(ThemeMode::Dark), Language::ZhCn).0;
        assert!(status.contains("剩余"));
        let status = transfer_status(
            &active,
            Palette::for_mode(ThemeMode::Dark),
            Language::EnUs,
        )
        .0;
        assert!(status.contains("ETA"));
    }
}
