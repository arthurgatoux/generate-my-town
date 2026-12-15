//! Terrain, routes, végétation, mobilier et lieux d'intérêt.

use crate::mesh::*;
use crate::osm::{OsmData, P2, Tags, Way};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub const CHUNK: f32 = 128.0;
/// Pas du terrain en mètres.
pub const CELL: f32 = 4.0;

#[derive(Default)]
pub struct Chunk {
    pub base: Mesh,
    /// Masqué au loin (LOD).
    pub detail: Mesh,
    /// Petits reliefs, masqués plus tôt que `detail`.
    pub fine: Mesh,
    /// Émissif la nuit.
    pub glow: Mesh,
}

pub type Chunks = BTreeMap<(i32, i32), Chunk>;

pub fn chunk_at(c: &mut Chunks, p: P2) -> &mut Chunk {
    c.entry(((p[0] / CHUNK).floor() as i32, (p[1] / CHUNK).floor() as i32))
        .or_default()
}

/// Terrain triangulé : la hauteur renvoyée est exactement celle du maillage affiché.
#[derive(Clone)]
pub struct Terrain {
    x0: f32,
    z0: f32,
    nx: usize,
    nz: usize,
    pub h: Vec<f32>,
}

impl Terrain {
    pub fn new(half: [f32; 2], height: impl Fn(P2) -> f32) -> Terrain {
        let n = |h: f32| (2.0 * h / CELL).ceil() as usize + 1;
        let (nx, nz) = (n(half[0]), n(half[1]));
        let (x0, z0) = (-half[0], -half[1]);
        let h = (0..nz)
            .flat_map(|j| (0..nx).map(move |i| [x0 + i as f32 * CELL, z0 + j as f32 * CELL]))
            .map(height)
            .collect();
        Terrain { x0, z0, nx, nz, h }
    }

    pub fn height(&self, p: P2) -> f32 {
        let fx = ((p[0] - self.x0) / CELL).clamp(0.0, (self.nx - 1) as f32);
        let fz = ((p[1] - self.z0) / CELL).clamp(0.0, (self.nz - 1) as f32);
        let (i, j) = (
            (fx as usize).min(self.nx - 2),
            (fz as usize).min(self.nz - 2),
        );
        let (tx, tz) = (fx - i as f32, fz - j as f32);
        let v = |i: usize, j: usize| self.h[j * self.nx + i];
        // Même diagonale que dans `mesh` : (0,0)-(1,1).
        if tx >= tz {
            v(i, j) + (v(i + 1, j) - v(i, j)) * tx + (v(i + 1, j + 1) - v(i + 1, j)) * tz
        } else {
            v(i, j) + (v(i + 1, j + 1) - v(i, j + 1)) * tx + (v(i, j + 1) - v(i, j)) * tz
        }
    }

    pub fn mesh(&self, osm: &OsmData, chunks: &mut Chunks) {
        for j in 0..self.nz - 1 {
            for i in 0..self.nx - 1 {
                let (x, z) = (self.x0 + i as f32 * CELL, self.z0 + j as f32 * CELL);
                let c = [x + CELL / 2.0, z + CELL / 2.0];
                let p = |di: usize, dj: usize| {
                    [
                        x + di as f32 * CELL,
                        self.h[(j + dj) * self.nx + i + di],
                        z + dj as f32 * CELL,
                    ]
                };
                let mut color = ground_color(osm, c);
                // Légère variation pour casser l'aplat.
                let k = 0.94 + 0.12 * (((i * 73 + j * 151) % 17) as f32 / 16.0);
                color = color.map(|v| v * k);
                let m = &mut chunk_at(chunks, c).base;
                m.tri(p(0, 0), p(1, 0), p(1, 1), [0., 1., 0.], color);
                m.tri(p(0, 0), p(1, 1), p(0, 1), [0., 1., 0.], color);
            }
        }
    }
}

fn area_color(t: &Tags) -> Option<u32> {
    let is = |k: &str, v: &[&str]| t.get(k).is_some_and(|x| v.contains(&x.as_str()));
    if is("natural", &["water"]) || is("leisure", &["swimming_pool"]) {
        Some(0x5b8fb0)
    } else if is("landuse", &["forest"]) || is("natural", &["wood", "scrub"]) {
        Some(0x4f6b3c)
    } else if is("leisure", &["park", "garden", "pitch", "playground"])
        || is(
            "landuse",
            &[
                "grass",
                "meadow",
                "village_green",
                "recreation_ground",
                "cemetery",
            ],
        )
        || is("natural", &["grassland"])
    {
        Some(0x7d9a52)
    } else if is("landuse", &["farmland"]) {
        Some(0xa8a061)
    } else if is("amenity", &["parking", "marketplace"]) {
        Some(0x8d8b86)
    } else if is("natural", &["sand", "beach"]) {
        Some(0xd8c795)
    } else {
        None
    }
}

