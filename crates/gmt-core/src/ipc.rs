//! Protocole local app ⇄ serveur MCP : une requête JSON par ligne, sur socket unix (AF_UNIX aussi sous Windows 10+).

use crate::buildings::BuildingOverride;
use crate::geo::BBox;
use crate::interior::InteriorPlan;
use crate::landmark::Landmark;
use crate::layers::Prop;
use crate::style::{Preset, StylePack};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    All,
    Terrain,
    Buildings,
    Roads,
    Vegetation,
    Furniture,
    Pois,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoArgs {}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SelectArea {
    /// Nom du projet (dossier sous ~/GenerateMyTown).
    pub name: String,
    pub bbox: BBox,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GenerateLayer {
    pub layer: Layer,
    /// Retélécharger les données sources.
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StreetviewImages {
    /// Soit un POI…
    pub poi_id: Option<String>,
    /// …soit des coordonnées.
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// Caps en degrés (0 = nord), 4 max. Vide : viser le lieu.
    #[serde(default)]
    pub headings: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateBuilding {
    /// Identifiant de bâtiment (building_id d'un POI), ex. « w123 ».
    pub id: String,
    pub changes: BuildingOverride,
    /// Justification, écrite dans le journal du projet.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BuildingId {
    /// Identifiant donné par list_landmarks ou list_points_of_interest, ex. « w123 ».
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelLandmark {
    pub id: String,
    pub model: Landmark,
    /// Justification, écrite dans le journal du projet.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureStyle {
    /// Un style prêt à l'emploi…
    pub preset: Option<Preset>,
    /// …ou un style écrit pour ce lieu (les champs absents gardent le style générique).
    pub custom: Option<StylePack>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceProp {
    pub prop: Prop,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GenerateInterior {
    pub poi_id: String,
    pub plan: InteriorPlan,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BlenderScript {
    /// Script Python (bpy). Écrit seulement dans son dossier courant (<projet>/blender), sans réseau.
    pub script: String,
    /// 5 à 600 s (défaut 120).
    pub timeout_s: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Camera {
    /// Cadrer un bâtiment en entier, du sol au sommet (à préférer pour les monuments).
    pub building_id: Option<String>,
    /// Viser un POI (sa porte, vue depuis la rue).
    pub poi_id: Option<String>,
    /// …ou des coordonnées.
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// Direction du regard, degrés (0 = nord).
    pub heading_deg: Option<f32>,
    /// Vers le bas, 0 à 89.
    pub pitch_deg: Option<f32>,
    /// Distance à la cible en mètres.
    pub distance: Option<f32>,
    /// Vue d'ensemble de toute la zone.
    #[serde(default)]
    pub overview: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Teleport {
    pub poi_id: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// Entrer dans le lieu (intérieur) au lieu d'arriver devant la porte.
    #[serde(default)]
    pub inside: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimeOfDay {
    /// Heure locale, 0 à 24.
    pub hours: f32,
}

macro_rules! requests {
    ($($variant:ident($args:ty) = $name:literal, $doc:literal;)*) => {
        #[derive(Debug, Clone, Serialize, Deserialize)]
        #[serde(tag = "tool", content = "args")]
        pub enum Request {
            $(#[serde(rename = $name)] $variant($args),)*
        }

        /// (nom, description, schéma JSON) de chaque outil MCP.
        pub fn tools() -> Vec<(&'static str, &'static str, serde_json::Value)> {
            vec![$(($name, $doc, serde_json::to_value(schemars::schema_for!($args)).unwrap()),)*]
        }
    };
}

requests! {
    GetProjectState(NoArgs) = "get_project_state", "État du projet ouvert : nom, bbox, couches générées, génération en cours.";
    SelectArea(SelectArea) = "select_area", "Crée ou ouvre un projet sur une zone (bbox WGS84, 10 km² max). Lancer ensuite generate_layer.";
    ListDataSources(NoArgs) = "list_data_sources", "Sources de données disponibles (OSM, élévation, LiDAR, images, Blender) et licences.";
    GenerateLayer(GenerateLayer) = "generate_layer", "Génère (ou régénère) une couche, ou toutes avec layer=all. Au-delà de 40 s répond « en cours » : suivre get_project_state.busy.";
    GetSceneSummary(NoArgs) = "get_scene_summary", "Statistiques de la scène : bâtiments par type, hauteurs, POI, arbres.";
    ListPointsOfInterest(NoArgs) = "list_points_of_interest", "Lieux importants avec id, building_id, coordonnées, importance (3 = majeur).";
    ListLandmarks(NoArgs) = "list_landmarks", "Bâtiments emblématiques de la zone (châteaux, églises, mairies, musées, tours), les plus importants d'abord. height = point le plus haut actuellement dessiné : le comparer à la hauteur réelle du monument.";
    GetBuilding(BuildingId) = "get_building", "Emprise d'un bâtiment en mètres [est, nord] depuis son centre, tags, lieux et voisins. À lire avant model_landmark.";
    ModelLandmark(ModelLandmark) = "model_landmark", "Remplace un bâtiment par un modèle low poly fait de volumes (tours, nefs, toits, dômes, flèches). S'appuyer sur la connaissance du monument réel et sur l'emprise, keep_existing=true pour ajouter ce qui manque (statue, flèche) sans effacer l'existant. Vérifier avec capture_screenshot building_id et corriger.";
    SetArchitectureStyle(ArchitectureStyle) = "set_architecture_style", "Change l'architecture de toute la zone (murs, toits, fenêtres, balcons, mots des affiches) puis régénère. get_project_state.architecture donne le style actuel.";
    GetStreetviewImages(StreetviewImages) = "get_streetview_images", "Photos de rue d'un POI ou d'un point, à regarder avant de corriger un bâtiment.";
    UpdateBuilding(UpdateBuilding) = "update_building", "Corrige hauteur, toit, matériau, couleurs ou enseigne d'un bâtiment, puis régénère les couches concernées.";
    PlaceProp(PlaceProp) = "place_prop", "Ajoute un objet urbain (lampadaire, banc, fontaine, arbre…).";
    GenerateInterior(GenerateInterior) = "generate_interior", "Construit l'intérieur d'un POI à partir d'un plan (pièces rectangulaires, portes, meubles).";
    RunBlenderScript(BlenderScript) = "run_blender_script", "Exécute un script Blender en bac à sable (nécessite Blender). Exporter street_lamp.glb, bench.glb ou tree.glb (dossier courant), puis generate_layer layer=furniture pour les voir dans la scène.";
    CaptureScreenshot(Camera) = "capture_screenshot", "Capture la vue 3D pour vérifier le résultat.";
    TeleportPlayer(Teleport) = "teleport_player", "Déplace le personnage devant un lieu ou à l'intérieur.";
    SetTimeOfDay(TimeOfDay) = "set_time_of_day", "Change l'heure du cycle jour/nuit.";
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Image {
    pub mime: String,
    pub base64: String,
    pub caption: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Response {
    #[serde(default)]
    pub data: serde_json::Value,
    #[serde(default)]
    pub images: Vec<Image>,
    #[serde(default)]
    pub error: Option<String>,
}

impl Response {
    pub fn error(e: impl std::fmt::Display) -> Response {
        Response {
            error: Some(e.to_string()),
            ..Default::default()
        }
    }

    pub fn data(v: impl Serialize) -> Response {
        match serde_json::to_value(v) {
            Ok(data) => Response {
                data,
                ..Default::default()
            },
            Err(e) => Response::error(e),
        }
    }
}

pub fn socket_path() -> PathBuf {
    crate::config::home().join("gmt.sock")
}

/// Socket réservé à l'utilisateur ; aucun port réseau.
pub fn listen() -> anyhow::Result<UnixListener> {
    let path = socket_path();
    std::fs::create_dir_all(crate::config::home())?;
    anyhow::ensure!(
        UnixStream::connect(&path).is_err(),
        "une autre instance écoute déjà sur {}",
        path.display()
    );
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    // Windows : le dossier du profil est déjà réservé à l'utilisateur.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(listener)
}

const MAX_REQUEST: u64 = 4 << 20;

pub fn read_request(stream: &UnixStream) -> anyhow::Result<Request> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut line = String::new();
    BufReader::new(stream.take(MAX_REQUEST)).read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}

pub fn write_response(mut stream: &UnixStream, r: &Response) -> anyhow::Result<()> {
    serde_json::to_writer(stream, r)?;
    stream.write_all(b"\n")?;
    Ok(())
}

/// Côté MCP : envoie une requête et attend la réponse (génération longue possible).
pub fn call(request: &Request) -> anyhow::Result<Response> {
    let mut stream = UnixStream::connect(socket_path()).map_err(|_| {
        anyhow::anyhow!("Generate My Town n'est pas lancée : ouvrez l'application puis réessayez.")
    })?;
    stream.set_read_timeout(Some(Duration::from_secs(900)))?;
    serde_json::to_writer(&stream, request)?;
    stream.write_all(b"\n")?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    anyhow::ensure!(!line.is_empty(), "l'application a fermé la connexion");
    Ok(serde_json::from_str(&line)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_schemas_for_all_tools() {
        let t = tools();
        assert_eq!(t.len(), 18);
        for (name, _, schema) in &t {
            assert_eq!(schema["type"], "object", "{name}");
            assert_eq!(schema["additionalProperties"], false, "{name}");
        }
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let bad = r#"{"tool":"set_time_of_day","args":{"hours":12,"oups":1}}"#;
        assert!(serde_json::from_str::<Request>(bad).is_err());
        let ok = r#"{"tool":"set_time_of_day","args":{"hours":12}}"#;
        assert!(serde_json::from_str::<Request>(ok).is_ok());
    }
}
