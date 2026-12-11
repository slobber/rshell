use super::*;
use crate::ui::components::icon_button;

pub(super) fn session_logs_window(
    app: &mut ShellCoreApp,
    ctx: &egui::Context,
    palette: Palette,
    lang: Language,
) {
    if !app.session_logs_open {
        return;
    }
    let mut clear = false;
    let (header_close, _) = dialog_window(
        ctx,
        "session_logs_dialog",
        tr(lang, "session_log_viewer"),
        Icon::Search,
        880.0,
        Some(640.0),
        false,
        palette,
        |ui| {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 300.0).max(220.0);
                singleline_input(
                    ui,
                    palette,
                    lang,
                    &mut app.session_log_query,
                    width,
                    false,
                    Some(tr(lang, "session_log_search_hint")),
                );
                if app.session_log_query != app.session_log_queried {
                    app.session_log_queried = app.session_log_query.clone();
                    app.session_log_results = app.search_session_logs(&app.session_log_queried);
                }
                let clear_label = if app.session_log_clear_confirm {
                    tr(lang, "session_log_clear_confirm")
                } else {
                    tr(lang, "session_log_clear")
                };
                if secondary_button(ui, palette, clear_label).clicked() {
                    if app.session_log_clear_confirm {
                        clear = true;
                    } else {
                        app.session_log_clear_confirm = true;
                    }
                }
                if secondary_button(ui, palette, tr(lang, "open_log_folder")).clicked() {
                    let _ = crate::session_log::open_directory(app.session_log.directory());
                }
                if secondary_button(ui, palette, tr(lang, "session_log_export")).clicked()
                    && !app.session_log_results.is_empty()
                {
                    let file_name = format!(
                        "rshell-session-logs-{}.csv",
                        chrono::Local::now().format("%Y%m%d-%H%M%S")
                    );
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title(tr(lang, "session_log_export"))
                        .set_file_name(file_name)
                        .add_filter("CSV", &["csv"])
                        .save_file()
                    {
                        match crate::session_log::export_csv(&app.session_log_results, &path) {
                            Ok(()) => {
                                let message = tr(lang, "session_log_exported")
                                    .replace("{count}", &app.session_log_results.len().to_string());
                                app.toast(message);
                            }
                            Err(error) => {
                                let message = tr(lang, "session_log_export_failed")
                                    .replace("{error}", &error);
                                app.toast(message);
                            }
                        }
                    }
                }
            });
            ui.add_space(2.0);
            ui.label(
                RichText::new(format!(
                    "{} {}",
                    app.session_log_results.len(),
                    tr(lang, "session_log_entries")
                ))
                .size(13.0)
                .monospace()
                .color(palette.muted),
            );
            if app.session_log_clear_confirm {
                ui.label(
                    RichText::new(tr(lang, "session_log_clear_hint"))
                        .size(12.0)
                        .color(palette.amber),
                );
            }
            ui.add_space(4.0);
            if app.session_log_results.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(
                        RichText::new(tr(lang, "session_log_empty"))
                            .size(13.0)
                            .color(palette.muted),
                    );
                });
                return;
            }
            ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(500.0)
                .show(ui, |ui| {
                    for entry in &app.session_log_results {
                        Frame::new()
                            .fill(palette.panel_alt)
                            .stroke(Stroke::new(1.0, palette.border))
                            .corner_radius(CornerRadius::same(4))
                            .inner_margin(Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width().max(200.0));
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "{}  ·  {}  ·  {}@{}",
                                                entry
                                                    .created_at
                                                    .with_timezone(&chrono::Local)
                                                    .format("%Y-%m-%d %H:%M:%S"),
                                                entry.host_name,
                                                entry.username,
                                                entry.host_ip
                                            ))
                                            .size(12.0)
                                            .monospace()
                                            .color(palette.muted),
                                        );
                                        let mut preview = entry.content.replace('\n', " ");
                                        if preview.chars().count() > 400 {
                                            preview =
                                                preview.chars().take(400).collect::<String>() + "…";
                                        }
                                        ui.label(
                                            RichText::new(preview)
                                                .size(13.0)
                                                .monospace()
                                                .color(palette.text),
                                        );
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if icon_button(
                                            ui,
                                            palette,
                                            Icon::Copy,
                                            12.0,
                                            tr(lang, "copy"),
                                            false,
                                        )
                                        .clicked()
                                        {
                                            ui.ctx().copy_text(entry.content.clone());
                                        }
                                    });
                                });
                            });
                        ui.add_space(4.0);
                    }
                });
        },
    );
    if header_close {
        app.session_logs_open = false;
    }
    if clear {
        match app.clear_session_logs() {
            Ok(()) => {
                app.session_log_results.clear();
                app.session_log_queried.clear();
            }
            Err(error) => app.storage_error = Some(error),
        }
        app.session_log_clear_confirm = false;
    }
    if !header_close {
        app.session_logs_open = true;
    }
}
