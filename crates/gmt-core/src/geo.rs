//! Coordonnées : bbox WGS84, repère local métrique et projections LiDAR.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const M_PER_DEG_LAT: f64 = 110_540.0;
const M_PER_DEG_LON: f64 = 111_320.0;

/// Rectangle géographique en degrés WGS84.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BBox {
    pub south: f64,
    pub west: f64,
    pub north: f64,
    pub east: f64,
}

impl BBox {
    pub fn validate(&self, max_km2: f64) -> anyhow::Result<()> {
        let ok = self.south >= -85.0
            && self.north <= 85.0
            && self.west >= -180.0
            && self.east <= 180.0
            && self.south < self.north
            && self.west < self.east;
        anyhow::ensure!(
            ok,
            "bbox invalide : attendu south<north, west<east en degrés WGS84"
        );
        let km2 = self.area_km2();
        anyhow::ensure!(
            km2 <= max_km2,
            "zone trop grande : {km2:.2} km² (max {max_km2} km², voir max_area_km2 dans config.toml)"
        );
        anyhow::ensure!(km2 >= 0.0004, "zone trop petite (min 20 m × 20 m)");
        Ok(())
    }

    pub fn center(&self) -> (f64, f64) {
        (
            (self.south + self.north) / 2.0,
            (self.west + self.east) / 2.0,
        )
    }

    pub fn area_km2(&self) -> f64 {
        let (w, h) = self.size_m();
        w * h / 1e6
    }

    /// (largeur est-ouest, hauteur nord-sud) en mètres.
    pub fn size_m(&self) -> (f64, f64) {
        let (lat, _) = self.center();
        (
            (self.east - self.west) * M_PER_DEG_LON * lat.to_radians().cos(),
            (self.north - self.south) * M_PER_DEG_LAT,
        )
    }

    pub fn contains(&self, lat: f64, lon: f64) -> bool {
        lat >= self.south && lat <= self.north && lon >= self.west && lon <= self.east
    }

    /// Couverture approximative du raster IGN (métropole).
    pub fn in_france(&self) -> bool {
        let (lat, lon) = self.center();
        (41.3..=51.1).contains(&lat) && (-5.2..=9.6).contains(&lon)
    }

    pub fn frame(&self) -> Frame {
        let (lat0, lon0) = self.center();
        Frame { lat0, lon0 }
    }
}

/// Repère local : x vers l'est, z vers le sud, en mètres, centré sur la zone.
#[derive(Debug, Clone, Copy)]
pub struct Frame {
    pub lat0: f64,
    pub lon0: f64,
}

impl Frame {
    pub fn to_local(&self, lat: f64, lon: f64) -> [f32; 2] {
        let k = M_PER_DEG_LON * self.lat0.to_radians().cos();
        [
            ((lon - self.lon0) * k) as f32,
            (-(lat - self.lat0) * M_PER_DEG_LAT) as f32,
        ]
    }

    pub fn to_geo(&self, x: f32, z: f32) -> (f64, f64) {
        let k = M_PER_DEG_LON * self.lat0.to_radians().cos();
        (
            self.lat0 - z as f64 / M_PER_DEG_LAT,
            self.lon0 + x as f64 / k,
        )
    }
}

/// WGS84 → Lambert-93 (EPSG:2154), pour les nuages IGN.
pub fn lambert93(lat: f64, lon: f64) -> (f64, f64) {
    const E: f64 = 0.081_819_191_042_8;
    const N: f64 = 0.725_607_765_053_267;
    const C: f64 = 11_754_255.426_096;
    const XS: f64 = 700_000.0;
    const YS: f64 = 12_655_612.049_876;
    let phi = lat.to_radians();
    let es = E * phi.sin();
    let iso = (std::f64::consts::FRAC_PI_4 + phi / 2.0).tan().ln()
        - E / 2.0 * ((1.0 + es) / (1.0 - es)).ln();
    let r = C * (-N * iso).exp();
    let g = N * (lon - 3.0).to_radians();
    (XS + r * g.sin(), YS - r * g.cos())
}

/// WGS84 → UTM (zone donnée), pour les nuages USGS.
pub fn utm(lat: f64, lon: f64, zone: u8) -> (f64, f64) {
    const A: f64 = 6_378_137.0;
    const E2: f64 = 0.006_694_379_990_14;
    const K0: f64 = 0.9996;
    let ep2 = E2 / (1.0 - E2);
    let phi = lat.to_radians();
    let lam0 = (zone as f64 * 6.0 - 183.0).to_radians();
    let n = A / (1.0 - E2 * phi.sin().powi(2)).sqrt();
    let t = phi.tan().powi(2);
    let c = ep2 * phi.cos().powi(2);
    let a = phi.cos() * (lon.to_radians() - lam0);
    let m = A
        * ((1.0 - E2 / 4.0 - 3.0 * E2 * E2 / 64.0 - 5.0 * E2.powi(3) / 256.0) * phi
            - (3.0 * E2 / 8.0 + 3.0 * E2 * E2 / 32.0 + 45.0 * E2.powi(3) / 1024.0)
                * (2.0 * phi).sin()
            + (15.0 * E2 * E2 / 256.0 + 45.0 * E2.powi(3) / 1024.0) * (4.0 * phi).sin()
            - 35.0 * E2.powi(3) / 3072.0 * (6.0 * phi).sin());
    let x = 500_000.0
        + K0 * n
            * (a + (1.0 - t + c) * a.powi(3) / 6.0
                + (5.0 - 18.0 * t + t * t + 72.0 * c - 58.0 * ep2) * a.powi(5) / 120.0);
    let mut y = K0
        * (m + n
            * phi.tan()
            * (a * a / 2.0
                + (5.0 - t + 9.0 * c + 4.0 * c * c) * a.powi(4) / 24.0
                + (61.0 - 58.0 * t + t * t + 600.0 * c - 330.0 * ep2) * a.powi(6) / 720.0));
    if lat < 0.0 {
        y += 10_000_000.0;
    }
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_roundtrip_and_area() {
        let b = BBox {
            south: 48.12,
            west: -1.22,
            north: 48.129,
            east: -1.2065,
        };
        assert!((b.area_km2() - 1.0).abs() < 0.05, "{}", b.area_km2());
        let f = b.frame();
        let [x, z] = f.to_local(48.129, -1.2065);
        assert!(x > 0.0 && z < 0.0);
        let (lat, lon) = f.to_geo(x, z);
        assert!((lat - 48.129).abs() < 1e-6 && (lon + 1.2065).abs() < 1e-6);
        assert!(b.validate(2.0).is_ok());
        assert!(b.validate(0.5).is_err());
        assert!(
            BBox {
                south: 1.0,
                west: 0.0,
                north: 0.0,
                east: 1.0
            }
            .validate(1e9)
            .is_err()
        );
    }

    #[test]
    fn projections_match_reference_points() {
        // Origine Lambert-93 : 46,5°N 3°E → (700000, 6600000)
        let (x, y) = lambert93(46.5, 3.0);
        assert!(
            (x - 700_000.0).abs() < 0.5 && (y - 6_600_000.0).abs() < 0.5,
            "{x} {y}"
        );
        // Méridien central UTM 31 à l'équateur
        let (x, y) = utm(0.0, 3.0, 31);
        assert!((x - 500_000.0).abs() < 0.01 && y.abs() < 0.01);
        let (_, y) = utm(45.0, 3.0, 31);
        assert!((y - 4_982_950.4).abs() < 1.0, "{y}");
    }
}
