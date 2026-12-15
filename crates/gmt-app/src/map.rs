//! Écran d'accueil : recherche, carte du monde, sélection de zone, connexion MCP.

use crate::autopilot;
use crate::remote::RemoteStatus;
use crate::session::{Reload, Screen, Session};
use crate::theme::{ACCENT, MUTED, PANEL, TEXT};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use gmt_core::config;
use gmt_core::geo::BBox;
use gmt_core::project::Project;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};
use walkers::sources::OpenStreetMap;
use walkers::{HeaderValue, HttpOptions, HttpTiles, Map, MapMemory, lat_lon, lon_lat};

pub struct MapPlugin;

impl Plugin for MapPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MapUi>()
            .init_non_send::<TilesSlot>()
            .add_systems(
                EguiPrimaryContextPass,
                (map_screen, mcp_panel).chain().after(crate::theme::apply),
            );
    }
}

struct Place {
    name: String,
    lat: f64,
    lon: f64,
}

type Found = Result<Vec<Place>, String>;

#[derive(Resource)]
struct MapUi {
    memory: MapMemory,
    center: (f64, f64),
    query: String,
    results: Vec<Place>,
    search: Option<Mutex<Receiver<Found>>>,
    selecting: bool,
    anchor: Option<(f64, f64)>,
    selection: Option<BBox>,
    name: String,
    projects: Option<Vec<Project>>,
    /// Projet dont la suppression attend confirmation.
    deleting: Option<String>,
    claude_found: bool,
    blender: Option<std::path::PathBuf>,
}

impl Default for MapUi {
    fn default() -> Self {
        let mut memory = MapMemory::default();
        let _ = memory.set_zoom(5.5);
        MapUi {
            memory,
            center: (46.8, 2.5),
            query: String::new(),
            results: Vec::new(),
            search: None,
            selecting: false,
            anchor: None,
            selection: None,
            name: "ma-ville".into(),
            projects: None,
            deleting: None,
            claude_found: config::Config::load()
                .ok()
                .is_some_and(|c| autopilot::find(&c).is_some()),
            blender: None,
        }
    }
}

/// Une requête par validation (politique d'usage de Nominatim).
fn geocode(query: &str) -> anyhow::Result<Vec<Place>> {
    let mut res = gmt_core::http_agent()
        .get("https://nominatim.openstreetmap.org/search")
        .query("format", "jsonv2")
        .query("limit", "6")
        .query("q", query)
        .call()?;
    let v: serde_json::Value = serde_json::from_slice(&res.body_mut().read_to_vec()?)?;
    Ok(v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            Some(Place {
                name: r["display_name"].as_str()?.to_owned(),
                lat: r["lat"].as_str()?.parse().ok()?,
                lon: r["lon"].as_str()?.parse().ok()?,
            })
        })
        .collect())
}

