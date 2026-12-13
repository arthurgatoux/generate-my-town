//! Grilles d'altitude : IGN (RGE ALTI, LiDAR HD MNH) ou Copernicus GLO-30.

use crate::geo::BBox;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::Path;

pub const IGN_DEM: &str = "ELEVATION.ELEVATIONGRIDCOVERAGE.HIGHRES";
pub const IGN_MNH: &str = "IGNF_LIDAR-HD_MNH_ELEVATION.ELEVATIONGRIDCOVERAGE.WGS84G";

/// Grille régulière sur la bbox ; ligne 0 = nord.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Grid {
    pub bbox: BBox,
    pub nx: usize,
    pub ny: usize,
    pub source: String,
    pub values: Vec<f32>,
}

impl Grid {
    pub fn flat(bbox: BBox) -> Grid {
        Grid {
            bbox,
            nx: 2,
            ny: 2,
            source: "plat".into(),
            values: vec![0.0; 4],
        }
    }

    /// Interpolation bilinéaire, bornée à la grille.
    pub fn sample(&self, lat: f64, lon: f64) -> f32 {
        let b = &self.bbox;
        let fx = ((lon - b.west) / (b.east - b.west)).clamp(0.0, 1.0) * (self.nx - 1) as f64;
        let fy = ((b.north - lat) / (b.north - b.south)).clamp(0.0, 1.0) * (self.ny - 1) as f64;
        let (x0, y0) = (fx as usize, fy as usize);
        let (x1, y1) = ((x0 + 1).min(self.nx - 1), (y0 + 1).min(self.ny - 1));
        let (tx, ty) = ((fx - x0 as f64) as f32, (fy - y0 as f64) as f32);
        let v = |x: usize, y: usize| self.values[y * self.nx + x];
        let top = v(x0, y0) * (1.0 - tx) + v(x1, y0) * tx;
        let bot = v(x0, y1) * (1.0 - tx) + v(x1, y1) * tx;
        top * (1.0 - ty) + bot * ty
    }

    pub fn min(&self) -> f32 {
        self.values.iter().copied().fold(f32::MAX, f32::min)
    }
}

fn grid_size(bbox: &BBox, step_m: f64) -> (usize, usize) {
    let (w, h) = bbox.size_m();
    let n = |m: f64| ((m / step_m).ceil() as usize + 1).clamp(2, 2048);
    (n(w), n(h))
}

/// Raster float32 via le WMS de la Géoplateforme (Licence Ouverte 2.0).
pub fn ign(bbox: &BBox, layer: &str, step_m: f64) -> anyhow::Result<Grid> {
    let (nx, ny) = grid_size(bbox, step_m);
    let url = format!(
        "https://data.geopf.fr/wms-r/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap&LAYERS={layer}&STYLES=&FORMAT=image/x-bil;bits=32&CRS=EPSG:4326&BBOX={},{},{},{}&WIDTH={nx}&HEIGHT={ny}",
        bbox.south, bbox.west, bbox.north, bbox.east
    );
    let data = crate::http_get(&url)?;
    let values = decode_bil(&data, nx * ny)?;
    Ok(Grid {
        bbox: *bbox,
        nx,
        ny,
        source: layer.to_owned(),
        values,
    })
}

fn decode_bil(data: &[u8], n: usize) -> anyhow::Result<Vec<f32>> {
    anyhow::ensure!(
        data.len() == n * 4,
        "réponse IGN inattendue ({} octets)",
        data.len()
    );
    let mut v: Vec<f32> = data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    // -99999 = pas de donnée : on bouche avec la plus petite valeur valide.
    let valid = |x: &f32| x.is_finite() && *x > -500.0 && *x < 9000.0;
    let min = v.iter().copied().filter(valid).fold(f32::MAX, f32::min);
    anyhow::ensure!(min != f32::MAX, "aucune donnée IGN sur cette zone");
    v.iter_mut().filter(|x| !valid(x)).for_each(|x| *x = min);
    Ok(v)
}

fn copernicus_name(lat: i32, lon: i32) -> String {
    let ns = if lat >= 0 { 'N' } else { 'S' };
    let ew = if lon >= 0 { 'E' } else { 'W' };
    format!(
        "Copernicus_DSM_COG_10_{ns}{:02}_00_{ew}{:03}_00_DEM",
        lat.abs(),
        lon.abs()
    )
}

struct Tile {
    w: usize,
    h: usize,
    data: Vec<f32>,
}

fn load_tile(cache: &Path, lat: i32, lon: i32) -> anyhow::Result<Tile> {
    let name = copernicus_name(lat, lon);
    let path = cache.join(format!("{name}.tif"));
    if !path.exists() {
        let url = format!("https://copernicus-dem-30m.s3.amazonaws.com/{name}/{name}.tif");
        crate::project::write_atomic(&path, &crate::http_get(&url)?)?;
    }
    let file = std::io::BufReader::new(std::fs::File::open(&path)?);
    let mut dec = tiff::decoder::Decoder::new(file)?;
    let (w, h) = dec.dimensions()?;
    let tiff::decoder::DecodingResult::F32(data) = dec.read_image()? else {
        anyhow::bail!("{name} : format de pixel inattendu");
    };
    Ok(Tile {
        w: w as usize,
        h: h as usize,
        data,
    })
}

/// Copernicus DEM GLO-30 (dalles 1°×1° en cache dans `cache`).
pub fn copernicus(bbox: &BBox, cache: &Path) -> anyhow::Result<Grid> {
    let (nx, ny) = grid_size(bbox, 15.0);
    let mut tiles: HashMap<(i32, i32), Tile> = HashMap::new();
    let mut values = Vec::with_capacity(nx * ny);
    for j in 0..ny {
        let lat = bbox.north - (bbox.north - bbox.south) * j as f64 / (ny - 1) as f64;
        for i in 0..nx {
            let lon = bbox.west + (bbox.east - bbox.west) * i as f64 / (nx - 1) as f64;
            let key = (lat.floor() as i32, lon.floor() as i32);
            let t = match tiles.entry(key) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => e.insert(load_tile(cache, key.0, key.1)?),
            };
            let x = (((lon - key.1 as f64) * t.w as f64) as usize).min(t.w - 1);
            let y = (((key.0 as f64 + 1.0 - lat) * t.h as f64) as usize).min(t.h - 1);
            values.push(t.data[y * t.w + x]);
        }
    }
    Ok(Grid {
        bbox: *bbox,
        nx,
        ny,
        source: "Copernicus DEM GLO-30".into(),
        values,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilinear_north_up() {
        let bbox = BBox {
            south: 0.0,
            west: 0.0,
            north: 1.0,
            east: 1.0,
        };
        let g = Grid {
            bbox,
            nx: 2,
            ny: 2,
            source: String::new(),
            values: vec![10., 20., 0., 0.],
        };
        assert_eq!(g.sample(1.0, 0.0), 10.0);
        assert_eq!(g.sample(0.0, 1.0), 0.0);
        assert_eq!(g.sample(0.5, 0.5), 7.5);
        assert_eq!(g.sample(9.0, 9.0), 20.0);
    }

    #[test]
    fn bil_nodata_is_filled() {
        let bytes: Vec<u8> = [5.0f32, -99999.0, 7.0]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        assert_eq!(decode_bil(&bytes, 3).unwrap(), vec![5.0, 5.0, 7.0]);
        assert!(decode_bil(&bytes, 4).is_err());
    }

    #[test]
    fn tile_names() {
        assert_eq!(
            copernicus_name(48, -2),
            "Copernicus_DSM_COG_10_N48_00_W002_00_DEM"
        );
    }
}
