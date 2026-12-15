use eframe::egui::{
    self, Color32, CornerRadius, FontId, Frame, Margin, Rect, RichText, Stroke, Ui, Vec2,
};

use crate::app::ShellCoreApp;
use crate::domain::{find_host, HighlightRule, SessionTab, TerminalSearch, TerminalSelection};
use crate::i18n::tr;
use crate::icons::Icon;
use crate::theme::{Palette, TerminalPalette};
use crate::ui::clipboard::copy_text;
use crate::ssh::bastion::BastionPhase;
use crate::ui::components::{
    context_menu_item, context_menu_separator, icon_button, prepare_context_menu,
    secondary_button,
};
use crate::ui::text_input::TextInput;

pub fn draw(app: &mut ShellCoreApp, ui: &mut Ui, tab: &mut SessionTab, palette: Palette) {
    if find_host(&app.hosts, tab.host_id).is_none() {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new(app.t("no_host_exists")).color(palette.red));
        });
        return;
    }
    let now = ui.input(|input| input.time);
    let query_changed = tab.terminal_search.query != tab.terminal_search.matched_query;
    let generation_changed = tab.terminal_search.generation != tab.terminal.generation();
    if tab.terminal_search.open
        && (query_changed || (generation_changed && now - tab.terminal_search.last_checked >= 0.25))
    {
        tab.terminal_search.last_checked = now;
        if tab.terminal.refresh_search(&mut tab.terminal_search) {
            tab.scroll_to_bottom = false;
        }
    }
    let lang = app.settings.language;
    let zoom = app.settings.terminal_zoom;
    let terminal_palette = TerminalPalette::for_theme(app.settings.terminal_theme);
    if let Some(status) = app.bastion_status.get(&tab.id).cloned() {
        let phase_text = match status.phase {
            BastionPhase::WaitingForAsset => app.t("bastion_phase_asset"),
            BastionPhase::WaitingForUsername => app.t("bastion_phase_username"),
            BastionPhase::WaitingForPassword => app.t("bastion_phase_password"),
            BastionPhase::WaitingForShell => app.t("bastion_phase_shell"),
            BastionPhase::Paused => app.t("bastion_phase_paused"),
            BastionPhase::Manual => app.t("bastion_phase_manual"),
            BastionPhase::Ready => app.t("bastion_phase_ready"),
            BastionPhase::Cancelled => app.t("bastion_phase_paused"),
        };
        Frame::new()
            .fill(palette.raised)
            .stroke(Stroke::new(1.0, palette.border))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(phase_text)
                            .size(12.0)
                            .color(if status.paused {
                                palette.amber
                            } else {
                                palette.text_soft
                            }),
                    );
                    if let Some(reason) = &status.reason {
                        ui.label(RichText::new(reason).size(12.0).color(palette.muted));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if secondary_button(ui, palette, tr(lang, "bastion_cancel")).clicked() {
                            app.ssh.cancel_bastion(tab.id);
                            app.bastion_status.remove(&tab.id);
                        }
                        if status.paused {
                            if secondary_button(ui, palette, tr(lang, "bastion_resume")).clicked()
                            {
                                app.ssh.resume_bastion(tab.id);
                                if let Some(current) = app.bastion_status.get_mut(&tab.id) {
                                    current.paused = false;
                                    current.reason = None;
                                }
                            }
                            if secondary_button(ui, palette, tr(lang, "bastion_copy_screen"))
                                .clicked()
                            {
                                let text = tab
                                    .terminal
                                    .with_screen(|screen| screen.contents())
                                    .unwrap_or_default();
                                ui.ctx().copy_text(text);
                            }
                        }
                    });
                });
            });
        ui.add_space(4.0);
    }
    let available = ui.available_size();
    let terminal_height = available.y.max(70.0);

    Frame::new()
        .fill(terminal_palette.background)
        .inner_margin(Margin::symmetric(5, 4))
        .show(ui, |ui| {
            let width = ui.available_width();
            let font = FontId::monospace(crate::theme::MIN_UI_FONT_SIZE * zoom);
            let line_height = (font.size * 1.35).max(18.0);
            let char_width = ui
                .ctx()
                .fonts_mut(|fonts| fonts.glyph_width(&font, ' '))
                .max(4.0);
            let cols = ((width - 8.0) / char_width).floor().clamp(20.0, 300.0) as u16;
            let rows = ((terminal_height - 8.0) / line_height)
                .floor()
                .clamp(8.0, 120.0) as u16;
            let (current_rows, current_cols) = tab.terminal.size();
            if current_rows != rows || current_cols != cols {
                tab.terminal.resize(rows, cols);
                app.ssh.resize(tab.id, u32::from(cols), u32::from(rows));
            }

            let (screen_rect, response) = ui.allocate_exact_size(
                Vec2::new(width, terminal_height - 8.0),
                egui::Sense::click_and_drag(),
            );
            let focus_requested = app.pending_focus_tab == Some(tab.id);
            if focus_requested
                || response.clicked()
                || response.secondary_clicked()
                || response.drag_started()
            {
                response.request_focus();
            }
            if focus_requested {
                app.pending_focus_tab = None;
            }
            let mut copy_selection = false;
            let mut paste_from_clipboard = false;
            if response.has_focus() {
                ui.memory_mut(|memory| {
                    memory.set_focus_lock_filter(
                        response.id,
                        egui::EventFilter {
                            tab: true,
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            escape: true,
                        },
                    );
                });
                let cursor_rect = tab
                    .terminal
                    .with_screen(|screen| (!screen.hide_cursor()).then(|| screen.cursor_position()))
                    .flatten()
                    .map(|(row, col)| {
                        Rect::from_min_size(
                            egui::pos2(
                                screen_rect.left() + f32::from(col) * char_width,
                                screen_rect.top() + f32::from(row) * line_height,
                            ),
                            Vec2::new(char_width.max(1.0), line_height),
                        )
                    })
                    .unwrap_or(screen_rect);
                let to_global = ui
                    .ctx()
                    .layer_transform_to_global(ui.layer_id())
                    .unwrap_or_default();
                ui.output_mut(|output| {
                    output.ime = Some(egui::output::IMEOutput {
                        purpose: egui::IMEPurpose::Normal,
                        rect: to_global * screen_rect,
                        cursor_rect: to_global * cursor_rect,
                        should_interrupt_composition: false,
                    });
                });
                let has_selection = tab.terminal_selection.is_some();
                let typed_before_enter = tab.input.clone();
                let (input, submitted_commands) = ui.input(|input| {
                    let collected =
                        collect_terminal_input(&input.events, has_selection, input.modifiers.ctrl);
                    let submitted = track_terminal_input(&input.events, &mut tab.input);
                    (collected, submitted)
                });
                let mut submitted_commands = submitted_commands;
                if submitted_commands.len() == 1 {
                    if let Some(command) = tab
                        .terminal
                        .with_screen(|screen| command_from_screen(screen, &typed_before_enter))
                        .flatten()
                    {
                        submitted_commands[0].text = command;
                        submitted_commands[0].uncertain = false;
                    } else if submitted_commands[0].uncertain {
                        submitted_commands.clear();
                    }
                }
                let submitted_commands = submitted_commands
                    .into_iter()
                    .filter(|command| !command.uncertain)
                    .map(|command| command.text)
                    .collect::<Vec<_>>();
                copy_selection = input.copy_selection;
                paste_from_clipboard = input.paste_from_clipboard;
                let bytes = input.bytes;
                if !bytes.is_empty() && app.ssh.send_input(tab.id, bytes) {
                    for command in submitted_commands {
                        app.pending_command_history.push((tab.id, command));
                    }
                }
            }

            let pointer = response.interact_pointer_pos();
            let shift_held = ui.input(|input| input.modifiers.shift);
            if response.triple_clicked() {
                if let Some(pointer) = pointer {
                    let (row, _) =
                        pointer_cell(pointer, screen_rect, char_width, line_height, rows, cols);
                    tab.terminal_selection = tab
                        .terminal
                        .with_screen(|screen| line_selection(screen, row))
                        .flatten();
                }
            } else if response.double_clicked() {
                if let Some(pointer) = pointer {
                    let (row, col) =
                        pointer_cell(pointer, screen_rect, char_width, line_height, rows, cols);
                    tab.terminal_selection = tab
                        .terminal
                        .with_screen(|screen| word_selection(screen, row, col))
                        .flatten();
                }
            } else if response.drag_started() {
                if let Some(pointer) = pointer {
                    let (row, col) =
                        pointer_cell(pointer, screen_rect, char_width, line_height, rows, cols);
                    if shift_held {
                        extend_selection(tab, row, col);
                    } else {
                        tab.terminal_selection = Some(TerminalSelection {
                            anchor_row: row,
                            anchor_col: col,
                            cursor_row: row,
                            cursor_col: col,
                        });
                    }
                }
            } else if response.dragged() || response.drag_stopped() {
                if let Some(pointer) = pointer {
                    let (row, col) =
                        pointer_cell(pointer, screen_rect, char_width, line_height, rows, cols);
                    if let Some(selection) = &mut tab.terminal_selection {
                        selection.cursor_row = row;
                        selection.cursor_col = col;
                    }
                }
            } else if response.clicked() {
                if shift_held {
                    if let Some(pointer) = pointer {
                        let (row, col) =
                            pointer_cell(pointer, screen_rect, char_width, line_height, rows, cols);
                        extend_selection(tab, row, col);
                    }
                } else {
                    tab.terminal_selection = None;
                }
            }
            if app.settings.copy_on_select
                && (response.drag_stopped()
                    || response.double_clicked()
                    || response.triple_clicked())
                && tab.terminal_selection.is_some()
            {
                copy_selection = true;
            }

            let copy_label = app.t("copy");
            let paste_label = app.t("paste");
            let select_all_label = app.t("select_all");
            let has_selection = tab.terminal_selection.is_some();
            let mut select_all = false;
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
                    copy_selection = true;
                    ui.close();
                }
                if context_menu_item(
                    ui,
                    palette,
                    Icon::Clipboard,
                    paste_label,
                    "Ctrl+V",
                    true,
                    false,
                ) {
                    paste_from_clipboard = true;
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

            if select_all {
                tab.terminal_selection = Some(TerminalSelection {
                    anchor_row: 0,
                    anchor_col: 0,
                    cursor_row: rows.saturating_sub(1),
                    cursor_col: cols.saturating_sub(1),
                });
            }
            if app.settings.middle_click_paste && response.middle_clicked() {
                paste_from_clipboard = true;
            }
            if copy_selection {
                let text = tab.terminal.with_screen(|screen| {
                    tab.terminal_selection
                        .map(|selection| selection_text(screen, selection))
                        .unwrap_or_default()
                });
                if let Some(text) = text.filter(|text| !text.is_empty()) {
                    copy_text(ui.ctx(), text);
                }
            }
            if paste_from_clipboard {
                if let Some(text) = clipboard_text() {
                    app.ssh.send_input(tab.id, paste_bytes(&text));
                    tab.scroll_to_bottom = true;
                }
            }
            if response.secondary_clicked() || copy_selection || paste_from_clipboard || select_all
            {
                response.request_focus();
            }

            if response.hovered() {
                let delta = ui.ctx().input(|input| input.smooth_scroll_delta.y);
                if delta.abs() > 0.1 {
                    let lines = (delta / line_height).round() as i32;
                    tab.terminal.with_screen_mut(|screen| {
                        let current = screen.scrollback() as i32;
                        screen.set_scrollback((current + lines).max(0) as usize);
                    });
                }
            }
            if tab.scroll_to_bottom {
                tab.terminal
                    .with_screen_mut(|screen| screen.set_scrollback(0));
                tab.scroll_to_bottom = false;
            }

            ui.painter().rect_filled(
                screen_rect,
                CornerRadius::same(2),
                terminal_palette.background,
            );
            let search = (tab.terminal_search.open
                && tab.terminal_search.generation == tab.terminal.generation())
            .then_some(&tab.terminal_search);
            let highlight_rules = &app.settings.highlight_rules;
            let hits = tab
                .terminal
                .with_screen(|screen| {
                    paint_screen(
                        ui,
                        screen_rect,
                        screen,
                        &font,
                        char_width,
                        line_height,
                        terminal_palette,
                        tab.terminal_selection,
                        search,
                        highlight_rules,
                    )
                })
                .unwrap_or(0);
            app.highlight_hits = hits;
            if tab.terminal_search.open {
                let action = search_bar(
                    ui,
                    screen_rect,
                    tab.id,
                    &mut tab.terminal_search,
                    palette,
                    lang,
                );
                match action {
                    SearchAction::Next => tab.search_step(true),
                    SearchAction::Previous => tab.search_step(false),
                    SearchAction::Close => {
                        tab.terminal_search.open = false;
                        app.pending_focus_tab = Some(tab.id);
                    }
                    SearchAction::None => {}
                }
            }
        });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchAction {
    None,
    Next,
    Previous,
    Close,
}

