//! HUD du mode visite : minimap, plan et repères, étiquettes, invite « E », heure.

use crate::player::{MainCamera, Player, Travel, Vehicle, nearest_road};
use crate::session::{Screen, Session};
use crate::theme::{ACCENT, MUTED, PANEL, TEXT};
use crate::world::SceneData;
use avian3d::prelude::*;
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use egui::{Align2, Color32, FontId, Pos2, Stroke, vec2};
use gmt_core::mesh::point_in_polygon;

#[allow(clippy::too_many_arguments)]
pub fn ui(
    mut contexts: EguiContexts,
    mut session: ResMut<Session>,
    mut player: ResMut<Player>,
    mut scene: ResMut<SceneData>,
    spatial: SpatialQuery,
    camera: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
) -> Result {
    if session.screen != Screen::Visit {
        player.map_open = false;
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    let screen = ctx.content_rect();
    let layer = ctx.layer_painter(egui::LayerId::background());

    // Étiquettes des lieux proches (projetées depuis la 3D).
    if let (Ok((cam, cam_t)), None) = (camera.single(), player.inside()) {
        // world_to_viewport renvoie des pixels logiques ; egui applique son zoom.
        let zoom = session.text_scale;
        // Texte centré au-dessus d'un point 3D, s'il est devant la caméra.
        let tag = |anchor: Vec3, text: String, color: Color32| {
            let Ok(v) = cam.world_to_viewport(cam_t, anchor) else {
                return;
            };
            let galley = layer.layout_no_wrap(text, FontId::proportional(13.0), color);
            let at = Pos2::new(v.x / zoom, v.y / zoom) - galley.size() / 2.0;
            let rect = egui::Rect::from_min_size(at, galley.size()).expand(5.0);
            layer.rect_filled(rect, 6.0, PANEL.gamma_multiply(0.82));
            layer.galley(at, galley, color);
        };
        for p in scene.pois.iter().filter(|p| p.building_id.is_some()) {
            let door = Vec3::from(p.door.pos);
            let d = door.distance(player.pos);
            let max = if p.importance == 3 { 90.0 } else { 35.0 };
            if d > max {
                continue;
            }
            let anchor = door + Vec3::new(p.door.normal[0] * 0.3, 3.3, p.door.normal[1] * 0.3);
            tag(
                anchor,
                p.sign.clone().unwrap_or_else(|| p.name.clone()),
                TEXT,
            );
        }
        for m in &scene.markers {
            // Posé sur le sol ou le toit à cet endroit.
            let top = Vec3::new(m.x, 400.0, m.z);
            let ground = spatial
                .cast_ray(
                    top,
                    Dir3::NEG_Y,
                    500.0,
                    true,
                    &SpatialQueryFilter::default(),
                )
                .map_or(player.pos.y, |h| top.y - h.distance);
            let d = (m.x - player.pos.x).hypot(m.z - player.pos.z);
            tag(
                Vec3::new(m.x, ground + 4.0, m.z),
                format!("{} · {d:.0} m", m.name),
                ACCENT,
            );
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
                    if ui.button("Plan et repères (M)").clicked() {
                        player.map_open = !player.map_open;
                    }
                });
                ui.add_enabled_ui(player.inside().is_none(), |ui| {
                    ui.horizontal(|ui| {
                        let mut vehicle = player.vehicle;
                        ui.selectable_value(&mut vehicle, Vehicle::Foot, "À pied");
                        ui.selectable_value(&mut vehicle, Vehicle::Car, "Voiture");
                        ui.selectable_value(&mut vehicle, Vehicle::Heli, "Hélico");
                        player.vehicle = vehicle;
                    });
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
                ui.weak("ZQSD/WASD · Maj : vite · C : vue · V : véhicule");
                ui.weak(match player.vehicle {
                    Vehicle::Foot => "Espace : sauter · E : porte",
                    Vehicle::Car => "Gauche/droite : tourner",
                    Vehicle::Heli => "Espace : monter · X : descendre",
                });
                ui.weak("© OpenStreetMap (ODbL) · IGN · Copernicus");
            });
        });

    minimap(&ctx, &player, &scene);

    if !ctx.egui_wants_keyboard_input() {
        if ctx.input(|i| i.key_pressed(egui::Key::M)) {
            player.map_open = !player.map_open;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            player.map_open = false;
        }
    }
    if player.map_open {
        full_map(&ctx, &mut session, &mut player, &mut scene);
    }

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
    egui::Area::new("minimap".into())
        .anchor(Align2::RIGHT_TOP, [-16.0, 16.0])
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(SIZE, SIZE), egui::Sense::hover());
            let paint = ui.painter().with_clip_rect(rect);
            let center = [player.pos.x, player.pos.z];
            draw_map(&paint, rect, center, 0.9, 140.0, player, scene);
        });
}

