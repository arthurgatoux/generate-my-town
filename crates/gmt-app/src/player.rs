//! Personnage, véhicules, caméra, collisions, portes et intérieurs.

use crate::remote::Capture;
use crate::session::{Screen, Session};
use crate::world::{Materials, SceneData, bevy_mesh, collider};
use avian3d::prelude::*;
use bevy::animation::graph::AnimationNodeIndex;
use bevy::asset::embedded_asset;
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::light::NotShadowReceiver;
use bevy::prelude::*;
use bevy::world_serialization::WorldInstanceReady;
use bevy_egui::input::EguiWantsInput;
use gmt_core::interior::{InteriorPlan, default_plan};
use gmt_core::layers::Poi;
use gmt_core::mesh::{Mesh as Model, rgb};
use std::time::Duration;

const MODEL: &str = "embedded://gmt_app/character.glb";
/// Profondeur à laquelle sont construits les intérieurs.
const UNDERGROUND: f32 = -200.0;
/// Hauteur de vol au-dessus du sol (ou du toit survolé).
const HELI_ALTITUDE: std::ops::RangeInclusive<f32> = 2.0..=300.0;

pub struct PlayerPlugin;

impl Plugin for PlayerPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "character.glb");
        app.init_resource::<Player>()
            .add_systems(Startup, (setup, spawn_vehicles))
            .add_systems(
                Update,
                (
                    place_on_new_project,
                    control,
                    doors,
                    vehicles,
                    camera,
                    animate,
                )
                    .chain(),
            );
    }
}

#[derive(Component)]
pub struct Body;

#[derive(Component)]
pub struct MainCamera;

#[derive(Component)]
struct InteriorEntity;

#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Vehicle {
    #[default]
    Foot,
    Car,
    Heli,
}

impl Vehicle {
    /// Rayon de collision (m).
    fn radius(self) -> f32 {
        match self {
            Vehicle::Foot => 0.35,
            Vehicle::Car => 1.3,
            Vehicle::Heli => 1.6,
        }
    }
}

#[derive(Component)]
struct Rotor;

struct Inside {
    poi_id: String,
    back: Vec3,
    /// Position monde de l'entrée intérieure.
    entry: Vec3,
}

#[derive(Debug, Clone)]
pub enum Travel {
    Enter(String),
    Exit,
    To(Vec3),
}

#[derive(Resource)]
pub struct Player {
    pub pos: Vec3,
    pub yaw: f32,
    pitch: f32,
    distance: f32,
    pub first_person: bool,
    pub vehicle: Vehicle,
    /// Plan plein écran ouvert : les commandes de déplacement sont gelées.
    pub map_open: bool,
    vy: f32,
    facing: f32,
    moving: Motion,
    inside: Option<Inside>,
    pending: Option<Travel>,
    /// Fondu noir : 0 (transparent) à 1.
    pub fade: f32,
    placed: String,
    /// Porte à portée de main.
    pub near: Option<Poi>,
    pub at_exit: bool,
}

impl Default for Player {
    fn default() -> Self {
        Player {
            pos: Vec3::new(0.0, 80.0, 0.0),
            yaw: 0.0,
            pitch: 0.35,
            distance: 7.0,
            first_person: false,
            vehicle: Vehicle::Foot,
            map_open: false,
            vy: 0.0,
            facing: 0.0,
            moving: Motion::Idle,
            inside: None,
            pending: None,
            fade: 0.0,
            placed: String::new(),
            near: None,
            at_exit: false,
        }
    }
}

impl Player {
    pub fn inside(&self) -> Option<&str> {
        self.inside.as_ref().map(|i| i.poi_id.as_str())
    }

