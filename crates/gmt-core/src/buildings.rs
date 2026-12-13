//! Extrusion des empreintes : murs, toits, fenêtres, enseignes.

use crate::mesh::*;
use crate::osm::{P2, Poly};
use crate::style::{Balconies, RoofStyle, StylePack};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Roof {
    Flat,
    Gabled,
    Hipped,
    Pyramidal,
    /// Brisis raide surmonté d'un terrasson (toits de Paris).
    Mansard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Material {
    Plaster,
    Brick,
    Stone,
    Concrete,
    Wood,
    Glass,
    Metal,
}

impl Material {
    pub(crate) fn color_linear(self) -> Color {
        rgb(self.color())
    }

    fn color(self) -> u32 {
        match self {
            Material::Plaster => 0xe8dcc4,
            Material::Brick => 0xb0624a,
            Material::Stone => 0xb9ae9a,
            Material::Concrete => 0xb4b4b0,
            Material::Wood => 0x9a7250,
            Material::Glass => 0x8fb4c8,
            Material::Metal => 0x9aa3ab,
        }
    }
}

/// Corrections décidées par Claude ; les champs absents ne changent rien.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BuildingOverride {
    /// Hauteur totale en mètres (2 à 300).
    pub height: Option<f32>,
    pub roof: Option<Roof>,
    pub material: Option<Material>,
    /// Couleur de façade « #rrggbb ».
    pub color: Option<String>,
    /// Couleur de toit « #rrggbb ».
    pub roof_color: Option<String>,
    /// Texte d'enseigne au-dessus de l'entrée (40 caractères max).
    pub sign: Option<String>,
}

impl BuildingOverride {
    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(h) = self.height {
            anyhow::ensure!(
                (2.0..=300.0).contains(&h),
                "height doit être entre 2 et 300 m"
            );
        }
        for c in [&self.color, &self.roof_color].into_iter().flatten() {
            anyhow::ensure!(
                parse_color(c).is_some(),
                "couleur invalide « {c} » (attendu #rrggbb)"
            );
        }
        if let Some(s) = &self.sign {
            anyhow::ensure!(s.chars().count() <= 40, "sign : 40 caractères max");
        }
        Ok(())
    }

    pub fn merge(&mut self, o: BuildingOverride) {
        self.height = o.height.or(self.height);
        self.roof = o.roof.or(self.roof);
        self.material = o.material.or(self.material);
        self.color = o.color.or(self.color.take());
        self.roof_color = o.roof_color.or(self.roof_color.take());
        self.sign = o.sign.or(self.sign.take());
    }
}

/// Résultat décrit pour le résumé de scène et les POI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Building {
    pub id: String,
    pub kind: String,
    pub name: Option<String>,
    pub height: f32,
    pub height_source: String,
    pub roof: Roof,
    pub center: P2,
    pub base_y: f32,
}

fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    })
}

fn osm_height(p: &Poly, lidar: Option<f32>) -> (f32, &'static str) {
    let num = |k: &str| {
        p.tags
            .get(k)
            .and_then(|v| v.trim().trim_end_matches('m').trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0 && *v < 400.0)
    };
    if let Some(h) = num("height") {
        return (h.max(2.0), "tag height");
    }
    if let Some(h) = lidar {
        return (h, "lidar");
    }
    if let Some(l) = num("building:levels") {
        return (l * 3.0 + 1.0, "tag levels");
    }
    let h = match p.tags.get("building").map(String::as_str) {
        Some("church" | "cathedral") => 16.0,
        Some("garage" | "garages" | "shed" | "roof" | "carport" | "hut") => 3.0,
        Some("industrial" | "warehouse" | "retail" | "supermarket") => 6.0,
        Some("apartments" | "commercial" | "office") => 12.0,
        _ => 6.0 + (hash(&p.id) % 3) as f32,
    };
    (h, "défaut")
}

pub(crate) struct Obb {
    center: P2,
    /// Axe long (unitaire), demi-longueur, demi-largeur.
    axis: P2,
    half_l: f32,
    half_w: f32,
}

/// Rectangle englobant minimal, aligné sur une des arêtes.
fn obb(poly: &[P2]) -> Obb {
    let mut best: Option<(f32, Obb)> = None;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let len = dist(a, b);
        if len < 0.1 {
            continue;
        }
        let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let v = [-u[1], u[0]];
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in poly {
            let q = [p[0] * u[0] + p[1] * u[1], p[0] * v[0] + p[1] * v[1]];
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        let (du, dv) = (hi[0] - lo[0], hi[1] - lo[1]);
        if best.as_ref().is_none_or(|(area, _)| du * dv < *area) {
            let (cu, cv) = ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0);
            let center = [u[0] * cu + v[0] * cv, u[1] * cu + v[1] * cv];
            let (axis, half_l, half_w) = if du >= dv {
                (u, du / 2.0, dv / 2.0)
            } else {
                (v, dv / 2.0, du / 2.0)
            };
            best = Some((
                du * dv,
                Obb {
                    center,
                    axis,
                    half_l,
                    half_w,
                },
            ));
        }
    }
    best.map(|b| b.1).unwrap_or(Obb {
        center: centroid(poly),
        axis: [1.0, 0.0],
        half_l: 1.0,
        half_w: 1.0,
    })
}

