pub mod blender;
pub mod buildings;
pub mod config;
pub mod elevation;
pub mod geo;
pub mod glb;
pub mod imagery;
pub mod interior;
pub mod ipc;
pub mod landmark;
pub mod layers;
pub mod lidar;
pub mod mesh;
pub mod osm;
pub mod parts;
pub mod pipeline;
pub mod project;
pub mod signs;
pub mod style;

/// User-Agent générique : aucune donnée personnelle envoyée aux services.
pub const USER_AGENT: &str = concat!("generate-my-town/", env!("CARGO_PKG_VERSION"));

pub fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(USER_AGENT)
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .build()
        .into()
}

/// GET binaire avec limite de taille large (dalles DEM / LiDAR).
pub fn http_get(url: &str) -> anyhow::Result<Vec<u8>> {
    let mut res = http_agent().get(url).call()?;
    Ok(res.body_mut().with_config().limit(1 << 31).read_to_vec()?)
}