    pub fn travel(&mut self, t: Travel) {
        self.pending = Some(t);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Motion {
    Idle,
    Walk,
    Run,
    Jump,
}

#[derive(Resource)]
struct Animations {
    graph: Handle<AnimationGraph>,
    nodes: [AnimationNodeIndex; 4],
}

fn setup(
    mut commands: Commands,
    assets: Res<AssetServer>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
) {
    // Indices des clips du modèle : Idle=2, Walking=10, Running=6, Jump=3.
    let (graph, nodes) = AnimationGraph::from_clips(
        [2, 10, 6, 3].map(|i| assets.load(GltfAssetLabel::Animation(i).from_asset(MODEL))),
    );
    commands.insert_resource(Animations {
        graph: graphs.add(graph),
        nodes: std::array::from_fn(|i| nodes[i]),
    });
    commands
        .spawn((Body, Transform::default(), Visibility::Hidden))
        .with_children(|p| {
            p.spawn((
                WorldAssetRoot(assets.load(GltfAssetLabel::Scene(0).from_asset(MODEL))),
                Transform::from_scale(Vec3::splat(0.4)),
            ))
            .observe(animate_when_ready);
        });
    commands.spawn((
        MainCamera,
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: 60f32.to_radians(),
            far: 4000.0,
            ..default()
        }),
        DistanceFog {
            falloff: FogFalloff::Linear {
                start: 180.0,
                end: 1100.0,
            },
            ..default()
        },
        Transform::from_xyz(0.0, 300.0, 300.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

fn animate_when_ready(
    ready: On<WorldInstanceReady>,
    mut commands: Commands,
    children: Query<&Children>,
    animations: Res<Animations>,
    mut players: Query<&mut AnimationPlayer>,
) {
    for child in children.iter_descendants(ready.entity) {
        if let Ok(mut player) = players.get_mut(child) {
            let mut transitions = AnimationTransitions::new();
            transitions
                .play(&mut player, animations.nodes[0], Duration::ZERO)
                .repeat();
            commands
                .entity(child)
                .insert((AnimationGraphHandle(animations.graph.clone()), transitions));
        }
    }
}

fn animate(
    player: Res<Player>,
    animations: Res<Animations>,
    mut players: Query<(&mut AnimationPlayer, &mut AnimationTransitions)>,
    mut last: Local<Option<Motion>>,
) {
    if *last == Some(player.moving) {
        return;
    }
    for (mut p, mut t) in &mut players {
        let node = animations.nodes[player.moving as usize];
        let anim = t.play(&mut p, node, Duration::from_millis(180));
        if player.moving != Motion::Jump {
            anim.repeat();
        }
        *last = Some(player.moving);
    }
}

/// Point de route le plus proche du centre : départ dans la rue.
fn start_point(scene: &SceneData) -> Vec3 {
    let p = nearest_road(&scene.roads, [0.0, 0.0]);
    Vec3::new(p[0], 150.0, p[1])
}

/// Point de route le plus proche, ou `to` s'il n'y a pas de route.
pub fn nearest_road(roads: &[Vec<[f32; 2]>], to: [f32; 2]) -> [f32; 2] {
    let d = |p: &[f32; 2]| (p[0] - to[0]).hypot(p[1] - to[1]);
    roads
        .iter()
        .flatten()
        .min_by(|a, b| d(a).total_cmp(&d(b)))
        .copied()
        .unwrap_or(to)
}

fn place_on_new_project(
    mut commands: Commands,
    scene: Res<SceneData>,
    mut player: ResMut<Player>,
    interior: Query<Entity, With<InteriorEntity>>,
) {
    // Tant que les routes ne sont pas chargées (première génération), on attend.
    if scene.project == player.placed || scene.roads.is_empty() {
        return;
    }
    player.placed = scene.project.clone();
    player.pos = start_point(&scene);
    player.vy = 0.0;
    player.vehicle = Vehicle::Foot;
    player.map_open = false;
    player.inside = None;
    player.pending = None;
    for e in &interior {
        commands.entity(e).despawn();
    }
}

#[allow(clippy::too_many_arguments)]
fn control(
    time: Res<Time>,
    session: Res<Session>,
    capture: Res<Capture>,
    scene: Res<SceneData>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    egui: Res<EguiWantsInput>,
    mut player: ResMut<Player>,
    body_move: MoveAndSlide,
    spatial: SpatialQuery,
    mut body: Query<(&mut Transform, &mut Visibility), With<Body>>,
) {
    let Ok((mut transform, mut visibility)) = body.single_mut() else {
        return;
    };
    let visiting = session.screen == Screen::Visit && session.project.is_some();
    let show = visiting
        && player.vehicle == Vehicle::Foot
        && !player.first_person
        && player.inside.is_none()
        && !capture.hides_player();
    *visibility = if show {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    transform.translation = player.pos;
    transform.rotation = Quat::from_rotation_y(player.facing);
    if !visiting {
        player.moving = Motion::Idle;
        return;
    }
    let dt = time.delta_secs().min(0.05);

    if !egui.wants_any_pointer_input() {
        if buttons.pressed(MouseButton::Left) || buttons.pressed(MouseButton::Right) {
            player.yaw -= motion.delta.x * 0.004;
            player.pitch = (player.pitch + motion.delta.y * 0.003).clamp(-1.2, 1.35);
        }
        player.distance = (player.distance - scroll.delta.y * 0.3).clamp(2.5, 40.0);
    }

    let keyboard = !egui.wants_any_keyboard_input() && !player.map_open;
    let down = |codes: &[KeyCode]| keyboard && codes.iter().any(|&k| keys.pressed(k));
    let axis =
        |plus: &[KeyCode], minus: &[KeyCode]| down(plus) as i8 as f32 - down(minus) as i8 as f32;
    // KeyCode = position physique : WASD couvre aussi ZQSD (AZERTY).
    let forward = axis(
        &[KeyCode::KeyW, KeyCode::ArrowUp],
        &[KeyCode::KeyS, KeyCode::ArrowDown],
    );
    let side = axis(&[KeyCode::KeyD], &[KeyCode::KeyA]);
    // Flèches gauche/droite : tourner la caméra sans souris.
    player.yaw += axis(&[KeyCode::ArrowLeft], &[KeyCode::ArrowRight]) * 1.8 * dt;
    if keyboard && keys.just_pressed(KeyCode::KeyC) {
        player.first_person = !player.first_person;
    }
    if keyboard && player.inside.is_none() && keys.just_pressed(KeyCode::KeyV) {
        player.vehicle = match player.vehicle {
            Vehicle::Foot => Vehicle::Car,
            Vehicle::Car => Vehicle::Heli,
            Vehicle::Heli => Vehicle::Foot,
        };
    }
    let vehicle = player.vehicle;
    // En véhicule, gauche/droite tournent : le nez suit toujours la caméra.
    if vehicle != Vehicle::Foot {
        player.yaw -= side * 1.8 * dt;
        player.facing = player.yaw + std::f32::consts::PI;
    }
    let run = down(&[KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let look = Vec3::new(-player.yaw.sin(), 0.0, -player.yaw.cos());
    let right = Vec3::new(-look.z, 0.0, look.x);
    let strafe = if vehicle == Vehicle::Foot { side } else { 0.0 };
    let wish = (look * forward + right * strafe).normalize_or_zero();
    let speed = match (vehicle, run) {
        (Vehicle::Foot, false) => 3.2,
        (Vehicle::Foot, true) => 8.0,
        (Vehicle::Car, false) => 14.0,
        (Vehicle::Car, true) => 28.0,
        (Vehicle::Heli, false) => 20.0,
        (Vehicle::Heli, true) => 50.0,
    };

    if wish != Vec3::ZERO {
        player.pos = walk(&body_move, player.pos, wish * speed, dt, vehicle.radius());
        if vehicle == Vehicle::Foot {
            let target = wish.x.atan2(wish.z);
            let diff = (target - player.facing + std::f32::consts::PI)
                .rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            player.facing += diff * (dt * 12.0).min(1.0);
        }
    }

    // Hors du terrain il n'y a plus de sol : les véhicules restent sur la zone.
    if vehicle != Vehicle::Foot {
        let [hx, hz] = scene.half;
        player.pos.x = player.pos.x.clamp(-hx, hx);
        player.pos.z = player.pos.z.clamp(-hz, hz);
    }

    // Sol : rayon vers le bas, depuis la taille.
    let ground = spatial
        .cast_ray(
            player.pos + Vec3::Y * 1.2,
            Dir3::NEG_Y,
            500.0,
            true,
            &SpatialQueryFilter::default(),
        )
        .map(|h| player.pos.y + 1.2 - h.distance);

    if vehicle == Vehicle::Heli {
        // Pas de Ctrl : macOS réserve Ctrl + flèches et Ctrl + Espace.
        let climb = axis(&[KeyCode::Space], &[KeyCode::KeyX]);
        player.pos.y += climb * if run { 30.0 } else { 12.0 } * dt;
        if let Some(g) = ground {
            player.pos.y = player
                .pos
                .y
                .clamp(g + HELI_ALTITUDE.start(), g + HELI_ALTITUDE.end());
        }
        player.vy = 0.0;
        player.moving = Motion::Idle;
        return;
    }

    let mut grounded = false;
    if let Some(g) = ground {
        player.vy -= 18.0 * dt;
        let y = player.pos.y + player.vy * dt;
        // Colle au sol dans les pentes et les marches.
        // Au-delà de 30 m : arrivée par les airs, on pose directement.
        if y <= g || player.pos.y - g > 30.0 || (player.vy <= 0.0 && player.pos.y - g < 0.4) {
            player.pos.y = g;
            player.vy = 0.0;
            grounded = true;
        } else {
            player.pos.y = y;
        }
    }
    if vehicle == Vehicle::Car {
        player.moving = Motion::Idle;
        return;
    }
    if grounded && keyboard && keys.just_pressed(KeyCode::Space) {
        player.vy = 6.0;
        grounded = false;
    }
    player.moving = match (grounded || ground.is_none(), wish != Vec3::ZERO, run) {
        (false, ..) => Motion::Jump,
        (_, false, _) => Motion::Idle,
        (_, true, false) => Motion::Walk,
        (_, true, true) => Motion::Run,
    };
}

/// Voiture et hélico en boîtes, nez vers +Z comme le personnage.
fn spawn_vehicles(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let material = materials.add(StandardMaterial {
        perceptual_roughness: 0.6,
        ..default()
    });
    let (paint, glass, dark) = (rgb(0xd8552b), rgb(0x2b3a4a), rgb(0x1a1a1c));

    let mut car = Model::default();
    car.boxed([0.0, 0.35, 0.0], [1.9, 0.6, 4.2], 0.0, paint);
    car.boxed([0.0, 0.95, -0.3], [1.7, 0.55, 2.2], 0.0, glass);
    car.boxed([0.0, 1.5, -0.3], [1.72, 0.08, 1.9], 0.0, paint);
    for x in [-0.9, 0.9] {
        for z in [-1.35, 1.35] {
            car.boxed([x, 0.0, z], [0.3, 0.7, 0.7], 0.0, dark);
        }
    }

    let mut heli = Model::default();
    heli.boxed([0.0, 0.5, 0.0], [1.6, 1.4, 2.6], 0.0, paint);
    heli.boxed([0.0, 0.8, 1.55], [1.4, 0.9, 0.5], 0.0, glass);
    heli.boxed([0.0, 1.3, -2.8], [0.3, 0.3, 3.2], 0.0, paint);
    heli.boxed([0.0, 1.3, -4.3], [0.12, 1.1, 0.5], 0.0, paint);
    heli.boxed([0.0, 1.9, 0.0], [0.2, 0.45, 0.2], 0.0, dark);
    for x in [-0.85, 0.85] {
        heli.boxed([x, 0.0, 0.0], [0.12, 0.12, 2.8], 0.0, dark);
        heli.boxed([x, 0.1, 0.0], [0.1, 0.5, 0.1], 0.0, dark);
    }
    let mut blades = Model::default();
    blades.boxed([0.0, 0.0, 0.0], [7.5, 0.05, 0.3], 0.0, dark);
    blades.boxed([0.0, 0.0, 0.0], [0.3, 0.05, 7.5], 0.0, dark);

    for (vehicle, model) in [(Vehicle::Car, car), (Vehicle::Heli, heli)] {
        let mut e = commands.spawn((
            vehicle,
            Mesh3d(meshes.add(bevy_mesh(&model, Vec3::ZERO))),
            MeshMaterial3d(material.clone()),
            Transform::default(),
            Visibility::Hidden,
        ));
        if vehicle == Vehicle::Heli {
            e.with_child((
                Rotor,
                Mesh3d(meshes.add(bevy_mesh(&blades, Vec3::ZERO))),
                MeshMaterial3d(material.clone()),
                Transform::from_xyz(0.0, 2.35, 0.0),
            ));
        }
    }
}

fn vehicles(
    time: Res<Time>,
    player: Res<Player>,
    session: Res<Session>,
    capture: Res<Capture>,
    mut rides: Query<(&Vehicle, &mut Transform, &mut Visibility), Without<Rotor>>,
    mut rotors: Query<&mut Transform, With<Rotor>>,
) {
    let shown = session.screen == Screen::Visit
        && session.project.is_some()
        && !player.first_person
        && player.inside.is_none()
        && !capture.hides_player();
    for (&vehicle, mut t, mut v) in &mut rides {
        *v = if shown && vehicle == player.vehicle {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        t.translation = player.pos;
        t.rotation = Quat::from_rotation_y(player.facing);
    }
    for mut t in &mut rotors {
        t.rotate_y(time.delta_secs() * 18.0);
    }
}

/// Déplacement horizontal avec glissement sur les murs.
pub fn walk(mover: &MoveAndSlide, feet: Vec3, velocity: Vec3, dt: f32, radius: f32) -> Vec3 {
    // 30 cm de garde au sol ; le personnage fait 1,6 m de capsule.
    let length = (1.6 - 2.0 * radius).max(0.0);
    let out = mover.move_and_slide(
        &Collider::capsule(radius, length),
        feet + Vec3::Y * (0.3 + radius + length / 2.0),
        Quat::IDENTITY,
        velocity,
        Duration::from_secs_f32(dt),
        &MoveAndSlideConfig::default(),
        &SpatialQueryFilter::default(),
        |_| MoveAndSlideHitResponse::Accept,
    );
    Vec3::new(out.position.x, feet.y, out.position.z)
}

fn interior_plan(session: &Session, poi: &Poi) -> InteriorPlan {
    session
        .project
        .as_ref()
        .and_then(|p| p.interior(&poi.id))
        .unwrap_or_else(|| default_plan(&poi.kind))
}

/// Détection des portes (touche E) et transitions en fondu.
#[allow(clippy::too_many_arguments)]
fn doors(
    mut commands: Commands,
    time: Res<Time>,
    session: Res<Session>,
    scene: Res<SceneData>,
    keys: Res<ButtonInput<KeyCode>>,
    egui: Res<EguiWantsInput>,
    materials: Res<Materials>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut player: ResMut<Player>,
    interior: Query<Entity, With<InteriorEntity>>,
) {
    let pos = player.pos;
    player.near = None;
    player.at_exit = false;
    match &player.inside {
        Some(i) => player.at_exit = pos.distance(i.entry) < 2.0,
        None if player.vehicle != Vehicle::Foot => {}
        None => {
            player.near = scene
                .pois
                .iter()
                .filter(|p| p.building_id.is_some())
                .map(|p| (pos.distance(Vec3::from(p.door.pos)), p))
                .filter(|(d, _)| *d < 2.8)
                .min_by(|a, b| {
                    a.0.total_cmp(&b.0)
                        .then(b.1.importance.cmp(&a.1.importance))
                })
                .map(|(_, p)| p.clone());
        }
    }
    let visiting = session.screen == Screen::Visit;
    if visiting
        && !player.map_open
        && !egui.wants_any_keyboard_input()
        && keys.just_pressed(KeyCode::KeyE)
    {
        if player.at_exit {
            player.pending = Some(Travel::Exit);
        } else if let Some(p) = &player.near {
            player.pending = Some(Travel::Enter(p.id.clone()));
        }
    }

    // Fondu : on assombrit, on se déplace, on éclaircit.
    let Some(travel) = player.pending.clone() else {
        player.fade = (player.fade - time.delta_secs() * 4.0).max(0.0);
        return;
    };
    player.fade = (player.fade + time.delta_secs() * 4.0).min(1.0);
    if player.fade < 1.0 {
        return;
    }
    player.pending = None;
    player.vy = 0.0;
    let leave = |commands: &mut Commands| {
        for e in &interior {
            commands.entity(e).despawn();
        }
    };
    match travel {
        Travel::Exit => {
            if let Some(i) = player.inside.take() {
                player.pos = i.back;
                player.first_person = false;
            }
            leave(&mut commands);
        }
        Travel::To(p) => {
            player.inside = None;
            player.first_person = false;
            player.pos = p;
            leave(&mut commands);
        }
        Travel::Enter(id) => {
            let Some(poi) = scene.pois.iter().find(|p| p.id == id) else {
                return;
            };
            let back = match &player.inside {
                Some(i) => i.back,
                None => {
                    let d = Vec3::from(poi.door.pos);
                    d + Vec3::new(poi.door.normal[0], 0.1, poi.door.normal[1]) * 1.2
                }
            };
            leave(&mut commands);
            let plan = interior_plan(&session, poi);
            let entry = Vec3::new(poi.door.pos[0], UNDERGROUND, poi.door.pos[2]);
            let (solid, glow) = plan.build();
            let mut e = commands.spawn((
                InteriorEntity,
                Mesh3d(meshes.add(bevy_mesh(&solid, Vec3::ZERO))),
                MeshMaterial3d(materials.base.clone()),
                Transform::from_translation(entry),
                NotShadowReceiver,
            ));
            if let Some(c) = collider(&solid, Vec3::ZERO) {
                e.insert((RigidBody::Static, c));
            }
            commands.spawn((
                InteriorEntity,
                Mesh3d(meshes.add(bevy_mesh(&glow, Vec3::ZERO))),
                MeshMaterial3d(materials.lamp.clone()),
                Transform::from_translation(entry),
            ));
            let [ex, ey] = plan.entrance;
            for r in plan.rooms.iter().take(12) {
                commands.spawn((
                    InteriorEntity,
                    PointLight {
                        intensity: 120_000.0,
                        range: (r.w.max(r.d) * 1.5).max(8.0),
                        color: Color::srgb(1.0, 0.9, 0.75),
                        ..default()
                    },
                    Transform::from_translation(
                        entry
                            + Vec3::new(
                                r.x + r.w / 2.0 - ex,
                                plan.height - 0.5,
                                r.y + r.d / 2.0 - ey,
                            ),
                    ),
                ));
            }
            player.pos = entry + Vec3::from(plan.spawn()) + Vec3::Y * 0.05;
            let s = plan.spawn();
            player.yaw = (-s[0]).atan2(-s[2]);
            player.pitch = 0.05;
            player.first_person = true;
            player.vehicle = Vehicle::Foot;
            player.inside = Some(Inside {
                poi_id: id,
                back,
                entry,
            });
        }
    }
}

fn camera(
    player: Res<Player>,
    session: Res<Session>,
    scene: Res<SceneData>,
    spatial: SpatialQuery,
    mut cam: Query<(&mut Transform, &mut DistanceFog), With<MainCamera>>,
) {
    let Ok((mut t, mut fog)) = cam.single_mut() else {
        return;
    };
    let flying = player.vehicle == Vehicle::Heli;
    let (start, end) = if player.inside.is_some() {
        (500.0, 900.0)
    } else if flying {
        (700.0, 3000.0)
    } else {
        (180.0, 1100.0)
    };
    fog.falloff = FogFalloff::Linear { start, end };
    if session.screen != Screen::Visit {
        let d = scene.half[0].max(scene.half[1]).max(100.0);
        *t = Transform::from_xyz(0.0, d * 1.3, d * 1.3).looking_at(Vec3::ZERO, Vec3::Y);
        return;
    }
    let head = player.pos + Vec3::Y * 1.65;
    let rotation = Quat::from_euler(EulerRot::YXZ, player.yaw, -player.pitch, 0.0);
    let back = rotation * Vec3::Z;
    let mut distance = if player.first_person {
        0.0
    } else if flying {
        player.distance * 2.0
    } else {
        player.distance
    };
    if distance > 0.0
        && let Ok(dir) = Dir3::new(back)
        && let Some(hit) =
            spatial.cast_ray(head, dir, distance, true, &SpatialQueryFilter::default())
    {
        distance = (hit.distance - 0.3).max(0.3);
    }
    *t = Transform::from_translation(head + back * distance).with_rotation(rotation);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    /// Le mur d'un bâtiment généré arrête le personnage.
    #[test]
    fn walls_stop_the_player() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            bevy::asset::AssetPlugin::default(),
            bevy::mesh::MeshPlugin,
            PhysicsPlugins::default(),
        ));
        app.finish();
        let mut wall = gmt_core::mesh::Mesh::default();
        wall.boxed([0.0, 0.0, -5.0], [10.0, 4.0, 0.5], 0.0, [1.0; 3]);
        app.world_mut().spawn((
            RigidBody::Static,
            collider(&wall, Vec3::ZERO).unwrap(),
            Transform::default(),
        ));
        for _ in 0..3 {
            app.update();
        }
        let end = app
            .world_mut()
            .run_system_once(|mover: MoveAndSlide| {
                let mut p = Vec3::ZERO;
                for _ in 0..200 {
                    p = walk(
                        &mover,
                        p,
                        Vec3::new(1.0, 0.0, -4.0),
                        1.0 / 60.0,
                        Vehicle::Foot.radius(),
                    );
                }
                p
            })
            .unwrap();
        assert!(
            end.z > -4.5 && end.z < -4.0,
            "traverse ou n'atteint pas le mur : {end}"
        );
        assert!(end.x > 2.0, "doit glisser le long du mur : {end}");
    }

    /// Les routes sont solides : un pont au-dessus d'une vallée porte le personnage.
    #[test]
    fn bridge_deck_is_solid() {
        use gmt_core::{layers, osm};
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            bevy::asset::AssetPlugin::default(),
            bevy::mesh::MeshPlugin,
            PhysicsPlugins::default(),
        ));
        app.finish();
        let half = [60.0, 20.0];
        let t = layers::Terrain::new(half, |p| if p[0].abs() < 10.0 { -10.0 } else { 0.0 });
        let mut tags = osm::Tags::new();
        tags.insert("highway".into(), "residential".into());
        tags.insert("bridge".into(), "yes".into());
        let data = osm::OsmData {
            roads: vec![osm::Way {
                tags,
                pts: vec![[-40.0, 0.0], [40.0, 0.0]],
            }],
            ..Default::default()
        };
        let mut chunks = layers::Chunks::new();
        layers::roads(&data, &t, half, &mut chunks);
        // Même chemin que `spawn_chunk` : un collider par chunk, dans le repère du monde.
        for c in chunks.values() {
            app.world_mut().spawn((
                RigidBody::Static,
                collider(&c.base, Vec3::ZERO).unwrap(),
                Transform::default(),
            ));
        }
        for _ in 0..3 {
            app.update();
        }
        let y = app
            .world_mut()
            .run_system_once(|spatial: SpatialQuery| {
                spatial
                    .cast_ray(
                        Vec3::new(0.0, 5.0, 0.0),
                        Dir3::NEG_Y,
                        50.0,
                        true,
                        &SpatialQueryFilter::default(),
                    )
                    .map(|h| 5.0 - h.distance)
            })
            .unwrap();
        assert!(
            y.is_some_and(|y| y > -0.5),
            "le tablier doit porter : {y:?}"
        );
    }
}