fn is_convex(p: &[P2]) -> bool {
    let n = p.len();
    let mut sign = 0.0f32;
    (0..n).all(|i| {
        let (a, b, c) = (p[i], p[(i + 1) % n], p[(i + 2) % n]);
        let z = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
        if z.abs() < 1e-3 {
            return true;
        }
        if sign == 0.0 {
            sign = z.signum();
        }
        z.signum() == sign
    })
}

pub struct Out<'a> {
    pub base: &'a mut Mesh,
    pub detail: &'a mut Mesh,
    /// Petits reliefs, visibles de près seulement.
    pub fine: &'a mut Mesh,
    pub glow: &'a mut Mesh,
}

/// Génère un bâtiment ; `ground` donne l'altitude du terrain.
pub fn build(
    p: &Poly,
    look: &StylePack,
    over: Option<&BuildingOverride>,
    lidar: Option<f32>,
    ground: impl Fn(P2) -> f32,
    out: Out,
) -> Building {
    let seed = hash(&p.id);
    let (mut height, mut source) = osm_height(p, lidar);
    if let Some(h) = over.and_then(|o| o.height) {
        (height, source) = (h, "claude");
    }
    let kind = p
        .tags
        .get("building")
        .cloned()
        .unwrap_or_else(|| "yes".into());
    let church = matches!(kind.as_str(), "church" | "cathedral" | "chapel")
        || p.tags
            .get("amenity")
            .is_some_and(|a| a == "place_of_worship");

    let box_ = obb(&p.outer);
    let area = signed_area(&p.outer).abs();
    let hangar = matches!(
        kind.as_str(),
        "industrial" | "warehouse" | "retail" | "supermarket" | "garages" | "roof"
    );
    let temple = p
        .tags
        .get("religion")
        .is_some_and(|r| r == "buddhist" || r == "shinto");
    // Les petits immeubles d'une zone haussmannienne restent des faubourgs sans balcons.
    let haussmann = look.roof == RoofStyle::Mansard && (13.0..=look.flat_above).contains(&height);
    let max_area = if haussmann { 3000.0 } else { 900.0 };
    let mut roof = over.and_then(|o| o.roof).unwrap_or_else(|| {
        match p.tags.get("roof:shape").map(String::as_str) {
            Some("flat") => Roof::Flat,
            Some("gabled") => Roof::Gabled,
            Some("hipped") => Roof::Hipped,
            Some("pyramidal") => Roof::Pyramidal,
            Some("mansard") => Roof::Mansard,
            _ if church => Roof::Gabled,
            _ if temple => Roof::Hipped,
            _ if hangar || height > look.flat_above || area > max_area => Roof::Flat,
            _ => match look.roof {
                RoofStyle::Flat => Roof::Flat,
                RoofStyle::Hipped => Roof::Hipped,
                RoofStyle::Mansard if haussmann => Roof::Mansard,
                _ if seed.is_multiple_of(3) => Roof::Hipped,
                _ => Roof::Gabled,
            },
        }
    });
    let ring = simplify(&p.outer);
    // Pans de l'emprise et des cours, réduits tant que le contour se replie.
    let mut slopes: Vec<(Vec<P2>, Slope, bool)> = vec![];
    if matches!(roof, Roof::Gabled | Roof::Hipped | Roof::Mansard) {
        let around: f32 = (0..ring.len())
            .map(|i| dist(ring[i], ring[(i + 1) % ring.len()]))
            .sum();
        let widest = if roof == Roof::Mansard { 1.3 } else { 4.5 };
        let mut d = (1.9 * signed_area(&ring).abs() / around.max(1.0)).min(widest);
        if roof == Roof::Gabled && ring.len() == 4 && p.holes.is_empty() {
            slopes.push((ring.clone(), gable(&ring), false));
        }
        // Les cours intérieures ne reçoivent des pans que pour les toits à la Mansart.
        while slopes.is_empty() && d >= 0.5 && (p.holes.is_empty() || roof == Roof::Mansard) {
            let inner = offset(&ring, -d);
            let courts: Option<Vec<_>> = p
                .holes
                .iter()
                .map(|h| {
                    let h = simplify(h);
                    offset(&h, d).map(|top| (h, top))
                })
                .collect();
            if let (Some(top), Some(courts)) = (inner, courts) {
                let slope = |top| Slope {
                    top,
                    run: d,
                    gable: false,
                };
                slopes.push((ring.clone(), slope(top), false));
                slopes.extend(courts.into_iter().map(|(h, top)| (h, slope(top), true)));
            }
            d *= 0.7;
        }
    }
    if matches!(roof, Roof::Gabled | Roof::Hipped | Roof::Mansard) && slopes.is_empty() {
        roof = Roof::Flat;
    }
    if roof == Roof::Pyramidal && (!is_convex(&p.outer) || !p.holes.is_empty()) {
        roof = Roof::Flat;
    }

    let material = over.and_then(|o| o.material);
    let wall = over
        .and_then(|o| o.color.as_deref())
        .or_else(|| p.tags.get("building:colour").map(String::as_str))
        .and_then(parse_color)
        .or_else(|| material.map(|m| rgb(m.color())))
        .unwrap_or_else(|| {
            if church {
                rgb(Material::Stone.color())
            } else if temple {
                rgb(0x9c4a34)
            } else {
                tone(seed >> 3, &look.walls)
            }
        });
    let roof_color = over
        .and_then(|o| o.roof_color.as_deref())
        .or_else(|| p.tags.get("roof:colour").map(String::as_str))
        .and_then(parse_color)
        .unwrap_or_else(|| {
            if roof == Roof::Flat && look.roof != RoofStyle::Flat {
                rgb(0x8d8a85)
            } else {
                tone(seed >> 7, &look.roofs)
            }
        });

    let mut ys: Vec<f32> = p.outer.iter().map(|&q| ground(q)).collect();
    ys.sort_by(f32::total_cmp);
    let base_y = ys[0];
    let floor_y = ys[ys.len() / 2];
    let roof_h = match roof {
        Roof::Flat => 0.0,
        Roof::Mansard => (height * 0.2).clamp(1.8, 3.2),
        _ => {
            let h = (box_.half_w * 0.75 * look.pitch)
                .clamp(0.8, 7.0)
                .min(height * 0.45);
            slopes
                .first()
                .map_or(h, |(_, s, _)| h.min(s.run * 1.2 * look.pitch.max(1.0)))
        }
    };
    let wall_top = floor_y + (height - roof_h).max(2.0);
    let mut style = Style::new(seed, &kind, church, material, wall, p, look);
    if look.balconies == Balconies::Haussmann && !haussmann {
        style.balconies = Balconies::None;
    }

    // Murs extérieurs puis cours intérieures.
    let rings = std::iter::once((&p.outer, false)).chain(p.holes.iter().map(|h| (h, true)));
    for (ring, is_hole) in rings {
        let orient = signed_area(ring).signum() * if is_hole { -1.0 } else { 1.0 };
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let len = dist(a, b);
            if len < 0.05 {
                continue;
            }
            let t = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
            let n = [t[1] * orient, -t[0] * orient];
            let f = Facade { a, t, n };
            // Nuance par pan : les longues emprises se lisent comme plusieurs maisons.
            let tint = shade(wall, 0.95 + (hash_u(seed ^ i as u64) % 11) as f32 / 100.0);
            f.rect(out.base, [0.0, len], [base_y, wall_top], 0.0, tint);
            facade(
                &f,
                len,
                seed ^ (i as u64) << 8,
                [base_y, floor_y, wall_top],
                &style,
                out.detail,
                out.fine,
                out.glow,
            );
        }
    }

    match roof {
        Roof::Flat => {
            for t in triangulate(&p.outer, &p.holes) {
                let v = t.map(|q| [q[0], wall_top, q[1]]);
                out.base.tri(v[0], v[1], v[2], [0.0, 1.0, 0.0], roof_color);
            }
            // Acrotère
            for i in 0..p.outer.len() {
                let (a, b) = (p.outer[i], p.outer[(i + 1) % p.outer.len()]);
                let len = dist(a, b);
                let mid = [(a[0] + b[0]) / 2.0, wall_top, (a[1] + b[1]) / 2.0];
                let rot = -(b[1] - a[1]).atan2(b[0] - a[0]);
                out.detail.boxed(mid, [len, 0.35, 0.25], rot, wall);
            }
            // Édicules techniques sur les grandes terrasses.
            let c = centroid(&p.outer);
            let inside = point_in_polygon(c, &p.outer);
            if look.water_tanks && inside && area > 120.0 && height > 12.0 && seed.is_multiple_of(4)
            {
                let at = [c[0] + 3.0, c[1]];
                for (dx, dz) in [(-0.8, -0.8), (0.8, -0.8), (0.8, 0.8), (-0.8, 0.8)] {
                    out.detail.boxed(
                        [at[0] + dx, wall_top, at[1] + dz],
                        [0.15, 2.0, 0.15],
                        0.0,
                        rgb(0x3a3a3c),
                    );
                }
                out.detail.boxed(
                    [at[0], wall_top + 2.0, at[1]],
                    [2.3, 2.4, 2.3],
                    0.4,
                    rgb(0x7a5537),
                );
                out.detail
                    .cone([at[0], wall_top + 4.4, at[1]], 1.8, 1.0, 8, rgb(0x4c4f54));
            }
            if area > 150.0 && inside {
                out.detail
                    .boxed([c[0], wall_top, c[1]], [2.4, 1.1, 1.6], 0.3, rgb(0x9aa0a4));
            }
        }
        Roof::Pyramidal => {
            let c = centroid(&p.outer);
            let apex = [c[0], wall_top + roof_h, c[1]];
            for i in 0..p.outer.len() {
                let (a, b) = (p.outer[i], p.outer[(i + 1) % p.outer.len()]);
                let facing = [(a[0] + b[0]) / 2.0 - c[0], 1.0, (a[1] + b[1]) / 2.0 - c[1]];
                out.base.tri(
                    [a[0], wall_top, a[1]],
                    [b[0], wall_top, b[1]],
                    apex,
                    facing,
                    roof_color,
                );
            }
        }
        Roof::Gabled | Roof::Hipped | Roof::Mansard => {
            let eaves = if temple { 1.4 } else { look.eaves };
            let roofing = Roofing {
                wall_top,
                roof_h,
                seed,
                wall,
                color: roof_color,
                eaves,
                mansard: roof == Roof::Mansard,
                church,
                chimneys: look.chimneys,
            };
            for (ring, slope, court) in &slopes {
                pitched(
                    ring, slope, *court, &roofing, out.base, out.detail, out.glow,
                );
            }
            // Terrasson, percé par les cours.
            if let Some((_, outer, _)) = slopes.first() {
                let courts: Vec<Vec<P2>> =
                    slopes[1..].iter().map(|(_, s, _)| s.top.clone()).collect();
                for t in triangulate(&outer.top, &courts) {
                    let v = t.map(|q| [q[0], wall_top + roof_h, q[1]]);
                    out.base
                        .tri(v[0], v[1], v[2], [0.0, 1.0, 0.0], shade(roof_color, 0.8));
                }
            }
        }
    }

    if church {
        // Clocher au bout de la nef
        let t = (box_.half_w * 0.9).clamp(2.0, 6.0);
        let x = box_.half_l - t / 2.0;
        let pos = [
            box_.center[0] - box_.axis[0] * x,
            box_.center[1] - box_.axis[1] * x,
        ];
        let rot = -box_.axis[1].atan2(box_.axis[0]);
        let h = height + 8.0;
        out.base.boxed(
            [pos[0], base_y, pos[1]],
            [t, floor_y - base_y + h, t],
            rot,
            wall,
        );
        out.base.cone(
            [pos[0], floor_y + h, pos[1]],
            t * 0.72,
            t * 1.6,
            4,
            roof_color,
        );
    }

    Building {
        id: p.id.clone(),
        kind,
        name: p.tags.get("name").cloned(),
        height,
        height_source: source.into(),
        roof,
        center: centroid(&p.outer),
        base_y: floor_y,
    }
}

