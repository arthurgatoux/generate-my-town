//! Monuments modélisés par Claude : des volumes simples qui remplacent le bloc générique.

use crate::buildings::Material;
use crate::mesh::{parse_color, signed_area};
use crate::osm::{P2, Poly};
use anyhow::{Context, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    #[default]
    Box,
    Cylinder,
    Polygon,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TopShape {
    #[default]
    Flat,
    Gabled,
    Hipped,
    Pyramidal,
    Cone,
    Dome,
    Onion,
    Skillion,
}

/// Un volume. Unités : mètres ; horizontales en [est, nord] depuis le centre du bâtiment
/// (voir get_building) ; verticales depuis le sol.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Volume {
    /// box (center, size, rotation_deg), cylinder (center, radius, sides) ou polygon (points).
    pub shape: Shape,
    pub center: [f32; 2],
    /// Largeur (est-ouest avant rotation) et profondeur d'un box.
    pub size: [f32; 2],
    /// Rotation d'un box, dans le sens horaire depuis le nord.
    pub rotation_deg: f32,
    pub radius: f32,
    /// Côtés d'un cylindre, 3 à 32 (défaut 12).
    pub sides: Option<u32>,
    /// Contour d'un polygon, 3 à 64 points [est, nord].
    pub points: Vec<[f32; 2]>,
    /// Hauteur du bas du volume (0 = posé au sol).
    pub base: f32,
    /// Hauteur du sommet, toit compris.
    pub top: f32,
    pub roof: TopShape,
    /// Part de la hauteur occupée par le toit.
    pub roof_height: Option<f32>,
    /// Pour skillion : azimut vers lequel le pan descend (0 = nord).
    pub roof_direction_deg: Option<f32>,
    /// Façade « #rrggbb ».
    pub color: Option<String>,
    pub roof_color: Option<String>,
    pub material: Option<Material>,
    /// Rangées de fenêtres ordinaires sur les murs (châteaux, palais, mairies).
    pub windows: bool,
    /// Charpente métallique ajourée au lieu de murs pleins.
    pub lattice: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Landmark {
    /// Volumes du monument (80 max). Liste vide : revient au rendu automatique.
    pub volumes: Vec<Volume>,
    /// Autres bâtiments du même monument à masquer (ids, voir get_building).
    #[serde(default)]
    pub hide: Vec<String>,
    /// true : les volumes s'ajoutent au rendu actuel au lieu de le remplacer
    /// (statue sur son piédestal, flèche ou antenne manquante).
    #[serde(default)]
    pub keep_existing: bool,
}

impl Landmark {
    /// Contrôle des valeurs reçues de Claude avant de les enregistrer.
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure!(self.volumes.len() <= 80, "80 volumes maximum");
        ensure!(self.hide.len() <= 50, "hide : 50 bâtiments maximum");
        for (i, v) in self.volumes.iter().enumerate() {
            v.validate().with_context(|| format!("volume {i}"))?;
        }
        Ok(())
    }

    pub fn height(&self) -> f32 {
        self.volumes.iter().map(|v| v.top).fold(0.0, f32::max)
    }
}

impl Volume {
    fn validate(&self) -> anyhow::Result<()> {
        ensure!(
            (0.0..600.0).contains(&self.base) && self.top > self.base && self.top <= 600.0,
            "hauteurs : 0 ≤ base < top ≤ 600"
        );
        if let Some(h) = self.roof_height {
            ensure!(
                (0.0..=self.top - self.base).contains(&h),
                "roof_height entre 0 et top - base"
            );
        }
        for c in [&self.color, &self.roof_color].into_iter().flatten() {
            ensure!(
                parse_color(c).is_some(),
                "couleur invalide « {c} » (#rrggbb)"
            );
        }
        match self.shape {
            Shape::Box => ensure!(
                self.size.iter().all(|s| (0.2..=500.0).contains(s)),
                "box : size entre 0,2 et 500"
            ),
            Shape::Cylinder => ensure!(
                (0.2..=250.0).contains(&self.radius)
                    && (3..=32).contains(&self.sides.unwrap_or(12)),
                "cylinder : radius entre 0,2 et 250, sides entre 3 et 32"
            ),
            Shape::Polygon => ensure!(
                (3..=64).contains(&self.points.len()) && signed_area(&self.points).abs() > 0.1,
                "polygon : 3 à 64 points non alignés"
            ),
        }
        ensure!(
            self.points
                .iter()
                .chain([&self.center])
                .flatten()
                .all(|c| c.abs() <= 500.0),
            "coordonnées à 500 m au plus du centre"
        );
        ensure!(self.rotation_deg.is_finite(), "rotation_deg invalide");
        Ok(())
    }

