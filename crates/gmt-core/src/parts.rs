//! Monuments détaillés dans OSM : volumes `building:part` (Simple 3D Buildings).

use crate::buildings::{self, BuildingOverride, Material};
use crate::mesh::*;
use crate::osm::{P2, Poly};

/// Point dans le rectangle englobant de l'anneau.
pub fn in_bounds(p: P2, ring: &[P2]) -> bool {
    (0..2).all(|i| ring.iter().any(|q| q[i] < p[i]) && ring.iter().any(|q| q[i] > p[i]))
}

/// Volumes qui composent l'emprise ; `true` s'ils la remplacent (assez couvrants).
pub fn inside<'a>(outline: &Poly, parts: &'a [Poly]) -> (Vec<&'a Poly>, bool) {
    // Les pieds d'une tour débordent de son emprise : son rectangle englobant suffit.
    let tower = outline.tags.get("man_made").is_some_and(|v| v == "tower");
    let found: Vec<&Poly> = parts
        .iter()
        // Le centre d'un volume arqué peut tomber hors de l'emprise : on vote aussi par sommets.
        .filter(|p| {
            let c = centroid(&p.outer);
            let near = |q: &P2| [q[0] + (c[0] - q[0]) * 0.05, q[1] + (c[1] - q[1]) * 0.05];
            let votes = p
                .outer
                .iter()
                .filter(|q| point_in_polygon(near(q), &outline.outer))
                .count();
            let boxed = tower && in_bounds(c, &outline.outer);
            boxed || point_in_polygon(c, &outline.outer) || votes * 2 > p.outer.len()
        })
        .collect();
    let covered: f32 = found.iter().map(|p| signed_area(&p.outer).abs()).sum();
    // Un simple détail (auvent, tourelle) ne doit pas faire disparaître le bâtiment.
    let replaces = covered >= 0.5 * signed_area(&outline.outer).abs();
    (found, replaces)
}

/// Point le plus haut d'un ensemble de volumes, depuis le sol.
pub fn top(parts: &[&Poly]) -> f32 {
    parts
        .iter()
        .filter_map(|p| number(p, "height"))
        .fold(0.0, f32::max)
}

/// Contexte commun aux volumes d'un même monument.
#[derive(Clone, Copy)]
pub struct Site<'a> {
    /// Altitude du sol, identique pour tous les volumes.
    pub ground: f32,
    pub over: Option<&'a BuildingOverride>,
    /// Tour métallique ajourée : poutres au lieu de faces pleines.
    pub lattice: bool,
    /// Lieu de culte : pas de rangées de fenêtres d'habitation.
    pub church: bool,
}

impl<'a> Site<'a> {
    pub fn new(outline: Option<&Poly>, ground: f32, over: Option<&'a BuildingOverride>) -> Self {
        let tag = |k: &str| outline.and_then(|p| p.tags.get(k)).map(String::as_str);
        Site {
            ground,
            over,
            lattice: tag("tower:construction") == Some("lattice"),
            // Culte, statues et mémoriaux : pas de fenêtres d'immeuble.
            church: tag("artwork_type").is_some()
                || tag("memorial").is_some()
                || tag("amenity") == Some("place_of_worship")
                || matches!(tag("building"), Some("church" | "cathedral" | "chapel")),
        }
    }
}

fn number(p: &Poly, key: &str) -> Option<f32> {
    p.tags
        .get(key)
        .and_then(|v| v.trim().trim_end_matches('m').trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && (0.0..1000.0).contains(v))
}

/// `roof:direction` : azimut vers lequel le pan descend, en degrés ou en lettres.
fn bearing(v: &str) -> Option<f32> {
    const NAMES: [&str; 16] = [
        "N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW",
        "NW", "NNW",
    ];
    v.parse().ok().or_else(|| {
        NAMES
            .iter()
            .position(|n| n.eq_ignore_ascii_case(v))
            .map(|i| i as f32 * 22.5)
    })
}

fn material(p: &Poly, key: &str) -> Option<Material> {
    Some(match p.tags.get(key)?.as_str() {
        "steel" | "iron" | "metal" | "copper" => Material::Metal,
        "glass" => Material::Glass,
        "stone" | "sandstone" | "limestone" | "marble" => Material::Stone,
        "brick" => Material::Brick,
        "concrete" => Material::Concrete,
        "wood" => Material::Wood,
        "plaster" => Material::Plaster,
        _ => return None,
    })
}