#[allow(clippy::too_many_arguments)]
fn map_screen(
    mut contexts: EguiContexts,
    mut session: ResMut<Session>,
    mut state: ResMut<MapUi>,
    mut tiles: NonSendMut<TilesSlot>,
    mut reload: MessageWriter<Reload>,
) -> Result {
    if session.screen != Screen::Map {
        state.projects = None;
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    let tiles = tiles.0.get_or_insert_with(|| {
        let options = HttpOptions {
            cache: Some(config::home().join("tiles/osm")),
            user_agent: Some(HeaderValue::from_static(gmt_core::USER_AGENT)),
            ..default()
        };
        HttpTiles::with_options(OpenStreetMap, options, ctx.clone())
    });

    if let Some(result) = state
        .search
        .as_ref()
        .and_then(|r| r.lock().ok()?.try_recv().ok())
    {
        state.search = None;
        match result {
            Ok(places) if places.is_empty() => session.notify("Aucun lieu trouvé"),
            Ok(places) => state.results = places,
            Err(e) => session.notify(format!("Recherche impossible : {e}")),
        }
    }
    if state.projects.is_none() {
        state.blender = gmt_core::blender::find(&session.config);
    }
    let projects = state
        .projects
        .get_or_insert_with(|| Project::list(&config::home()))
        .clone();

    let mut root = egui::Ui::new(
        ctx.clone(),
        "root".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    egui::Panel::left("side")
        .exact_size(330.0)
        .resizable(false)
        .show(&mut root, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(8.0);
                ui.heading("Generate My Town");
                ui.weak("Choisissez un lieu, tracez une zone, visitez-la en 3D.");
                ui.separator();

                let field = ui.add(
                    egui::TextEdit::singleline(&mut state.query)
                        .hint_text("Rechercher un lieu (Entrée)")
                        .desired_width(f32::INFINITY),
                );
                if field.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && !state.query.trim().is_empty()
                {
                    let (tx, rx) = channel();
                    let q = state.query.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(geocode(&q).map_err(|e| e.to_string()));
                    });
                    state.search = Some(Mutex::new(rx));
                }
                if state.search.is_some() {
                    ui.spinner();
                }
                let mut goto = None;
                for place in &state.results {
                    if ui.add(egui::Button::new(&place.name).wrap()).clicked() {
                        goto = Some((place.lat, place.lon));
                    }
                }
                if let Some(c) = goto {
                    state.center = c;
                    state.memory.follow_my_position();
                    let _ = state.memory.set_zoom(16.0);
                    state.results.clear();
                }

                ui.separator();
                let label = if state.selecting {
                    "Glissez sur la carte… (Échap)"
                } else {
                    "Sélectionner une zone"
                };
                // Action principale de l'écran : pleine largeur, couleur d'accent.
                let main = ui.add_sized(
                    [ui.available_width(), 44.0],
                    egui::Button::new(egui::RichText::new(label).size(17.0).strong().color(PANEL))
                        .fill(ACCENT),
                );
                if main.has_focus() {
                    ui.painter().rect_stroke(
                        main.rect.expand(3.0),
                        10.0,
                        egui::Stroke::new(2.0, TEXT),
                        egui::StrokeKind::Outside,
                    );
                }
                if main.clicked() {
                    state.selecting = !state.selecting;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    state.selecting = false;
                }
                // Alternative clavier à la souris : zone autour du centre de la carte.
                if ui.button("Zone de 500 m au centre de la carte").clicked() {
                    let c = state
                        .memory
                        .detached()
                        .unwrap_or_else(|| lat_lon(state.center.0, state.center.1));
                    let (dlat, dlon) = (
                        250.0 / 110_540.0,
                        250.0 / (111_320.0 * c.y().to_radians().cos()),
                    );
                    state.selection = Some(BBox {
                        south: c.y() - dlat,
                        west: c.x() - dlon,
                        north: c.y() + dlat,
                        east: c.x() + dlon,
                    });
                }
                if state.claude_found {
                    let mut auto = session.auto_claude;
                    if ui
                        .checkbox(&mut auto, "Monuments modélisés par Claude après génération")
                        .on_hover_text("Lance Claude Code : consomme votre quota Claude.")
                        .changed()
                    {
                        session.set_auto_claude(auto);
                    }
                } else {
                    ui.weak("Claude Code non détecté : monuments non modélisés");
                }
                if let Some(b) = state.selection {
                    let max = session.config.max_area_km2;
                    let (w, h) = b.size_m();
                    ui.label(format!(
                        "{w:.0} m × {h:.0} m — {:.2} km² (max {max})",
                        b.area_km2()
                    ));
                    ui.horizontal(|ui| {
                        ui.label("Projet");
                        ui.add(egui::TextEdit::singleline(&mut state.name).desired_width(200.0));
                    });
                    let check = b.validate(max);
                    if let Err(e) = &check {
                        ui.colored_label(ACCENT, e.to_string());
                    }
                    let can = check.is_ok() && session.job.is_none();
                    if ui
                        .add_enabled(can, egui::Button::new("Générer la ville en 3D"))
                        .clicked()
                    {
                        let name = state.name.clone();
                        match session.create_project(&name, b, &mut reload) {
                            Ok(()) => {
                                session.generate_from_ui();
                                state.projects = None;
                            }
                            Err(e) => session.notify(e.to_string()),
                        }
                    }
                }

                if let Some(p) = &session.project {
                    ui.separator();
                    let name = p.meta.name.clone();
                    let ready = !gmt_core::pipeline::generated_layers(p).is_empty();
                    ui.label(format!("Projet ouvert : {name}"));
                    if let Ok(style) = p.style() {
                        ui.weak(format!("Architecture : {}", style.name));
                    }
                    if ui
                        .add_enabled(ready, egui::Button::new("▶ Visiter"))
                        .clicked()
                    {
                        session.screen = Screen::Visit;
                    }
                    if ui
                        .add_enabled(session.job.is_none(), egui::Button::new("Régénérer"))
                        .clicked()
                    {
                        session.generate_from_ui();
                    }
                }

                if !projects.is_empty() {
                    ui.separator();
                    ui.label("Mes projets");
                    for p in projects {
                        let name = p.meta.name.clone();
                        let (open, delete) = ui
                            .horizontal(|ui| {
                                let open = ui.button(&name).clicked();
                                let delete = ui
                                    .add_enabled(
                                        session.job.is_none(),
                                        egui::Button::new("Supprimer").small(),
                                    )
                                    .clicked();
                                (open, delete)
                            })
                            .inner;
                        if delete {
                            state.deleting = Some(name.clone());
                        }
                        if state.deleting.as_ref() == Some(&name) {
                            ui.colored_label(
                                ACCENT,
                                format!(
                                    "Supprimer « {name} » et toutes ses données ? Irréversible."
                                ),
                            );
                            ui.horizontal(|ui| {
                                if ui.button("Oui, supprimer").clicked() {
                                    session.delete(&p, &mut reload);
                                    state.deleting = None;
                                    state.projects = None;
                                }
                                if ui.button("Annuler").clicked() {
                                    state.deleting = None;
                                }
                            });
                        } else if open {
                            let b = p.meta.bbox;
                            state.center = b.center();
                            state.memory.follow_my_position();
                            let _ = state.memory.set_zoom(15.5);
                            state.selection = Some(b);
                            state.name = name;
                            session.open(p, &mut reload);
                        }
                    }
                }

                ui.separator();
                ui.add(
                    egui::Slider::new(&mut session.text_scale, 0.8..=1.6)
                        .text("Taille du texte")
                        .step_by(0.1),
                );
                if let Some(exe) = &state.blender {
                    let ready = session.project.is_some() && session.job.is_none();
                    if ui
                        .add_enabled(ready, egui::Button::new("Assets détaillés (Blender)"))
                        .on_disabled_hover_text("Ouvrir d'abord un projet")
                        .clicked()
                    {
                        session.blender_assets(exe.clone());
                    }
                } else {
                    ui.weak("Blender non détecté (optionnel)");
                }
                if ui.button("🔌 Connexion Claude MCP").clicked() {
                    session.show_mcp = true;
                }
            });
        });

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(&mut root, |ui| {
            let state = &mut *state;
            let selecting = state.selecting;
            let (lat, lon) = state.center;
            let map = Map::new(Some(tiles), &mut state.memory, lat_lon(lat, lon))
                .zoom_with_ctrl(false)
                .panning(!selecting)
                // `panning` ne bloque pas le glisser : sans ceci la carte suit le tracé.
                .drag_pan_buttons(if selecting {
                    egui::DragPanButtons::empty()
                } else {
                    egui::DragPanButtons::PRIMARY
                })
                // Au pavé tactile, un effleurement à deux doigts ne doit pas zoomer en plein tracé.
                .zoom_gesture(state.anchor.is_none());
            let response = map.show(ui, |ui, response, projector, _| {
                let geo = |p: egui::Pos2| {
                    let g = projector.unproject(p.to_vec2());
                    (g.y(), g.x())
                };
                if selecting {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                    let pointer = response.interact_pointer_pos();
                    if response.drag_started() {
                        state.anchor = ui.input(|i| i.pointer.press_origin()).map(geo);
                    }
                    if let (Some(a), Some(p)) = (state.anchor, pointer) {
                        let b = geo(p);
                        state.selection = Some(BBox {
                            south: a.0.min(b.0),
                            north: a.0.max(b.0),
                            west: a.1.min(b.1),
                            east: a.1.max(b.1),
                        });
                    }
                    if response.drag_stopped() {
                        state.anchor = None;
                        state.selecting = false;
                    }
                }
                if let Some(b) = state.selection {
                    let p = |lat, lon| projector.project(lon_lat(lon, lat)).to_pos2();
                    let rect = egui::Rect::from_two_pos(p(b.north, b.west), p(b.south, b.east));
                    ui.painter().rect(
                        rect,
                        3.0,
                        ACCENT.gamma_multiply(0.18),
                        egui::Stroke::new(2.0, ACCENT),
                        egui::StrokeKind::Outside,
                    );
                }
            });
            let corner = response.response.rect.right_bottom();
            let painter = ui.painter();
            let galley = painter.layout_no_wrap(
                "© OpenStreetMap contributors (ODbL)".into(),
                egui::FontId::proportional(12.0),
                egui::Color32::BLACK,
            );
            let pos = corner - galley.size() - egui::vec2(8.0, 6.0);
            painter.rect_filled(
                egui::Rect::from_min_size(pos, galley.size()).expand(3.0),
                3.0,
                egui::Color32::from_white_alpha(220),
            );
            painter.galley(pos, galley, egui::Color32::BLACK);
        });
    Ok(())
}

