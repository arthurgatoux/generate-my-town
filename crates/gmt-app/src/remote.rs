//! Serveur IPC local : exécute les outils MCP dans l'application.

use crate::player::{MainCamera, Player, Travel};
use crate::session::{Reload, Screen, Session};
use crate::world::SceneData;
use base64::Engine;
use bevy::camera::RenderTarget;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use gmt_core::imagery;
use gmt_core::ipc::{self, Camera, Image as IpcImage, Layer, Request, Response};
use gmt_core::{blender, config, pipeline};
use serde_json::json;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct RemotePlugin;

impl Plugin for RemotePlugin {
    fn build(&self, app: &mut App) {
        let (tx, rx) = channel();
        let error = serve(tx).err().map(|e| e.to_string());
        app.insert_resource(RemoteStatus { error, ..default() })
            .insert_resource(Inbox(Mutex::new(rx)))
            .init_resource::<Capture>()
            .init_resource::<Imagery>()
            .add_systems(Update, (dispatch, drive_capture, debug_shot));
    }
}

type Pending = (Request, Sender<Response>);

#[derive(Resource)]
struct Inbox(Mutex<Receiver<Pending>>);

#[derive(Resource, Default)]
pub struct RemoteStatus {
    pub error: Option<String>,
    pub count: u64,
    pub last: Option<Instant>,
    pub last_tool: String,
}

#[derive(Resource, Default)]
struct Imagery(Arc<Mutex<imagery::Cache>>);

/// Un thread par connexion ; la réponse vient du thread principal.
fn serve(inbox: Sender<Pending>) -> anyhow::Result<()> {
    let listener = ipc::listen()?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let inbox = inbox.clone();
            std::thread::spawn(move || {
                let response = ipc::read_request(&stream).and_then(|request| {
                    let (tx, rx) = channel();
                    inbox.send((request, tx))?;
                    Ok(rx.recv_timeout(Duration::from_secs(900))?)
                });
                let response = response.unwrap_or_else(Response::error);
                let _ = ipc::write_response(&stream, &response);
            });
        }
    });
    Ok(())
}

struct Shot {
    view: Option<Transform>,
    overview: bool,
    frames: u32,
    requested: bool,
    started: Instant,
    /// Caméra hors écran et son image : indépendantes de la fenêtre.
    target: Option<(Entity, Handle<Image>)>,
    reply: Sender<Response>,
}

#[derive(Resource, Default)]
pub struct Capture(Mutex<Option<Shot>>);

impl Capture {
    fn with<T>(&self, f: impl FnOnce(Option<&Shot>) -> T) -> T {
        f(self.0.lock().unwrap().as_ref())
    }
    pub fn active(&self) -> bool {
        self.with(|s| s.is_some())
    }
    /// Point de vue demandé, s'il diffère de celui du joueur.
    pub fn view(&self) -> Option<Transform> {
        self.with(|s| s.and_then(|s| s.view))
    }
    pub fn hides_player(&self) -> bool {
        self.view().is_some()
    }
}

#[derive(SystemParam)]
struct Tools<'w> {
    session: ResMut<'w, Session>,
    player: ResMut<'w, Player>,
    scene: Res<'w, SceneData>,
    capture: Res<'w, Capture>,
    imagery: Res<'w, Imagery>,
    reload: MessageWriter<'w, Reload>,
}

fn dispatch(inbox: Res<Inbox>, mut status: ResMut<RemoteStatus>, mut tools: Tools) {
    let pending: Vec<Pending> = inbox
        .0
        .lock()
        .map(|rx| rx.try_iter().collect())
        .unwrap_or_default();
    for (request, reply) in pending {
        status.count += 1;
        status.last = Some(Instant::now());
        status.last_tool = serde_json::to_value(&request)
            .ok()
            .and_then(|v| v["tool"].as_str().map(str::to_owned))
            .unwrap_or_default();
        if let Err(e) = tools.handle(request, reply.clone()) {
            let _ = reply.send(Response::error(format!("{e:#}")));
        }
    }
}