/// Face pleine, ou poutres en croix vues des deux côtés pour les treillis.
struct Surface {
    lattice: bool,
    color: Color,
}

impl Surface {
    /// Quadrilatère quelconque (les deux bords peuvent être confondus).
    fn quad(&self, m: &mut Mesh, q: [P3; 4], facing: P3) {
        if !self.lattice {
            return m.quad(q, facing, self.color);
        }
        let lerp =
            |a: P3, b: P3, k: f32| -> P3 { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k) };
        let len = |a: P3, b: P3| (0..3).map(|i| (b[i] - a[i]).powi(2)).sum::<f32>().sqrt();
        let cells = |l: f32| ((l / 5.0).ceil() as usize).clamp(1, 24);
        let nu = cells(len(q[0], q[1]).max(len(q[3], q[2])));
        let nv = cells(len(q[0], q[3]).max(len(q[1], q[2])));
        let at = |u: usize, v: usize| {
            let (u, v) = (u as f32 / nu as f32, v as f32 / nv as f32);
            lerp(lerp(q[0], q[1], u), lerp(q[3], q[2], u), v)
        };
        for u in 0..nu {
            for v in 0..nv {
                let (a, b, c, d) = (at(u, v), at(u + 1, v), at(u + 1, v + 1), at(u, v + 1));
                for (p, r) in [(a, c), (b, d), (a, b), (a, d)] {
                    beam(m, p, r, facing, self.color);
                }
            }
        }
        beam(m, q[1], q[2], facing, self.color);
        beam(m, q[3], q[2], facing, self.color);
    }
}

/// Poutre plate dans le plan de normale `facing`, visible des deux côtés.
fn beam(m: &mut Mesh, a: P3, b: P3, facing: P3, color: Color) {
    let d: P3 = std::array::from_fn(|i| b[i] - a[i]);
    let w = [
        d[1] * facing[2] - d[2] * facing[1],
        d[2] * facing[0] - d[0] * facing[2],
        d[0] * facing[1] - d[1] * facing[0],
    ];
    let l = w.iter().map(|v| v * v).sum::<f32>().sqrt();
    if l < 1e-6 {
        return;
    }
    let off = |p: P3, k: f32| -> P3 { std::array::from_fn(|i| p[i] + w[i] / l * k) };
    let q = [off(a, -0.4), off(b, -0.4), off(b, 0.4), off(a, 0.4)];
    m.quad(q, facing, color);
    m.quad(q, facing.map(|v| -v), color);
}

/// Profil (échelle vers le centre, hauteur relative) des toits de révolution.
fn profile(shape: &str) -> Option<&'static [(f32, f32)]> {
    Some(match shape {
        "pyramidal" | "cone" => &[(1.0, 0.0), (0.0, 1.0)],
        "dome" => &[
            (1.0, 0.0),
            (0.92, 0.38),
            (0.71, 0.71),
            (0.38, 0.92),
            (0.0, 1.0),
        ],
        "onion" => &[
            (1.0, 0.0),
            (1.25, 0.2),
            (1.1, 0.45),
            (0.45, 0.75),
            (0.0, 1.0),
        ],
        "hipped" | "gabled" | "mansard" => &[(1.0, 0.0), (0.15, 1.0)],
        _ => return None,
    })
}