fn ground_color(osm: &OsmData, p: P2) -> Color {
    let hit = osm
        .areas
        .iter()
        .filter_map(|a| Some((area_color(&a.tags)?, a)))
        .filter(|(_, a)| point_in_polygon(p, &a.outer))
        // La plus petite zone l'emporte (bassin dans un parc).
        .min_by(|a, b| {
            signed_area(&a.1.outer)
                .abs()
                .total_cmp(&signed_area(&b.1.outer).abs())
        });
    rgb(hit.map(|h| h.0).unwrap_or(0x97977d))
}

fn road_style(t: &Tags) -> (f32, u32, f32) {
    let kind = t.get("highway").map(String::as_str).unwrap_or("");
    // (largeur, couleur, largeur de trottoir de chaque côté)
    match kind {
        "motorway" | "trunk" => (11.0, 0x4a4b4f, 0.0),
        "primary" | "secondary" => (8.0, 0x505155, 2.0),
        "tertiary" | "residential" | "unclassified" | "living_street" => (5.5, 0x5a5b5f, 1.5),
        "service" => (3.5, 0x66676a, 0.0),
        "pedestrian" => (5.0, 0xb3a995, 0.0),
        "footway" | "path" | "cycleway" | "steps" | "bridleway" => (1.8, 0xa99f8a, 0.0),
        "track" => (3.0, 0x94806a, 0.0),
        _ => (4.0, 0x5a5b5f, 0.0),
    }
}

/// Découpe une polyligne en pas courts pour qu'elle épouse le terrain.
fn densify(pts: &[P2], step: f32) -> Vec<P2> {
    let mut out = Vec::new();
    for w in pts.windows(2) {
        let n = (dist(w[0], w[1]) / step).ceil().max(1.0) as usize;
        for i in 0..n {
            let t = i as f32 / n as f32;
            out.push([
                w[0][0] + (w[1][0] - w[0][0]) * t,
                w[0][1] + (w[1][1] - w[0][1]) * t,
            ]);
        }
    }
    out.extend(pts.last());
    out
}

/// Hauteur du sol (ou du tablier) en un point décalé ; `f` = avancement 0..1 le long de la ligne.
type Height<'a> = &'a dyn Fn(P2, f32) -> f32;

/// Points espacés de `step` avec leur avancement 0..1 le long de la ligne.
fn along(pts: &[P2], step: f32) -> Vec<(P2, f32)> {
    let d = densify(pts, step);
    let mut cum = vec![0.0];
    for w in d.windows(2) {
        cum.push(cum.last().unwrap() + dist(w[0], w[1]));
    }
    let total = cum.last().copied().unwrap_or(0.0).max(1e-6);
    d.into_iter()
        .zip(cum)
        .map(|(p, c)| (p, c / total))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn ribbon(
    pts: &[P2],
    offset: f32,
    width: f32,
    lift: f32,
    color: Color,
    y: Height,
    half: [f32; 2],
    chunks: &mut Chunks,
) {
    let inside = |p: P2| p[0].abs() <= half[0] && p[1].abs() <= half[1];
    for w in along(pts, 2.0).windows(2) {
        let ((a, fa), (b, fb)) = (w[0], w[1]);
        let len = dist(a, b);
        if len < 0.01 || !inside(a) || !inside(b) {
            continue;
        }
        let d = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let n = [-d[1], d[0]];
        // Léger recouvrement pour fermer les angles.
        let (a, b) = (
            [a[0] - d[0] * 0.2, a[1] - d[1] * 0.2],
            [b[0] + d[0] * 0.2, b[1] + d[1] * 0.2],
        );
        let v = |p: P2, f: f32, s: f32| {
            let q = [p[0] + n[0] * (offset + s), p[1] + n[1] * (offset + s)];
            [q[0], y(q, f) + lift, q[1]]
        };
        let h = width / 2.0;
        let m = &mut chunk_at(chunks, w[0].0).base;
        // En deux bandes : suit mieux les dévers.
        for (s0, s1) in [(-h, 0.0), (0.0, h)] {
            m.quad(
                [v(a, fa, s0), v(b, fb, s0), v(b, fb, s1), v(a, fa, s1)],
                [0., 1., 0.],
                color,
            );
        }
    }
}

fn is_bridge(t: &Tags) -> bool {
    t.get("bridge").is_some_and(|v| v != "no")
}

/// Raccorde les tronçons de pont bout à bout (OSM les coupe au moindre changement de tag),
/// pour que le tablier relie les deux rives et pas deux points au milieu de l'eau.
fn bridge_chains<'a>(ways: &[&'a Way]) -> Vec<(Vec<P2>, &'a Tags)> {
    let mut chains: Vec<(Vec<P2>, &Tags)> = ways
        .iter()
        .filter(|w| w.pts.len() >= 2)
        .map(|w| (w.pts.clone(), &w.tags))
        .collect();
    let class = |t: &Tags| t.get("highway").cloned();
    'again: loop {
        for i in 0..chains.len() {
            for j in 0..chains.len() {
                if i == j || class(chains[i].1) != class(chains[j].1) {
                    continue;
                }
                let end = *chains[i].0.last().unwrap();
                let (first, last) = (chains[j].0[0], *chains[j].0.last().unwrap());
                let mut other = chains[j].0.clone();
                // Le bout de i touche un bout de j (j retourné si besoin) ; l'inverse est vu quand i et j sont permutés.
                if end == last {
                    other.reverse();
                } else if end != first {
                    continue;
                }
                let (mut pts, tags) = chains[i].clone();
                pts.extend(other.into_iter().skip(1));
                chains[i] = (pts, tags);
                chains.remove(j);
                continue 'again;
            }
        }
        return chains;
    }
}

