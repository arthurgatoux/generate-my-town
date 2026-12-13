//! HUD du mode visite : minimap, étiquettes, invite « E », heure.

use crate::player::{MainCamera, Player};
use crate::session::{Screen, Session};
use crate::theme::{ACCENT, MUTED, PANEL, TEXT};
use crate::world::SceneData;
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use egui::{Align2, Color32, FontId, Pos2, Stroke, vec2};

#[allow(clippy::too_many_arguments)]
pub fn ui(
    mut contexts: EguiContexts,
    mut session: ResMut<Session>,
    player: Res<Player>,
    scene: Res<SceneData>,
    camera: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
) -> Result {
    if session.screen != Screen::Visit {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    let screen = ctx.content_rect();
    let layer = ctx.layer_painter(egui::LayerId::background());

    // Étiquettes des lieux proches (projetées depuis la 3D).
    if let (Ok((cam, cam_t)), None) = (camera.single(), player.inside()) {
        // world_to_viewport renvoie des pixels logiques ; egui applique son zoom.
        let zoom = session.text_scale;
        for p in scene.pois.iter().filter(|p| p.building_id.is_some()) {
            let door = Vec3::from(p.door.pos);
            let d = door.distance(player.pos);
            let max = if p.importance == 3 { 90.0 } else { 35.0 };
            if d > max {
                continue;
            }
            let anchor = door + Vec3::new(p.door.normal[0] * 0.3, 3.3, p.door.normal[1] * 0.3);
            let Ok(v) = cam.world_to_viewport(cam_t, anchor) else {
                continue;
            };
            let text = p.sign.clone().unwrap_or_else(|| p.name.clone());
            let galley = layer.layout_no_wrap(text, FontId::proportional(13.0), TEXT);
            let at = Pos2::new(v.x / zoom, v.y / zoom) - galley.size() / 2.0;
            let rect = egui::Rect::from_min_size(at, galley.size()).expand(5.0);
            layer.rect_filled(rect, 6.0, PANEL.gamma_multiply(0.82));
            layer.galley(at, galley, TEXT);
        }
    }

    // Un clic souris ne doit pas garder le focus clavier (sinon ZQSD est ignoré). Tab reste actif.
    if ctx.input(|i| i.pointer.any_released()) {
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
    }

    egui::Area::new("hud_top".into())
        .anchor(Align2::LEFT_TOP, [16.0, 16.0])
        .show(&ctx, |ui| {
            egui::Frame::window(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Retour à la carte").clicked() {
                        session.screen = Screen::Map;
                    }
                    if ui.button("Claude MCP").clicked() {
                        session.show_mcp = true;
                    }
                });
                let mut hours = session.time;
                let h = hours.floor();
                let label = format!("{:02}:{:02}", h as u32, ((hours - h) * 60.0) as u32);
                ui.horizontal(|ui| {
                    ui.label(label);
                    if ui
                        .add(
                            egui::Slider::new(&mut hours, 0.0..=23.99)
                                .show_value(false)
                                .text("heure"),
                        )
                        .changed()
                    {
                        session.time = hours;
                    }
                });
                ui.checkbox(&mut session.time_flows, "Cycle jour/nuit");
                ui.weak("ZQSD/WASD · Maj : courir · Espace · C : vue · E : porte");
                ui.weak("© OpenStreetMap (ODbL) · IGN · Copernicus");
            });
        });

    minimap(&ctx, &player, &scene);

    let prompt = if player.at_exit {
        Some("E — Sortir".to_owned())
    } else {
        player
            .near
            .as_ref()
            .map(|p| format!("E — Entrer : {}", p.name))
    };
    if let Some(prompt) = prompt {
        egui::Area::new("prompt".into())
            .anchor(Align2::CENTER_BOTTOM, [0.0, -80.0])
            .interactable(false)
            .show(&ctx, |ui| {
                egui::Frame::window(ui.style()).show(ui, |ui| {
                    ui.label(egui::RichText::new(prompt).size(18.0).color(ACCENT));
                });
            });
    }
    if player.fade > 0.0 {
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, "fade".into()))
            .rect_filled(
                screen,
                0.0,
                Color32::from_black_alpha((player.fade * 255.0) as u8),
            );
    }
    Ok(())
}

fn minimap(ctx: &egui::Context, player: &Player, scene: &SceneData) {
    const SIZE: f32 = 180.0;
    const SCALE: f32 = 0.9; // points par mètre
    egui::Area::new("minimap".into())
        .anchor(Align2::RIGHT_TOP, [-16.0, 16.0])
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(SIZE, SIZE), egui::Sense::hover());
            let paint = ui.painter().with_clip_rect(rect);
            paint.rect_filled(rect, 12.0, PANEL.gamma_multiply(0.92));
            let at = |p: [f32; 2]| {
                rect.center() + vec2(p[0] - player.pos.x, p[1] - player.pos.z) * SCALE
            };
            let near = |p: &[f32; 2]| {
                (p[0] - player.pos.x).abs() < 140.0 && (p[1] - player.pos.z).abs() < 140.0
            };
            for b in scene
                .buildings
                .iter()
                .filter(|b| b.first().is_some_and(near))
            {
                let pts: Vec<Pos2> = b.iter().map(|&p| at(p)).collect();
                paint.add(egui::Shape::closed_line(
                    pts,
                    Stroke::new(1.0, MUTED.gamma_multiply(0.55)),
                ));
            }
            for r in scene.roads.iter().filter(|r| r.iter().any(near)) {
                paint.add(egui::Shape::line(
                    r.iter().map(|&p| at(p)).collect(),
                    Stroke::new(2.0, MUTED),
                ));
            }
            for p in scene.pois.iter().filter(|p| p.importance == 3) {
                paint.circle_filled(at([p.door.pos[0], p.door.pos[2]]), 3.0, ACCENT);
            }
            // Flèche du joueur, orientée selon la caméra.
            let dir = vec2(-player.yaw.sin(), -player.yaw.cos());
            let side = vec2(-dir.y, dir.x);
            let c = rect.center();
            paint.add(egui::Shape::convex_polygon(
                vec![
                    c + dir * 9.0,
                    c - dir * 5.0 + side * 6.0,
                    c - dir * 5.0 - side * 6.0,
                ],
                ACCENT,
                Stroke::new(1.0, Color32::BLACK),
            ));
            paint.text(
                rect.center_top() + vec2(0.0, 4.0),
                Align2::CENTER_TOP,
                "N",
                FontId::proportional(12.0),
                TEXT,
            );
        });
}