fn hash_u(v: u64) -> u64 {
    hash(&v.to_string())
}

/// Couleur dominante (la première) la moitié du temps, variantes sinon.
fn tone(seed: u64, list: &[String]) -> Color {
    let i = if seed.is_multiple_of(2) {
        0
    } else {
        (seed / 2) as usize % list.len()
    };
    list.get(i).and_then(|c| parse_color(c)).unwrap_or([0.5; 3])
}

fn tint(list: &[String], seed: u64) -> Color {
    list.get(seed as usize % list.len().max(1))
        .and_then(|c| parse_color(c))
        .unwrap_or([0.5; 3])
}

fn shade(c: Color, k: f32) -> Color {
    c.map(|v| (v * k).min(1.0))
}

/// Repère d'un mur : `s` le long du mur, `out` vers la rue.
struct Facade {
    a: P2,
    t: P2,
    n: P2,
}

impl Facade {
    fn at(&self, s: f32, y: f32, out: f32) -> P3 {
        [
            self.a[0] + self.t[0] * s + self.n[0] * out,
            y,
            self.a[1] + self.t[1] * s + self.n[1] * out,
        ]
    }

    fn rect(&self, m: &mut Mesh, [s0, s1]: [f32; 2], [y0, y1]: [f32; 2], out: f32, c: Color) {
        m.quad(
            [
                self.at(s0, y0, out),
                self.at(s1, y0, out),
                self.at(s1, y1, out),
                self.at(s0, y1, out),
            ],
            [self.n[0], 0.0, self.n[1]],
            c,
        );
    }