fn search_bar(
    ui: &mut Ui,
    screen_rect: Rect,
    tab_id: u64,
    search: &mut TerminalSearch,
    palette: Palette,
    lang: crate::i18n::Language,
) -> SearchAction {
    let width = (screen_rect.width() - 16.0).clamp(180.0, 380.0);
    let mut action = SearchAction::None;
    egui::Area::new(egui::Id::unique(("terminal_search_bar", tab_id)))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2(
            screen_rect.right() - width - 8.0,
            screen_rect.top() + 8.0,
        ))
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(palette.panel)
                .stroke(egui::Stroke::new(1.0, palette.border_strong))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::symmetric(7, 4))
                .show(ui, |ui| {
                    ui.set_width(width - 14.0);
                    ui.horizontal(|ui| {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(13.0), egui::Sense::hover());
                        crate::icons::paint(ui, Icon::Search, icon_rect, palette.muted);
                        let input = TextInput::singleline(&mut search.query)
                            .desired_width((width - 190.0).max(60.0))
                            .hint_text(tr(lang, "find_hint"))
                            .font(FontId::monospace(13.0))
                            .show(ui, palette, lang);
                        if std::mem::take(&mut search.focus_pending) {
                            input.request_focus();
                        }
                        let enter = ui.input(|state| state.key_pressed(egui::Key::Enter));
                        if enter && (input.has_focus() || input.lost_focus()) {
                            action = if ui.input(|state| state.modifiers.shift) {
                                SearchAction::Previous
                            } else {
                                SearchAction::Next
                            };
                            input.request_focus();
                        }
                        let count = if search.matches.is_empty() {
                            "0/0".to_owned()
                        } else {
                            format!("{}/{}", search.current + 1, search.matches.len())
                        };
                        ui.label(
                            RichText::new(count)
                                .size(11.0)
                                .monospace()
                                .color(palette.muted),
                        );
                        if icon_button(
                            ui,
                            palette,
                            Icon::ChevronUp,
                            12.0,
                            tr(lang, "find_previous"),
                            false,
                        )
                        .clicked()
                        {
                            action = SearchAction::Previous;
                        }
                        if icon_button(
                            ui,
                            palette,
                            Icon::ChevronDown,
                            12.0,
                            tr(lang, "find_next"),
                            false,
                        )
                        .clicked()
                        {
                            action = SearchAction::Next;
                        }
                        if icon_button(ui, palette, Icon::X, 12.0, tr(lang, "close"), false)
                            .clicked()
                        {
                            action = SearchAction::Close;
                        }
                    });
                });
        });
    action
}

