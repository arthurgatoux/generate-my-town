# Generate My Town

Carte du monde → zone → ville 3D visitable, pilotée par Claude Desktop (MCP). macOS, Linux, Windows 10+. Aucun LLM embarqué.

## Lancer
```sh
cargo run --release -p gmt-app      # ou scripts/bundle.sh
```
1. Rechercher un lieu, « Sélectionner une zone » (≤ 10 km²), « Générer la ville en 3D ».
2. « ▶ Visiter » : ZQSD/WASD, flèches, souris (clic glissé), Maj, Espace, C (vue), E (porte).

## Connecter Claude Desktop
1. `cargo build --release`
2. Claude Desktop → Réglages → Développeur → Modifier la config (`~/Library/Application Support/Claude/claude_desktop_config.json`) :
```json
{
  "mcpServers": {
    "generate-my-town": {
      "command": "/CHEMIN/ABSOLU/generate-my-town/target/release/gmt-mcp"
    }
  }
}
```
(l'app affiche le bon chemin : bouton « Connexion Claude MCP », « Copier »)

3. Relancer Claude Desktop, garder l'app ouverte.
4. Demander : « Ouvre mon projet ma-ville et rends les lieux importants réalistes. »

Outils : `get_project_state`, `select_area`, `list_data_sources`, `generate_layer`, `get_scene_summary`,
`list_points_of_interest`, `get_streetview_images`, `update_building`, `place_prop`, `generate_interior`,
`run_blender_script`, `capture_screenshot`, `teleport_player`, `set_time_of_day`,
`list_landmarks`, `get_building`, `model_landmark`, `set_architecture_style`.

**Architecture** : choisie d'après les coordonnées (Paris, ouest et sud de la France, Japon, Royaume-Uni,
Amérique du Nord, Méditerranée, terres arides, Europe du Nord, sinon générique). Claude peut en écrire
une autre, enregistrée dans `<projet>/style.json`.

**Monuments** : demander à Claude « Ouvre le projet <nom> et modélise ses monuments en low poly ».
Depuis l'app, la case « Monuments modélisés par Claude après génération » le fait automatiquement :
l'app lance Claude Code (`claude`, abonnement requis) sans outils intégrés ni connecteurs. Journal : `<projet>/claude.log`.
Les modèles sont gardés dans `<projet>/landmarks.json` et restent visibles sans Claude.

## Configuration : `~/GenerateMyTown/config.toml` (créé au premier lancement)
```toml
google_api_key = "…"     # Street View Static API (optionnel)
mapillary_token = "…"    # repli ouvert (optionnel)
blender_path = "/Applications/Blender.app/Contents/MacOS/Blender"  # auto-détecté
max_area_km2 = 10
lidar_download = false   # nuages USGS (US)
```

## Données
OSM (Overpass) · IGN RGE ALTI + hauteurs LiDAR HD (France) · Copernicus DEM (ailleurs) ·
LAS/LAZ déposés dans `<projet>/sources/lidar/`. Hors ligne une fois la zone téléchargée, sauf images de rue.
Licences : [LICENSES-DATA.md](LICENSES-DATA.md).

## Limites
- Linux/Windows : compilés en CI, jamais lancés à la main. Linux : paquets `libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev libx11-dev libxcursor-dev libxi-dev libxrandr-dev` (Debian/Ubuntu). Pas de bundle (`scripts/bundle.sh` = macOS) : copier `gmt-app` et `gmt-mcp` côte à côte.
- `run_blender_script` : macOS seulement (bac à sable `sandbox-exec`).
- Overture Maps et extraits PBF non pris en charge.
- Nuages IGN LiDAR HD non téléchargés automatiquement (le raster de hauteurs l'est) ; LAS en pieds (State Plane) non géré.
- Toits à pans seulement sur les emprises à peu près rectangulaires, sinon plats.