/// Les tuiles ne sont pas `Sync` : ressource non partagée.
#[derive(Default)]
struct TilesSlot(Option<HttpTiles>);

fn claude_config() -> String {
    let exe = std::env::current_exe()
        .map(|p| {
            p.with_file_name(format!("gmt-mcp{}", std::env::consts::EXE_SUFFIX))
                .display()
                .to_string()
        })
        .unwrap_or_else(|_| "gmt-mcp".into());
    let v = serde_json::json!({ "mcpServers": { "generate-my-town": { "command": exe } } });
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

fn mcp_panel(
    mut contexts: EguiContexts,
    mut session: ResMut<Session>,
    status: Res<RemoteStatus>,
) -> Result {
    if !session.show_mcp {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let mut open = true;
    egui::Window::new("Connexion Claude MCP")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(520.0);
            match &status.error {
                Some(e) => ui.colored_label(ACCENT, format!("✖ Serveur local arrêté : {e}")),
                None => ui.label("✔ L'application écoute (socket local, rien sur le réseau)."),
            };
            match status.last {
                Some(t) => ui.label(format!(
                    "✔ Claude connecté : {} appels, dernier « {} » il y a {} s",
                    status.count,
                    status.last_tool,
                    t.elapsed().as_secs()
                )),
                None => ui.colored_label(MUTED, "… Aucun appel reçu de Claude pour l'instant."),
            };
            ui.separator();
            ui.label("1. Compiler : cargo build --release");
            ui.label("2. Claude Desktop > Réglages > Développeur > Modifier la config");
            ui.label("3. Coller ceci dans claude_desktop_config.json :");
            let mut json = claude_config();
            ui.add(
                egui::TextEdit::multiline(&mut json)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY),
            );
            if ui.button("Copier").clicked() {
                ui.ctx().copy_text(json);
            }
            ui.label("4. Quitter puis relancer Claude Desktop, garder cette app ouverte.");
        });
    session.show_mcp = open;
    Ok(())
}
