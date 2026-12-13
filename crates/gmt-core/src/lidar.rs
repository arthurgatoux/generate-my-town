//! Hauteurs de bâtiments depuis des nuages LAS/LAZ (IGN LiDAR HD, USGS 3DEP).
//! Placez vos dalles dans `<projet>/sources/lidar/`.

use crate::geo::{BBox, Frame, lambert93, utm};
use crate::mesh::point_in_polygon;
use crate::osm::{P2, Poly};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub fn files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("laz") || x.eq_ignore_ascii_case("las"))
        })
        .collect()
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p) as usize]
}

/// Hauteur = 90ᵉ centile des points dans l'emprise − sol (5ᵉ centile autour).
/// shortcut: CRS supposé Lambert-93 (France) ou UTM mètres (ailleurs) ; le State Plane
/// en pieds n'est pas géré, ajouter la lecture du VLR WKT si nécessaire.
pub fn building_heights(
    dir: &Path,
    bbox: &BBox,
    buildings: &[Poly],
) -> anyhow::Result<HashMap<String, f32>> {
    let files = files(dir);
    if files.is_empty() {
        return Ok(HashMap::new());
    }
    let frame: Frame = bbox.frame();
    let france = bbox.in_france();
    let zone = ((bbox.center().1 + 180.0) / 6.0).floor() as u8 + 1;
    let project = |p: P2| {
        let (lat, lon) = frame.to_geo(p[0], p[1]);
        let (x, y) = if france {
            lambert93(lat, lon)
        } else {
            utm(lat, lon, zone)
        };
        [x, y]
    };
    // Emprises projetées, indexées par cases de 32 m.
    const CELL: f64 = 32.0;
    let origin = project([0.0, 0.0]);
    let polys: Vec<Vec<P2>> = buildings
        .iter()
        .map(|b| {
            b.outer
                .iter()
                .map(|&p| {
                    let q = project(p);
                    [(q[0] - origin[0]) as f32, (q[1] - origin[1]) as f32]
                })
                .collect()
        })
        .collect();
    let mut index: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    let cell = |v: f64| (v / CELL).floor() as i32;
    for (i, poly) in polys.iter().enumerate() {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in poly {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        for cx in cell(lo[0] as f64 - 4.0)..=cell(hi[0] as f64 + 4.0) {
            for cy in cell(lo[1] as f64 - 4.0)..=cell(hi[1] as f64 + 4.0) {
                index.entry((cx, cy)).or_default().push(i);
            }
        }
    }
    let mut roof: Vec<Vec<f64>> = vec![Vec::new(); polys.len()];
    let mut near: Vec<Vec<f64>> = vec![Vec::new(); polys.len()];
    for file in files {
        let mut reader = las::Reader::from_path(&file)?;
        // Lecture par lots : une dalle peut compter des dizaines de millions de points.
        loop {
            let batch = reader.read_points(1_000_000)?;
            if batch.is_empty() {
                break;
            }
            for point in batch.points() {
                let p = point?;
                let (x, y) = (p.x - origin[0], p.y - origin[1]);
                let Some(list) = index.get(&(cell(x), cell(y))) else {
                    continue;
                };
                for &i in list {
                    if point_in_polygon([x as f32, y as f32], &polys[i]) {
                        roof[i].push(p.z);
                    } else {
                        near[i].push(p.z);
                    }
                }
            }
        }
    }
    Ok(buildings
        .iter()
        .zip(roof.iter_mut().zip(near.iter_mut()))
        .filter(|(_, (r, n))| r.len() >= 8 && n.len() >= 8)
        .filter_map(|(b, (r, n))| {
            let h = (percentile(r, 0.9) - percentile(n, 0.05)) as f32;
            (2.0..400.0).contains(&h).then(|| (b.id.clone(), h))
        })
        .collect())
}

/// Télécharge les dalles USGS 3DEP couvrant la zone (lourd, activé par `lidar_download`).
pub fn download_usgs(bbox: &BBox, dir: &Path) -> anyhow::Result<usize> {
    let url = format!(
        "https://tnmaccess.nationalmap.gov/api/v1/products?datasets=Lidar%20Point%20Cloud%20(LPC)&bbox={},{},{},{}&max=4&outputFormat=JSON",
        bbox.west, bbox.south, bbox.east, bbox.north
    );
    let v: serde_json::Value = serde_json::from_slice(&crate::http_get(&url)?)?;
    let mut n = 0;
    for item in v["items"].as_array().into_iter().flatten() {
        let Some(u) = item["downloadURL"].as_str().filter(|u| u.ends_with(".laz")) else {
            continue;
        };
        let name = u.rsplit('/').next().unwrap_or("tile.laz");
        let path = dir.join(name);
        if !path.exists() {
            crate::project::write_atomic(&path, &crate::http_get(u)?)?;
        }
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_height_from_laz() {
        let bbox = BBox {
            south: 48.0,
            west: 1.0,
            north: 48.002,
            east: 1.003,
        };
        let frame = bbox.frame();
        let poly = Poly {
            id: "w1".into(),
            tags: Default::default(),
            outer: vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.]],
            holes: vec![],
        };
        let dir = std::env::temp_dir().join(format!("gmt-laz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut builder = las::Builder::from((1, 4));
        builder.point_format.is_compressed = true;
        let transform = las::Transform {
            scale: 0.01,
            offset: 0.0,
        };
        builder.transforms = las::Vector {
            x: transform,
            y: transform,
            z: transform,
        };
        let mut w =
            las::Writer::from_path(dir.join("t.laz"), builder.into_header().unwrap()).unwrap();
        for i in -3..13 {
            for j in -3..13 {
                let (x, z) = (i as f32 + 0.5, j as f32 + 0.5);
                let (lat, lon) = frame.to_geo(x, z);
                let (px, py) = lambert93(lat, lon);
                let inside = (0..10).contains(&i) && (0..10).contains(&j);
                let point = las::Point {
                    x: px,
                    y: py,
                    z: if inside { 107.0 } else { 100.0 },
                    return_number: 1,
                    number_of_returns: 1,
                    ..Default::default()
                };
                w.write_point(point).unwrap();
            }
        }
        w.close().unwrap();
        drop(w);
        let h = building_heights(&dir, &bbox, &[poly]).unwrap();
        assert!((h["w1"] - 7.0).abs() < 0.1, "{h:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
