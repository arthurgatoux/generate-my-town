# Generate My Town

**Pick any spot on Earth. Walk through it in 3D. Let Claude make it look real.**

Generate My Town is a desktop app that turns a rectangle on a world map into a low-poly 3D city you can walk, drive and fly through. The terrain, buildings, roads, bridges, trees and street furniture are built from open geodata. Claude Desktop then drives the app over [MCP](https://modelcontextprotocol.io) to refine the result: it models landmarks, adjusts architecture, furnishes interiors and checks its own work with screenshots.

Everything runs on your machine. No server, no cloud, no embedded LLM. macOS, Linux and Windows 10+.

---

## Why you might like it

- **Real places, not a generic map.** Your street, your hometown, a holiday spot. Buildings keep their real footprints, heights, roof shapes and shop names.
- **Offline once generated.** Sources are cached on disk. Only Street View images need a connection.
- **Claude is the art director.** Ask in plain language ("open my project and model its monuments in low poly") and watch it work through 18 MCP tools.
- **Fast to explore.** One mesh material, vertex colours and LODs. Our reference 1 km² area (2.1 M triangles) regenerates in about 2 s from cache.
- **Private by design.** The app talks to Claude Desktop through a local unix socket (mode 0600). Nothing listens on the network.

## Features

| Area | What you get |
|---|---|
| **Map** | World map, place search, drag-and-drop rectangle (up to 10 km²). |
| **Terrain** | IGN RGE ALTI + LiDAR height model (France), Copernicus DEM elsewhere, USGS 3DEP LiDAR (US), or your own LAS/LAZ files. |
| **Buildings** | OSM footprints extruded in geometry (no textures): pitched roofs, windows, shutters, lintels, sills. Details appear as you get closer (LOD at 450 m and 130 m). |
| **Regional architecture** | Style packs picked from the coordinates (Paris, western and southern France, Japan, UK, North America, Mediterranean, arid regions, Northern Europe). Claude can write its own. |
| **Landmarks** | OSM `building:part` volumes, lattice towers, or low-poly models authored by Claude. |
| **Roads and bridges** | Roads, sidewalks and markings. Bridges get a real deck, parapets and piers, and are solid to walk on. |
| **Signs** | Real shop and street names, typeset with system fonts. |
| **Vegetation and furniture** | Trees, lamps, benches. Optional detailed props generated in Blender. |
| **Interiors** | Rooms generated on demand for any building. |
| **Visit mode** | On foot, by car or by helicopter. Time-of-day control, a top-down plan with markers, teleporting. |
| **Realism loop** | Claude sees the scene through off-screen screenshots, compares it with Street View or Mapillary, then fixes buildings and props. |

Pipeline: `terrain → buildings → roads → vegetation → furniture → POIs`. Each layer can be regenerated on its own.

## Tech stack

| Layer | Choice |
|---|---|
| Language | Rust (edition 2024), three crates in one workspace |
| 3D engine | [Bevy](https://bevy.org) 0.20 |
| UI | egui via `bevy_egui`; map via [walkers](https://crates.io/crates/walkers) |
| Physics | [avian3d](https://crates.io/crates/avian3d): trimesh colliders and a capsule character controller |
| MCP | [rmcp](https://crates.io/crates/rmcp) over stdio |
| IPC | JSON lines over a unix socket (AF_UNIX on Windows through `uds_windows`) |
| Text and meshes | `parley` + `swash` for signs, `earcutr` for triangulation, `gltf` for GLB I/O |
| Geodata | OSM (Overpass), IGN, Copernicus, USGS, `las` (LAZ), `tiff` |

```
Claude Desktop ⇄ (stdio) gmt-mcp ⇄ (unix socket) gmt-app ⇄ gmt-core
```

| Crate | Role |
|---|---|
| `crates/gmt-core` | Config, project on disk, data sources, projection, generation, GLB export, IPC protocol |
| `crates/gmt-app` | Bevy + egui: map, scene, visit mode, IPC server |
| `crates/gmt-mcp` | MCP stdio server and IPC client |

## Installation

### Requirements
- Rust stable, recent enough for edition 2024 (1.85 or later). Install with [rustup](https://rustup.rs).
- A GPU with Metal, Vulkan or DirectX 12.
- **Linux (Debian/Ubuntu):**
  ```sh
  sudo apt install libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev libx11-dev libxcursor-dev libxi-dev libxrandr-dev
  ```
- Optional: [Blender](https://www.blender.org) (detailed props), [Claude Code](https://claude.com/claude-code) (automatic landmark modelling), a Google Street View API key.

### Build and run
```sh
git clone https://github.com/arthurgatoux/generate-my-town.git
cd generate-my-town
cargo run -p gmt-app --release
```

Always use `--release`: Bevy is far too slow in debug.

macOS app bundle (unsigned): `scripts/bundle.sh` produces `dist/Generate My Town.app`. On Linux and Windows, copy `gmt-app` and `gmt-mcp` side by side.

Prebuilt binaries: run the **Build** workflow (Actions tab → Run workflow, or push a `v*` tag). Each run uploads one artifact per OS, with `gmt-app(.exe)` and `gmt-mcp(.exe)` side by side (macOS: the `.app`).

### First city
1. Search for a place and click **Select an area** (10 km² maximum).
2. Click **Generate the 3D city**.
3. Click **▶ Visit**. Controls: `WASD`/`ZQSD` and up/down arrows to move, left/right arrows or mouse drag to look, `Shift` to run, `Space` to jump, `C` camera, `E` doors, `V` vehicle (foot, car, helicopter), `M` plan.

### Connect Claude Desktop
1. `cargo build --release`
2. In Claude Desktop: Settings → Developer → Edit config, then add:
   ```json
   {
     "mcpServers": {
       "generate-my-town": {
         "command": "/ABSOLUTE/PATH/generate-my-town/target/release/gmt-mcp"
       }
     }
   }
   ```
   The app shows the exact path under **Claude MCP connection** → **Copy**.
3. Restart Claude Desktop and keep the app open.
4. Ask: *"Open my project my-town and make the important places look realistic."*

**MCP tools:** `get_project_state`, `select_area`, `list_data_sources`, `generate_layer`, `get_scene_summary`, `list_points_of_interest`, `get_streetview_images`, `update_building`, `place_prop`, `generate_interior`, `run_blender_script`, `capture_screenshot`, `teleport_player`, `set_time_of_day`, `list_landmarks`, `get_building`, `model_landmark`, `set_architecture_style`.

### Configuration
Created on first launch at `~/GenerateMyTown/config.toml`:
```toml
google_api_key = "…"     # Street View Static API (optional)
mapillary_token = "…"    # open fallback (optional)
blender_path = "/Applications/Blender.app/Contents/MacOS/Blender"  # auto-detected
max_area_km2 = 10
lidar_download = false   # USGS point clouds (US)
```
API keys live in this file only.

## Getting the best results

**A good workflow**
1. **Generate a small area first** (about 0.25 to 1 km²) to check the place is what you expect, then enlarge.
2. **Open the project in Claude Desktop** once the app shows a city. Claude works on the project you name, so use the project name from the app.
3. **Ask for one thing at a time.** "Model the landmarks", then "set a Mediterranean style", then "fix the church on the main square" works better than one big request.
4. **Let Claude look.** It can take screenshots (`capture_screenshot`, with an overview, a building or a position). Ask it to check its work after each change.
5. **Walk the result yourself.** Use the visit mode (**▶ Visit**) to spot what looks off, and tell Claude where (a building, a street, a landmark name).
6. **Regenerate only what changed.** **Regenerate** reruns the whole pipeline from cache. To redo one layer (terrain, buildings, roads, vegetation, furniture, POIs), ask Claude to run `generate_layer` on it.

**Prompts that work**
- *"Open the project my-town and model its landmarks in low poly."*
- *"Which buildings near the main square look wrong? Take screenshots and fix them."*
- *"Use Street View to compare the town hall with reality, then update it."* (needs a Street View key, or Mapillary)
- *"Set an architecture style that fits this region."*
- *"Teleport me to the market and set the time to sunset."*
- *"Furnish the interior of the bakery."*

**Good habits**
- **Use the plan and markers** (**Plan and markers**, `M`) to find your way around and keep notes on places. Markers are saved in the project but Claude cannot see them: to point at something, give it a building id, a name or an address.
- **Fix one building by name or id.** Claude's edits (`update_building`) take priority over OSM tags, which take priority over the regional style.
- **If OSM is thin, expect plain blocks.** Buildings without detailed OSM tags get a generic look. Ask Claude to refine the ones you care about instead of all of them.
- **Click the landmark checkbox** if you want landmarks modelled automatically after each generation started from the app. It never fires from an MCP call, so Claude cannot loop on itself.
- **Detailed props:** the **Detailed assets (Blender)** button builds nicer lamps, benches and trees (macOS, Blender installed), then regenerates the furniture layer. Rebuild the app after editing the script, since it is embedded at compile time.
- **Keep the app open** while Claude is working. Claude Desktop talks to the running app. A generation longer than 40 s answers "in progress"; ask for the project state to follow it.
- **Read the log** at `<project>/claude.log` if the automatic landmark step seems to do nothing.

## Recommendations

- **Start small.** Try 0.25 to 1 km² first. A 1 km² area makes about 285 MB of chunks. The largest area we measured (9.9 km², 8,029 buildings) took 3 minutes to generate, 1 GB of disk and 1.9 GB of memory, and ran at 60 fps. The whole area loads at once with no streaming, so very dense 10 km² zones are the first thing to watch.
- **Hardware.** Any recent integrated GPU handles a 1 km² area. For 10 km², plan on 16 GB of RAM and a dedicated or Apple Silicon GPU. This is a rule of thumb from the numbers above, not a benchmark.
- **Disk.** Keep a few GB free in `~/GenerateMyTown/`.
- **Be kind to public servers.** OSM servers want one area at a time. Re-runs use the cache.
- **France gives the best terrain.** IGN LiDAR heights are the most precise source. Elsewhere, Copernicus (30 m) is smoother.
- **Let Claude finish the job.** Generate first, then ask it to model landmarks and set the architecture style. The checkbox **Landmarks modelled by Claude after generation** does this for you through Claude Code (subscription needed). The log is `<project>/claude.log`.
- **Street View is optional.** Without a key, the realism loop still works with Mapillary or with screenshots alone.

## Data and licences

OSM (Overpass) · IGN RGE ALTI and LiDAR HD · Copernicus DEM · USGS 3DEP · Mapillary · Google Street View (on demand, memory only, never written to disk).

Attributions and obligations are listed in [LICENSES-DATA.md](LICENSES-DATA.md). The code is MIT-licensed (see `Cargo.toml`). The character model is CC0 (Quaternius).

## Current limits

- Linux and Windows are built and tested in CI but have never been run by hand. Please report issues.
- `run_blender_script` works on macOS only (it uses `sandbox-exec`).
- Overture Maps and PBF extracts are not supported.
- IGN LiDAR HD point clouds are not downloaded automatically (the height raster is). LAS files in feet (State Plane) are not handled.
- Pitched roofs only fit roughly rectangular footprints. Others fall back to flat roofs.
- Tunnels and rail bridges are ignored.

Contributor and architecture notes: [CLAUDE.md](CLAUDE.md).
