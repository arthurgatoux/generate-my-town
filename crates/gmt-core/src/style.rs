//! Architecture locale : un jeu de réglages par région, choisi d'après les coordonnées.
//! Claude peut en choisir un autre, ou en écrire un (`set_architecture_style`).

use anyhow::ensure;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    Generic,
    Paris,
    FranceOuest,
    FranceSud,
    Japan,
    Britain,
    UsaCity,
    Mediterranean,
    Arid,
    NorthEurope,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Balconies {
    #[default]
    None,
    /// Filants en fer forgé aux 2e et 5e étages (haussmannien).
    Haussmann,
    /// À chaque étage, garde-corps plein (immeubles japonais).
    Every,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RoofStyle {
    /// Deux ou quatre pans, au hasard.
    #[default]
    Pitched,
    Hipped,
    Mansard,
    Flat,
}

/// Réglages d'architecture d'une zone. Couleurs « #rrggbb » ; la première domine.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct StylePack {
    pub name: String,
    pub walls: Vec<String>,
    pub roofs: Vec<String>,
    pub roof: RoofStyle,
    /// Raideur des toits, 0,2 (presque plat) à 1,8 (très pentu).
    pub pitch: f32,
    /// Débord des toits en mètres, 0 à 1,5.
    pub eaves: f32,
    /// Au-dessus de cette hauteur (m), toits plats.
    pub flat_above: f32,
    /// Volets ; liste vide : aucun.
    pub shutters: Vec<String>,
    /// Largeur et hauteur des fenêtres courantes.
    pub window: [f32; 2],
    pub balconies: Balconies,
    /// Cheminées maximum par toit, 0 à 4.
    pub chimneys: u32,
    pub fire_escapes: bool,
    pub water_tanks: bool,
    /// Enseignes verticales lumineuses sur certaines façades ; liste vide : aucune.
    pub signs: Vec<String>,
    /// Mots des affiches et enseignes, dans la langue et l'alphabet du lieu (vide : ceux du pays).
    pub words: Vec<String>,
}

impl Default for StylePack {
    fn default() -> Self {
        Preset::Generic.pack()
    }
}

