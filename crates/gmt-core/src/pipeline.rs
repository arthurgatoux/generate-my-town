//! Pipeline en couches : sources en cache, chaque couche relançable seule.

use crate::buildings::{self, Building, Out};
use crate::config::{self, Config};
use crate::elevation::{self, Grid};
use crate::geo::Frame;
use crate::ipc::Layer;
use crate::layers::{self, Chunks, Poi, PropKind, Terrain};
use crate::mesh::{Mesh, point_in_polygon};
use crate::osm::{self, OsmData, Poly};
use crate::parts;
use crate::project::{Project, read_json, write_atomic, write_json};
use crate::signs;
use crate::{glb, lidar};
use anyhow::Context;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

pub const LAYERS: [Layer; 6] = [
    Layer::Terrain,
    Layer::Buildings,
    Layer::Roads,
    Layer::Vegetation,
    Layer::Furniture,
    Layer::Pois,
];

pub fn layer_name(l: Layer) -> &'static str {
    match l {
        Layer::All => "all",
        Layer::Terrain => "terrain",
        Layer::Buildings => "buildings",
        Layer::Roads => "roads",
        Layer::Vegetation => "vegetation",
        Layer::Furniture => "furniture",
        Layer::Pois => "pois",
    }
}

/// Modèles exportés par Blender : ceux du projet (`<projet>/blender/`), sinon les globaux (`assets/`).
fn blender_assets(p: &Project) -> HashMap<PropKind, Mesh> {
    [
        (PropKind::StreetLamp, "street_lamp"),
        (PropKind::Bench, "bench"),
        (PropKind::Tree, "tree"),
    ]
    .into_iter()
    .filter_map(|(kind, name)| {
        let file = format!("{name}.glb");
        let data = std::fs::read(p.path("blender").join(&file))
            .or_else(|_| std::fs::read(config::home().join("assets").join(&file)))
            .ok()?;
        let mut mesh = Mesh::default();
        for (_, m) in glb::read(&data).ok()? {
            mesh.append_at(&m, [0.0; 3], 0.0, 1.0);
        }
        (!mesh.is_empty()).then_some((kind, mesh))
    })
    .collect()
}

struct Ctx {
    frame: Frame,
    half: [f32; 2],
    osm: OsmData,
    terrain: Terrain,
    dem: Grid,
}

fn load(p: &Project, refresh: bool, progress: &dyn Fn(&str)) -> anyhow::Result<Ctx> {
    let bbox = p.meta.bbox;
    let frame = bbox.frame();
    let (w, h) = bbox.size_m();
    let half = [w as f32 / 2.0, h as f32 / 2.0];

    let osm_path = p.path("sources/osm.json");
    // La requête est notée à côté du cache : si elle change (nouvelles données), on retélécharge.
    let query_path = p.path("sources/osm.query");
    let query = osm::query(&bbox);
    let outdated = std::fs::read_to_string(&query_path).map_or(true, |q| q != query);
    if refresh || outdated || !osm_path.exists() {
        progress("Téléchargement OpenStreetMap…");
        // Ne pas mettre en cache une réponse invalide.
        let fresh = osm::download(&bbox).and_then(|d| osm::parse(&d, &frame).map(|_| d));
        match fresh {
            Ok(data) => {
                write_atomic(&osm_path, &data)?;
                write_atomic(&query_path, query.as_bytes())?;
            }
            // Hors ligne : l'ancien cache reste utilisable.
            Err(e) if !refresh && osm_path.exists() => {
                progress(&format!("OpenStreetMap indisponible, cache conservé : {e}"));
            }
            Err(e) => return Err(e),
        }
    }
    let osm = osm::parse(&std::fs::read(&osm_path)?, &frame)?;

    let dem_path = p.path("sources/dem.json");
    if refresh || !dem_path.exists() {
        progress("Téléchargement de l'élévation…");
        let cache = config::home().join("tiles/dem");
        let grid = bbox
            .in_france()
            .then(|| elevation::ign(&bbox, elevation::IGN_DEM, 4.0))
            .and_then(Result::ok)
            .map_or_else(|| elevation::copernicus(&bbox, &cache), Ok);
        match grid {
            Ok(g) => write_json(&dem_path, &g)?,
            // Pas de cache : un nouvel essai aura lieu à la prochaine génération.
            Err(e) => progress(&format!("Élévation indisponible, terrain plat ({e})")),
        }
    }
    let dem: Grid = read_json(&dem_path).unwrap_or_else(|_| Grid::flat(bbox));
    let base = dem.min();
    let terrain = Terrain::new(half, |q| {
        let (lat, lon) = frame.to_geo(q[0], q[1]);
        dem.sample(lat, lon) - base
    });
    Ok(Ctx {
        frame,
        half,
        osm,
        terrain,
        dem,
    })
}