/// Dessous du tablier, garde-corps et piles ; `y` donne le dessus du tablier.
fn bridge_body(
    pts: &[P2],
    width: f32,
    y: Height,
    t: &Terrain,
    half: [f32; 2],
    chunks: &mut Chunks,
) {
    const THICK: f32 = 0.9;
    let (concrete, rail) = (rgb(0x9a9890), rgb(0x85837c));
    let inside = |p: P2| p[0].abs() <= half[0] && p[1].abs() <= half[1];
    let hw = width / 2.0;
    for (i, w) in along(pts, 3.0).windows(2).enumerate() {
        let ((a, fa), (b, fb)) = (w[0], w[1]);
        let len = dist(a, b);
        if len < 0.01 || !inside(a) || !inside(b) {
            continue;
        }
        let d = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let n = [-d[1], d[0]];
        let (ya, yb) = (y(a, fa), y(b, fb));
        let at = |p: P2, s: f32, h: f32| [p[0] + n[0] * s, h, p[1] + n[1] * s];
        let m = &mut chunk_at(chunks, a).base;
        m.quad(
            [
                at(a, -hw, ya - THICK),
                at(b, -hw, yb - THICK),
                at(b, hw, yb - THICK),
                at(a, hw, ya - THICK),
            ],
            [0., -1., 0.],
            concrete,
        );
        for (s, face) in [(-hw, [-n[0], 0., -n[1]]), (hw, [n[0], 0., n[1]])] {
            m.quad(
                [
                    at(a, s, ya - THICK),
                    at(b, s, yb - THICK),
                    at(b, s, yb),
                    at(a, s, ya),
                ],
                face,
                concrete,
            );
            let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            let top = ya.min(yb);
            m.boxed(
                at(mid, s - s.signum() * 0.15, top),
                [0.3, 1.0 + (ya - yb).abs(), len + 0.3],
                d[0].atan2(d[1]),
                rail,
            );
        }
        // Une pile toutes les 4 mailles là où le sol est loin sous le tablier.
        let g = t.height(a);
        if i % 4 == 2 && ya - g > 2.0 {
            let base = g - 0.5;
            m.boxed(
                [a[0], base, a[1]],
                [width * 0.7, ya - THICK - base, 1.2],
                d[0].atan2(d[1]) + std::f32::consts::FRAC_PI_2,
                concrete,
            );
        }
    }
}