impl Tools<'_> {
    fn project(&self) -> anyhow::Result<&gmt_core::project::Project> {
        self.session
            .project
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("aucun projet ouvert : appeler select_area d'abord"))
    }

    fn state(&self) -> serde_json::Value {
        let project = self.session.project.as_ref().map(|p| {
            json!({
                "name": p.meta.name,
                "bbox": p.meta.bbox,
                "dir": p.dir,
                "generated_layers": pipeline::generated_layers(p),
            })
        });
        let player = self.session.project.as_ref().map(|p| {
            let (lat, lon) = p
                .meta
                .bbox
                .frame()
                .to_geo(self.player.pos.x, self.player.pos.z);
            json!({ "lat": lat, "lon": lon, "inside_poi": self.player.inside() })
        });
        json!({
            "project": project,
            "busy": self.session.job.as_ref().map(|j| &j.steps),
            "last_generation": self.session.last_job,
            "screen": if self.session.screen == Screen::Visit { "visit" } else { "map" },
            "time_of_day": self.session.time,
            "player": player,
            "architecture": self.session.project.as_ref().and_then(|p| p.style().ok()).map(|s| s.name),
        })
    }

    /// Cible 3D d'un POI ou de coordonnées, avec la direction « depuis la rue ».
    fn target(
        &self,
        poi_id: &Option<String>,
        lat: Option<f64>,
        lon: Option<f64>,
    ) -> anyhow::Result<Option<(Vec3, Option<Vec3>)>> {
        let project = self.project()?;
        if let Some(id) = poi_id {
            let p = pipeline::poi(project, id)?;
            let n = Vec3::new(p.door.normal[0], 0.0, p.door.normal[1]);
            return Ok(Some((Vec3::from(p.door.pos), Some(n))));
        }
        match (lat, lon) {
            (Some(lat), Some(lon)) => {
                // Marge : un monument à cheval sur le bord a son centre juste dehors.
                let [x, z] = project.meta.bbox.frame().to_local(lat, lon);
                let (w, h) = project.meta.bbox.size_m();
                anyhow::ensure!(
                    x.abs() <= w as f32 / 2.0 + 250.0 && z.abs() <= h as f32 / 2.0 + 250.0,
                    "coordonnées hors de la zone du projet"
                );
                let y = self
                    .scene
                    .pois
                    .iter()
                    .map(|p| {
                        (
                            Vec3::from(p.door.pos),
                            (p.door.pos[0] - x).hypot(p.door.pos[2] - z),
                        )
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map_or(0.0, |(p, _)| p.y);
                Ok(Some((Vec3::new(x, y, z), None)))
            }
            (None, None) => Ok(None),
            _ => anyhow::bail!("lat et lon vont ensemble"),
        }
    }

    fn view(&self, c: &Camera) -> anyhow::Result<Option<Transform>> {
        if c.overview {
            let d = self.scene.half[0].max(self.scene.half[1]).max(80.0);
            return Ok(Some(
                Transform::from_xyz(0.0, d * 1.7, d * 1.35).looking_at(Vec3::ZERO, Vec3::Y),
            ));
        }
        if let Some(id) = &c.building_id {
            // Vise la mi-hauteur, assez loin pour voir le sommet.
            let ([x, z], base, height, radius) = pipeline::building_extent(self.project()?, id)?;
            let target = Vec3::new(x, base + height * 0.5, z);
            let heading = c.heading_deg.unwrap_or(0.0).to_radians();
            let forward = Vec3::new(heading.sin(), 0.0, -heading.cos());
            let pitch = c.pitch_deg.unwrap_or(8.0).clamp(0.0, 89.0).to_radians();
            let distance = c
                .distance
                .unwrap_or_else(|| (height * 1.6).max(radius * 2.5).max(30.0))
                .clamp(3.0, 1500.0);
            let pos = target - forward * pitch.cos() * distance + Vec3::Y * pitch.sin() * distance;
            return Ok(Some(
                Transform::from_translation(pos).looking_at(target, Vec3::Y),
            ));
        }
        let Some((at, street)) = self.target(&c.poi_id, c.lat, c.lon)? else {
            return Ok(None);
        };
        let target = at + Vec3::Y * 4.0;
        // Sans cap demandé : depuis la rue, face à l'entrée.
        let forward = match c.heading_deg {
            Some(h) => Vec3::new(h.to_radians().sin(), 0.0, -h.to_radians().cos()),
            None => street.map_or(Vec3::NEG_Z, |n| -n),
        };
        let pitch = c.pitch_deg.unwrap_or(22.0).clamp(0.0, 89.0).to_radians();
        let distance = c.distance.unwrap_or(24.0).clamp(3.0, 500.0);
        let pos = target - forward * pitch.cos() * distance + Vec3::Y * pitch.sin() * distance;
        Ok(Some(
            Transform::from_translation(pos).looking_at(target, Vec3::Y),
        ))
    }

    fn handle(&mut self, request: Request, reply: Sender<Response>) -> anyhow::Result<()> {
        let send = |r: Response| {
            let _ = reply.send(r);
        };
        match request {
            Request::GetProjectState(_) => send(Response::data(self.state())),
            Request::SelectArea(a) => {
                anyhow::ensure!(
                    self.session.job.is_none(),
                    "génération en cours, réessayer ensuite"
                );
                self.session
                    .create_project(&a.name, a.bbox, &mut self.reload)?;
                self.project()?.journal("select_area", json!(a))?;
                send(Response::data(self.state()));
            }
            Request::ListDataSources(_) => {
                if let Ok(c) = config::Config::load() {
                    self.session.config = c;
                }
                let c = &self.session.config;
                let images: Vec<_> = imagery::providers(c).iter().map(|p| p.name()).collect();
                send(Response::data(json!({
                    "osm": "Overpass API — ODbL © contributeurs OpenStreetMap",
                    "elevation": "IGN RGE ALTI (France, Licence Ouverte 2.0), sinon Copernicus DEM GLO-30",
                    "lidar": "IGN LiDAR HD (hauteurs MNH, automatique en France) ; fichiers LAS/LAZ dans <projet>/sources/lidar ; USGS 3DEP si lidar_download=true",
                    "imagery": if images.is_empty() { json!("aucune : ajouter google_api_key ou mapillary_token dans config.toml") } else { json!(images) },
                    "blender": blender::find(c),
                    "overture": "non pris en charge",
                })));
            }
            Request::GenerateLayer(g) => {
                self.project()?;
                self.session
                    .generate(vec![g.layer], g.refresh, Some(reply.clone()));
            }
            Request::GetSceneSummary(_) => {
                send(Response::data(pipeline::summary(self.project()?)?))
            }
            Request::ListPointsOfInterest(_) => {
                send(Response::data(pipeline::pois(self.project()?)?))
            }
            Request::GetStreetviewImages(s) => {
                let (lat, lon) = match (&s.poi_id, s.lat, s.lon) {
                    (Some(id), _, _) => {
                        let p = pipeline::poi(self.project()?, id)?;
                        (p.lat, p.lon)
                    }
                    (None, Some(lat), Some(lon)) => (lat, lon),
                    _ => anyhow::bail!("donner poi_id, ou lat et lon"),
                };
                if let Ok(c) = config::Config::load() {
                    self.session.config = c;
                }
                let providers = imagery::providers(&self.session.config);
                let cache = self.imagery.0.clone();
                std::thread::spawn(move || {
                    let result = cache.lock().unwrap_or_else(|e| e.into_inner()).fetch(
                        &providers,
                        lat,
                        lon,
                        &s.headings,
                    );
                    let _ = reply.send(match result {
                        Ok(pictures) => Response {
                            data: json!({ "count": pictures.len() }),
                            images: pictures
                                .into_iter()
                                .map(|p| IpcImage {
                                    mime: "image/jpeg".into(),
                                    base64: base64::engine::general_purpose::STANDARD
                                        .encode(p.data),
                                    caption: p.caption,
                                })
                                .collect(),
                            error: None,
                        },
                        Err(e) => Response::error(e),
                    });
                });
            }
            Request::UpdateBuilding(u) => {
                u.changes.validate()?;
                anyhow::ensure!(
                    self.session.job.is_none(),
                    "génération en cours, réessayer ensuite"
                );
                let project = self.project()?;
                anyhow::ensure!(
                    pipeline::buildings_list(project)?
                        .iter()
                        .any(|b| b.id == u.id),
                    "bâtiment inconnu « {} » (utiliser le building_id d'un POI)",
                    u.id
                );
                project.set_override(&u.id, u.changes.clone())?;
                project.journal("update_building", json!(u))?;
                self.session.generate(
                    vec![Layer::Buildings, Layer::Pois],
                    false,
                    Some(reply.clone()),
                );
            }
            Request::ListLandmarks(_) => send(Response::data(pipeline::landmark_candidates(
                self.project()?,
            )?)),
            Request::GetBuilding(b) => send(Response::data(pipeline::building_info(
                self.project()?,
                &b.id,
            )?)),
            Request::SetArchitectureStyle(a) => {
                let style = match (&a.preset, &a.custom) {
                    (Some(preset), None) => preset.pack(),
                    (None, Some(custom)) => custom.clone(),
                    _ => anyhow::bail!("donner preset ou custom, pas les deux"),
                };
                style.validate()?;
                anyhow::ensure!(
                    self.session.job.is_none(),
                    "génération en cours, réessayer ensuite"
                );
                let project = self.project()?;
                project.set_style(&style)?;
                project.journal("set_architecture_style", json!(a))?;
                self.session.generate(
                    vec![Layer::Buildings, Layer::Pois],
                    false,
                    Some(reply.clone()),
                );
            }
            Request::ModelLandmark(m) => {
                m.model.validate()?;
                anyhow::ensure!(
                    self.session.job.is_none(),
                    "génération en cours, réessayer ensuite"
                );
                let project = self.project()?;
                let known = pipeline::buildings_list(project)?;
                for id in std::iter::once(&m.id).chain(&m.model.hide) {
                    anyhow::ensure!(
                        known.iter().any(|b| &b.id == id),
                        "bâtiment inconnu « {id} » (voir list_landmarks)"
                    );
                }
                project.set_landmark(&m.id, &m.model)?;
                project.journal("model_landmark", json!(m))?;
                self.session.generate(
                    vec![Layer::Buildings, Layer::Pois],
                    false,
                    Some(reply.clone()),
                );
            }
            Request::PlaceProp(p) => {
                anyhow::ensure!((0.2..=5.0).contains(&p.prop.scale), "scale entre 0,2 et 5");
                anyhow::ensure!(
                    self.session.job.is_none(),
                    "génération en cours, réessayer ensuite"
                );
                let project = self.project()?;
                anyhow::ensure!(
                    project.meta.bbox.contains(p.prop.lat, p.prop.lon),
                    "coordonnées hors de la zone"
                );
                project.add_prop(p.prop.clone())?;
                project.journal("place_prop", json!(p))?;
                self.session
                    .generate(vec![Layer::Furniture], false, Some(reply.clone()));
            }
            Request::GenerateInterior(g) => {
                g.plan.validate()?;
                let project = self.project()?;
                pipeline::poi(project, &g.poi_id)?;
                project.save_interior(&g.poi_id, &g.plan)?;
                project.journal("generate_interior", json!(g))?;
                if self.player.inside() == Some(g.poi_id.as_str()) {
                    self.player.travel(Travel::Enter(g.poi_id.clone()));
                }
                send(Response::data(json!({
                    "saved": g.poi_id,
                    "next": "teleport_player avec inside=true puis capture_screenshot pour vérifier"
                })));
            }
            Request::RunBlenderScript(b) => {
                let timeout = b.timeout_s.unwrap_or(120);
                anyhow::ensure!((5..=600).contains(&timeout), "timeout_s entre 5 et 600");
                let exe = blender::find(&self.session.config).ok_or_else(|| {
                    anyhow::anyhow!("Blender introuvable (blender_path dans config.toml)")
                })?;
                let project = self.project()?;
                project.journal("run_blender_script", json!({ "script": b.script }))?;
                let work = project.path("blender");
                std::thread::spawn(move || {
                    let _ = reply.send(
                        match blender::run(&exe, &b.script, &work, Duration::from_secs(timeout)) {
                            Ok(log) => Response::data(json!({ "dir": work, "log": log })),
                            Err(e) => Response::error(e),
                        },
                    );
                });
            }
            Request::CaptureScreenshot(c) => {
                self.project()?;
                anyhow::ensure!(!self.capture.active(), "une capture est déjà en cours");
                let view = self.view(&c)?;
                if view.is_none() {
                    // La caméra principale doit être celle du joueur.
                    self.session.screen = Screen::Visit;
                }
                *self.capture.0.lock().unwrap() = Some(Shot {
                    view,
                    overview: c.overview || c.building_id.is_some(),
                    frames: 0,
                    requested: false,
                    target: None,
                    started: Instant::now(),
                    reply: reply.clone(),
                });
            }
            Request::TeleportPlayer(t) => {
                let Some((at, street)) = self.target(&t.poi_id, t.lat, t.lon)? else {
                    anyhow::bail!("donner poi_id, ou lat et lon");
                };
                self.session.screen = Screen::Visit;
                match (&t.poi_id, t.inside) {
                    (Some(id), true) => self.player.travel(Travel::Enter(id.clone())),
                    (None, true) => anyhow::bail!("inside=true demande un poi_id"),
                    _ => {
                        let pos = at
                            + street.unwrap_or(Vec3::ZERO) * 1.5
                            + Vec3::Y * if street.is_some() { 0.3 } else { 60.0 };
                        self.player.travel(Travel::To(pos));
                        if let Some(n) = street {
                            self.player.yaw = n.x.atan2(n.z);
                        }
                    }
                }
                send(Response::data(json!({ "ok": true })));
            }
            Request::SetTimeOfDay(t) => {
                anyhow::ensure!((0.0..=24.0).contains(&t.hours), "hours entre 0 et 24");
                self.session.time = t.hours % 24.0;
                self.session.time_flows = false;
                send(Response::data(json!({ "time_of_day": self.session.time })));
            }
        }
        Ok(())
    }
}

/// Rend la vue dans une image (fenêtre masquée ou réduite comprise), puis l'envoie.
fn drive_capture(
    mut commands: Commands,
    capture: Res<Capture>,
    scene: Res<SceneData>,
    mut images: ResMut<Assets<Image>>,
    main: Query<(&Transform, &Projection, &DistanceFog), With<MainCamera>>,
) {
    let mut guard = capture.0.lock().unwrap();
    let Some(shot) = guard.as_mut() else { return };
    let Ok((main_view, projection, fog)) = main.single() else {
        return;
    };
    let view = shot.view.unwrap_or(*main_view);
    let mut fog = fog.clone();
    if shot.overview {
        fog.falloff = FogFalloff::Linear {
            start: 2000.0,
            end: 6000.0,
        };
    }
    let Some((camera, image)) = shot.target.clone() else {
        let image = images.add(Image::new_target_texture(
            1280,
            800,
            TextureFormat::Rgba8UnormSrgb,
            None,
        ));
        let camera = commands
            .spawn((
                Camera3d::default(),
                bevy::camera::Camera {
                    order: -1,
                    ..default()
                },
                RenderTarget::Image(image.clone().into()),
                projection.clone(),
                view,
                fog,
            ))
            .id();
        shot.target = Some((camera, image));
        return;
    };
    // Suit le joueur : une téléportation peut finir pendant l'attente.
    commands.entity(camera).try_insert((view, fog));
    if shot.started.elapsed() > Duration::from_secs(20) {
        let _ = shot
            .reply
            .send(Response::error("capture impossible (rendu bloqué)"));
        commands.entity(camera).despawn();
        *guard = None;
        return;
    }
    shot.frames += 1;
    // Le temps du fondu de téléportation et de la compilation des shaders.
    if shot.frames < 20 || shot.started.elapsed() < Duration::from_millis(800) {
        return;
    }
    if std::mem::replace(&mut shot.requested, true) {
        return;
    }
    let reply = shot.reply.clone();
    // Les enseignes sont dessinées par l'interface : on les liste à part.
    let labels: Vec<&str> = scene
        .pois
        .iter()
        .filter(|p| Vec3::from(p.door.pos).distance(view.translation) < 40.0)
        .map(|p| p.sign.as_deref().unwrap_or(&p.name))
        .take(12)
        .collect();
    let data = json!({ "nearby_labels": labels });
    commands.spawn(Screenshot::image(image)).observe(
        move |captured: On<ScreenshotCaptured>, capture: Res<Capture>, mut commands: Commands| {
            let _ = reply.send(match picture(&captured.image) {
                Ok(image) => Response {
                    data: data.clone(),
                    images: vec![image],
                    error: None,
                },
                Err(e) => Response::error(e),
            });
            if let Some(shot) = capture.0.lock().unwrap().take()
                && let Some((camera, _)) = shot.target
            {
                commands.entity(camera).despawn();
            }
        },
    );
}

/// Image réduite à 1280 px de large.
fn encode(img: &Image, format: image::ImageFormat) -> anyhow::Result<Vec<u8>> {
    let mut d = img.clone().try_into_dynamic()?;
    if d.width() > 1280 {
        d = d.resize(1280, 1280, image::imageops::FilterType::Triangle);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    d.to_rgb8().write_to(&mut out, format)?;
    Ok(out.into_inner())
}

/// JPEG : une capture PNG dépasse la limite de taille des réponses MCP (~1 Mo).
fn picture(img: &Image) -> anyhow::Result<IpcImage> {
    let data = encode(img, image::ImageFormat::Jpeg)?;
    Ok(IpcImage {
        mime: "image/jpeg".into(),
        base64: base64::engine::general_purpose::STANDARD.encode(data),
        caption: "Capture de la vue 3D".into(),
    })
}

/// `GMT_DEBUG_SHOT=fichier.png` : capture l'interface après quelques secondes (tests visuels) et mesure la fluidité.
fn debug_shot(
    mut commands: Commands,
    time: Res<Time>,
    mut done: Local<bool>,
    mut frames: Local<u32>,
) {
    let Some(path) = std::env::var_os("GMT_DEBUG_SHOT") else {
        return;
    };
    if (5.0..8.0).contains(&time.elapsed_secs()) {
        *frames += 1;
    }
    if !*done && time.elapsed_secs() >= 8.0 {
        info!("images par seconde (5-8 s) : {}", *frames / 3);
    }
    if *done || time.elapsed_secs() < 8.0 {
        return;
    }
    *done = true;
    commands.spawn(Screenshot::primary_window()).observe(
        move |captured: On<ScreenshotCaptured>| {
            if let Err(e) = encode(&captured.image, image::ImageFormat::Png)
                .and_then(|d| Ok(std::fs::write(&path, d)?))
            {
                error!("capture : {e}");
            }
        },
    );
}
