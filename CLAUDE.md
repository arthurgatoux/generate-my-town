# Generate My Town

App desktop Rust 100 % locale : carte du monde → sélection d'une zone → ville 3D visitable, pilotée par Claude Desktop via MCP. Aucun LLM embarqué.

## Préférences
- Arthur, dev web/automatisation. Réponses courtes, checklists, chemins exacts, pas de blabla.
- Ne pas commit/push sans demande.
- Mettre ce fichier à jour à chaque étape.

## Commandes
- Lancer : `cargo run -p gmt-app --release`
- MCP (lancé par Claude Desktop) : `target/release/gmt-mcp`
- Tests : `cargo test --workspace`
- Lint : `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`
- Pipeline sans UI : `cargo run -p gmt-core --release --example pipeline -- <projet> <sud> <ouest> <nord> <est>`
- Exécutables 3 OS : workflow `.github/workflows/build.yml` (manuel ou tag `v*`, artefacts). Bundle macOS : `scripts/bundle.sh` (Linux/Windows : copier `gmt-app` + `gmt-mcp` côte à côte ; paquets Linux dans `.github/workflows/ci.yml`)

## Architecture
| Crate | Rôle |
|---|---|
| `crates/gmt-core` | config, projet disque, sources, projection, génération, GLB, protocole IPC |
| `crates/gmt-app` | Bevy + egui : carte, scène, visite, serveur IPC |
| `crates/gmt-mcp` | serveur MCP stdio (rmcp), client IPC |

Flux : Claude Desktop ⇄ (stdio) `gmt-mcp` ⇄ (socket unix, JSON 1 ligne) `gmt-app` ⇄ `gmt-core`.

Pipeline : `terrain → buildings → roads → vegetation → furniture → pois`, chaque couche relançable seule.

Disque `~/GenerateMyTown/` : `config.toml`, `gmt.sock`, `assets/`, `tiles/`, `<projet>/{project.json, sources/, chunks/<couche>/*.glb, layers/*.json, overrides.json, props.json, markers.json, interiors/, journal.jsonl}`.

