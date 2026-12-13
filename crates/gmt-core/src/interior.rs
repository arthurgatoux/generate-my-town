//! Intérieurs : Claude fournit un plan (pièces, portes, meubles), l'app le construit.

use crate::mesh::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Room {
    pub name: String,
    /// Coin nord-ouest en mètres (x vers l'est, y vers le sud).
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub d: f32,
    /// « #rrggbb »
    pub floor_color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InnerDoor {
    /// Centre de l'ouverture, posé sur un mur.
    pub x: f32,
    pub y: f32,
    #[serde(default = "door_width")]
    pub width: f32,
}

fn door_width() -> f32 {
    1.2
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FurnitureKind {
    Table,
    Chair,
    Counter,
    Shelf,
    Bed,
    Sofa,
    Desk,
    Pew,
    Altar,
    Bench,
    Plant,
    Lamp,
    Cabinet,
    Blackboard,
    Stage,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Furniture {
    pub kind: FurnitureKind,
    pub x: f32,
    pub y: f32,
    /// Degrés, sens horaire.
    #[serde(default)]
    pub rotation_deg: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InteriorPlan {
    /// Ambiance libre : « boulangerie ancienne », « mairie »…
    pub style: String,
    /// Hauteur sous plafond (2,4 à 15 m).
    #[serde(default = "height")]
    pub height: f32,
    pub wall_color: Option<String>,
    pub rooms: Vec<Room>,
    #[serde(default)]
    pub doors: Vec<InnerDoor>,
    #[serde(default)]
    pub furniture: Vec<Furniture>,
    /// Porte vers la rue : point sur un mur extérieur [x, y].
    pub entrance: [f32; 2],
}

fn height() -> f32 {
    3.0
}

const EPS: f32 = 0.2;

impl InteriorPlan {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            (2.4..=15.0).contains(&self.height),
            "height doit être entre 2,4 et 15"
        );
        anyhow::ensure!(
            (1..=30).contains(&self.rooms.len()),
            "rooms : 1 à 30 pièces"
        );
        anyhow::ensure!(
            self.doors.len() <= 60 && self.furniture.len() <= 300,
            "trop de portes (60) ou de meubles (300)"
        );
        for r in &self.rooms {
            anyhow::ensure!(
                [r.x, r.y].iter().all(|v| v.abs() <= 100.0)
                    && (1.5..=60.0).contains(&r.w)
                    && (1.5..=60.0).contains(&r.d),
                "pièce « {} » : w et d entre 1,5 et 60 m, x et y entre -100 et 100",
                r.name
            );
        }
        for c in self
            .rooms
            .iter()
            .filter_map(|r| r.floor_color.as_ref())
            .chain(self.wall_color.as_ref())
        {
            anyhow::ensure!(parse_color(c).is_some(), "couleur invalide « {c} »");
        }
        for d in &self.doors {
            anyhow::ensure!(
                (0.8..=4.0).contains(&d.width),
                "largeur de porte entre 0,8 et 4 m"
            );
            anyhow::ensure!(
                self.on_wall(d.x, d.y),
                "porte ({}, {}) hors d'un mur",
                d.x,
                d.y
            );
        }
        let [ex, ey] = self.entrance;
        anyhow::ensure!(
            self.on_wall(ex, ey),
            "entrance ({ex}, {ey}) doit être sur un mur"
        );
        for f in &self.furniture {
            anyhow::ensure!(
                self.rooms
                    .iter()
                    .any(|r| f.x >= r.x && f.x <= r.x + r.w && f.y >= r.y && f.y <= r.y + r.d),
                "meuble {:?} ({}, {}) hors de toute pièce",
                f.kind,
                f.x,
                f.y
            );
            anyhow::ensure!(
                (f.x - ex).hypot(f.y - ey) > 1.0,
                "meuble {:?} bloque l'entrée (laisser 1 m libre)",
                f.kind
            );
        }
        Ok(())
    }

    fn on_wall(&self, x: f32, y: f32) -> bool {
        self.rooms.iter().any(|r| {
            let in_x = x >= r.x - EPS && x <= r.x + r.w + EPS;
            let in_y = y >= r.y - EPS && y <= r.y + r.d + EPS;
            (in_x && ((y - r.y).abs() < EPS || (y - r.y - r.d).abs() < EPS))
                || (in_y && ((x - r.x).abs() < EPS || (x - r.x - r.w).abs() < EPS))
        })
    }

    /// Point d'arrivée du joueur, juste à l'intérieur de l'entrée (relatif à l'entrée).
    pub fn spawn(&self) -> [f32; 3] {
        let [ex, ey] = self.entrance;
        // Vers le centre de la pièce qui contient l'entrée.
        let room = self
            .rooms
            .iter()
            .find(|r| {
                ex >= r.x - EPS && ex <= r.x + r.w + EPS && ey >= r.y - EPS && ey <= r.y + r.d + EPS
            })
            .unwrap_or(&self.rooms[0]);
        let (dx, dy) = (room.x + room.w / 2.0 - ex, room.y + room.d / 2.0 - ey);
        let l = dx.hypot(dy).max(0.1);
        [dx / l * 1.0, 0.0, dy / l * 1.0]
    }

    /// (opaque, émissif) ; l'entrée est à l'origine.
    pub fn build(&self) -> (Mesh, Mesh) {
        let (mut m, mut g) = (Mesh::default(), Mesh::default());
        let [ex, ey] = self.entrance;
        let h = self.height;
        let wall = self
            .wall_color
            .as_deref()
            .and_then(parse_color)
            .unwrap_or(rgb(0xe9e2d3));
        for r in &self.rooms {
            let c = r
                .floor_color
                .as_deref()
                .and_then(parse_color)
                .unwrap_or(rgb(0xa07b56));
            m.boxed(
                [r.x + r.w / 2.0 - ex, -0.2, r.y + r.d / 2.0 - ey],
                [r.w, 0.2, r.d],
                0.0,
                c,
            );
            // Plafonnier au centre
            g.boxed(
                [r.x + r.w / 2.0 - ex, h - 0.09, r.y + r.d / 2.0 - ey],
                [0.6, 0.08, 0.6],
                0.0,
                rgb(0xffe9bd),
            );
        }

        // Plafond visible seulement d'en dessous.
        for r in &self.rooms {
            let at = |x: f32, z: f32| [x - ex, h, z - ey];
            m.quad(
                [
                    at(r.x, r.y),
                    at(r.x + r.w, r.y),
                    at(r.x + r.w, r.y + r.d),
                    at(r.x, r.y + r.d),
                ],
                [0.0, -1.0, 0.0],
                rgb(0xf2eee6),
            );
        }

        // Murs : arêtes des pièces fusionnées par ligne, percées par les portes.
        // Clé (vertical ?, coordonnée en cm).
        let mut lines: BTreeMap<(bool, i32), Vec<(f32, f32)>> = BTreeMap::new();
        for r in &self.rooms {
            for y in [r.y, r.y + r.d] {
                lines
                    .entry((false, (y * 10.0).round() as i32))
                    .or_default()
                    .push((r.x, r.x + r.w));
            }
            for x in [r.x, r.x + r.w] {
                lines
                    .entry((true, (x * 10.0).round() as i32))
                    .or_default()
                    .push((r.y, r.y + r.d));
            }
        }
        let entrance = InnerDoor {
            x: ex,
            y: ey,
            width: 1.4,
        };
        for ((vertical, key), mut spans) in lines {
            let at = key as f32 / 10.0;
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut merged: Vec<(f32, f32)> = Vec::new();
            for s in spans {
                match merged.last_mut() {
                    Some(l) if s.0 <= l.1 + 0.01 => l.1 = l.1.max(s.1),
                    _ => merged.push(s),
                }
            }
            let gaps: Vec<(f32, f32)> = self
                .doors
                .iter()
                .chain([&entrance])
                .filter(|d| (if vertical { d.x } else { d.y } - at).abs() < EPS)
                .map(|d| {
                    let c = if vertical { d.y } else { d.x };
                    (c - d.width / 2.0, c + d.width / 2.0)
                })
                .collect();
            let mut seg = |a: f32, b: f32, y: f32, height: f32| {
                if b - a < 0.02 || height < 0.02 {
                    return;
                }
                let mid = (a + b) / 2.0;
                let (pos, size) = if vertical {
                    ([at - ex, y, mid - ey], [0.15, height, b - a])
                } else {
                    ([mid - ex, y, at - ey], [b - a, height, 0.15])
                };
                m.boxed(pos, size, 0.0, wall);
            };
            for (a, b) in merged {
                let mut cuts: Vec<_> = gaps
                    .iter()
                    .filter(|g| g.1 > a && g.0 < b)
                    .copied()
                    .collect();
                cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut x = a;
                for (g0, g1) in cuts {
                    seg(x, g0.max(a), 0.0, h);
                    seg(g0.max(a), g1.min(b), 2.3, h - 2.3); // linteau
                    x = x.max(g1);
                }
                seg(x, b, 0.0, h);
            }
        }
        for f in &self.furniture {
            let (item, glow) = furniture_mesh(f.kind);
            let pos = [f.x - ex, 0.0, f.y - ey];
            let rot = -f.rotation_deg.to_radians();
            m.append_at(&item, pos, rot, 1.0);
            g.append_at(&glow, pos, rot, 1.0);
        }
        (m, g)
    }
}

fn furniture_mesh(kind: FurnitureKind) -> (Mesh, Mesh) {
    use FurnitureKind::*;
    let (mut m, mut g) = (Mesh::default(), Mesh::default());
    let wood = rgb(0x8a6440);
    let dark = rgb(0x4a3a2c);
    let fabric = rgb(0x5d6f8a);
    let legs = |m: &mut Mesh, w: f32, d: f32, h: f32| {
        for x in [-1.0, 1.0] {
            for z in [-1.0, 1.0] {
                m.boxed(
                    [x * (w / 2.0 - 0.06), 0.0, z * (d / 2.0 - 0.06)],
                    [0.07, h, 0.07],
                    0.0,
                    dark,
                );
            }
        }
    };
    match kind {
        Table => {
            legs(&mut m, 1.2, 0.8, 0.72);
            m.boxed([0., 0.72, 0.], [1.2, 0.06, 0.8], 0.0, wood);
        }
        Desk => {
            legs(&mut m, 1.4, 0.7, 0.72);
            m.boxed([0., 0.72, 0.], [1.4, 0.06, 0.7], 0.0, wood);
            m.boxed([0., 0.78, -0.2], [0.55, 0.35, 0.04], 0.0, rgb(0x22262b));
        }
        Chair => {
            legs(&mut m, 0.45, 0.45, 0.45);
            m.boxed([0., 0.45, 0.], [0.45, 0.06, 0.45], 0.0, wood);
            m.boxed([0., 0.5, -0.2], [0.45, 0.5, 0.05], 0.0, wood);
        }
        Counter => {
            m.boxed([0., 0., 0.], [2.4, 1.0, 0.7], 0.0, wood);
            m.boxed([0., 1.0, 0.], [2.5, 0.06, 0.8], 0.0, rgb(0xd8d2c4));
        }
        Shelf => {
            for x in [-0.78, 0.78] {
                m.boxed([x, 0., 0.], [0.05, 1.9, 0.4], 0.0, dark);
            }
            for i in 0..4 {
                let y = 0.2 + i as f32 * 0.5;
                m.boxed([0., y, 0.], [1.55, 0.05, 0.4], 0.0, wood);
                for k in 0..5 {
                    let c = [0xc9853f, 0x7a9a5a, 0xa8504a, 0x5d7fa3, 0xd9b36a][(i + k) % 5];
                    m.boxed(
                        [-0.6 + k as f32 * 0.3, y + 0.05, 0.],
                        [0.18, 0.25, 0.25],
                        0.0,
                        rgb(c),
                    );
                }
            }
        }
        Cabinet => m.boxed([0., 0., 0.], [1.0, 1.8, 0.5], 0.0, wood),
        Bed => {
            m.boxed([0., 0., 0.], [1.5, 0.45, 2.1], 0.0, wood);
            m.boxed([0., 0.45, 0.1], [1.4, 0.15, 1.8], 0.0, fabric);
            m.boxed([0., 0.6, -0.7], [0.9, 0.12, 0.4], 0.0, rgb(0xf0ede4));
        }
        Sofa => {
            m.boxed([0., 0., 0.], [2.0, 0.45, 0.85], 0.0, fabric);
            m.boxed([0., 0.45, -0.32], [2.0, 0.45, 0.22], 0.0, fabric);
            for x in [-0.9, 0.9] {
                m.boxed([x, 0.45, 0.05], [0.2, 0.2, 0.75], 0.0, fabric);
            }
        }
        Pew | Bench => {
            m.boxed([0., 0.4, 0.], [2.2, 0.08, 0.45], 0.0, wood);
            m.boxed([0., 0.48, -0.2], [2.2, 0.55, 0.06], 0.0, wood);
            for x in [-1.0, 1.0] {
                m.boxed([x, 0., 0.], [0.1, 0.4, 0.45], 0.0, dark);
            }
        }
        Altar => {
            m.boxed([0., 0., 0.], [2.2, 1.0, 1.0], 0.0, rgb(0xd8d2c4));
            m.boxed([0., 1.0, 0.], [0.12, 0.9, 0.12], 0.0, rgb(0xc9a24a));
            m.boxed([0., 1.55, 0.], [0.55, 0.1, 0.1], 0.0, rgb(0xc9a24a));
            for x in [-0.8, 0.8] {
                m.boxed([x, 1.0, 0.], [0.07, 0.35, 0.07], 0.0, rgb(0xf0ede4));
                g.cone([x, 1.35, 0.], 0.05, 0.14, 5, rgb(0xffc36b));
            }
        }
        Plant => {
            m.boxed([0., 0., 0.], [0.4, 0.4, 0.4], 0.0, rgb(0xa65a41));
            m.cone([0., 0.4, 0.], 0.35, 0.9, 7, rgb(0x4f7a3a));
        }
        Lamp => {
            m.boxed([0., 0., 0.], [0.06, 1.5, 0.06], 0.0, dark);
            g.cone([0., 1.45, 0.], 0.22, 0.3, 8, rgb(0xffe2a8));
        }
        Blackboard => {
            m.boxed([0., 0.9, 0.], [3.0, 1.3, 0.06], 0.0, wood);
            m.boxed([0., 0.98, 0.04], [2.8, 1.14, 0.02], 0.0, rgb(0x274235));
        }
        Stage => m.boxed([0., 0., 0.], [4.0, 0.35, 2.5], 0.0, wood),
    }
    (m, g)
}

/// Plan par défaut selon le type de lieu, tant que Claude n'en a pas fourni.
pub fn default_plan(kind: &str) -> InteriorPlan {
    use FurnitureKind::*;
    let f = |kind, x, y, rotation_deg| Furniture {
        kind,
        x,
        y,
        rotation_deg,
    };
    let room = |name: &str, w, d| Room {
        name: name.into(),
        x: 0.0,
        y: 0.0,
        w,
        d,
        floor_color: None,
    };
    let (w, d, height, mut items): (f32, f32, f32, Vec<Furniture>) = if kind.contains("worship")
        || kind.contains("church")
        || kind.contains("chapel")
        || kind.contains("cathedral")
    {
        let mut v = vec![f(Altar, 6.0, 2.0, 0.0)];
        for i in 0..5 {
            let y = 6.0 + i as f32 * 2.2;
            v.push(f(Pew, 3.2, y, 180.0));
            v.push(f(Pew, 8.8, y, 180.0));
        }
        (12.0, 20.0, 8.0, v)
    } else if kind.starts_with("shop")
        || kind == "pharmacy"
        || kind == "bank"
        || kind == "post_office"
    {
        (
            8.0,
            9.0,
            3.2,
            vec![
                f(Counter, 4.0, 2.0, 0.0),
                f(Shelf, 0.4, 4.0, -90.0),
                f(Shelf, 7.6, 4.0, 90.0),
                f(Shelf, 0.4, 6.0, -90.0),
                f(Plant, 7.4, 8.4, 0.0),
            ],
        )
    } else if ["restaurant", "cafe", "bar", "pub", "fast_food"].contains(&kind) {
        let mut v = vec![f(Counter, 5.0, 1.2, 0.0)];
        for (x, y) in [(2.2, 4.0), (7.8, 4.0), (2.2, 7.0), (7.8, 7.0)] {
            v.extend([
                f(Table, x, y, 0.0),
                f(Chair, x, y - 0.7, 0.0),
                f(Chair, x, y + 0.7, 180.0),
            ]);
        }
        (10.0, 9.5, 3.2, v)
    } else if ["school", "university", "college", "library"].contains(&kind) {
        let mut v = vec![f(Blackboard, 5.0, 0.3, 0.0), f(Desk, 5.0, 2.0, 180.0)];
        for x in [2.0, 5.0, 8.0] {
            for y in [4.0, 6.0] {
                v.extend([f(Desk, x, y, 0.0), f(Chair, x, y + 0.7, 180.0)]);
            }
        }
        (10.0, 9.0, 3.2, v)
    } else {
        (
            10.0,
            9.0,
            3.5,
            vec![
                f(Counter, 5.0, 2.0, 0.0),
                f(Desk, 1.5, 2.0, 0.0),
                f(Bench, 0.5, 6.0, -90.0),
                f(Bench, 9.5, 6.0, 90.0),
                f(Plant, 9.4, 0.6, 0.0),
                f(Cabinet, 0.4, 0.4, 0.0),
            ],
        )
    };
    items.push(f(Lamp, 0.5, d - 0.5, 0.0));
    InteriorPlan {
        style: kind.to_owned(),
        height,
        wall_color: None,
        rooms: vec![room("Salle", w, d)],
        doors: vec![],
        furniture: items,
        entrance: [w / 2.0, d],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_plans_are_valid() {
        for kind in [
            "townhall",
            "place_of_worship",
            "shop:bakery",
            "cafe",
            "school",
            "station",
        ] {
            let p = default_plan(kind);
            p.validate().unwrap_or_else(|e| panic!("{kind}: {e}"));
            let (m, g) = p.build();
            assert!(!m.is_empty() && !g.is_empty());
        }
    }

    #[test]
    fn doors_pierce_shared_walls() {
        let mut p = default_plan("townhall");
        p.furniture.clear();
        p.rooms.push(Room {
            name: "b".into(),
            x: 10.0,
            y: 0.0,
            w: 4.0,
            d: 9.0,
            floor_color: None,
        });
        p.doors.push(InnerDoor {
            x: 10.0,
            y: 4.0,
            width: 1.2,
        });
        p.validate().unwrap();
        let (m, _) = p.build();
        // Aucun sommet de mur à hauteur d'homme au milieu de la porte (x=10-5, z=4-9).
        let blocked = m.indices.chunks(3).any(|t| {
            let v: Vec<_> = t.iter().map(|&i| m.positions[i as usize]).collect();
            let (zmin, zmax) = (
                v.iter().map(|p| p[2]).fold(f32::MAX, f32::min),
                v.iter().map(|p| p[2]).fold(f32::MIN, f32::max),
            );
            v.iter()
                .all(|p| (p[0] - 5.0).abs() < 0.1 && p[1] < 2.2 && p[1] >= 0.0)
                && zmin < -5.0
                && zmax > -5.0
        });
        assert!(!blocked);
        p.doors.push(InnerDoor {
            x: 5.0,
            y: 4.0,
            width: 1.2,
        });
        assert!(p.validate().is_err());
    }
}