    /// Bandeau en relief : face, dessus et dessous.
    fn ledge(&self, m: &mut Mesh, s: [f32; 2], [y0, y1]: [f32; 2], depth: f32, c: Color) {
        self.rect(m, s, [y0, y1], depth, c);
        for (y, up) in [(y0, -1.0), (y1, 1.0)] {
            m.quad(
                [
                    self.at(s[0], y, 0.0),
                    self.at(s[1], y, 0.0),
                    self.at(s[1], y, depth),
                    self.at(s[0], y, depth),
                ],
                [0.0, up, 0.0],
                c,
            );
        }
    }
}

struct Style {
    tall: bool,
    curtain: bool,
    blind: bool,
    shop: bool,
    shutters: Option<Color>,
    trim: Color,
    plinth: Color,
    window: [f32; 2],
    balconies: Balconies,
    fire_escapes: bool,
    signs: Vec<Color>,
    words: Vec<String>,
}

impl Style {
    fn new(
        seed: u64,
        kind: &str,
        church: bool,
        material: Option<Material>,
        wall: Color,
        p: &Poly,
        look: &StylePack,
    ) -> Self {
        let curtain = material == Some(Material::Glass);
        let home = !church
            && !curtain
            // Pierre choisie explicitement (château, rempart) : pas de volets.
            && material != Some(Material::Stone)
            && matches!(
                kind,
                "yes" | "house" | "residential" | "detached" | "terrace" | "apartments"
            );
        Style {
            tall: church,
            curtain,
            blind: matches!(kind, "garage" | "garages" | "shed" | "roof" | "carport"),
            shop: matches!(kind, "retail" | "commercial") || p.tags.contains_key("shop"),
            shutters: (home && !look.shutters.is_empty() && !hash_u(seed >> 11).is_multiple_of(3))
                .then(|| tint(&look.shutters, seed >> 13)),
            trim: shade(wall, 1.25),
            plinth: shade(rgb(Material::Stone.color()), 0.6),
            window: look.window,
            balconies: if church {
                Balconies::None
            } else {
                look.balconies
            },
            fire_escapes: home && look.fire_escapes,
            signs: if church {
                vec![]
            } else {
                look.signs.iter().filter_map(|c| parse_color(c)).collect()
            },
            words: look
                .words
                .iter()
                .filter(|w| crate::signs::vertical_ok(w))
                .cloned()
                .collect(),
        }
    }
}

