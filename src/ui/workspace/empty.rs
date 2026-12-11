use super::*;
pub(super) fn empty_pane(app: &mut ShellCoreApp, ui: &mut Ui, pane: &mut Pane, palette: Palette) {
    let has_hosts = app.has_hosts();
    let recents = if has_hosts {
        app.recent_host_previews(5)
    } else {
        Vec::new()
    };
    let recents_height = if recents.is_empty() {
        0.0
    } else {
        22.0 + recents.len() as f32 * 42.0
    };
    let content_height = if has_hosts {
        260.0 + recents_height
    } else {
        308.0
    };
    let top = ((ui.available_height() - content_height) * 0.45).max(16.0);
    let mut open_host = None;
    let watermark_text = Color32::from_rgba_unmultiplied(
        palette.muted.r(),
        palette.muted.g(),
        palette.muted.b(),
        62,
    );
    ui.add_space(top);
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        crate::icons::app_logo_muted(ui, 192.0);
        ui.add_space(12.0);
        ui.label(
            RichText::new("RShell")
                .size(44.0)
                .strong()
                .color(watermark_text),
        );
        if !has_hosts {
            ui.add_space(16.0);
            if ui
                .add_sized(
                    [128.0, 30.0],
                    egui::Button::new(
                        RichText::new(format!("+ {}", app.t("new_host")))
                            .size(13.0)
                            .strong()
                            .color(palette.on_accent),
                    )
                    .fill(palette.accent)
                    .stroke(Stroke::NONE),
                )
                .clicked()
            {
                app.open_new_session();
            }
        } else if recents.is_empty() {
            ui.add_space(14.0);
            ui.label(
                RichText::new(app.t("open_host_hint"))
                    .size(13.0)
                    .color(palette.muted),
            );
        } else {
            ui.add_space(10.0);
            ui.label(
                RichText::new(app.t("recent_sessions"))
                    .size(12.0)
                    .monospace()
                    .color(palette.muted),
            );
            ui.add_space(4.0);
            for host in &recents {
                let row_width = ui.available_width().clamp(220.0, 380.0);
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(row_width, 38.0), Sense::click());
                if response.hovered() {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(4), palette.hover);
                }
                let icon_rect = egui::Rect::from_center_size(
                    egui::pos2(rect.left() + 16.0, rect.center().y),
                    Vec2::splat(16.0),
                );
                crate::icons::paint(
                    ui,
                    crate::ui::components::host_icon(host),
                    icon_rect,
                    host.color
                        .map(|rgb| Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
                        .unwrap_or(palette.text_soft),
                );
                let text_left = rect.left() + 30.0;
                let text_right = rect.right() - 8.0;
                ui.painter()
                    .with_clip_rect(Rect::from_min_max(
                        egui::pos2(text_left, rect.top() + 2.0),
                        egui::pos2(text_right, rect.top() + 21.0),
                    ))
                    .text(
                        egui::pos2(text_left, rect.top() + 11.0),
                        egui::Align2::LEFT_CENTER,
                        &host.name,
                        FontId::proportional(13.0),
                        palette.text,
                    );
                ui.painter()
                    .with_clip_rect(Rect::from_min_max(
                        egui::pos2(text_left, rect.top() + 19.0),
                        egui::pos2(text_right, rect.bottom() - 2.0),
                    ))
                    .text(
                        egui::pos2(text_left, rect.bottom() - 9.0),
                        egui::Align2::LEFT_CENTER,
                        host.address(),
                        FontId::monospace(11.0),
                        palette.muted,
                    );
                if response.clicked() {
                    open_host = Some(host.id);
                }
            }
        }
        pane.active = 0;
    });
    if let Some(host_id) = open_host {
        app.pending_open_recent = Some(host_id);
    }
}

pub(super) fn drop_zone(rect: Rect, pointer: egui::Pos2) -> DropZone {
    let rel_x = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    let rel_y = ((pointer.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
    if rel_x < 0.25 {
        DropZone::Left
    } else if rel_x > 0.75 {
        DropZone::Right
    } else if rel_y < 0.25 {
        DropZone::Top
    } else if rel_y > 0.75 {
        DropZone::Bottom
    } else {
        DropZone::Center
    }
}

pub(super) fn paint_drop_preview(
    ui: &mut Ui,
    pane_rect: Rect,
    zone: DropZone,
    title: &str,
    palette: Palette,
    language: crate::i18n::Language,
) {
    let preview = match zone {
        DropZone::Center => pane_rect.shrink(5.0),
        DropZone::Left => Rect::from_min_max(
            pane_rect.min,
            egui::pos2(pane_rect.center().x, pane_rect.max.y),
        ),
        DropZone::Right => Rect::from_min_max(
            egui::pos2(pane_rect.center().x, pane_rect.min.y),
            pane_rect.max,
        ),
        DropZone::Top => Rect::from_min_max(
            pane_rect.min,
            egui::pos2(pane_rect.max.x, pane_rect.center().y),
        ),
        DropZone::Bottom => Rect::from_min_max(
            egui::pos2(pane_rect.min.x, pane_rect.center().y),
            pane_rect.max,
        ),
    };
    ui.painter().rect_filled(
        preview,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(
            palette.accent.r(),
            palette.accent.g(),
            palette.accent.b(),
            38,
        ),
    );
    ui.painter().rect_stroke(
        preview,
        CornerRadius::same(3),
        Stroke::new(1.5, palette.accent),
        egui::StrokeKind::Inside,
    );
    let hint = match zone {
        DropZone::Center => format!("{}: {title}", crate::i18n::tr(language, "move_here")),
        DropZone::Left => format!("{}: {title}", crate::i18n::tr(language, "split_left")),
        DropZone::Right => format!("{}: {title}", crate::i18n::tr(language, "split_right")),
        DropZone::Top => format!("{}: {title}", crate::i18n::tr(language, "split_top")),
        DropZone::Bottom => format!("{}: {title}", crate::i18n::tr(language, "split_bottom")),
    };
    ui.painter().text(
        preview.center(),
        egui::Align2::CENTER_CENTER,
        hint,
        FontId::proportional(13.0),
        palette.accent,
    );
}