## Décisions
- **walkers 0.62** (pas 0.68) : seule ligne compatible avec egui 0.36 de `bevy_egui 0.43`.
- **avian3d** (pas rapier) : natif ECS, compatible Bevy 0.20, colliders trimesh directs, `MoveAndSlide` pour le personnage.
- **IPC = socket unix 0600** (pas de TCP) : rien sur le réseau, pas de jeton. Windows : AF_UNIX via `uds_windows` (même API que `std`), pas de chmod.
- Meshes à couleurs par sommet, un seul matériau : low-poly et peu de draw calls.
- Repère local : mètres, x = est, z = sud, y = altitude − altitude min.
- Images Street View : mémoire uniquement (TTL court), jamais sur disque.
- Licences : OSM ODbL (attribution dans l'UI), Copernicus DEM, IGN Licence Ouverte 2.0, personnage CC0 (Quaternius).
- Bâtiments : relief en géométrie (pas de textures). Maillages `base` (collision : murs et pans), `detail` (450 m), `fine` (130 m : croisillons, appuis, linteaux), `glow`. Toits à pans par décalage de l'emprise (L, U…), plats si hangar, > 18 m, > 900 m², cour intérieure ou décalage impossible. Rez-de-chaussée calé sur le sol médian.
- Monuments : volumes OSM `building:part` (Simple 3D Buildings, `parts.rs`), qui remplacent l'emprise s'ils en couvrent la moitié ; tours métalliques en treillis. Un override `height`/`roof` revient au bloc. Sans `building:part` dans OSM, rendu générique.
- Ponts (`layers.rs`, `roads`) : tronçons `bridge=*` raccordés bout à bout (même `highway`), tablier en pente droite entre les hauteurs du sol aux deux extrémités (jamais le lit de la rivière), dessous, garde-corps et piles (toutes les ~12 m si le sol est à > 2 m). Tout dans `base` ; les colliders (`world.rs`, `spawn_chunk`) couvrent terrain, **routes**, bâtiments, végétation, mobilier : sans la couche routes, on traversait les ponts. Tunnels ignorés. Pas de rails ni de `man_made=bridge`.
- `sources/osm.query` : si la requête change, les sources sont retéléchargées (cache conservé hors ligne).
- Monuments sans volumes OSM : Claude envoie des volumes (`model_landmark`, `landmark.rs`), rendus par `parts.rs`, stockés dans `landmarks.json`. Priorité : modèle de Claude > `building:part` > bloc générique.
- Automatisation : après une génération lancée **depuis l'UI**, `autopilot.rs` lance `claude -p` (sonnet, `--tools ""`, MCP de l'app seulement, outils listés). Témoin `claude_off` = case décochée. Jamais déclenché par un appel MCP (pas de boucle).
- `capture_screenshot building_id` cadre du sol au sommet ; `keep_existing` ajoute au rendu automatique (la statue de la Liberté n'a que son piédestal dans OSM).
- Architecture : `style.rs` (StylePack par région, par coordonnées, hors ligne) ; `style.json` le remplace. Priorité : `update_building` > tags OSM > style de zone.
- Enseignes (`signs.rs`) : texte composé par `parley` avec les polices système, rastérisé en rectangles (`fine`). Noms réels des commerces et rues (OSM) ; affiches par pays ou `StylePack.words`.
- Captures MCP rendues **hors écran** (JPEG 1280×800) : une fenêtre réduite donnait une image noire. L'UI n'y figure pas, les enseignes sont listées dans `nearby_labels`.
- Interface (egui, toasts, erreurs du cœur affichées) en anglais ; messages MCP destinés à Claude (réponses d'outils, `status: "en cours"`, prompt de `claude -p`) restés en français. Les repères déjà posés gardent leur nom « Repère N » (nouveaux : « Marker N »).
- Génération : réponse « en cours » après 40 s (les clients MCP abandonnent vers 60 s), suite via `get_project_state`.
- Assets Blender : `<projet>/blender/{street_lamp,bench,tree}.glb`, sinon `~/GenerateMyTown/assets/`.
- Visite : `Vehicle` {à pied, voiture, hélico} est un mode du `Player` (V), pas un corps physique : même `walk()` avec un rayon plus grand, conduite arcade sans inertie. Modèles en boîtes (`spawn_vehicles`).
- Plan de visite (M) : dessiné depuis `SceneData` (pas de tuiles), un clic pose un repère (`markers.json`, mètres locaux).

## Mesures (M5)
- Bâtiments détaillés : 0,25 km² = 0,92 M triangles, 1 km² = 2,15 M (chunks 285 Mo). Visite : 60 à 160 images/s selon le lancement (variation non expliquée, indépendante de la taille). 1 km² : environ 2 s de régénération avec les sources en cache (les 48 s d’origine étaient surtout des téléchargements). Matériau `stone` imposé = pas de volets. 9,9 km² (Vitré, 8 029 bâtiments) : 3 min, 1 Go de chunks, 1,9 Go de mémoire, 60 images/s, tout chargé d’un coup (pas de streaming : à revoir pour une zone de 10 km² très dense).

## Conventions
- `gmt-mcp` n'écrit que le protocole sur stdout ; logs sur stderr.
- Tests sans réseau ni `$HOME` (fixtures dans `crates/gmt-core/tests/fixtures/`, dossiers temporaires, `GMT_HOME`).
- Clés API : `~/GenerateMyTown/config.toml` uniquement.

## Vérifier visuellement
Lancer l'app avec `GMT_HOME=<dossier temporaire>`, envoyer une requête JSON par ligne sur `$GMT_HOME/gmt.sock`
(`{"tool":"capture_screenshot","args":{"overview":true}}`, image en base64). `GMT_DEBUG_SHOT=x.png` capture l'UI à 8 s et journalise les images/s.
Test du bac à sable (Blender requis) : `cargo test -p gmt-core sandbox -- --ignored`.

## Pièges connus
- `sandbox-exec` : un refus `file-read-data` l'emporte sur `allow file-read*` ; réautoriser `file-read-data` explicitement. Le test `sandbox` (ignoré par défaut) le vérifie : le relancer après toute retouche.
- `character.glb` : poids de skinning renormalisés (l'original casse les mains dans Bevy).
- Glyphes absents de la police egui : éviter « ← → ▭ ».
- `walkers` doit rester sur la même version d'egui que `bevy_egui`.

## Étapes
- [x] 0. Plan + CLAUDE.md + workspace qui compile
- [x] 1. Fenêtre + thème + carte + sélection (glisser-déposer du rectangle et recherche de lieu non testés à la main)
- [x] 2. Ingestion OSM + élévation + LiDAR (MNH IGN réel ; LAZ testé sur fichier synthétique ; USGS non testé)
- [x] 3. Génération 3D extérieure
- [x] 4. Mode visite (collisions testées ; clavier/souris non testés à la main)
- [x] 5. MCP + panneau de connexion (testé avec client factice, pas encore avec Claude Desktop)
- [x] 6. Boucle de réalisme (Street View / Mapillary non testés : aucune clé)
- [x] 7. Intérieurs
- [x] 8. Blender
- [x] 9. LOD, polish, packaging (`scripts/bundle.sh`)
- [x] 10. Voiture, hélico, plan et repères en visite (clavier/souris non testés à la main)

## Multiplateforme
- CI : macOS + Linux + Windows. Linux/Windows jamais lancés à la main (compilation seule). `run_blender_script` reste macOS (`sandbox-exec`), refusé ailleurs.
- Exécutables : `EXE_SUFFIX` pour `gmt-mcp`, `claude(.exe/.cmd)`, `blender(.exe)` ; `windows_subsystem = "windows"` en release pour `gmt-app` seulement.

## Reste possible
Overture, extraits PBF, bac à sable Blender Linux (bwrap) / Windows, signature du .app, toits complexes, façades/personnage générés par Blender.