/// Plan vu de dessus, nord en haut. `center` et `radius` en mètres, `scale` en points par mètre.
fn draw_map(
    paint: &egui::Painter,
    rect: egui::Rect,
    center: [f32; 2],
    scale: f32,
    radius: f32,
    player: &Player,
    scene: &SceneData,
) {
    paint.rect_filled(rect, 12.0, PANEL.gamma_multiply(0.92));
    let at = |p: [f32; 2]| rect.center() + vec2(p[0] - center[0], p[1] - center[1]) * scale;
    let near =
        |p: &[f32; 2]| (p[0] - center[0]).abs() < radius && (p[1] - center[1]).abs() < radius;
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
    for m in &scene.markers {
        let c = at([m.x, m.z]);
        paint.circle(c, 5.0, TEXT, Stroke::new(2.0, ACCENT));
        paint.text(
            c - vec2(0.0, 7.0),
            Align2::CENTER_BOTTOM,
            &m.name,
            FontId::proportional(12.0),
            TEXT,
        );
    }
    // Flèche du joueur, orientée selon la caméra.
    let dir = vec2(-player.yaw.sin(), -player.yaw.cos());
    let side = vec2(-dir.y, dir.x);
    let c = at([player.pos.x, player.pos.z]);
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
}

/// Toute la zone : un clic pose un repère, la liste permet d'y aller ou de le retirer.
fn full_map(
    ctx: &egui::Context,
    session: &mut Session,
    player: &mut Player,
    scene: &mut SceneData,
) {
    let Some(project) = session.project.clone() else {
        return;
    };
    let room = ctx.content_rect().size() - vec2(320.0, 140.0);
    let [hx, hz] = scene.half.map(|h| h.max(1.0));
    let scale = (room.x / (2.0 * hx)).min(room.y / (2.0 * hz)).max(0.01);
    let mut open = true;
    let mut change = None;
    egui::Window::new("Plan et repères")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                let size = vec2(2.0 * hx, 2.0 * hz) * scale;
                let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                let response = response.on_hover_cursor(egui::CursorIcon::Crosshair);
                let paint = ui.painter().with_clip_rect(rect);
                draw_map(
                    &paint,
                    rect,
                    [0.0, 0.0],
                    scale,
                    f32::INFINITY,
                    player,
                    scene,
                );
                if response.clicked()
                    && let Some(at) = response.interact_pointer_pos()
                {
                    let p = (at - rect.center()) / scale;
                    change = Some(project.add_marker(p.x, p.y));
                }
                ui.vertical(|ui| {
                    ui.set_width(240.0);
                    ui.weak("Cliquez sur le plan pour poser un repère.");
                    if ui.button("Repère à ma position").clicked() {
                        // À l'intérieur d'un bâtiment, x/z restent ceux de sa porte.
                        change = Some(project.add_marker(player.pos.x, player.pos.z));
                    }
                    egui::ScrollArea::vertical()
                        .max_height(size.y - 70.0)
                        .show(ui, |ui| {
                            for m in &scene.markers {
                                ui.horizontal(|ui| {
                                    ui.label(&m.name);
                                    if ui.button("Aller").clicked() {
                                        // Arrivée par les airs : à pied ou en voiture, on est posé
                                        // au sol, dans la rue si le repère est sur un bâtiment.
                                        let mut to = [m.x, m.z];
                                        let mut y = 200.0;
                                        if player.vehicle != Vehicle::Heli {
                                            y = 400.0;
                                            if scene
                                                .buildings
                                                .iter()
                                                .any(|b| b.len() > 2 && point_in_polygon(to, b))
                                            {
                                                to = nearest_road(&scene.roads, to);
                                            }
                                        }
                                        player.travel(Travel::To(Vec3::new(to[0], y, to[1])));
                                        player.map_open = false;
                                    }
                                    if ui.small_button("Supprimer").clicked() {
                                        change = Some(project.remove_marker(&m.name));
                                    }
                                });
                            }
                        });
                });
            });
        });
    if !open {
        player.map_open = false;
    }
    match change {
        Some(Ok(markers)) => scene.markers = markers,
        Some(Err(e)) => session.notify(format!("Repère non enregistré : {e:#}")),
        None => {}
    }
}