fn colors(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

impl Preset {
    /// Choix approximatif par coordonnées, sans réseau.
    pub fn at(lat: f64, lon: f64) -> Preset {
        let within = |s: f64, n: f64, w: f64, e: f64| lat >= s && lat <= n && lon >= w && lon <= e;
        if within(48.80, 48.91, 2.22, 2.47) {
            Preset::Paris
        } else if within(30.0, 46.0, 129.3, 146.0) {
            Preset::Japan
        } else if within(49.9, 60.9, -10.7, 1.6) {
            Preset::Britain
        } else if within(25.0, 60.0, -130.0, -60.0) {
            Preset::UsaCity
        } else if within(46.8, 49.7, -5.3, 0.3) {
            Preset::FranceOuest
        } else if within(42.3, 46.8, -1.9, 7.7) {
            Preset::FranceSud
        } else if within(15.0, 35.8, -13.0, 60.0) {
            Preset::Arid
        } else if within(34.0, 44.5, -9.5, 30.0) {
            Preset::Mediterranean
        } else if within(50.5, 66.0, 3.0, 25.0) {
            Preset::NorthEurope
        } else {
            Preset::Generic
        }
    }

    pub fn pack(self) -> StylePack {
        let base = StylePack {
            name: "générique".into(),
            walls: colors(&[
                "#e8dcc4", "#d9c5a0", "#efe6d2", "#c9a58a", "#d6d0c4", "#b9ae9a", "#c98f74",
            ]),
            roofs: colors(&["#55606b", "#4a5259", "#a65a41", "#8a4a3a", "#626a70"]),
            roof: RoofStyle::Pitched,
            pitch: 1.0,
            eaves: 0.35,
            flat_above: 18.0,
            shutters: colors(&[
                "#4d6a7d", "#7a3b32", "#46624a", "#d8d3c6", "#6b5138", "#8a9aa0",
            ]),
            window: [0.95, 1.5],
            balconies: Balconies::None,
            chimneys: 2,
            fire_escapes: false,
            water_tanks: false,
            signs: vec![],
            words: vec![],
        };
        match self {
            Preset::Generic => base,
            Preset::Paris => StylePack {
                name: "parisien haussmannien".into(),
                walls: colors(&["#e6d9bc", "#dfd0b0", "#ece2c9"]),
                roofs: colors(&["#7d868f", "#6f7882"]),
                roof: RoofStyle::Mansard,
                eaves: 0.25,
                flat_above: 32.0,
                shutters: vec![],
                window: [1.15, 2.1],
                balconies: Balconies::Haussmann,
                chimneys: 4,
                ..base
            },
            Preset::FranceOuest => StylePack {
                name: "ouest de la France (ardoise et granit)".into(),
                walls: colors(&["#d8d0bd", "#b9ae9a", "#e7e0cf", "#a9a191"]),
                roofs: colors(&["#47515d", "#3f4854", "#515b66"]),
                pitch: 1.35,
                eaves: 0.2,
                shutters: colors(&["#e9e6dc", "#4d6a7d", "#7a3b32", "#46624a"]),
                ..base
            },
            Preset::FranceSud => StylePack {
                name: "sud de la France (pierre claire et tuile)".into(),
                walls: colors(&["#efe4c8", "#e8d8b4", "#f3ecd9", "#ddc9a0"]),
                roofs: colors(&["#c0704a", "#b5623f", "#cb8257"]),
                pitch: 0.55,
                eaves: 0.45,
                shutters: colors(&["#8fa9b8", "#9bae95", "#d8d3c6", "#6d8a9c"]),
                ..base
            },
            Preset::Japan => StylePack {
                name: "japonais urbain".into(),
                walls: colors(&[
                    "#e9e7e1", "#8a6a55", "#d9cdb4", "#5f656d", "#b7b4ac", "#c9b29a",
                ]),
                roofs: colors(&["#3d434b", "#2f353d", "#4a5560"]),
                roof: RoofStyle::Hipped,
                pitch: 0.6,
                eaves: 0.8,
                flat_above: 10.0,
                shutters: vec![],
                window: [1.7, 1.2],
                balconies: Balconies::Every,
                chimneys: 0,
                signs: colors(&["#e0453a", "#2f6fd0", "#f2c230", "#21a67a"]),
                ..base
            },
            Preset::Britain => StylePack {
                name: "britannique (brique)".into(),
                walls: colors(&["#a9533f", "#97493a", "#b8654b", "#d8cdb8"]),
                roofs: colors(&["#474d57", "#555b64"]),
                pitch: 1.15,
                eaves: 0.2,
                shutters: vec![],
                window: [1.1, 1.7],
                chimneys: 4,
                ..base
            },
            Preset::UsaCity => StylePack {
                name: "ville américaine (brique et brownstone)".into(),
                walls: colors(&["#8d4a3a", "#a4614a", "#6f4436", "#c8b596", "#b9b4aa"]),
                roofs: colors(&["#6d6f72", "#55585c"]),
                roof: RoofStyle::Flat,
                shutters: vec![],
                window: [1.1, 1.8],
                chimneys: 0,
                fire_escapes: true,
                water_tanks: true,
                ..base
            },
            Preset::Mediterranean => StylePack {
                name: "méditerranéen".into(),
                walls: colors(&["#f1e3c6", "#e7b98a", "#d98e6a", "#f4efe4", "#e9cf8f"]),
                roofs: colors(&["#bd6a45", "#ab5a3b", "#cc7c55"]),
                pitch: 0.45,
                eaves: 0.45,
                shutters: colors(&["#4f7a62", "#3f6e8c", "#7b5a3c"]),
                chimneys: 1,
                ..base
            },
            Preset::Arid => StylePack {
                name: "terres arides (enduit et toits-terrasses)".into(),
                walls: colors(&["#e3c9a0", "#d8b98d", "#f0e6d2", "#c99f74"]),
                roofs: colors(&["#cdb48e", "#bfa47c"]),
                roof: RoofStyle::Flat,
                shutters: colors(&["#2f6f8f", "#5a4330"]),
                window: [0.75, 1.1],
                chimneys: 0,
                ..base
            },
            Preset::NorthEurope => StylePack {
                name: "Europe du Nord (pignons pentus)".into(),
                walls: colors(&["#a8503c", "#7e3f33", "#d9b56d", "#e6e1d6", "#8a9aa0"]),
                roofs: colors(&["#8a4a3a", "#3f454d", "#a65a41"]),
                pitch: 1.6,
                eaves: 0.25,
                shutters: vec![],
                window: [1.1, 1.6],
                ..base
            },
        }
    }
}

impl StylePack {
    /// Contrôle d'un style écrit par Claude.
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure!(self.name.chars().count() <= 60, "name : 60 caractères max");
        ensure!(
            (1..=12).contains(&self.walls.len()) && (1..=12).contains(&self.roofs.len()),
            "walls et roofs : 1 à 12 couleurs"
        );
        ensure!(
            self.shutters.len() <= 12 && self.signs.len() <= 12,
            "12 couleurs maximum"
        );
        for c in self
            .walls
            .iter()
            .chain(&self.roofs)
            .chain(&self.shutters)
            .chain(&self.signs)
        {
            ensure!(
                crate::mesh::parse_color(c).is_some(),
                "couleur invalide « {c} » (#rrggbb)"
            );
        }
        ensure!((0.2..=1.8).contains(&self.pitch), "pitch entre 0,2 et 1,8");
        ensure!((0.0..=1.5).contains(&self.eaves), "eaves entre 0 et 1,5");
        ensure!(
            (0.0..=600.0).contains(&self.flat_above),
            "flat_above entre 0 et 600"
        );
        ensure!(
            (0.4..=2.4).contains(&self.window[0]) && (0.5..=2.4).contains(&self.window[1]),
            "window : largeur 0,4 à 2,4 m, hauteur 0,5 à 2,4 m"
        );
        ensure!(self.chimneys <= 4, "chimneys : 4 max");
        ensure!(
            self.words.len() <= 40 && self.words.iter().all(|w| w.chars().count() <= 30),
            "words : 40 mots de 30 caractères max"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_map_to_their_style() {
        for (lat, lon, want) in [
            (48.8584, 2.2945, Preset::Paris),
            (35.66, 139.70, Preset::Japan),
            (48.12, -1.21, Preset::FranceOuest),
            (45.75, -0.63, Preset::FranceSud),
            (40.69, -74.04, Preset::UsaCity),
            (51.5, -0.12, Preset::Britain),
            (31.6, -8.0, Preset::Arid),
            (41.9, 12.5, Preset::Mediterranean),
        ] {
            assert_eq!(Preset::at(lat, lon), want, "{lat},{lon}");
        }
    }

    #[test]
    fn every_preset_is_valid_and_bad_values_are_not() {
        for p in [
            Preset::Generic,
            Preset::Paris,
            Preset::FranceOuest,
            Preset::FranceSud,
            Preset::Japan,
            Preset::Britain,
            Preset::UsaCity,
            Preset::Mediterranean,
            Preset::Arid,
            Preset::NorthEurope,
        ] {
            p.pack().validate().unwrap();
        }
        let bad = |f: fn(&mut StylePack)| {
            let mut s = StylePack::default();
            f(&mut s);
            s.validate().is_err()
        };
        assert!(bad(|s| s.walls.clear()));
        assert!(bad(|s| s.roofs = vec!["rouge".into()]));
        assert!(bad(|s| s.pitch = 9.0));
        assert!(bad(|s| s.window = [0.0, 1.0]));
    }
}
