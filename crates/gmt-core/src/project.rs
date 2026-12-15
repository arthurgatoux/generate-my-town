//! Un projet = un dossier `~/GenerateMyTown/<nom>/`.

use crate::buildings::BuildingOverride;
use crate::geo::BBox;
use crate::interior::InteriorPlan;
use crate::landmark::Landmark;
use crate::layers::Prop;
use crate::style::{Preset, StylePack};
use anyhow::Context;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub name: String,
    pub bbox: BBox,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub dir: PathBuf,
    pub meta: Meta,
}

/// Repère posé par l'utilisateur, en mètres locaux (x = est, z = sud).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub name: String,
    pub x: f32,
    pub z: f32,
}

/// Nom de dossier sûr : pas de séparateur ni de chemin relatif.
pub fn slug(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if s.chars().all(|c| c == '_') {
        "zone".into()
    } else {
        s
    }
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> anyhow::Result<T> {
    let data = std::fs::read(path).with_context(|| format!("lecture {}", path.display()))?;
    serde_json::from_slice(&data).with_context(|| format!("JSON invalide : {}", path.display()))
}

/// Écriture atomique (fichier temporaire puis renommage).
pub fn write_atomic(path: &Path, data: &[u8]) -> anyhow::Result<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    write_atomic(path, &serde_json::to_vec_pretty(value)?)
}

impl Project {
    pub fn create(root: &Path, name: &str, bbox: BBox) -> anyhow::Result<Project> {
        let name = slug(name);
        let dir = root.join(&name);
        if let Ok(old) = Self::open(&dir) {
            anyhow::ensure!(
                old.meta.bbox == bbox,
                "project \"{name}\" already exists with a different area: choose another name"
            );
            return Ok(old);
        }
        let project = Project {
            dir,
            meta: Meta { name, bbox },
        };
        write_json(&project.dir.join("project.json"), &project.meta)?;
        Ok(project)
    }

    pub fn open(dir: &Path) -> anyhow::Result<Project> {
        Ok(Project {
            dir: dir.to_owned(),
            meta: read_json(&dir.join("project.json"))?,
        })
    }