/// Génère un volume ; `detail` et `glow` ne servent qu'aux façades ordinaires.
pub fn build(p: &Poly, site: Site, out: buildings::Out) {
    let shape = p.tags.get("roof:shape").map_or("flat", String::as_str);
    let height = number(p, "height")
        .or_else(|| number(p, "building:levels").map(|l| l * 3.0))
        .unwrap_or(3.0);
    let min = number(p, "min_height")
        .or_else(|| number(p, "building:min_level").map(|l| l * 3.0))
        .unwrap_or(0.0)
        .min(height);
    let skillion = shape == "skillion";
    let revolved = profile(shape);
    let roof_h = if shape == "flat" {
        0.0
    } else {
        number(p, "roof:height")
            .or_else(|| number(p, "roof:levels").map(|l| l * 3.0))
            .unwrap_or_else(|| (signed_area(&p.outer).abs().sqrt() * 0.35).min(height - min))
            .min(height - min)
    };
    let mat = site
        .over
        .and_then(|o| o.material)
        .or_else(|| material(p, "building:material"));
    let tag_color = |k: &str| p.tags.get(k).and_then(|v| parse_color(v));
    let wall = site
        .over
        .and_then(|o| o.color.as_deref())
        .and_then(parse_color)
        .or_else(|| tag_color("building:colour"))
        .unwrap_or_else(|| mat.unwrap_or(Material::Stone).color_linear());
    let roof_color = site
        .over
        .and_then(|o| o.roof_color.as_deref())
        .and_then(parse_color)
        .or_else(|| tag_color("roof:colour"))
        .or_else(|| material(p, "roof:material").map(Material::color_linear))
        .unwrap_or(wall);

    let metal = matches!(mat, Some(Material::Metal));
    // Les plateformes restent pleines ; seuls les volumes hauts sont ajourés.
    let lattice = site.lattice && height - min > 8.0;
    let side = Surface {
        lattice,
        color: wall,
    };
    let top = Surface {
        lattice,
        color: roof_color,
    };
    let y0 = site.ground + min;
    let eave = site.ground + height - roof_h;
    let p3 = |q: P2, y: f32| [q[0], y, q[1]];

    // Pan incliné : hauteur de chaque point selon la direction de descente.
    let down = p
        .tags
        .get("roof:direction")
        .and_then(|v| bearing(v))
        .unwrap_or(0.0)
        .to_radians();
    let t = |q: P2| q[0] * down.sin() - q[1] * down.cos();
    let (tmin, tmax) = p.outer.iter().fold((f32::MAX, f32::MIN), |(a, b), &q| {
        (a.min(t(q)), b.max(t(q)))
    });
    let y_at = |q: P2| {
        if skillion {
            eave + roof_h * (tmax - t(q)) / (tmax - tmin).max(0.01)
        } else {
            eave
        }
    };

    let roof_only = p.tags.get("building:part").is_some_and(|v| v == "roof");
    let windows = !site.church && !site.lattice && !metal && !roof_only && !skillion;
    let rings = std::iter::once((&p.outer, 1.0)).chain(p.holes.iter().map(|h| (h, -1.0)));
    for (ring, inner) in rings {
        let orient = signed_area(ring).signum() * inner;
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let len = dist(a, b);
            if len < 0.05 || roof_only || (y_at(a) - y0).max(y_at(b) - y0) < 0.05 {
                continue;
            }
            let n = [(b[1] - a[1]) / len * orient, -(b[0] - a[0]) / len * orient];
            side.quad(
                out.base,
                [p3(a, y0), p3(b, y0), p3(b, y_at(b)), p3(a, y_at(a))],
                [n[0], 0.0, n[1]],
            );
            if windows && eave - y0 >= 3.0 {
                buildings::plain_facade(
                    a,
                    b,
                    n,
                    [y0, eave],
                    wall,
                    mat,
                    out.detail,
                    out.fine,
                    out.glow,
                );
            }
        }
    }

    // Sous-face des volumes suspendus.
    if min > 0.5 && !lattice {
        for tri in triangulate(&p.outer, &p.holes) {
            let v = tri.map(|q| p3(q, if roof_only { eave - 0.3 } else { y0 }));
            out.base.tri(v[0], v[1], v[2], [0.0, -1.0, 0.0], wall);
        }
    }

    let ridge = (shape == "gabled" && p.outer.len() == 4 && roof_h > 0.0)
        .then(|| buildings::gable(&p.outer).top);
    match revolved {
        _ if ridge.is_some() => {
            let ridge = ridge.unwrap_or_default();
            let c = centroid(&p.outer);
            for i in 0..4 {
                let j = (i + 1) % 4;
                let (a, b) = (p.outer[i], p.outer[j]);
                let d = [(a[0] + b[0]) / 2.0 - c[0], (a[1] + b[1]) / 2.0 - c[1]];
                let (ta, tb) = (p3(ridge[i], eave + roof_h), p3(ridge[j], eave + roof_h));
                if dist(ridge[i], ridge[j]) < 0.01 {
                    // Pignon
                    out.base
                        .tri(p3(a, eave), p3(b, eave), ta, [d[0], 0.0, d[1]], wall);
                } else {
                    top.quad(
                        out.base,
                        [p3(a, eave), p3(b, eave), tb, ta],
                        [d[0], 1.0, d[1]],
                    );
                }
            }
        }
        Some(rings) if p.holes.is_empty() && roof_h > 0.0 => {
            let c = centroid(&p.outer);
            let at = |q: P2, (s, h): (f32, f32)| {
                p3(
                    [c[0] + (q[0] - c[0]) * s, c[1] + (q[1] - c[1]) * s],
                    eave + roof_h * h,
                )
            };
            for i in 0..p.outer.len() {
                let (a, b) = (p.outer[i], p.outer[(i + 1) % p.outer.len()]);
                let facing = [(a[0] + b[0]) / 2.0 - c[0], 0.5, (a[1] + b[1]) / 2.0 - c[1]];
                for w in rings.windows(2) {
                    top.quad(
                        out.base,
                        [at(a, w[0]), at(b, w[0]), at(b, w[1]), at(a, w[1])],
                        facing,
                    );
                }
            }
        }
        // Grand pan ajouré : découpé en carreaux pour laisser voir à travers.
        _ if lattice && skillion => {
            let lo = p
                .outer
                .iter()
                .fold([f32::MAX; 2], |m, q| [m[0].min(q[0]), m[1].min(q[1])]);
            let hi = p
                .outer
                .iter()
                .fold([f32::MIN; 2], |m, q| [m[0].max(q[0]), m[1].max(q[1])]);
            const CELL: f32 = 3.0;
            let mut x = lo[0];
            while x < hi[0] {
                let mut z = lo[1];
                while z < hi[1] {
                    if point_in_polygon([x + CELL / 2.0, z + CELL / 2.0], &p.outer) {
                        let c = [[x, z], [x + CELL, z], [x + CELL, z + CELL], [x, z + CELL]]
                            .map(|q| p3(q, y_at(q).min(eave + roof_h)));
                        for (a, b) in [(0, 2), (1, 3), (0, 1), (0, 3)] {
                            beam(out.base, c[a], c[b], [0.0, 1.0, 0.0], roof_color);
                        }
                    }
                    z += CELL;
                }
                x += CELL;
            }
            // Rive continue : dessine la courbe des arches.
            for i in 0..p.outer.len() {
                let (a, b) = (p.outer[i], p.outer[(i + 1) % p.outer.len()]);
                beam(
                    out.base,
                    p3(a, y_at(a)),
                    p3(b, y_at(b)),
                    [0.0, 1.0, 0.0],
                    roof_color,
                );
                beam(
                    out.base,
                    p3(a, y_at(a) - 1.2),
                    p3(b, y_at(b) - 1.2),
                    [0.0, 1.0, 0.0],
                    roof_color,
                );
            }
        }
        _ => {
            for tri in triangulate(&p.outer, &p.holes) {
                let v = tri.map(|q| p3(q, y_at(q)));
                out.base.tri(v[0], v[1], v[2], [0.0, 1.0, 0.0], roof_color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(tags: &[(&str, &str)]) -> Poly {
        Poly {
            id: "w2".into(),
            tags: tags
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            outer: vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.]],
            holes: vec![],
        }
    }

    fn mesh(p: &Poly, site: Site) -> Mesh {
        let [mut base, mut detail, mut fine, mut glow]: [Mesh; 4] = Default::default();
        build(
            p,
            site,
            buildings::Out {
                base: &mut base,
                detail: &mut detail,
                fine: &mut fine,
                glow: &mut glow,
            },
        );
        base
    }

    fn span(m: &Mesh) -> (f32, f32) {
        m.positions
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p[1]), b.max(p[1])))
    }

    #[test]
    fn min_height_and_roofs() {
        let site = Site::new(None, 2.0, None);
        let dome = part(&[
            ("height", "30"),
            ("min_height", "20"),
            ("roof:shape", "dome"),
            ("roof:height", "6"),
        ]);
        assert_eq!(span(&mesh(&dome, site)), (22.0, 32.0));
    }

    #[test]
    fn skillion_slopes_down_toward_its_direction() {
        // Descend vers le nord : le point haut est au sud (z maximal).
        let p = part(&[
            ("height", "50"),
            ("min_height", "4"),
            ("roof:shape", "skillion"),
            ("roof:height", "46"),
            ("roof:direction", "N"),
        ]);
        let m = mesh(&p, Site::new(None, 0.0, None));
        let highest = |z: f32| {
            m.positions
                .iter()
                .filter(|p| (p[2] - z).abs() < 0.01)
                .map(|p| p[1])
                .fold(f32::MIN, f32::max)
        };
        assert!((highest(10.0) - 50.0).abs() < 0.01);
        assert!((highest(0.0) - 4.0).abs() < 0.01);
    }

    #[test]
    fn small_part_keeps_the_outline() {
        let outline = part(&[]);
        let mut small = part(&[]);
        small.outer = vec![[1., 1.], [2., 1.], [2., 2.]];
        assert!(!inside(&outline, &[small]).1);
        assert!(inside(&outline, &[part(&[])]).1);
    }
}
