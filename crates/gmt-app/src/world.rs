//! Scène : chunks GLB → meshes Bevy, colliders, LOD et cycle jour/nuit.

use crate::session::{Reload, Session};
use avian3d::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::VisibilityRange;
use bevy::light::CascadeShadowConfigBuilder;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use gmt_core::ipc::Layer;
use gmt_core::layers::{CHUNK, Poi};
use gmt_core::pipeline::{self, layer_name};
use gmt_core::project::Marker;

pub struct WorldPlugin;

impl Plugin for WorldPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<Reload>()
            .init_resource::<SceneData>()
            .add_systems(Startup, setup)
            .add_systems(Update, (reload, day_night));
    }
}

/// Données 2D de la zone ouverte (minimap, portes, placement).
#[derive(Resource, Default)]
pub struct SceneData {
    pub half: [f32; 2],
    pub roads: Vec<Vec<[f32; 2]>>,
    pub buildings: Vec<Vec<[f32; 2]>>,
    pub pois: Vec<Poi>,
    pub markers: Vec<Marker>,
    /// Change à chaque projet : sert à replacer le joueur.
    pub project: String,
}

#[derive(Component)]
pub struct ChunkOf(Layer);

#[derive(Resource)]
pub struct Materials {
    pub base: Handle<StandardMaterial>,
    pub glow: Handle<StandardMaterial>,
    /// Lampes d'intérieur, toujours allumées.
    pub lamp: Handle<StandardMaterial>,
}

#[derive(Component)]
pub struct Sun;

fn setup(mut commands: Commands, mut materials: ResMut<Assets<StandardMaterial>>) {
    let base = StandardMaterial {
        perceptual_roughness: 0.95,
        reflectance: 0.15,
        ..default()
    };
    commands.insert_resource(Materials {
        glow: materials.add(base.clone()),
        lamp: materials.add(StandardMaterial {
            emissive: LinearRgba::rgb(3.0, 2.2, 1.2),
            ..base.clone()
        }),
        base: materials.add(base),
    });
    commands.spawn((
        Sun,
        DirectionalLight {
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::default(),
        CascadeShadowConfigBuilder {
            maximum_distance: 260.0,
            first_cascade_far_bound: 30.0,
            ..default()
        }
        .build(),
    ));
}

pub fn bevy_mesh(m: &gmt_core::mesh::Mesh, origin: Vec3) -> Mesh {
    let positions: Vec<[f32; 3]> = m
        .positions
        .iter()
        .map(|p| (Vec3::from(*p) - origin).to_array())
        .collect();
    let colors: Vec<[f32; 4]> = m.colors.iter().map(|c| [c[0], c[1], c[2], 1.0]).collect();
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, m.normals.clone())
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(m.indices.clone()))
}

pub fn collider(m: &gmt_core::mesh::Mesh, origin: Vec3) -> Option<Collider> {
    let v: Vec<Vec3> = m
        .positions
        .iter()
        .map(|p| Vec3::from(*p) - origin)
        .collect();
    let i: Vec<[u32; 3]> = m
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [t[0], t[1], t[2]])
        .collect();
    (!i.is_empty())
        .then(|| Collider::try_trimesh(v, i).ok())
        .flatten()
}

/// Distance de disparition des détails (LOD).
fn range(end: f32) -> VisibilityRange {
    VisibilityRange {
        start_margin: 0.0..0.0,
        end_margin: end..end + 40.0,
        use_aabb: false,
    }
}