pub fn roads(osm: &OsmData, t: &Terrain, half: [f32; 2], chunks: &mut Chunks) {
    let (bridges, plain): (Vec<&Way>, Vec<&Way>) = osm
        .roads
        .iter()
        .filter(|r| r.tags.get("tunnel").is_none_or(|v| v == "no"))
        .partition(|r| is_bridge(&r.tags));
    let mut lines: Vec<(Vec<P2>, &Tags, bool)> = plain
        .iter()
        .map(|r| (r.pts.clone(), &r.tags, false))
        .collect();
    lines.extend(
        bridge_chains(&bridges)
            .into_iter()
            .map(|(p, t)| (p, t, true)),
    );
    for (pts, tags, bridge) in lines {
        let Some(&last) = pts.last() else { continue };
        let (w, color, side) = road_style(tags);
        // Les routes larges passent au-dessus des chemins (pas de z-fighting).
        let lift = 0.06 + w * 0.006;
        // Pont : tablier en pente droite entre les deux rives, jamais dans le lit de la rivière.
        let (h0, h1) = (t.height(pts[0]), t.height(last));
        let ground = |q: P2, _| t.height(q);
        let deck = |_: P2, f: f32| h0 + (h1 - h0) * f;
        let y: Height = if bridge { &deck } else { &ground };
        ribbon(&pts, 0.0, w, lift, rgb(color), y, half, chunks);
        if side > 0.0 {
            for s in [-1.0, 1.0] {
                ribbon(
                    &pts,
                    s * (w + side) / 2.0,
                    side,
                    lift + 0.05,
                    rgb(0xb9b5ac),
                    y,
                    half,
                    chunks,
                );
            }
        }
        if w >= 7.0 {
            ribbon(&pts, 0.0, 0.15, lift + 0.02, rgb(0xd8d4c4), y, half, chunks);
        }
        if bridge {
            bridge_body(&pts, w + 2.0 * side, y, t, half, chunks);
        }
    }
    let water = |q: P2, _| t.height(q);
    for r in &osm.waterways {
        let w = if r.tags.get("waterway").is_some_and(|v| v == "river") {
            10.0
        } else {
            2.5
        };
        ribbon(&r.pts, 0.0, w, 0.04, rgb(0x5b8fb0), &water, half, chunks);
    }
}

fn noise(a: i32, b: i32) -> f32 {
    let h = (a.wrapping_mul(374761393) ^ b.wrapping_mul(668265263)).wrapping_mul(1274126177);
    ((h as u32) >> 8) as f32 / (1u32 << 24) as f32
}

fn tree(c: &mut Chunk, p: P2, y: f32) {
    let k = 0.75 + noise(p[0] as i32, p[1] as i32) * 0.7;
    c.base
        .boxed([p[0], y - 0.2, p[1]], [0.3, 2.2 * k, 0.3], k, rgb(0x6b4f36));
    let green = rgb(if k > 1.1 { 0x4f7a3a } else { 0x648c3f });
    c.detail
        .cone([p[0], y + 1.4 * k, p[1]], 1.9 * k, 2.8 * k, 7, green);
    c.detail
        .cone([p[0], y + 2.8 * k, p[1]], 1.4 * k, 2.4 * k, 7, green);
}