    /// Volume au format des `building:part` d'OSM, placé dans le repère de la scène.
    pub fn to_part(&self, anchor: P2) -> Poly {
        // Repère de la scène : x = est, z = sud.
        let place = |[e, n]: [f32; 2]| [anchor[0] + e, anchor[1] - n];
        let outer = match self.shape {
            Shape::Box => {
                let (s, c) = self.rotation_deg.to_radians().sin_cos();
                let [w, d] = self.size.map(|v| v / 2.0);
                [[-w, -d], [w, -d], [w, d], [-w, d]]
                    .map(|[x, y]| {
                        place([
                            self.center[0] + x * c + y * s,
                            self.center[1] - x * s + y * c,
                        ])
                    })
                    .to_vec()
            }
            Shape::Cylinder => {
                let n = self.sides.unwrap_or(12);
                (0..n)
                    .map(|i| {
                        let a = i as f32 / n as f32 * std::f32::consts::TAU;
                        place([
                            self.center[0] + self.radius * a.cos(),
                            self.center[1] + self.radius * a.sin(),
                        ])
                    })
                    .collect()
            }
            Shape::Polygon => self.points.iter().map(|&p| place(p)).collect(),
        };
        let shape = format!("{:?}", self.roof).to_lowercase();
        let material = self.material.map(|m| format!("{m:?}").to_lowercase());
        let mut tags = vec![
            ("height", Some(self.top.to_string())),
            ("min_height", Some(self.base.to_string())),
            ("roof:shape", Some(shape)),
            ("roof:height", self.roof_height.map(|v| v.to_string())),
            (
                "roof:direction",
                self.roof_direction_deg.map(|v| v.to_string()),
            ),
            ("building:colour", self.color.clone()),
            ("roof:colour", self.roof_color.clone()),
            ("building:material", material),
        ];
        Poly {
            id: "claude".into(),
            tags: tags
                .drain(..)
                .filter_map(|(k, v)| Some((k.to_owned(), v?)))
                .collect(),
            outer,
            holes: vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn north_is_negative_z_and_rotation_is_clockwise() {
        let v = Volume {
            center: [0.0, 10.0],
            size: [4.0, 2.0],
            rotation_deg: 90.0,
            top: 5.0,
            ..Default::default()
        };
        let p = v.to_part([100.0, 50.0]);
        let (xs, zs): (Vec<f32>, Vec<f32>) = p.outer.iter().map(|q| (q[0], q[1])).unzip();
        let span = |v: &[f32]| {
            v.iter()
                .fold((f32::MAX, f32::MIN), |(a, b), &x| (a.min(x), b.max(x)))
        };
        // Tourné d'un quart de tour : 2 m d'est en ouest, 4 m du nord au sud.
        let ((x0, x1), (z0, z1)) = (span(&xs), span(&zs));
        assert!((x0 - 99.0).abs() < 1e-3 && (x1 - 101.0).abs() < 1e-3);
        assert!((z0 - 38.0).abs() < 1e-3 && (z1 - 42.0).abs() < 1e-3);
    }

    #[test]
    fn bad_volumes_are_refused() {
        let ok = Volume {
            shape: Shape::Cylinder,
            radius: 5.0,
            top: 20.0,
            ..Default::default()
        };
        assert!(ok.validate().is_ok());
        for bad in [
            Volume {
                top: 0.0,
                ..ok.clone()
            },
            Volume {
                radius: 0.0,
                ..ok.clone()
            },
            Volume {
                color: Some("rouge".into()),
                ..ok.clone()
            },
            Volume {
                center: [9000.0, 0.0],
                ..ok.clone()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }
}