fn spawn_chunk(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &Materials,
    layer: Layer,
    cell: (i32, i32),
    data: &[u8],
) -> anyhow::Result<()> {
    let origin = Vec3::new(
        (cell.0 as f32 + 0.5) * CHUNK,
        0.0,
        (cell.1 as f32 + 0.5) * CHUNK,
    );
    for (name, mesh) in gmt_core::glb::read(data)? {
        let material = if name == "glow" {
            &materials.glow
        } else {
            &materials.base
        };
        let mut e = commands.spawn((
            ChunkOf(layer),
            Mesh3d(meshes.add(bevy_mesh(&mesh, origin))),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(origin),
        ));
        match name.as_str() {
            "fine" => {
                e.insert(range(130.0));
            }
            "detail" => {
                e.insert(range(match layer {
                    Layer::Vegetation => 900.0,
                    Layer::Furniture => 250.0,
                    _ => 450.0,
                }));
            }
            "base"
                if matches!(
                    layer,
                    Layer::Terrain
                        | Layer::Roads
                        | Layer::Buildings
                        | Layer::Vegetation
                        | Layer::Furniture
                ) =>
            {
                if let Some(c) = collider(&mesh, origin) {
                    e.insert((RigidBody::Static, c));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn scene_data(project: &gmt_core::project::Project) -> SceneData {
    let bbox = project.meta.bbox;
    let (w, h) = bbox.size_m();
    let mut data = SceneData {
        half: [w as f32 / 2.0, h as f32 / 2.0],
        pois: pipeline::pois(project).unwrap_or_default(),
        markers: project.markers().unwrap_or_else(|e| {
            warn!("repères ignorés : {e:#}");
            Vec::new()
        }),
        project: project.meta.name.clone(),
        ..default()
    };
    if let Ok(raw) = std::fs::read(project.path("sources/osm.json"))
        && let Ok(osm) = gmt_core::osm::parse(&raw, &bbox.frame())
    {
        data.roads = osm.roads.into_iter().map(|r| r.pts).collect();
        data.buildings = osm.buildings.into_iter().map(|b| b.outer).collect();
    }
    data
}

fn reload(
    mut commands: Commands,
    mut messages: MessageReader<Reload>,
    session: Res<Session>,
    materials: Res<Materials>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut scene: ResMut<SceneData>,
    chunks: Query<(Entity, &ChunkOf)>,
) {
    let layers: Vec<Layer> = messages.read().flat_map(|r| r.0.clone()).collect();
    if layers.is_empty() {
        return;
    }
    let Some(project) = &session.project else {
        // Projet supprimé : la scène est vidée.
        for (e, _) in &chunks {
            commands.entity(e).despawn();
        }
        *scene = SceneData::default();
        return;
    };
    // Autre projet : on repart d'une scène vide.
    let switched = scene.project != project.meta.name;
    for (e, c) in &chunks {
        if switched || layers.contains(&c.0) {
            commands.entity(e).despawn();
        }
    }
    for layer in layers {
        let dir = project.path(&format!("chunks/{}", layer_name(layer)));
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let cell = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.split_once('_'))
                .and_then(|(x, z)| Some((x.parse().ok()?, z.parse().ok()?)));
            let Some(cell) = cell else { continue };
            let result = std::fs::read(&path).map_err(Into::into).and_then(|data| {
                spawn_chunk(&mut commands, &mut meshes, &materials, layer, cell, &data)
            });
            if let Err(e) = result {
                warn!("chunk {} ignoré : {e}", path.display());
            }
        }
    }
    *scene = scene_data(project);
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> Color {
    let v: [f32; 3] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
    Color::srgb(v[0], v[1], v[2])
}

#[allow(clippy::too_many_arguments)]
fn day_night(
    time: Res<Time>,
    mut session: ResMut<Session>,
    materials: Option<Res<Materials>>,
    mut assets: ResMut<Assets<StandardMaterial>>,
    mut sun: Query<(&mut Transform, &mut DirectionalLight), With<Sun>>,
    mut ambient: ResMut<GlobalAmbientLight>,
    mut clear: ResMut<ClearColor>,
    mut fog: Query<&mut DistanceFog>,
    mut last: Local<f32>,
) {
    if session.time_flows {
        session.time = (session.time + time.delta_secs() * 0.1) % 24.0;
    }
    let hours = session.time;
    // Élévation du soleil : -1 (minuit) à 1 (midi).
    let angle = (hours - 6.0) / 12.0 * std::f32::consts::PI;
    let elevation = angle.sin();
    let day = ((elevation + 0.1) / 0.45).clamp(0.0, 1.0);
    let dusk = (1.0 - elevation.abs() / 0.35).clamp(0.0, 1.0);
    let sky = {
        let base = mix([0.04, 0.06, 0.12], [0.62, 0.77, 0.90], day).to_srgba();
        mix(
            [base.red, base.green, base.blue],
            [0.95, 0.62, 0.45],
            dusk * 0.6,
        )
    };
    clear.0 = sky;
    for mut f in &mut fog {
        f.color = sky;
    }
    for (mut t, mut light) in &mut sun {
        // La nuit, la « lune » reste au-dessus de l'horizon.
        let dir = Vec3::new(angle.cos(), elevation.abs().max(0.12), 0.45).normalize();
        *t = Transform::default().looking_to(-dir, Vec3::Y);
        light.illuminance = 600.0 + 9000.0 * day;
        light.color = if elevation < 0.0 {
            Color::srgb(0.55, 0.65, 0.95)
        } else {
            mix([1.0, 0.95, 0.86], [1.0, 0.6, 0.35], dusk)
        };
    }
    ambient.color = mix([0.45, 0.55, 0.85], [0.85, 0.9, 1.0], day);
    ambient.brightness = 420.0 + 240.0 * day;
    // Fenêtres et lampadaires s'allument au crépuscule.
    let night = 1.0 - day;
    if (night - *last).abs() > 0.01 || materials.as_ref().is_some_and(|m| m.is_added()) {
        *last = night;
        if let Some(mut m) = materials.and_then(|m| assets.get_mut(&m.glow)) {
            m.emissive = LinearRgba::rgb(5.0, 3.2, 1.3) * night * night;
        }
    }
}
