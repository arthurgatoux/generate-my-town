//! Configuration locale (`~/GenerateMyTown/config.toml`), jamais committée.

use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub google_api_key: Option<String>,
    pub mapillary_token: Option<String>,
    pub blender_path: Option<PathBuf>,
    /// Claude Code, lancé après génération ; cherché aux emplacements habituels si absent.
    pub claude_path: Option<PathBuf>,
    pub max_area_km2: f64,
    /// Télécharger les nuages de points USGS (plusieurs centaines de Mo par dalle).
    pub lidar_download: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            google_api_key: None,
            mapillary_token: None,
            blender_path: None,
            claude_path: None,
            max_area_km2: 10.0,
            lidar_download: false,
        }
    }
}

const TEMPLATE: &str = r#"# Generate My Town - configuration locale (ne pas partager)
# google_api_key = ""      # Street View Static API
# mapillary_token = ""     # https://www.mapillary.com/dashboard/developers
# blender_path = "/Applications/Blender.app/Contents/MacOS/Blender"  # macOS seulement
# claude_path = "/Users/vous/.local/bin/claude"  # auto-détecté
max_area_km2 = 10
lidar_download = false     # nuages USGS 3DEP (lourds)
"#;

/// Racine des données (`GMT_HOME` pour les tests).
pub fn home() -> PathBuf {
    std::env::var_os("GMT_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("GenerateMyTown"))
}

impl Config {
    /// Charge la config, crée un modèle commenté s'il n'existe pas.
    pub fn load() -> anyhow::Result<Config> {
        let path = home().join("config.toml");
        if !path.exists() {
            std::fs::create_dir_all(home())?;
            std::fs::write(&path, TEMPLATE)?;
        }
        let text = std::fs::read_to_string(&path)?;
        toml::from_str(&text)
            .map_err(|e| anyhow::anyhow!("{} illisible : {}", path.display(), e.message()))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn template_parses() {
        let c: super::Config = toml::from_str(super::TEMPLATE).unwrap();
        assert_eq!(c.max_area_km2, 10.0);
        assert!(c.google_api_key.is_none());
    }
}