    pub fn list(root: &Path) -> Vec<Project> {
        let mut v: Vec<Project> = std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| Self::open(&e.path()).ok())
            .collect();
        v.sort_by(|a, b| a.meta.name.cmp(&b.meta.name));
        v
    }

    /// Efface le dossier du projet, définitivement. Refuse un dossier sans `project.json`.
    pub fn delete(&self) -> anyhow::Result<()> {
        Self::open(&self.dir)?;
        std::fs::remove_dir_all(&self.dir)
            .with_context(|| format!("suppression {}", self.dir.display()))
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    fn read_or_default<T: DeserializeOwned + Default>(&self, rel: &str) -> anyhow::Result<T> {
        let p = self.path(rel);
        if p.exists() {
            read_json(&p)
        } else {
            Ok(T::default())
        }
    }

    pub fn overrides(&self) -> anyhow::Result<BTreeMap<String, BuildingOverride>> {
        self.read_or_default("overrides.json")
    }

    pub fn set_override(&self, id: &str, o: BuildingOverride) -> anyhow::Result<BuildingOverride> {
        let mut all = self.overrides()?;
        let entry = all.entry(id.to_owned()).or_default();
        entry.merge(o);
        let merged = entry.clone();
        write_json(&self.path("overrides.json"), &all)?;
        Ok(merged)
    }

    pub fn props(&self) -> anyhow::Result<Vec<Prop>> {
        self.read_or_default("props.json")
    }

    pub fn add_prop(&self, p: Prop) -> anyhow::Result<usize> {
        let mut all = self.props()?;
        anyhow::ensure!(all.len() < 2000, "limite de 2000 props atteinte");
        all.push(p);
        write_json(&self.path("props.json"), &all)?;
        Ok(all.len())
    }

    pub fn markers(&self) -> anyhow::Result<Vec<Marker>> {
        self.read_or_default("markers.json")
    }

    /// Ajoute un repère nommé « Repère n » et renvoie la liste.
    pub fn add_marker(&self, x: f32, z: f32) -> anyhow::Result<Vec<Marker>> {
        let mut all = self.markers()?;
        let name = (1..)
            .map(|n| format!("Marker {n}"))
            .find(|name| all.iter().all(|m| &m.name != name))
            .unwrap_or_default();
        all.push(Marker { name, x, z });
        write_json(&self.path("markers.json"), &all)?;
        Ok(all)
    }

    pub fn remove_marker(&self, name: &str) -> anyhow::Result<Vec<Marker>> {
        let mut all = self.markers()?;
        all.retain(|m| m.name != name);
        write_json(&self.path("markers.json"), &all)?;
        Ok(all)
    }

    pub fn landmarks(&self) -> anyhow::Result<BTreeMap<String, Landmark>> {
        self.read_or_default("landmarks.json")
    }

    /// Enregistre le modèle d'un monument ; sans volumes, il est retiré.
    pub fn set_landmark(&self, id: &str, model: &Landmark) -> anyhow::Result<()> {
        let mut all = self.landmarks()?;
        if model.volumes.is_empty() {
            all.remove(id);
        } else {
            all.insert(id.to_owned(), model.clone());
        }
        write_json(&self.path("landmarks.json"), &all)
    }

    /// Architecture de la zone : celle choisie, sinon d'après les coordonnées.
    pub fn style(&self) -> anyhow::Result<StylePack> {
        let p = self.path("style.json");
        if p.exists() {
            read_json(&p)
        } else {
            let (lat, lon) = self.meta.bbox.center();
            Ok(Preset::at(lat, lon).pack())
        }
    }

    pub fn set_style(&self, style: &StylePack) -> anyhow::Result<()> {
        write_json(&self.path("style.json"), style)
    }

    fn interior_path(&self, poi_id: &str) -> PathBuf {
        self.path(&format!("interiors/{}.json", slug(poi_id)))
    }

    pub fn interior(&self, poi_id: &str) -> Option<InteriorPlan> {
        read_json(&self.interior_path(poi_id)).ok()
    }

    pub fn save_interior(&self, poi_id: &str, plan: &InteriorPlan) -> anyhow::Result<()> {
        write_json(&self.interior_path(poi_id), plan)
    }

    /// Journal des décisions (une ligne JSON par action).
    pub fn journal(&self, action: &str, detail: serde_json::Value) -> anyhow::Result<()> {
        use std::io::Write;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let line = serde_json::json!({ "ts": ts, "action": action, "detail": detail });
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path("journal.jsonl"))?;
        writeln!(f, "{line}")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_blocks_traversal() {
        assert_eq!(slug("../../etc"), "______etc");
        assert_eq!(slug("  "), "zone");
        assert_eq!(slug("Vitré centre"), "Vitré_centre");
    }

    #[test]
    fn markers_are_saved_and_never_clobbered() {
        let root = std::env::temp_dir().join(format!("gmt-mark-{}", std::process::id()));
        let b = BBox {
            south: 48.0,
            west: 1.0,
            north: 48.01,
            east: 1.01,
        };
        let p = Project::create(&root, "m", b).unwrap();
        p.add_marker(1.0, 2.0).unwrap();
        p.add_marker(3.0, 4.0).unwrap();
        p.remove_marker("Marker 1").unwrap();
        let all = p.add_marker(5.0, 6.0).unwrap();
        assert_eq!(all, p.markers().unwrap());
        assert_eq!(
            all.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["Marker 2", "Marker 1"]
        );
        std::fs::write(p.path("markers.json"), "abîmé").unwrap();
        assert!(p.add_marker(0.0, 0.0).is_err(), "fichier illisible écrasé");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn create_refuses_to_overwrite_other_area() {
        let root = std::env::temp_dir().join(format!("gmt-proj-{}", std::process::id()));
        let b = BBox {
            south: 48.0,
            west: 1.0,
            north: 48.01,
            east: 1.01,
        };
        Project::create(&root, "a", b).unwrap();
        assert!(Project::create(&root, "a", b).is_ok());
        assert!(Project::create(&root, "a", BBox { east: 1.02, ..b }).is_err());
        assert_eq!(Project::list(&root).len(), 1);
        let other = Project {
            dir: root.clone(),
            ..Project::list(&root).remove(0)
        };
        assert!(other.delete().is_err(), "dossier sans project.json");
        Project::list(&root)[0].delete().unwrap();
        assert!(Project::list(&root).is_empty() && root.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