pub fn vegetation(osm: &OsmData, t: &Terrain, half: [f32; 2], chunks: &mut Chunks) -> usize {
    let mut n = 0;
    let mut plant = |p: P2, chunks: &mut Chunks| {
        if p[0].abs() <= half[0] && p[1].abs() <= half[1] && n < 6000 {
            tree(chunk_at(chunks, p), p, t.height(p));
            n += 1;
        }
    };
    for p in osm
        .points
        .iter()
        .filter(|p| p.tags.get("natural").is_some_and(|v| v == "tree"))
    {
        plant(p.pos, chunks);
    }
    for a in &osm.areas {
        let spacing = match area_color(&a.tags) {
            Some(0x4f6b3c) => 6.0,
            Some(0x7d9a52) if a.tags.get("leisure").is_some_and(|v| v == "park") => 14.0,
            _ => continue,
        };
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in &a.outer {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]).max(-half[k]);
                hi[k] = hi[k].max(p[k]).min(half[k]);
            }
        }
        let mut x = (lo[0] / spacing).floor() * spacing;
        while x <= hi[0] {
            let mut z = (lo[1] / spacing).floor() * spacing;
            while z <= hi[1] {
                let p = [
                    x + (noise(x as i32, z as i32) - 0.5) * spacing * 0.8,
                    z + (noise(z as i32, x as i32) - 0.5) * spacing * 0.8,
                ];
                if point_in_polygon(p, &a.outer) {
                    plant(p, chunks);
                }
                z += spacing;
            }
            x += spacing;
        }
    }
    n
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PropKind {
    StreetLamp,
    Bench,
    TrashBin,
    Planter,
    Fountain,
    Tree,
    Statue,
    Bollard,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Prop {
    pub kind: PropKind,
    pub lat: f64,
    pub lon: f64,
    /// Degrés, sens horaire depuis le nord.
    #[serde(default)]
    pub rotation_deg: f32,
    /// 0,2 à 5.
    #[serde(default = "one")]
    pub scale: f32,
}

fn one() -> f32 {
    1.0
}

/// Modèle procédural d'un prop : (opaque, émissif).
pub fn prop_mesh(kind: PropKind) -> (Mesh, Mesh) {
    let (mut m, mut g) = (Mesh::default(), Mesh::default());
    let dark = rgb(0x33383d);
    let wood = rgb(0x8a6440);
    match kind {
        PropKind::StreetLamp => {
            m.boxed([0., 0., 0.], [0.14, 4.0, 0.14], 0.0, dark);
            m.cone([0., 4.3, 0.], 0.38, 0.25, 6, dark);
            g.boxed([0., 4.0, 0.], [0.32, 0.32, 0.32], 0.0, rgb(0xffdf9e));
        }
        PropKind::Bench => {
            m.boxed([0., 0.4, 0.], [1.6, 0.08, 0.45], 0.0, wood);
            m.boxed([0., 0.55, -0.2], [1.6, 0.4, 0.06], 0.0, wood);
            for x in [-0.65, 0.65] {
                m.boxed([x, 0., 0.], [0.1, 0.4, 0.4], 0.0, dark);
            }
        }
        PropKind::TrashBin => m.boxed([0., 0., 0.], [0.45, 0.9, 0.45], 0.0, rgb(0x3d5a45)),
        PropKind::Planter => {
            m.boxed([0., 0., 0.], [1.0, 0.5, 1.0], 0.0, rgb(0x9b8a75));
            m.cone([0., 0.5, 0.], 0.45, 0.7, 6, rgb(0x648c3f));
        }
        PropKind::Fountain => {
            m.boxed([0., 0., 0.], [3.0, 0.45, 3.0], 0.0, rgb(0xb9ae9a));
            m.boxed([0., 0.45, 0.], [2.6, 0.05, 2.6], 0.0, rgb(0x5b8fb0));
            m.boxed([0., 0.45, 0.], [0.4, 1.3, 0.4], 0.0, rgb(0xb9ae9a));
        }
        PropKind::Tree => {
            let mut c = Chunk::default();
            tree(&mut c, [0., 0.], 0.0);
            m.append_at(&c.base, [0.; 3], 0.0, 1.0);
            m.append_at(&c.detail, [0.; 3], 0.0, 1.0);
        }
        PropKind::Statue => {
            m.boxed([0., 0., 0.], [1.0, 1.2, 1.0], 0.0, rgb(0xb9ae9a));
            m.boxed([0., 1.2, 0.], [0.45, 1.3, 0.35], 0.0, rgb(0x5d7a6e));
            m.boxed([0., 2.5, 0.], [0.32, 0.32, 0.32], 0.0, rgb(0x5d7a6e));
        }
        PropKind::Bollard => m.boxed([0., 0., 0.], [0.18, 0.9, 0.18], 0.0, dark),
    }
    (m, g)
}

fn osm_prop(t: &Tags) -> Option<PropKind> {
    let v = |k: &str| t.get(k).map(String::as_str);
    match (v("highway"), v("amenity"), v("historic")) {
        (Some("street_lamp"), ..) => Some(PropKind::StreetLamp),
        (_, Some("bench"), _) => Some(PropKind::Bench),
        (_, Some("waste_basket"), _) => Some(PropKind::TrashBin),
        (_, Some("fountain"), _) => Some(PropKind::Fountain),
        (_, _, Some("memorial" | "monument")) => Some(PropKind::Statue),
        _ => None,
    }
}

/// `assets` : modèles Blender optionnels qui remplacent les modèles procéduraux.
pub fn furniture(
    osm: &OsmData,
    extra: &[Prop],
    frame: crate::geo::Frame,
    t: &Terrain,
    half: [f32; 2],
    assets: &HashMap<PropKind, Mesh>,
    chunks: &mut Chunks,
) -> usize {
    let mut items: Vec<(PropKind, P2, f32, f32)> = osm
        .points
        .iter()
        .filter_map(|p| Some((osm_prop(&p.tags)?, p.pos, 0.0, 1.0)))
        .collect();
    // Peu de lampadaires dans OSM : on en ajoute le long des rues habitées.
    if !items.iter().any(|i| i.0 == PropKind::StreetLamp) {
        for r in &osm.roads {
            let (w, _, side) = road_style(&r.tags);
            if side == 0.0 {
                continue;
            }
            for (i, seg) in densify(&r.pts, 30.0).windows(2).enumerate() {
                let len = dist(seg[0], seg[1]).max(0.01);
                let n = [
                    -(seg[1][1] - seg[0][1]) / len,
                    (seg[1][0] - seg[0][0]) / len,
                ];
                let s = if i % 2 == 0 { 1.0 } else { -1.0 } * (w / 2.0 + side);
                items.push((
                    PropKind::StreetLamp,
                    [seg[0][0] + n[0] * s, seg[0][1] + n[1] * s],
                    0.0,
                    1.0,
                ));
            }
        }
    }
    items.extend(extra.iter().map(|p| {
        (
            p.kind,
            frame.to_local(p.lat, p.lon),
            -p.rotation_deg.to_radians(),
            p.scale,
        )
    }));
    let mut n = 0;
    for (kind, p, rot, scale) in items {
        if p[0].abs() > half[0] || p[1].abs() > half[1] {
            continue;
        }
        let (mut mesh, glow) = prop_mesh(kind);
        if let Some(a) = assets.get(&kind) {
            mesh = a.clone();
        }
        let pos = [p[0], t.height(p), p[1]];
        let c = chunk_at(chunks, p);
        c.base.append_at(&mesh, pos, rot, scale);
        c.glow.append_at(&glow, pos, rot, scale);
        n += 1;
    }
    n
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Door {
    pub pos: [f32; 3],
    /// Vers l'extérieur du bâtiment.
    pub normal: [f32; 2],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Poi {
    pub id: String,
    pub name: String,
    pub kind: String,
    /// 3 = monument/service public, 2 = commerce, 1 = autre.
    pub importance: u8,
    pub lat: f64,
    pub lon: f64,
    pub building_id: Option<String>,
    pub door: Door,
    #[serde(default)]
    pub sign: Option<String>,
}

fn poi_kind(t: &Tags) -> Option<(String, u8)> {
    let v = |k: &str| t.get(k).map(String::as_str);
    if let Some(a) = v("amenity") {
        let imp = match a {
            "townhall" | "place_of_worship" | "school" | "library" | "theatre" | "hospital"
            | "post_office" | "police" | "courthouse" | "university" | "college" => 3,
            "restaurant" | "cafe" | "bar" | "pub" | "pharmacy" | "bank" | "cinema"
            | "fast_food" | "community_centre" | "marketplace" => 2,
            "bench" | "waste_basket" | "parking" | "bicycle_parking" | "waste_disposal"
            | "recycling" | "vending_machine" | "parking_entrance" | "post_box" | "telephone"
            | "drinking_water" | "fountain" | "parking_space" | "motorcycle_parking"
            | "shelter" | "clock" | "grit_bin" => return None,
            _ => 1,
        };
        return Some((a.to_owned(), imp));
    }
    if v("railway") == Some("station") {
        return Some(("station".into(), 3));
    }
    if let Some(s) = v("shop") {
        return Some((format!("shop:{s}"), 2));
    }
    if let Some(s) =
        v("tourism").filter(|s| ["museum", "hotel", "attraction", "gallery"].contains(s))
    {
        return Some((s.to_owned(), if s == "hotel" { 2 } else { 3 }));
    }
    if let Some(h) = v("historic").filter(|_| t.contains_key("name")) {
        return Some((format!("historic:{h}"), 2));
    }
    match v("building") {
        Some(b @ ("church" | "cathedral" | "chapel")) => Some((b.to_owned(), 3)),
        _ => None,
    }
}

/// Entrée : point de l'emprise le plus proche d'une rue.
fn door_for(poly: &[P2], osm: &OsmData, t: &Terrain) -> Door {
    let c = centroid(poly);
    let road = osm
        .roads
        .iter()
        .flat_map(|r| r.pts.windows(2))
        .map(|w| closest_on_segment(c, w[0], w[1]))
        .min_by(|a, b| dist(c, *a).total_cmp(&dist(c, *b)))
        .unwrap_or([c[0], c[1] + 100.0]);
    let orient = signed_area(poly).signum();
    let mut best = (f32::MAX, c, [0.0, 1.0]);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let len = dist(a, b);
        if len < 1.2 {
            continue;
        }
        let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let n = [(b[1] - a[1]) / len * orient, -(b[0] - a[0]) / len * orient];
        let d = dist(mid, road);
        if d < best.0 {
            best = (d, mid, n);
        }
    }
    let (_, p, n) = best;
    let out = [p[0] + n[0] * 0.8, p[1] + n[1] * 0.8];
    Door {
        pos: [p[0], t.height(out), p[1]],
        normal: n,
    }
}

pub fn pois(osm: &OsmData, frame: crate::geo::Frame, t: &Terrain, half: [f32; 2]) -> Vec<Poi> {
    let tagged_buildings = osm
        .buildings
        .iter()
        .map(|b| (b.id.clone(), &b.tags, centroid(&b.outer)));
    let tagged_areas = osm
        .areas
        .iter()
        .map(|a| (a.id.clone(), &a.tags, centroid(&a.outer)));
    let points = osm.points.iter().map(|p| (p.id.clone(), &p.tags, p.pos));
    let mut out: Vec<Poi> = tagged_buildings
        .chain(tagged_areas)
        .chain(points)
        .filter(|(_, _, p)| p[0].abs() <= half[0] && p[1].abs() <= half[1])
        .filter_map(|(id, tags, pos)| {
            let (kind, importance) = poi_kind(tags)?;
            let building = osm
                .buildings
                .iter()
                .find(|b| b.id == id || point_in_polygon(pos, &b.outer))
                .or_else(|| {
                    osm.buildings
                        .iter()
                        .map(|b| (dist(centroid(&b.outer), pos), b))
                        .filter(|(d, _)| *d < 15.0)
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .map(|(_, b)| b)
                });
            let door = match building {
                Some(b) => door_for(&b.outer, osm, t),
                None => Door {
                    pos: [pos[0], t.height(pos), pos[1]],
                    normal: [0.0, 1.0],
                },
            };
            let (lat, lon) = frame.to_geo(pos[0], pos[1]);
            let name = tags
                .get("name")
                .cloned()
                .unwrap_or_else(|| kind.replace('_', " "));
            Some(Poi {
                id,
                name,
                kind,
                importance,
                lat,
                lon,
                building_id: building.map(|b| b.id.clone()),
                door,
                sign: None,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.importance
            .cmp(&a.importance)
            .then_with(|| a.name.cmp(&b.name))
    });
    // Le même lieu peut être un nœud et un bâtiment.
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert((p.name.clone(), p.building_id.clone())));
    out
}

/// Portes visibles (cadre + battant) et enseignes.
pub fn doors(pois: &[Poi], chunks: &mut Chunks) {
    for p in pois.iter().filter(|p| p.building_id.is_some()) {
        let n = p.door.normal;
        let rot = n[0].atan2(n[1]);
        let at = |o: f32, y: f32| {
            [
                p.door.pos[0] + n[0] * o,
                p.door.pos[1] + y,
                p.door.pos[2] + n[1] * o,
            ]
        };
        let c = chunk_at(chunks, [p.door.pos[0], p.door.pos[2]]);
        c.base
            .boxed(at(0.02, 0.0), [1.5, 2.5, 0.1], rot, rgb(0xefe6d2));
        c.base
            .boxed(at(0.06, 0.0), [1.2, 2.3, 0.1], rot, rgb(0x6e3f2e));
        // Pas de panneau vide au-dessus d'un lieu sans nom.
        if p.importance >= 2 && (p.sign.is_some() || crate::signs::named(p)) {
            let color = rgb(if p.importance == 3 {
                0x2f4a78
            } else {
                0x2f6b55
            });
            c.base.boxed(at(0.1, 2.65), [2.4, 0.55, 0.12], rot, color);
        }
        if [
            "shop",
            "restaurant",
            "bar",
            "cafe",
            "fast_food",
            "bakery",
            "pharmacy",
        ]
        .iter()
        .any(|k| p.kind.starts_with(k))
        {
            // Vitrines de part et d'autre de la porte, et store banne.
            let t = [n[1], -n[0]];
            let side = |x: f32, o: f32, y: f32| {
                let q = at(o, y);
                [q[0] + t[0] * x, q[1], q[2] + t[1] * x]
            };
            let awning = [0x7a2e2a, 0x2c4a3e, 0x2a3f5f, 0xc28a2c]
                [p.id.bytes().map(usize::from).sum::<usize>() % 4];
            for x in [-1.25, 1.25] {
                c.detail
                    .boxed(side(x, 0.12, 0.1), [1.0, 2.15, 0.1], rot, rgb(0x2b2f33));
                c.glow
                    .boxed(side(x, 0.15, 0.55), [0.86, 1.6, 0.08], rot, rgb(0x5d7686));
            }
            c.detail.quad(
                [
                    side(-1.8, 0.05, 2.45),
                    side(1.8, 0.05, 2.45),
                    side(1.8, 0.85, 2.15),
                    side(-1.8, 0.85, 2.15),
                ],
                [n[0], 1.0, n[1]],
                rgb(awning),
            );
        }
        c.glow
            .boxed(at(0.25, 2.45), [0.18, 0.12, 0.18], rot, rgb(0xffdf9e));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::Frame;

    fn fixture() -> OsmData {
        crate::osm::parse(
            include_bytes!("../tests/fixtures/osm_small.json"),
            &Frame {
                lat0: 48.0,
                lon0: 1.0,
            },
        )
        .unwrap()
    }

    #[test]
    fn terrain_height_matches_mesh() {
        let t = Terrain::new([20.0, 20.0], |p| (p[0] * 0.3).sin() * 2.0 + p[1] * 0.1);
        let mut chunks = Chunks::new();
        t.mesh(&OsmData::default(), &mut chunks);
        for c in chunks.values() {
            for tri in c.base.positions.chunks(3) {
                let m: [f32; 3] =
                    std::array::from_fn(|k| (tri[0][k] + tri[1][k] + tri[2][k]) / 3.0);
                assert!((t.height([m[0], m[2]]) - m[1]).abs() < 0.01);
            }
        }
    }

    #[test]
    fn pois_from_fixture_with_doors_on_street_side() {
        let osm = fixture();
        let t = Terrain::new([100.0, 100.0], |_| 0.0);
        let pois = pois(
            &osm,
            Frame {
                lat0: 48.0,
                lon0: 1.0,
            },
            &t,
            [100.0, 100.0],
        );
        let names: Vec<_> = pois.iter().map(|p| p.name.as_str()).collect();
        assert!(
            names.contains(&"Mairie")
                && names.contains(&"Boulangerie")
                && names.contains(&"Église")
        );
        let mairie = pois.iter().find(|p| p.name == "Mairie").unwrap();
        // La rue est au sud-est... en z = +10 (fixture : y OSM = -10 m).
        assert!(mairie.door.normal[1] > 0.9, "{:?}", mairie.door.normal);
        assert_eq!(
            pois.iter()
                .find(|p| p.name == "Boulangerie")
                .unwrap()
                .building_id
                .as_deref(),
            Some("w1")
        );
    }

    #[test]
    fn layers_produce_geometry_inside_bounds() {
        let osm = fixture();
        let t = Terrain::new([100.0, 100.0], |_| 0.0);
        let mut c = Chunks::new();
        roads(&osm, &t, [100.0, 100.0], &mut c);
        assert!(vegetation(&osm, &t, [100.0, 100.0], &mut c) >= 1);
        let extra = [Prop {
            kind: PropKind::Bench,
            lat: 48.0,
            lon: 1.0,
            rotation_deg: 90.0,
            scale: 1.0,
        }];
        assert_eq!(
            furniture(
                &osm,
                &extra,
                Frame {
                    lat0: 48.0,
                    lon0: 1.0
                },
                &t,
                [100.0, 100.0],
                &HashMap::new(),
                &mut c
            ),
            2
        );
        assert!(c.values().any(|c| !c.base.is_empty()));
    }

    #[test]
    fn bridge_deck_spans_the_river() {
        // Vallée de 10 m de profondeur au milieu ; la route la franchit en pont.
        let valley = |p: P2| if p[0].abs() < 10.0 { -10.0 } else { 0.0 };
        let t = Terrain::new([60.0, 20.0], valley);
        let way = |bridge: bool| {
            let mut tags = Tags::new();
            tags.insert("highway".into(), "residential".into());
            if bridge {
                tags.insert("bridge".into(), "yes".into());
            }
            // Deux tronçons : le raccord est au milieu de l'eau.
            [
                Way {
                    tags: tags.clone(),
                    pts: vec![[-40.0, 0.0], [0.0, 0.0]],
                },
                Way {
                    tags,
                    pts: vec![[0.0, 0.0], [40.0, 0.0]],
                },
            ]
        };
        let road_y = |bridge: bool| {
            let osm = OsmData {
                roads: way(bridge).into(),
                ..Default::default()
            };
            let mut c = Chunks::new();
            roads(&osm, &t, [60.0, 20.0], &mut c);
            let color = rgb(0x5a5b5f);
            c.values()
                .flat_map(|c| c.base.positions.iter().zip(&c.base.colors))
                .filter(|(p, col)| **col == color && p[0].abs() < 5.0)
                .map(|(p, _)| p[1])
                .fold(f32::MAX, f32::min)
        };
        assert!(road_y(false) < -5.0);
        assert!(road_y(true) > -1.0);
    }
}