#[allow(clippy::too_many_arguments)]
fn paint_screen(
    ui: &Ui,
    rect: Rect,
    screen: &vt100::Screen,
    font: &FontId,
    char_width: f32,
    line_height: f32,
    terminal_palette: TerminalPalette,
    selection: Option<TerminalSelection>,
    search: Option<&TerminalSearch>,
    highlight_rules: &[HighlightRule],
) -> usize {
    let (rows, cols) = screen.size();
    let hits = paint_keyword_highlights(
        ui,
        rect,
        screen,
        rows,
        cols,
        char_width,
        line_height,
        highlight_rules,
    );
    if let Some(selection) = selection {
        let ((start_row, start_col), (end_row, end_col)) = selection.ordered();
        let start_row = start_row.min(rows.saturating_sub(1));
        let end_row = end_row.min(rows.saturating_sub(1));
        let start_col = start_col.min(cols.saturating_sub(1));
        let end_col = end_col.min(cols.saturating_sub(1));
        for row in start_row..=end_row {
            let from_col = if row == start_row { start_col } else { 0 };
            let to_col = if row == end_row { end_col } else { cols - 1 };
            if from_col > to_col {
                continue;
            }
            let highlight = Rect::from_min_max(
                egui::pos2(
                    rect.left() + f32::from(from_col) * char_width,
                    rect.top() + f32::from(row) * line_height,
                ),
                egui::pos2(
                    rect.left() + f32::from(to_col + 1) * char_width,
                    rect.top() + f32::from(row + 1) * line_height,
                ),
            );
            ui.painter().rect_filled(
                highlight,
                CornerRadius::ZERO,
                terminal_palette.selection_fill(),
            );
        }
    }
    if let Some(search) = search {
        let offset = screen.scrollback();
        for (index, matched) in search.matches.iter().enumerate() {
            let row = matched.line as i64 - search.history_len as i64 + offset as i64;
            if row < 0 || row >= i64::from(rows) {
                continue;
            }
            let row = row as u16;
            let start = matched.start_col.min(cols.saturating_sub(1));
            let end = matched.end_col.min(cols.saturating_sub(1)).max(start);
            let highlight = Rect::from_min_max(
                egui::pos2(
                    rect.left() + f32::from(start) * char_width,
                    rect.top() + f32::from(row) * line_height,
                ),
                egui::pos2(
                    rect.left() + f32::from(end + 1) * char_width,
                    rect.top() + f32::from(row + 1) * line_height,
                ),
            );
            let fill = if index == search.current {
                Color32::from_rgba_unmultiplied(255, 145, 0, 140)
            } else {
                Color32::from_rgba_unmultiplied(255, 205, 60, 70)
            };
            ui.painter()
                .rect_filled(highlight, CornerRadius::same(1), fill);
        }
    }
    for row in 0..rows {
        let y = rect.top() + f32::from(row) * line_height + line_height * 0.5;
        let mut run_start = 0_u16;
        let mut run_color = terminal_palette.foreground;
        let mut run_text = String::new();
        for col in 0..cols {
            let Some(cell) = screen.cell(row, col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let color = terminal_color(cell.fgcolor(), terminal_palette, cell.bold());
            let contents = if cell.contents().is_empty() {
                " "
            } else {
                cell.contents()
            };
            if !run_text.is_empty() && color != run_color {
                paint_run(
                    ui, rect, &run_text, run_start, y, font, char_width, run_color,
                );
                run_text.clear();
                run_start = col;
            } else if run_text.is_empty() {
                run_start = col;
            }
            run_text.push_str(contents);
            run_color = color;
        }
        if !run_text.is_empty() {
            paint_run(
                ui, rect, &run_text, run_start, y, font, char_width, run_color,
            );
        }
    }

    if !screen.hide_cursor() && screen.scrollback() == 0 {
        let (row, col) = screen.cursor_position();
        let cursor = Rect::from_min_size(
            egui::pos2(
                rect.left() + f32::from(col) * char_width,
                rect.top() + f32::from(row) * line_height + 1.0,
            ),
            Vec2::new(2.0, line_height - 2.0),
        );
        ui.painter()
            .rect_filled(cursor, CornerRadius::ZERO, terminal_palette.cursor);
    }
    hits
}

#[allow(clippy::too_many_arguments)]
fn paint_keyword_highlights(
    ui: &Ui,
    rect: Rect,
    screen: &vt100::Screen,
    rows: u16,
    cols: u16,
    char_width: f32,
    line_height: f32,
    rules: &[HighlightRule],
) -> usize {
    if rules.iter().all(|rule| rule.keyword.trim().is_empty()) {
        return 0;
    }
    let mut hits = 0;
    for row in 0..rows {
        let mut text = String::new();
        let mut columns = Vec::new();
        for col in 0..cols {
            let Some(cell) = screen.cell(row, col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            columns.push((text.len(), col));
            let contents = cell.contents();
            if contents.is_empty() {
                text.push(' ');
            } else {
                text.push_str(contents);
            }
        }
        let spans = keyword_spans(&text, &columns, rules);
        if spans.is_empty() {
            continue;
        }
        hits += spans.len();
        let row_rect = Rect::from_min_size(
            egui::pos2(rect.left(), rect.top() + f32::from(row) * line_height),
            Vec2::new(rect.width(), line_height),
        );
        let tint = spans[0].2;
        ui.painter().rect_filled(
            row_rect,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(tint[0], tint[1], tint[2], 26),
        );
        for (start, end, color) in spans {
            let highlight = Rect::from_min_max(
                egui::pos2(rect.left() + f32::from(start) * char_width, row_rect.top()),
                egui::pos2(
                    rect.left() + f32::from(end + 1) * char_width,
                    row_rect.bottom(),
                ),
            );
            ui.painter().rect_filled(
                highlight,
                CornerRadius::same(1),
                Color32::from_rgba_unmultiplied(color[0], color[1], color[2], 72),
            );
        }
    }
    hits
}

fn keyword_spans(
    text: &str,
    columns: &[(usize, u16)],
    rules: &[HighlightRule],
) -> Vec<(u16, u16, [u8; 3])> {
    let haystack = text.to_ascii_lowercase();
    let mut spans = Vec::new();
    for rule in rules {
        let keyword = rule.keyword.trim();
        if keyword.is_empty() {
            continue;
        }
        let needle = keyword.to_ascii_lowercase();
        for (start, matched) in haystack.match_indices(&needle) {
            let end = start + matched.len();
            spans.push((
                byte_to_column(columns, start),
                byte_to_column(columns, end.saturating_sub(1)),
                rule.color,
            ));
        }
    }
    spans
}

fn byte_to_column(columns: &[(usize, u16)], byte: usize) -> u16 {
    if columns.is_empty() {
        return 0;
    }
    match columns.binary_search_by_key(&byte, |(offset, _)| *offset) {
        Ok(index) => columns[index].1,
        Err(index) => columns[index.saturating_sub(1)].1,
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_run(
    ui: &Ui,
    rect: Rect,
    text: &str,
    start_col: u16,
    y: f32,
    font: &FontId,
    char_width: f32,
    color: Color32,
) {
    ui.painter().text(
        egui::pos2(rect.left() + f32::from(start_col) * char_width, y),
        egui::Align2::LEFT_CENTER,
        text,
        font.clone(),
        color,
    );
}

fn terminal_color(color: vt100::Color, palette: TerminalPalette, bold: bool) -> Color32 {
    let base = match color {
        vt100::Color::Default => palette.foreground,
        vt100::Color::Idx(index) => ansi_color(index, palette),
        vt100::Color::Rgb(red, green, blue) => Color32::from_rgb(red, green, blue),
    };
    if bold {
        base.gamma_multiply(1.12)
    } else {
        base
    }
}

fn ansi_color(index: u8, palette: TerminalPalette) -> Color32 {
    match index {
        0..=15 => palette.color(index),
        16..=231 => {
            let cube = index - 16;
            let red = cube / 36;
            let green = (cube % 36) / 6;
            let blue = cube % 6;
            Color32::from_rgb(
                cube_component(red),
                cube_component(green),
                cube_component(blue),
            )
        }
        _ => {
            let level = 8 + (index - 232) * 10;
            Color32::from_gray(level)
        }
    }
}

fn cube_component(value: u8) -> u8 {
    if value == 0 {
        0
    } else {
        55 + value * 40
    }
}

fn pointer_cell(
    pointer: egui::Pos2,
    rect: Rect,
    char_width: f32,
    line_height: f32,
    rows: u16,
    cols: u16,
) -> (u16, u16) {
    let col = ((pointer.x - rect.left()) / char_width)
        .floor()
        .clamp(0.0, f32::from(cols.saturating_sub(1))) as u16;
    let row = ((pointer.y - rect.top()) / line_height)
        .floor()
        .clamp(0.0, f32::from(rows.saturating_sub(1))) as u16;
    (row, col)
}

fn extend_selection(tab: &mut SessionTab, row: u16, col: u16) {
    match &mut tab.terminal_selection {
        Some(selection) => {
            selection.cursor_row = row;
            selection.cursor_col = col;
        }
        None => {
            tab.terminal_selection = Some(TerminalSelection {
                anchor_row: row,
                anchor_col: col,
                cursor_row: row,
                cursor_col: col,
            });
        }
    }
}

fn word_selection(screen: &vt100::Screen, row: u16, col: u16) -> Option<TerminalSelection> {
    let (_, cols) = screen.size();
    if cols == 0 || !cell_is_word(screen, row, col) {
        return None;
    }
    let col = col.min(cols - 1);
    let mut start = col;
    while start > 0 && cell_is_word(screen, row, start - 1) {
        start -= 1;
    }
    while start < col
        && screen
            .cell(row, start)
            .is_some_and(|cell| cell.is_wide_continuation())
    {
        start += 1;
    }
    let mut end = col;
    while end + 1 < cols && cell_is_word(screen, row, end + 1) {
        end += 1;
    }
    Some(TerminalSelection {
        anchor_row: row,
        anchor_col: start,
        cursor_row: row,
        cursor_col: end,
    })
}

fn line_selection(screen: &vt100::Screen, row: u16) -> Option<TerminalSelection> {
    let (_, cols) = screen.size();
    if cols == 0 {
        return None;
    }
    Some(TerminalSelection {
        anchor_row: row,
        anchor_col: 0,
        cursor_row: row,
        cursor_col: cols - 1,
    })
}

fn cell_is_word(screen: &vt100::Screen, row: u16, col: u16) -> bool {
    let Some(cell) = screen.cell(row, col) else {
        return false;
    };
    if cell.is_wide_continuation() {
        return col > 0 && cell_is_word(screen, row, col - 1);
    }
    cell.contents().chars().next().is_some_and(is_word_char)
}

fn is_word_char(character: char) -> bool {
    !character.is_whitespace()
        && !matches!(
            character,
            '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'' | ',' | ';' | '<' | '>' | '|'
        )
}

#[derive(Default)]
struct TerminalInput {
    bytes: Vec<u8>,
    copy_selection: bool,
    paste_from_clipboard: bool,
}

fn collect_terminal_input(
    events: &[egui::Event],
    has_selection: bool,
    ctrl_down: bool,
) -> TerminalInput {
    let mut input = TerminalInput::default();
    let has_paste_event = events
        .iter()
        .any(|event| matches!(event, egui::Event::Paste(_)));
    for event in events {
        match event {
            egui::Event::Copy => {
                if has_selection {
                    input.copy_selection = true;
                } else if !cfg!(target_os = "macos") || ctrl_down {
                    input.bytes.push(0x03);
                }
            }
            egui::Event::Paste(text) => input.bytes.extend_from_slice(&paste_bytes(text)),
            egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                input.bytes.extend_from_slice(text.as_bytes());
            }
            egui::Event::Text(text) => input.bytes.extend_from_slice(text.as_bytes()),
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                if (modifiers.ctrl || modifiers.command) && *key == egui::Key::C {
                    if has_selection {
                        input.copy_selection = true;
                    } else if modifiers.ctrl && !modifiers.command {
                        input.bytes.push(0x03);
                    }
                    continue;
                }
                if (modifiers.ctrl || modifiers.command) && *key == egui::Key::V {
                    if !has_paste_event {
                        input.paste_from_clipboard = true;
                    }
                    continue;
                }
                if modifiers.ctrl && !modifiers.command {
                    if let Some(sequence) = ctrl_key_sequence(*key) {
                        input.bytes.extend_from_slice(sequence);
                        continue;
                    }
                    if let Some(byte) = ctrl_key_byte(*key) {
                        input.bytes.push(byte);
                        continue;
                    }
                }
                input.bytes.extend_from_slice(key_sequence(*key));
            }
            _ => {}
        }
    }
    input
}

struct TrackedCommand {
    text: String,
    uncertain: bool,
}

fn track_terminal_input(events: &[egui::Event], line: &mut String) -> Vec<TrackedCommand> {
    let mut submitted = Vec::new();
    let mut uncertain = false;
    let has_paste_event = events
        .iter()
        .any(|event| matches!(event, egui::Event::Paste(_)));
    for event in events {
        match event {
            egui::Event::Text(text) if !has_paste_event => {
                append_command_text(line, text, &mut submitted);
            }
            egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                append_command_text(line, text.as_str(), &mut submitted);
            }
            egui::Event::Paste(text) => append_command_text(line, text, &mut submitted),
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => match key {
                egui::Key::Backspace => {
                    line.pop();
                }
                egui::Key::Enter => {
                    submit_command_line(line, &mut submitted, uncertain);
                    uncertain = false;
                }
                egui::Key::Escape | egui::Key::C if modifiers.ctrl || modifiers.command => {
                    line.clear();
                    uncertain = false;
                }
                egui::Key::Tab
                | egui::Key::ArrowUp
                | egui::Key::ArrowDown
                | egui::Key::ArrowLeft
                | egui::Key::ArrowRight
                | egui::Key::Home
                | egui::Key::End
                | egui::Key::Delete
                | egui::Key::PageUp
                | egui::Key::PageDown => uncertain = true,
                _ => {}
            },
            _ => {}
        }
    }
    submitted
}

fn append_command_text(line: &mut String, text: &str, submitted: &mut Vec<TrackedCommand>) {
    for character in text.chars() {
        if character == '\r' || character == '\n' {
            submit_command_line(line, submitted, false);
        } else if !character.is_control() {
            line.push(character);
        }
    }
}

fn submit_command_line(line: &mut String, submitted: &mut Vec<TrackedCommand>, uncertain: bool) {
    let command = line.trim();
    if !command.is_empty() {
        submitted.push(TrackedCommand {
            text: command.to_owned(),
            uncertain,
        });
    }
    line.clear();
}

fn command_from_screen(screen: &vt100::Screen, typed: &str) -> Option<String> {
    let (row, col) = screen.cursor_position();
    let mut line = String::new();
    for column in 0..=col {
        if let Some(cell) = screen.cell(row, column) {
            if !cell.is_wide_continuation() {
                line.push_str(cell.contents());
            }
        }
    }
    let line = line.trim_end();
    let typed = typed.trim();
    if !typed.is_empty() {
        if let Some(index) = line.rfind(typed) {
            let command = line[index..].trim();
            if !command.is_empty() {
                return Some(command.to_owned());
            }
        }
    }
    let mut best = None;
    for marker in ['$', '#', '%', '>', '❯', 'λ', '→'] {
        if let Some(index) = line.rfind(marker) {
            let after = &line[index + marker.len_utf8()..];
            if after.is_empty() || after.chars().next().is_some_and(char::is_whitespace) {
                best = Some(best.map_or(index, |current: usize| current.max(index)));
            }
        }
    }
    best.and_then(|index| {
        let marker = line[index..].chars().next()?;
        let command = line[index + marker.len_utf8()..].trim();
        (!command.is_empty()).then(|| command.to_owned())
    })
}

fn paste_bytes(text: &str) -> Vec<u8> {
    text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
}

fn clipboard_text() -> Option<String> {
    let mut clipboard = arboard::Clipboard::new().ok()?;
    clipboard.get_text().ok()
}

fn selection_text(screen: &vt100::Screen, selection: TerminalSelection) -> String {
    let (rows, cols) = screen.size();
    let ((start_row, start_col), (end_row, end_col)) = selection.ordered();
    let start_row = start_row.min(rows.saturating_sub(1));
    let end_row = end_row.min(rows.saturating_sub(1));
    let start_col = start_col.min(cols.saturating_sub(1));
    let end_col = end_col.min(cols.saturating_sub(1));
    let mut output = String::new();
    for row in start_row..=end_row {
        let from_col = if row == start_row { start_col } else { 0 };
        let to_col = if row == end_row { end_col } else { cols - 1 };
        let mut line = String::new();
        let mut col = from_col;
        while col <= to_col {
            let Some(cell) = screen.cell(row, col) else {
                col = col.saturating_add(1);
                continue;
            };
            if !cell.is_wide_continuation() {
                if cell.has_contents() {
                    line.push_str(cell.contents());
                } else {
                    line.push(' ');
                }
            }
            col = col.saturating_add(1);
        }
        output.push_str(line.trim_end());
        if row < end_row {
            output.push('\n');
        }
    }
    output
}

fn key_sequence(key: egui::Key) -> &'static [u8] {
    match key {
        egui::Key::Enter => b"\r",
        egui::Key::Backspace => b"\x7f",
        egui::Key::Tab => b"\t",
        egui::Key::Escape => b"\x1b",
        egui::Key::ArrowUp => b"\x1b[A",
        egui::Key::ArrowDown => b"\x1b[B",
        egui::Key::ArrowRight => b"\x1b[C",
        egui::Key::ArrowLeft => b"\x1b[D",
        egui::Key::Home => b"\x1b[H",
        egui::Key::End => b"\x1b[F",
        egui::Key::Delete => b"\x1b[3~",
        egui::Key::PageUp => b"\x1b[5~",
        egui::Key::PageDown => b"\x1b[6~",
        _ => b"",
    }
}

