//! `cargo run -p gmt-core --release --example pipeline -- <projet> <sud> <ouest> <nord> <est>`

use gmt_core::{config, geo::BBox, ipc::Layer, pipeline, project::Project};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    anyhow::ensure!(
        a.len() == 5,
        "usage : pipeline <projet> <sud> <ouest> <nord> <est>"
    );
    let n = |i: usize| a[i].parse::<f64>();
    let bbox = BBox {
        south: n(1)?,
        west: n(2)?,
        north: n(3)?,
        east: n(4)?,
    };
    let cfg = config::Config::load()?;
    bbox.validate(cfg.max_area_km2)?;
    let p = Project::create(&config::home(), &a[0], bbox)?;
    let t = std::time::Instant::now();
    let stats = pipeline::generate(&p, &cfg, Layer::All, false, &|m| eprintln!("{m}"))?;
    println!("{}", serde_json::to_string_pretty(&stats)?);
    println!("{}", serde_json::to_string_pretty(&pipeline::summary(&p)?)?);
    eprintln!(
        "Terminé en {:.1} s → {}",
        t.elapsed().as_secs_f32(),
        p.dir.display()
    );
    Ok(())
}