/// Fenêtres sobres (sans volets) sur le mur d'un volume.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plain_facade(
    a: P2,
    b: P2,
    n: P2,
    [floor_y, top]: [f32; 2],
    wall: Color,
    material: Option<Material>,
    detail: &mut Mesh,
    fine: &mut Mesh,
    glow: &mut Mesh,
) {
    let len = dist(a, b).max(0.01);
    let f = Facade {
        a,
        t: [(b[0] - a[0]) / len, (b[1] - a[1]) / len],
        n,
    };
    let style = Style {
        tall: false,
        curtain: material == Some(Material::Glass),
        blind: false,
        shop: false,
        shutters: None,
        trim: shade(wall, 1.25),
        plinth: shade(wall, 0.7),
        window: [0.95, 1.5],
        balconies: Balconies::None,
        fire_escapes: false,
        signs: vec![],
        words: vec![],
    };
    let seed = hash_u(u64::from(a[0].to_bits()) ^ u64::from(a[1].to_bits()));
    facade(
        &f,
        len,
        seed,
        [floor_y, floor_y, top],
        &style,
        detail,
        fine,
        glow,
    );
}

/// Soubassement, bandeaux, corniche et fenêtres d'un mur.
#[allow(clippy::too_many_arguments)]
fn facade(
    f: &Facade,
    len: f32,
    seed: u64,
    [base_y, floor_y, top]: [f32; 3],
    st: &Style,
    detail: &mut Mesh,
    fine: &mut Mesh,
    glow: &mut Mesh,
) {
    if len < 0.6 {
        return;
    }
    let full = [0.0, len];
    f.ledge(
        detail,
        [-0.08, len + 0.08],
        [base_y, floor_y + 0.45],
        0.08,
        st.plinth,
    );
    f.ledge(detail, [-0.2, len + 0.2], [top - 0.25, top], 0.2, st.trim);
    if len < 2.2 || st.blind {
        return;
    }
    let spacing = if st.curtain {
        1.6
    } else if st.tall {
        4.5
    } else {
        st.window[0] + 1.65
    };
    let count = (len / spacing).floor().max(1.0) as usize;
    let step = len / count as f32;
    // Étages répartis sur la hauteur du mur (jamais sous 2,75 m) : pas de bande vide sous le toit.
    let height = top - floor_y;
    let mut floors = ((height / 3.0).round() as usize).min(40);
    if floors > 1 && height / (floors as f32) < 2.75 {
        floors -= 1;
    }
    if st.tall {
        floors = 1;
    }
    let storey = height / floors.max(1) as f32;
    if floors > 1 {
        let y = floor_y + storey - 0.05;
        f.ledge(detail, full, [y, y + 0.14], 0.07, st.trim);
    }
    let white = rgb(0xd9d6cc);
    for level in 0..floors {
        let storefront = st.shop && level == 0;
        let ww: f32 = if st.curtain {
            1.4
        } else if storefront {
            (step - 0.5).min(2.2)
        } else if st.tall {
            1.2
        } else {
            st.window[0].min(step - 0.4)
        };
        let (dy, wh) = if st.tall {
            (1.6, ((top - floor_y) * 0.55).max(1.4))
        } else if st.curtain {
            (0.5, 2.4)
        } else if storefront {
            (0.55, 1.95)
        } else if st.balconies == Balconies::None {
            (0.95, st.window[1].min(storey - 1.2))
        } else {
            // Portes-fenêtres quand il y a un balcon.
            (
                storey - 0.45 - st.window[1].min(storey - 0.8),
                st.window[1].min(storey - 0.8),
            )
        };
        let y = floor_y + level as f32 * storey + dy;
        for i in 0..count {
            let s = step * (i as f32 + 0.5);
            let x = [s - ww / 2.0, s + ww / 2.0];
            let grown = |m: f32| [x[0] - m, x[1] + m];
            f.rect(
                detail,
                grown(0.11),
                [y - 0.11, y + wh + 0.11],
                0.02,
                st.trim,
            );
            // Une fenêtre sur trois s'allume la nuit.
            let lit = hash(&format!("{seed}.{level}.{i}")).is_multiple_of(3);
            let (mesh, color) = if lit {
                (&mut *glow, rgb(0x6f8796))
            } else {
                (&mut *detail, rgb(0x35495a))
            };
            f.rect(mesh, x, [y, y + wh], 0.035, color);
            if st.tall {
                // Ogive
                detail.tri(
                    f.at(x[0], y + wh, 0.035),
                    f.at(x[1], y + wh, 0.035),
                    f.at(s, y + wh + ww * 0.7, 0.035),
                    [f.n[0], 0.0, f.n[1]],
                    rgb(0x35495a),
                );
            }
            // Croisillons, appui et linteau
            f.rect(fine, [s - 0.025, s + 0.025], [y, y + wh], 0.05, white);
            f.rect(fine, x, [y + wh * 0.62, y + wh * 0.62 + 0.05], 0.05, white);
            if st.curtain {
                continue;
            }
            f.ledge(fine, grown(0.18), [y - 0.14, y - 0.04], 0.14, st.trim);
            if !st.tall {
                f.ledge(
                    fine,
                    grown(0.14),
                    [y + wh + 0.08, y + wh + 0.22],
                    0.08,
                    st.trim,
                );
            }
            if let Some(c) = st.shutters.filter(|_| !storefront && step > ww + 1.1) {
                let w = ww * 0.45;
                for x0 in [x[0] - w - 0.13, x[1] + 0.13] {
                    f.rect(detail, [x0, x0 + w], [y, y + wh], 0.06, c);
                    f.rect(fine, [x0, x0 + w], [y + 0.3, y + 0.36], 0.07, shade(c, 0.7));
                    f.rect(
                        fine,
                        [x0, x0 + w],
                        [y + wh - 0.36, y + wh - 0.3],
                        0.07,
                        shade(c, 0.7),
                    );
                }
            }
        }
    }
    let balcony = |level: usize| match st.balconies {
        Balconies::None => false,
        Balconies::Haussmann => level == 2 || (level + 1 == floors && level > 2),
        Balconies::Every => level >= 1,
    };
    let iron = rgb(0x2b2d30);
    for level in (1..floors).filter(|&l| balcony(l)) {
        let y = floor_y + level as f32 * storey + 0.35;
        let span = [0.2, len - 0.2];
        f.ledge(detail, span, [y - 0.14, y], 0.65, st.trim);
        if st.balconies == Balconies::Every {
            // Garde-corps contrasté : allège sombre et main courante claire.
            f.rect(detail, span, [y, y + 0.95], 0.65, shade(st.plinth, 0.9));
            f.rect(detail, span, [y + 0.95, y + 1.05], 0.66, st.trim);
        } else {
            f.rect(detail, span, [y + 0.9, y + 0.98], 0.62, iron);
            for k in 0..((len - 0.4) / 0.3) as usize {
                let s = 0.25 + k as f32 * 0.3;
                f.rect(fine, [s, s + 0.05], [y, y + 0.9], 0.62, iron);
            }
        }
    }
    // Escalier de secours sur une façade sur trois.
    if st.fire_escapes && floors > 2 && len > 5.0 && hash_u(seed >> 2).is_multiple_of(3) {
        let (s0, s1) = (len / 2.0 - 1.3, len / 2.0 + 1.3);
        for level in 1..floors {
            let y = floor_y + level as f32 * storey + 0.3;
            f.ledge(detail, [s0, s1], [y - 0.08, y], 0.9, iron);
            f.rect(detail, [s0, s1], [y + 0.85, y + 0.92], 0.9, iron);
            if level + 1 < floors {
                detail.quad(
                    [
                        f.at(s0 + 0.2, y, 0.6),
                        f.at(s0 + 0.55, y, 0.6),
                        f.at(s1 - 0.2, y + storey, 0.6),
                        f.at(s1 - 0.55, y + storey, 0.6),
                    ],
                    [f.n[0], 0.0, f.n[1]],
                    iron,
                );
            }
        }
    }
    // Enseigne verticale lumineuse, écrite de haut en bas.
    if !st.signs.is_empty() && floors > 1 && len > 3.0 && hash_u(seed >> 4).is_multiple_of(3) {
        let color = st.signs[hash_u(seed >> 6) as usize % st.signs.len()];
        let (x, bottom, ceiling) = (len - 0.55, floor_y + 2.8, top - 0.4);
        f.rect(glow, [x - 0.3, x + 0.3], [bottom, ceiling], 0.75, color);
        if !st.words.is_empty() {
            let word = &st.words[hash_u(seed >> 8) as usize % st.words.len()];
            let step = ((ceiling - bottom) / word.chars().count() as f32).min(0.55);
            for (i, c) in word.chars().enumerate() {
                let at = f.at(x, ceiling - step * (i as f32 + 0.5), 0.77);
                let size = [0.45, step * 0.85];
                crate::signs::write(fine, &c.to_string(), at, f.n, size, rgb(0x14161a));
            }
        }
    }
    // Descente de gouttière au coin d'une façade sur trois.
    if len > 4.0 && seed.is_multiple_of(3) {
        f.ledge(
            fine,
            [0.18, 0.28],
            [floor_y, top - 0.2],
            0.12,
            rgb(0x5d6166),
        );
    }
}