fn ctrl_key_byte(key: egui::Key) -> Option<u8> {
    let letter = match key {
        egui::Key::A => b'a',
        egui::Key::B => b'b',
        egui::Key::C => b'c',
        egui::Key::D => b'd',
        egui::Key::E => b'e',
        egui::Key::F => b'f',
        egui::Key::G => b'g',
        egui::Key::H => b'h',
        egui::Key::I => b'i',
        egui::Key::J => b'j',
        egui::Key::K => b'k',
        egui::Key::L => b'l',
        egui::Key::M => b'm',
        egui::Key::N => b'n',
        egui::Key::O => b'o',
        egui::Key::P => b'p',
        egui::Key::Q => b'q',
        egui::Key::R => b'r',
        egui::Key::S => b's',
        egui::Key::T => b't',
        egui::Key::U => b'u',
        egui::Key::V => b'v',
        egui::Key::W => b'w',
        egui::Key::X => b'x',
        egui::Key::Y => b'y',
        egui::Key::Z => b'z',
        _ => return None,
    };
    Some(letter - b'a' + 1)
}

fn ctrl_key_sequence(key: egui::Key) -> Option<&'static [u8]> {
    match key {
        egui::Key::ArrowLeft => Some(b"\x1b[1;5D"),
        egui::Key::ArrowRight => Some(b"\x1b[1;5C"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn selection_text_copies_multiple_rows() {
        let mut parser = vt100::Parser::new(4, 20, 0);
        parser.process(b"hello\r\nworld");
        let selection = TerminalSelection {
            anchor_row: 0,
            anchor_col: 0,
            cursor_row: 1,
            cursor_col: 4,
        };
        assert_eq!(selection_text(parser.screen(), selection), "hello\nworld");
    }

    #[test]
    fn copy_event_copies_the_current_selection() {
        let input = collect_terminal_input(&[egui::Event::Copy], true, true);

        assert!(input.copy_selection);
        assert!(input.bytes.is_empty());
    }

    #[test]
    fn copy_event_without_selection_sends_ctrl_c() {
        let input = collect_terminal_input(&[egui::Event::Copy], false, true);

        assert!(!input.copy_selection);
        assert_eq!(input.bytes, vec![0x03]);
    }

    #[test]
    fn paste_normalizes_windows_and_unix_line_endings() {
        let input = collect_terminal_input(
            &[egui::Event::Paste("one\r\ntwo\nthree".to_owned())],
            false,
            false,
        );

        assert_eq!(input.bytes, b"one\rtwo\rthree");
    }

    #[test]
    fn ctrl_v_requests_the_clipboard_when_no_paste_event_was_emitted() {
        let modifiers = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let input = collect_terminal_input(&[key_event(egui::Key::V, modifiers)], false, true);

        assert!(input.paste_from_clipboard);
        assert!(input.bytes.is_empty());
    }

    #[test]
    fn ctrl_arrow_keys_move_by_word() {
        let modifiers = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let input = collect_terminal_input(
            &[
                key_event(egui::Key::ArrowLeft, modifiers),
                key_event(egui::Key::ArrowRight, modifiers),
            ],
            false,
            true,
        );

        assert_eq!(input.bytes, b"\x1b[1;5D\x1b[1;5C");

        let input = collect_terminal_input(
            &[
                key_event(egui::Key::ArrowLeft, egui::Modifiers::default()),
                key_event(egui::Key::ArrowRight, egui::Modifiers::default()),
            ],
            false,
            false,
        );

        assert_eq!(input.bytes, b"\x1b[D\x1b[C");
    }

    #[test]
    fn tracks_submitted_terminal_commands() {
        let mut line = String::new();
        let submitted = track_terminal_input(
            &[
                egui::Event::Text("df -h".to_owned()),
                key_event(egui::Key::Enter, egui::Modifiers::default()),
            ],
            &mut line,
        );
        assert_eq!(submitted[0].text, "df -h");
        assert!(!submitted[0].uncertain);
        assert!(line.is_empty());
    }

    #[test]
    fn tracks_history_lines_from_multiline_paste() {
        let mut line = String::new();
        let submitted = track_terminal_input(
            &[egui::Event::Paste("df -h\nfree -h\n".to_owned())],
            &mut line,
        );
        assert_eq!(
            submitted
                .iter()
                .map(|command| command.text.as_str())
                .collect::<Vec<_>>(),
            vec!["df -h", "free -h"]
        );
    }

    #[test]
    fn completion_and_navigation_discard_uncertain_lines() {
        let mut line = String::new();
        let submitted = track_terminal_input(
            &[
                egui::Event::Text("cd /srv".to_owned()),
                key_event(egui::Key::Tab, egui::Modifiers::default()),
                key_event(egui::Key::Enter, egui::Modifiers::default()),
            ],
            &mut line,
        );
        assert_eq!(submitted.len(), 1);
        assert!(submitted[0].uncertain);
        assert_eq!(submitted[0].text, "cd /srv");
    }

    #[test]
    fn extracts_final_command_from_terminal_screen() {
        let mut parser = vt100::Parser::new(4, 40, 0);
        parser.process(b"root@host:/# cd /srv");
        assert_eq!(
            command_from_screen(parser.screen(), "cd /s"),
            Some("cd /srv".to_owned())
        );
        assert_eq!(
            command_from_screen(parser.screen(), ""),
            Some("cd /srv".to_owned())
        );
    }

    #[test]
    fn ansi_256_colors_use_the_extended_palette() {
        let palette = TerminalPalette::for_theme(crate::domain::TerminalColorTheme::RShellDark);
        assert_eq!(
            terminal_color(vt100::Color::Idx(1), palette, false),
            palette.color(1)
        );
        assert_eq!(
            terminal_color(vt100::Color::Idx(196), palette, false),
            Color32::from_rgb(255, 0, 0)
        );
        assert_eq!(
            terminal_color(vt100::Color::Idx(232), palette, false),
            Color32::from_rgb(8, 8, 8)
        );
        assert_eq!(
            terminal_color(vt100::Color::Idx(255), palette, false),
            Color32::from_rgb(238, 238, 238)
        );
    }

    #[test]
    fn ime_commit_text_is_sent_to_the_session() {
        let input = collect_terminal_input(
            &[egui::Event::Ime(egui::ImeEvent::Commit("你好".to_owned()))],
            false,
            false,
        );

        assert_eq!(input.bytes, "你好".as_bytes());
    }

    #[test]
    fn ime_preedit_is_not_sent_before_commit() {
        let input = collect_terminal_input(
            &[egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "nihao".to_owned(),
                active_range_chars: None,
            })],
            false,
            false,
        );

        assert!(input.bytes.is_empty());
    }

    #[test]
    fn tracks_commands_committed_through_ime() {
        let mut line = String::new();
        let submitted = track_terminal_input(
            &[
                egui::Event::Ime(egui::ImeEvent::Commit("你好".to_owned())),
                key_event(egui::Key::Enter, egui::Modifiers::default()),
            ],
            &mut line,
        );

        assert_eq!(submitted[0].text, "你好");
        assert!(line.is_empty());
    }

    #[test]
    fn double_click_selects_the_word_under_the_cursor() {
        let mut parser = vt100::Parser::new(4, 40, 0);
        parser.process(b"echo /var/log/nginx/access.log");
        let selection = word_selection(parser.screen(), 0, 10).unwrap();

        assert_eq!(
            selection_text(parser.screen(), selection),
            "/var/log/nginx/access.log"
        );
    }

    #[test]
    fn double_click_on_whitespace_selects_nothing() {
        let mut parser = vt100::Parser::new(4, 40, 0);
        parser.process(b"echo  value");

        assert!(word_selection(parser.screen(), 0, 5).is_none());
    }

    #[test]
    fn triple_click_selects_the_whole_line() {
        let mut parser = vt100::Parser::new(4, 40, 0);
        parser.process(b"top -b -n 1");
        let selection = line_selection(parser.screen(), 0).unwrap();

        assert_eq!(selection_text(parser.screen(), selection), "top -b -n 1");
    }

    #[test]
    fn keyword_spans_map_matches_to_cell_columns() {
        let columns = vec![(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)];
        let rules = vec![HighlightRule {
            keyword: "error".to_owned(),
            color: [255, 0, 0],
        }];

        assert_eq!(
            keyword_spans("ERROR", &columns, &rules),
            vec![(0, 4, [255, 0, 0])]
        );
    }

    #[test]
    fn keyword_spans_ignore_empty_rules() {
        let columns = vec![(0, 0)];
        let rules = vec![HighlightRule {
            keyword: "  ".to_owned(),
            color: [1, 2, 3],
        }];

        assert!(keyword_spans("x", &columns, &rules).is_empty());
    }

    #[test]
    fn ansi_sgr_colors_reach_screen_cells() {
        let mut parser = vt100::Parser::new(4, 20, 0);
        parser.process(b"\x1b[01;34mblue\x1b[0m plain");
        let screen = parser.screen();
        let blue = screen.cell(0, 0).unwrap();
        assert_eq!(blue.fgcolor(), vt100::Color::Idx(4));
        assert!(blue.bold());
        assert_eq!(screen.cell(0, 5).unwrap().fgcolor(), vt100::Color::Default);
    }
}