/// Hauteurs mesurées : nuages LAS/LAZ du projet, sinon MNH IGN LiDAR HD.
fn measured_heights(
    p: &Project,
    cfg: &Config,
    ctx: &Ctx,
    refresh: bool,
    progress: &dyn Fn(&str),
) -> HashMap<String, f32> {
    let bbox = p.meta.bbox;
    let dir = p.path("sources/lidar");
    let _ = std::fs::create_dir_all(&dir);
    if cfg.lidar_download && !bbox.in_france() && lidar::files(&dir).is_empty() {
        progress("Téléchargement LiDAR USGS 3DEP (long)…");
        if let Err(e) = lidar::download_usgs(&bbox, &dir) {
            progress(&format!("LiDAR USGS indisponible : {e}"));
        }
    }
    let mut out = HashMap::new();
    if bbox.in_france() {
        let path = p.path("sources/mnh.json");
        if refresh || !path.exists() {
            progress("Téléchargement des hauteurs LiDAR HD (IGN)…");
            match elevation::ign(&bbox, elevation::IGN_MNH, 1.0) {
                Ok(g) => {
                    let _ = write_json(&path, &g);
                }
                Err(e) => progress(&format!("LiDAR HD indisponible : {e}")),
            }
        }
        if let Ok(mnh) = read_json::<Grid>(&path) {
            out.extend(mnh_heights(&mnh, ctx.frame, &ctx.osm.buildings));
        }
    }
    match lidar::building_heights(&dir, &bbox, &ctx.osm.buildings) {
        Ok(h) => out.extend(h),
        Err(e) => progress(&format!("Fichier LiDAR ignoré : {e}")),
    }
    out
}