/// Retire les points quasi alignés (ils gênent le décalage des toits).
fn simplify(ring: &[P2]) -> Vec<P2> {
    let mut r = ring.to_vec();
    let mut i = 0;
    while r.len() > 4 && i < r.len() {
        let (a, b, c) = (r[(i + r.len() - 1) % r.len()], r[i], r[(i + 1) % r.len()]);
        if dist(b, closest_on_segment(b, a, c)) < 0.3 {
            r.remove(i);
        } else {
            i += 1;
        }
    }
    r
}

fn outward(a: P2, b: P2, orient: f32) -> P2 {
    let len = dist(a, b).max(1e-4);
    [(b[1] - a[1]) / len * orient, -(b[0] - a[0]) / len * orient]
}

fn crosses(a: P2, b: P2, c: P2, d: P2) -> bool {
    let side = |p: P2, q: P2, r: P2| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
}

/// Contour décalé (positif vers l'extérieur), ou rien s'il se replie sur lui-même.
fn offset(ring: &[P2], d: f32) -> Option<Vec<P2>> {
    let n = ring.len();
    let orient = signed_area(ring).signum();
    let out: Vec<P2> = (0..n)
        .map(|i| {
            let (a, b, c) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            let (u, v) = (outward(a, b, orient), outward(b, c, orient));
            let k = d / (1.0 + u[0] * v[0] + u[1] * v[1]).max(0.35);
            [b[0] + (u[0] + v[0]) * k, b[1] + (u[1] + v[1]) * k]
        })
        .collect();
    let ok = (0..n).all(|i| {
        let j = (i + 1) % n;
        let dot = (out[j][0] - out[i][0]) * (ring[j][0] - ring[i][0])
            + (out[j][1] - out[i][1]) * (ring[j][1] - ring[i][1]);
        dot > 0.0 && (i + 2..n).all(|k| !crosses(out[i], out[j], out[k], out[(k + 1) % n]))
    });
    ok.then_some(out)
}

