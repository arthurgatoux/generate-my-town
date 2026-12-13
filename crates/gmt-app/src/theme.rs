//! Thème sombre, contrasté ; taille du texte réglable.

use crate::session::Session;
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use egui::{Color32, CornerRadius, Stroke};

pub const ACCENT: Color32 = Color32::from_rgb(255, 176, 92);
pub const TEXT: Color32 = Color32::from_rgb(236, 238, 242);
pub const MUTED: Color32 = Color32::from_rgb(166, 174, 188);
pub const PANEL: Color32 = Color32::from_rgb(22, 25, 31);

pub fn apply(mut contexts: EguiContexts, session: Res<Session>, mut done: Local<bool>) -> Result {
    let ctx = contexts.ctx_mut()?;
    if ctx.zoom_factor() != session.text_scale {
        ctx.set_zoom_factor(session.text_scale);
    }
    if *done {
        return Ok(());
    }
    *done = true;

    let mut v = egui::Visuals::dark();
    v.override_text_color = Some(TEXT);
    v.weak_text_color = Some(MUTED);
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.extreme_bg_color = Color32::from_rgb(13, 15, 19);
    v.window_corner_radius = CornerRadius::same(12);
    v.window_stroke = Stroke::new(1.0, Color32::from_rgb(52, 58, 70));
    v.selection.bg_fill = Color32::from_rgb(120, 78, 36);
    v.selection.stroke = Stroke::new(1.5, ACCENT);
    v.hyperlink_color = ACCENT;
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(8);
    }
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(40, 45, 56);
    v.widgets.inactive.bg_fill = Color32::from_rgb(40, 45, 56);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(54, 61, 76);
    // Focus clavier bien visible.
    v.widgets.hovered.bg_stroke = Stroke::new(1.5, ACCENT);
    v.widgets.active.bg_stroke = Stroke::new(2.0, ACCENT);
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.all_styles_mut(|s| {
        use egui::{FontFamily::Proportional, FontId, TextStyle};
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.window_margin = egui::Margin::same(16);
        s.animation_time = 0.15;
        s.text_styles
            .insert(TextStyle::Heading, FontId::new(22.0, Proportional));
        s.text_styles
            .insert(TextStyle::Body, FontId::new(14.5, Proportional));
        s.text_styles
            .insert(TextStyle::Button, FontId::new(14.5, Proportional));
        s.text_styles
            .insert(TextStyle::Small, FontId::new(12.0, Proportional));
    });
    Ok(())
}