/// 80ᵉ centile du modèle de hauteur (MNH) à l'intérieur de chaque emprise.
fn mnh_heights(mnh: &Grid, frame: Frame, buildings: &[Poly]) -> HashMap<String, f32> {
    buildings
        .iter()
        .filter_map(|b| {
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for q in &b.outer {
                for k in 0..2 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
            let mut v = Vec::new();
            let mut x = lo[0];
            while x <= hi[0] {
                let mut z = lo[1];
                while z <= hi[1] {
                    if point_in_polygon([x, z], &b.outer) {
                        let (lat, lon) = frame.to_geo(x, z);
                        v.push(mnh.sample(lat, lon));
                    }
                    z += 1.0;
                }
                x += 1.0;
            }
            v.sort_by(f32::total_cmp);
            let h = *v.get((v.len().max(1) - 1) * 4 / 5)?;
            // En dessous de 2,5 m : bâtiment absent du LiDAR (récent ou démoli).
            (v.len() >= 6 && h > 2.5).then(|| (b.id.clone(), h))
        })
        .collect()
}

fn write_chunks(p: &Project, layer: &str, chunks: &Chunks) -> anyhow::Result<usize> {
    let tmp = p.path(&format!("chunks/.{layer}.tmp"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    let mut tris = 0;
    for ((x, z), c) in chunks {
        let nodes = [
            ("base", &c.base),
            ("detail", &c.detail),
            ("fine", &c.fine),
            ("glow", &c.glow),
        ];
        tris += nodes
            .iter()
            .map(|(_, m)| m.indices.len() / 3)
            .sum::<usize>();
        let data = glb::write(&nodes);
        std::fs::write(tmp.join(format!("{x}_{z}.glb")), data)?;
    }
    let dir = p.path(&format!("chunks/{layer}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(tmp, dir)?;
    Ok(tris)
}

fn is_tower(p: &crate::osm::Poly) -> bool {
    p.tags.get("man_made").is_some_and(|v| v == "tower")
}

fn out(c: &mut layers::Chunk) -> Out<'_> {
    Out {
        base: &mut c.base,
        detail: &mut c.detail,
        fine: &mut c.fine,
        glow: &mut c.glow,
    }
}

fn build_layer(
    p: &Project,
    cfg: &Config,
    ctx: &Ctx,
    layer: Layer,
    refresh: bool,
    progress: &dyn Fn(&str),
) -> anyhow::Result<Value> {
    let name = layer_name(layer);
    let mut chunks = Chunks::new();
    let mut stats = match layer {
        Layer::All => unreachable!("développé par generate"),
        Layer::Terrain => {
            ctx.terrain.mesh(&ctx.osm, &mut chunks);
            json!({ "elevation_source": ctx.dem.source })
        }
        Layer::Buildings => {
            let measured = measured_heights(p, cfg, ctx, refresh, progress);
            let overrides = p.overrides()?;
            let mut look = p.style()?;
            if look.words.is_empty() {
                let (lat, lon) = p.meta.bbox.center();
                look.words = signs::lang(lat, lon)
                    .words
                    .iter()
                    .map(|w| w.to_string())
                    .collect();
            }
            let models = p.landmarks()?;
            let hidden: std::collections::HashSet<&str> = models
                .values()
                .flat_map(|m| m.hide.iter().map(String::as_str))
                .collect();
            let inside =
                |q: [f32; 2]| q[0].abs() <= ctx.half[0] + 20.0 && q[1].abs() <= ctx.half[1] + 20.0;
            let mut used = std::collections::HashSet::new();
            // Sous une tour, le LiDAR mesure la tour et non le bâtiment au sol.
            let towers: Vec<_> = ctx.osm.buildings.iter().filter(|b| is_tower(b)).collect();
            let list: Vec<Building> = ctx
                .osm
                .buildings
                .iter()
                .filter(|b| inside(crate::mesh::centroid(&b.outer)))
                .map(|b| {
                    let c = layers::chunk_at(&mut chunks, crate::mesh::centroid(&b.outer));
                    let over = overrides.get(&b.id);
                    let (found, covers) = parts::inside(b, &ctx.osm.parts);
                    let found: Vec<_> = found
                        .into_iter()
                        .filter(|q| used.insert(q.id.clone()))
                        .collect();
                    // Priorité : modèle de Claude, volumes OSM, puis bloc générique.
                    let model = models.get(&b.id);
                    let hide = hidden.contains(b.id.as_str());
                    // Hauteur ou toit imposés par Claude : il reprend la main sur le bloc entier.
                    let detailed =
                        covers && over.is_none_or(|o| o.height.is_none() && o.roof.is_none());
                    // Un modèle qui « complète » laisse le rendu automatique en place.
                    let replaces = model.is_some_and(|m| !m.keep_existing);
                    let replaced = replaces || hide || detailed;
                    // Le bloc remplacé est généré à vide : il garde sa fiche (POI, nom, id).
                    let mut unused = layers::Chunk::default();
                    let target = if replaced { &mut unused } else { &mut *c };
                    let mut info = buildings::build(
                        b,
                        &look,
                        over,
                        measured.get(&b.id).copied().filter(|_| {
                            let c = crate::mesh::centroid(&b.outer);
                            is_tower(b) || !towers.iter().any(|t| parts::in_bounds(c, &t.outer))
                        }),
                        |q| ctx.terrain.height(q),
                        out(target),
                    );
                    if !replaces && !hide && (detailed || !covers) {
                        let site = parts::Site::new(Some(b), info.base_y, over);
                        // La hauteur annoncée est celle du point le plus haut dessiné.
                        info.height = info.height.max(parts::top(&found));
                        for q in found {
                            parts::build(q, site, out(c));
                        }
                    }
                    if let Some(m) = model {
                        let anchor = crate::mesh::centroid(&b.outer);
                        for v in &m.volumes {
                            let site = parts::Site {
                                ground: info.base_y,
                                over: None,
                                lattice: v.lattice,
                                church: !v.windows,
                            };
                            parts::build(&v.to_part(anchor), site, out(c));
                        }
                        info.height = if replaces {
                            m.height()
                        } else {
                            info.height.max(m.height())
                        };
                        info.height_source = "claude".into();
                    }
                    info
                })
                .collect();
            // Volumes sans emprise englobante.
            for q in ctx.osm.parts.iter().filter(|q| !used.contains(&q.id)) {
                let center = crate::mesh::centroid(&q.outer);
                if inside(center) {
                    let site = parts::Site::new(None, ctx.terrain.height(center), None);
                    parts::build(q, site, out(layers::chunk_at(&mut chunks, center)));
                }
            }
            write_json(&p.path("layers/buildings_list.json"), &list)?;
            json!({ "buildings": list.len(), "measured_by_lidar": list.iter().filter(|b| b.height_source == "lidar").count() })
        }
        Layer::Roads => {
            layers::roads(&ctx.osm, &ctx.terrain, ctx.half, &mut chunks);
            json!({ "ways": ctx.osm.roads.len() })
        }
        Layer::Vegetation => {
            json!({ "trees": layers::vegetation(&ctx.osm, &ctx.terrain, ctx.half, &mut chunks) })
        }
        Layer::Furniture => {
            let n = layers::furniture(
                &ctx.osm,
                &p.props()?,
                ctx.frame,
                &ctx.terrain,
                ctx.half,
                &blender_assets(p),
                &mut chunks,
            );
            json!({ "props": n })
        }
        Layer::Pois => {
            let overrides = p.overrides()?;
            let mut pois = layers::pois(&ctx.osm, ctx.frame, &ctx.terrain, ctx.half);
            for poi in &mut pois {
                poi.sign = poi
                    .building_id
                    .as_ref()
                    .and_then(|b| overrides.get(b)?.sign.clone());
            }
            // Pas de porte plantée au milieu du parvis d'une tour ni dans un monument remodelé.
            let models = p.landmarks()?;
            let replaced = |id: &str| {
                models.get(id).is_some_and(|m| !m.keep_existing)
                    || models.values().any(|m| m.hide.iter().any(|h| h == id))
                    || ctx.osm.buildings.iter().any(|b| b.id == id && is_tower(b))
            };
            let doors: Vec<_> = pois
                .iter()
                .filter(|poi| !poi.building_id.as_deref().is_some_and(replaced))
                .cloned()
                .collect();
            layers::doors(&doors, &mut chunks);
            signs::shops(&doors, &mut chunks);
            let (lat, lon) = p.meta.bbox.center();
            let lang = signs::lang(lat, lon);
            let mut words = p.style()?.words;
            if words.is_empty() {
                words = lang.words.iter().map(|w| w.to_string()).collect();
            }
            signs::streets(&ctx.osm, &ctx.terrain, ctx.half, &lang, &words, &mut chunks);
            write_json(&p.path("layers/pois_list.json"), &pois)?;
            json!({ "pois": pois.len() })
        }
    };
    stats["triangles"] = json!(write_chunks(p, name, &chunks)?);
    stats["chunks"] = json!(chunks.len());
    write_json(&p.path(&format!("layers/{name}.json")), &stats)?;
    Ok(stats)
}

/// Génère une couche (ou toutes) ; renvoie les statistiques par couche.
pub fn generate(
    p: &Project,
    cfg: &Config,
    layer: Layer,
    refresh: bool,
    progress: &dyn Fn(&str),
) -> anyhow::Result<BTreeMap<String, Value>> {
    let ctx = load(p, refresh, progress)?;
    let todo: Vec<Layer> = if layer == Layer::All {
        LAYERS.to_vec()
    } else {
        vec![layer]
    };
    let mut out = BTreeMap::new();
    for l in todo {
        progress(&format!("Génération : {}…", layer_name(l)));
        out.insert(
            layer_name(l).to_owned(),
            build_layer(p, cfg, &ctx, l, refresh, progress)?,
        );
    }
    Ok(out)
}

pub fn generated_layers(p: &Project) -> Vec<&'static str> {
    LAYERS
        .iter()
        .map(|&l| layer_name(l))
        .filter(|n| p.path(&format!("layers/{n}.json")).exists())
        .collect()
}

pub fn pois(p: &Project) -> anyhow::Result<Vec<Poi>> {
    read_json(&p.path("layers/pois_list.json"))
        .map_err(|_| anyhow::anyhow!("aucun POI : générer d'abord la couche « pois »"))
}

pub fn poi(p: &Project, id: &str) -> anyhow::Result<Poi> {
    pois(p)?
        .into_iter()
        .find(|x| x.id == id)
        .ok_or_else(|| anyhow::anyhow!("POI inconnu « {id} » (voir list_points_of_interest)"))
}

pub fn buildings_list(p: &Project) -> anyhow::Result<Vec<Building>> {
    read_json(&p.path("layers/buildings_list.json"))
        .map_err(|_| anyhow::anyhow!("aucun bâtiment : générer d'abord la couche « buildings »"))
}

fn osm_data(p: &Project) -> anyhow::Result<OsmData> {
    let raw = std::fs::read(p.path("sources/osm.json"))
        .context("générer la zone avant (generate_layer layer=all)")?;
    osm::parse(&raw, &p.meta.bbox.frame())
}

/// Intérêt patrimonial d'un bâtiment, d'après ses tags et les lieux qu'il contient.
fn interest(tags: &crate::osm::Tags, inside: &[&Poi], height: f32, area: f32) -> u32 {
    let has = |k: &str| u32::from(tags.contains_key(k));
    let is = |k: &str, v: &[&str]| u32::from(tags.get(k).is_some_and(|x| v.contains(&x.as_str())));
    let famous = [
        "historic",
        "museum",
        "attraction",
        "place_of_worship",
        "townhall",
        "theatre",
        "castle",
        "monument",
    ];
    let visits = inside
        .iter()
        .filter(|p| famous.iter().any(|f| p.kind.contains(f)))
        .count() as u32;
    3 * has("historic")
        + 3 * has("heritage")
        + 2 * (has("wikidata") | has("wikipedia"))
        + 2 * (has("tourism") | has("man_made"))
        + 2 * is("amenity", &["place_of_worship", "townhall", "theatre"])
        + 2 * is(
            "building",
            &[
                "church",
                "cathedral",
                "chapel",
                "castle",
                "tower",
                "train_station",
                "museum",
            ],
        )
        + has("name")
        // Plusieurs lieux à visiter dans un même bâtiment : monument, même sans tag.
        + 3 * visits.min(4)
        + u32::from(height > 25.0)
        + u32::from(area > 2000.0)
}

/// Bâtiments que Claude devrait modéliser, les plus emblématiques d'abord.
pub fn landmark_candidates(p: &Project) -> anyhow::Result<Value> {
    let data = osm_data(p)?;
    let pois = pois(p)?;
    let models = p.landmarks()?;
    let frame = p.meta.bbox.frame();
    let mut found: Vec<(u32, Value)> = buildings_list(p)?
        .iter()
        .filter_map(|b| {
            let poly = data.buildings.iter().find(|q| q.id == b.id)?;
            let inside: Vec<&Poi> = pois
                .iter()
                .filter(|x| x.building_id.as_deref() == Some(&b.id))
                .collect();
            let area = crate::mesh::signed_area(&poly.outer).abs();
            let score = interest(&poly.tags, &inside, b.height, area);
            if score < 3 {
                return None;
            }
            let places: Vec<&str> = inside.iter().map(|x| x.name.as_str()).take(6).collect();
            let (lat, lon) = frame.to_geo(b.center[0], b.center[1]);
            Some((
                score,
                json!({
                    "id": b.id, "name": b.name, "places_inside": places, "score": score,
                    "lat": lat, "lon": lon, "height": b.height,
                    "modeled": models.contains_key(&b.id),
                    "detailed_in_osm": parts::inside(poly, &data.parts).1,
                }),
            ))
        })
        .collect();
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    found.truncate(25);
    Ok(Value::Array(found.into_iter().map(|(_, v)| v).collect()))
}

/// Emprise et contexte d'un bâtiment, dans le repère attendu par `model_landmark`.
pub fn building_info(p: &Project, id: &str) -> anyhow::Result<Value> {
    let data = osm_data(p)?;
    let poly = data
        .buildings
        .iter()
        .find(|b| b.id == id)
        .with_context(|| format!("bâtiment inconnu « {id} » (voir list_landmarks)"))?;
    let c = crate::mesh::centroid(&poly.outer);
    let round = |v: f32| (f64::from(v) * 10.0).round() / 10.0;
    let local = |q: &[f32; 2]| [round(q[0] - c[0]), round(c[1] - q[1])];
    let touches = |q: [f32; 2]| {
        (0..poly.outer.len()).any(|i| {
            let (a, b) = (poly.outer[i], poly.outer[(i + 1) % poly.outer.len()]);
            crate::mesh::dist(q, crate::mesh::closest_on_segment(q, a, b)) < 1.0
        })
    };
    let near: Vec<&str> = data
        .buildings
        .iter()
        .filter(|o| o.id != poly.id && o.outer.iter().any(|&q| touches(q)))
        .map(|o| o.id.as_str())
        .take(30)
        .collect();
    let places: Vec<String> = pois(p)?
        .into_iter()
        .filter(|x| x.building_id.as_deref() == Some(id))
        .map(|x| x.name)
        .collect();
    let (lat, lon) = p.meta.bbox.frame().to_geo(c[0], c[1]);
    let current = buildings_list(p)?.into_iter().find(|b| b.id == id);
    Ok(json!({
        "id": id, "lat": lat, "lon": lon, "tags": poly.tags, "places_inside": places,
        "footprint_east_north_m": poly.outer.iter().map(local).collect::<Vec<_>>(),
        "courtyards_east_north_m": poly.holes.iter()
            .map(|h| h.iter().map(local).collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        "height": current.map(|b| (b.height, b.height_source)),
        "touching_buildings": near,
        "current_model": p.landmarks()?.get(id),
    }))
}

/// Centre, sol, hauteur et rayon d'un bâtiment, pour le cadrer en entier.
pub fn building_extent(p: &Project, id: &str) -> anyhow::Result<([f32; 2], f32, f32, f32)> {
    let data = osm_data(p)?;
    let b = buildings_list(p)?
        .into_iter()
        .find(|b| b.id == id)
        .with_context(|| format!("bâtiment inconnu « {id} »"))?;
    let radius = data
        .buildings
        .iter()
        .find(|q| q.id == id)
        .map_or(10.0, |q| {
            q.outer
                .iter()
                .map(|&v| crate::mesh::dist(v, b.center))
                .fold(0.0, f32::max)
        });
    Ok((b.center, b.base_y, b.height, radius))
}

pub fn summary(p: &Project) -> anyhow::Result<Value> {
    let count = |it: &mut dyn Iterator<Item = String>| {
        let mut m = BTreeMap::<String, usize>::new();
        for k in it {
            *m.entry(k).or_default() += 1;
        }
        m
    };
    let b = buildings_list(p).unwrap_or_default();
    let pois = pois(p).unwrap_or_default();
    let layers: BTreeMap<_, Value> = generated_layers(p)
        .into_iter()
        .map(|n| {
            (
                n,
                read_json(&p.path(&format!("layers/{n}.json"))).unwrap_or(Value::Null),
            )
        })
        .collect();
    Ok(json!({
        "bbox": p.meta.bbox,
        "area_km2": p.meta.bbox.area_km2(),
        "layers": layers,
        "buildings_total": b.len(),
        "buildings_by_kind": count(&mut b.iter().map(|b| b.kind.clone())),
        "height_sources": count(&mut b.iter().map(|b| b.height_source.clone())),
        "pois_total": pois.len(),
        "pois_by_kind": count(&mut pois.iter().map(|p| p.kind.clone())),
        "overrides": p.overrides()?.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buildings::BuildingOverride;
    use crate::geo::BBox;

    #[test]
    fn mnh_percentile_inside_footprint() {
        let bbox = BBox {
            south: 48.0,
            west: 1.0,
            north: 48.001,
            east: 1.0015,
        };
        let mnh = Grid {
            bbox,
            nx: 2,
            ny: 2,
            source: String::new(),
            values: vec![8.0; 4],
        };
        let poly = Poly {
            id: "w1".into(),
            tags: Default::default(),
            outer: vec![[0., 0.], [8., 0.], [8., 8.], [0., 8.]],
            holes: vec![],
        };
        assert_eq!(mnh_heights(&mnh, bbox.frame(), &[poly])["w1"], 8.0);
    }

    /// Pipeline complet hors ligne, à partir de sources déjà en cache.
    #[test]
    fn full_pipeline_from_cached_sources() {
        let root = std::env::temp_dir().join(format!("gmt-pipe-{}", std::process::id()));
        // Hors de France : pas de MNH à télécharger.
        let bbox = BBox {
            south: 47.999,
            west: 0.999,
            north: 48.001,
            east: 1.001,
        };
        let bbox = BBox {
            south: bbox.south + 10.0,
            west: bbox.west + 20.0,
            north: bbox.north + 10.0,
            east: bbox.east + 20.0,
        };
        let p = Project::create(&root, "t", bbox).unwrap();
        let osm =
            String::from_utf8(include_bytes!("../tests/fixtures/osm_small.json").to_vec()).unwrap();
        // Recaler la fixture (48°N 1°E) sur la zone du test.
        let mut v: Value = serde_json::from_str(&osm).unwrap();
        fn shift(v: &mut Value) {
            match v {
                Value::Object(o) => {
                    for (k, val) in o.iter_mut() {
                        match k.as_str() {
                            "lat" => *val = json!(val.as_f64().unwrap() + 10.0),
                            "lon" => *val = json!(val.as_f64().unwrap() + 20.0),
                            _ => shift(val),
                        }
                    }
                }
                Value::Array(a) => a.iter_mut().for_each(shift),
                _ => {}
            }
        }
        shift(&mut v);
        write_json(&p.path("sources/osm.json"), &v).unwrap();
        write_atomic(
            &p.path("sources/osm.query"),
            osm::query(&p.meta.bbox).as_bytes(),
        )
        .unwrap();
        write_json(&p.path("sources/dem.json"), &Grid::flat(bbox)).unwrap();
        let cfg = Config::default();
        let stats = generate(&p, &cfg, Layer::All, false, &|_| {}).unwrap();
        assert_eq!(stats.len(), 6);
        assert_eq!(buildings_list(&p).unwrap().len(), 3);
        let chunk = std::fs::read_dir(p.path("chunks/buildings"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        assert!(
            !glb::read(&std::fs::read(chunk.path()).unwrap())
                .unwrap()
                .is_empty()
        );

        // Relancer une seule couche applique les corrections.
        p.set_override(
            "w1",
            BuildingOverride {
                height: Some(25.0),
                sign: Some("Hôtel de ville".into()),
                ..Default::default()
            },
        )
        .unwrap();
        generate(&p, &cfg, Layer::Buildings, false, &|_| {}).unwrap();
        generate(&p, &cfg, Layer::Pois, false, &|_| {}).unwrap();
        assert_eq!(
            buildings_list(&p)
                .unwrap()
                .iter()
                .find(|b| b.id == "w1")
                .unwrap()
                .height,
            25.0
        );
        assert!(
            pois(&p)
                .unwrap()
                .iter()
                .any(|x| x.sign.as_deref() == Some("Hôtel de ville"))
        );
        assert_eq!(summary(&p).unwrap()["overrides"], 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