/// Sommet des pans : un point par sommet du contour.
pub(crate) struct Slope {
    pub(crate) top: Vec<P2>,
    run: f32,
    gable: bool,
}

/// Toit à deux pans d'un quadrilatère : le faîtage joint les milieux des petits côtés.
pub(crate) fn gable(r: &[P2]) -> Slope {
    let k = usize::from(dist(r[0], r[1]) > dist(r[1], r[2]));
    let mid = |i: usize| {
        let (a, b) = (r[i % 4], r[(i + 1) % 4]);
        [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]
    };
    let mut top = vec![[0.0; 2]; 4];
    for (end, m) in [(k, mid(k)), (k + 2, mid(k + 2))] {
        top[end % 4] = m;
        top[(end + 1) % 4] = m;
    }
    Slope {
        top,
        run: dist(r[k], r[(k + 1) % 4]) / 2.0,
        gable: true,
    }
}

struct Roofing {
    wall_top: f32,
    roof_h: f32,
    seed: u64,
    wall: Color,
    color: Color,
    eaves: f32,
    mansard: bool,
    church: bool,
    chimneys: u32,
}

/// Pans, pignons, débords, rangs d'ardoises, lucarnes et cheminées d'un contour.
fn pitched(
    ring: &[P2],
    sl: &Slope,
    court: bool,
    r: &Roofing,
    base: &mut Mesh,
    detail: &mut Mesh,
    glow: &mut Mesh,
) {
    let &Roofing {
        wall_top,
        roof_h,
        seed,
        wall,
        color,
        eaves,
        mansard,
        church,
        chimneys,
    } = r;
    let n = ring.len();
    // Autour d'une cour, « dehors » désigne le vide intérieur.
    let side = if court { -1.0 } else { 1.0 };
    let orient = signed_area(ring).signum() * side;
    let eave = offset(ring, eaves * side).unwrap_or_else(|| ring.to_vec());
    let y1 = wall_top + roof_h;
    let p3 = |p: P2, y: f32| [p[0], y, p[1]];
    let lerp = |a: P2, b: P2, k: f32| [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k];
    for i in 0..n {
        let j = (i + 1) % n;
        let out = outward(ring[i], ring[j], orient);
        let (a, b, ta, tb) = (eave[i], eave[j], sl.top[i], sl.top[j]);
        if sl.gable && dist(ta, tb) < 0.01 {
            // Pignon
            base.tri(
                p3(ring[i], wall_top),
                p3(ring[j], wall_top),
                p3(ta, y1),
                [out[0], 0.2, out[1]],
                wall,
            );
            continue;
        }
        let facing = [out[0], 1.0, out[1]];
        let q = [p3(a, wall_top), p3(b, wall_top), p3(tb, y1), p3(ta, y1)];
        base.quad(q, facing, color);
        // Rangs de couverture : une bande sur deux, plus sombre.
        let rows = 7;
        for r in (0..rows).step_by(2) {
            let (k0, k1) = (r as f32 / rows as f32, (r + 1) as f32 / rows as f32);
            let at = |e: P2, t: P2, k: f32| p3(lerp(e, t, k), wall_top + roof_h * k + 0.015);
            detail.quad(
                [at(a, ta, k0), at(b, tb, k0), at(b, tb, k1), at(a, ta, k1)],
                facing,
                shade(color, 0.85),
            );
        }
        // Rive et sous-face du débord
        let under = wall_top - 0.16;
        detail.quad(
            [p3(a, under), p3(b, under), p3(b, wall_top), p3(a, wall_top)],
            [out[0], 0.0, out[1]],
            shade(color, 0.6),
        );
        detail.quad(
            [
                p3(ring[i], under),
                p3(ring[j], under),
                p3(b, under),
                p3(a, under),
            ],
            [0.0, -1.0, 0.0],
            shade(wall, 0.7),
        );
        // Lucarnes sur les longs pans
        let len = dist(a, b);
        let some = mansard || hash_u(seed ^ i as u64).is_multiple_of(3);
        if church || roof_h < 1.8 || len < 5.0 || !some {
            continue;
        }
        let count = ((len - 2.0) / 3.2).floor() as usize;
        for d in 0..count {
            let k = (d as f32 + 1.0) / (count as f32 + 1.0);
            let (e, t) = (lerp(a, b, k), lerp(ta, tb, k));
            // Façade de la lucarne au quart du pan, arrière enfoui dans la toiture.
            let front = lerp(e, t, if mansard { 0.45 } else { 0.25 });
            let depth = (dist(e, t) * 0.5).min(1.6);
            let back = [front[0] - out[0] * depth, front[1] - out[1] * depth];
            let mid = lerp(front, back, 0.5);
            let y = wall_top + roof_h * 0.25 - 0.1;
            let rot = out[0].atan2(out[1]);
            detail.boxed(p3(mid, y), [0.95, 1.0, depth], rot, wall);
            detail.boxed(p3(mid, y + 1.0), [1.2, 0.14, depth + 0.2], rot, color);
            let f = Facade {
                a: front,
                t: [-out[1], out[0]],
                n: out,
            };
            f.rect(glow, [-0.3, 0.3], [y + 0.2, y + 0.85], 0.02, rgb(0x35495a));
        }
    }
    if church || court || chimneys == 0 {
        return;
    }
    // Cheminées près des extrémités du faîtage.
    let c = centroid(&sl.top);
    let rot = -(ring[1][1] - ring[0][1]).atan2(ring[1][0] - ring[0][0]);
    let count = 1 + (hash_u(seed >> 5) % u64::from(chimneys)) as usize;
    for k in 0..count {
        let pos = lerp(sl.top[(k * n / count.max(2)) % n], c, 0.15);
        let y = wall_top + roof_h * 0.4;
        let h = roof_h * 0.6 + 0.9;
        detail.boxed(p3(pos, y), [0.9, h, 0.5], rot, rgb(0x9c6350));
        detail.boxed(p3(pos, y + h), [1.05, 0.12, 0.65], rot, rgb(0xb9ae9a));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(tags: &[(&str, &str)]) -> Poly {
        Poly {
            id: "w1".into(),
            tags: tags
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            outer: vec![[0., 0.], [10., 0.], [10., 8.], [0., 8.]],
            holes: vec![],
        }
    }

    fn run(p: &Poly, o: Option<&BuildingOverride>, lidar: Option<f32>) -> (Building, Mesh) {
        let (mut base, mut detail, mut fine, mut glow) = Default::default();
        let b = build(
            p,
            &StylePack::default(),
            o,
            lidar,
            |_| 0.0,
            Out {
                base: &mut base,
                detail: &mut detail,
                fine: &mut fine,
                glow: &mut glow,
            },
        );
        (b, base)
    }

    fn top(m: &Mesh) -> f32 {
        m.positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max)
    }

    #[test]
    fn height_priority_and_geometry() {
        let p = square(&[("building", "yes"), ("building:levels", "2")]);
        assert_eq!(run(&p, None, None).0.height, 7.0);
        assert_eq!(run(&p, None, Some(9.0)).0.height_source, "lidar");
        let o = BuildingOverride {
            height: Some(20.0),
            roof: Some(Roof::Gabled),
            ..Default::default()
        };
        let (b, m) = run(&p, Some(&o), Some(9.0));
        assert_eq!(b.height, 20.0);
        assert!((top(&m) - 20.0).abs() < 0.01, "{}", top(&m));
    }

    #[test]
    fn walls_face_outward() {
        let p = square(&[("building", "yes"), ("roof:shape", "flat")]);
        let (_, m) = run(&p, None, None);
        for (pos, n) in m
            .positions
            .iter()
            .zip(&m.normals)
            .filter(|(_, n)| n[1].abs() < 0.1)
        {
            assert!(n[0] * (pos[0] - 5.0) + n[2] * (pos[2] - 4.0) > 0.0);
        }
    }

    #[test]
    fn pitched_roof_on_l_shape() {
        let mut p = square(&[("building", "house")]);
        p.outer = vec![
            [0., 0.],
            [16., 0.],
            [16., 7.],
            [7., 7.],
            [7., 14.],
            [0., 14.],
        ];
        let (b, m) = run(&p, None, Some(9.0));
        assert_ne!(b.roof, Roof::Flat);
        assert!((top(&m) - 9.0).abs() < 0.01);
        // Aucun pan ne regarde vers le bas.
        assert!(m.normals.iter().all(|n| n[1] > -0.01));
        assert!(offset(&p.outer, -5.0).is_none());
    }

    #[test]
    fn mansard_roof_reaches_the_height_with_a_courtyard() {
        let mut p = square(&[("building", "apartments")]);
        p.outer = vec![[0., 0.], [24., 0.], [24., 20.], [0., 20.]];
        p.holes = vec![vec![[9., 7.], [15., 7.], [15., 13.], [9., 13.]]];
        let look = crate::style::Preset::Paris.pack();
        let [mut base, mut detail, mut fine, mut glow]: [Mesh; 4] = Default::default();
        let out = Out {
            base: &mut base,
            detail: &mut detail,
            fine: &mut fine,
            glow: &mut glow,
        };
        let b = build(&p, &look, None, Some(20.0), |_| 0.0, out);
        assert_eq!(b.roof, Roof::Mansard);
        assert!((top(&base) - 20.0).abs() < 0.01);
        // La cour reste ouverte.
        assert!(
            !base
                .positions
                .iter()
                .any(|v| v[1] > 19.0 && (v[0] - 12.0).abs() < 1.0)
        );
        // Balcons filants.
        assert!(detail.positions.iter().any(|v| v[2] < -0.5 && v[1] > 5.0));
    }

    #[test]
    fn override_validation() {
        let bad = BuildingOverride {
            color: Some("bleu".into()),
            ..Default::default()
        };
        assert!(bad.validate().is_err());
        assert!(
            BuildingOverride {
                height: Some(1000.0),
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }
}
