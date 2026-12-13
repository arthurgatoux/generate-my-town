//! Images de rue. Jamais écrites sur disque : cache mémoire court seulement.

use crate::config::Config;
use anyhow::{Context, bail};
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Picture {
    pub data: Vec<u8>,
    pub heading: f32,
    pub caption: String,
}

pub trait ImageryProvider: Send {
    fn name(&self) -> &'static str;
    /// `headings` vide = viser le point demandé.
    fn images(&self, lat: f64, lon: f64, headings: &[f32]) -> anyhow::Result<Vec<Picture>>;
}

/// Cap (degrés, 0 = nord) du point a vers le point b.
pub fn bearing(a: (f64, f64), b: (f64, f64)) -> f32 {
    let dx = (b.1 - a.1) * a.0.to_radians().cos();
    let dy = b.0 - a.0;
    (dx.atan2(dy).to_degrees() as f32).rem_euclid(360.0)
}

fn angle_gap(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

/// Les erreurs HTTP ne doivent jamais recopier l'URL (elle contient la clé).
fn get(url: &str, what: &str) -> anyhow::Result<Vec<u8>> {
    crate::http_get(url).map_err(|e| match e.downcast_ref::<ureq::Error>() {
        Some(ureq::Error::StatusCode(c)) => {
            anyhow::anyhow!("{what} : HTTP {c} (clé invalide ou quota ?)")
        }
        _ => anyhow::anyhow!("{what} : réseau indisponible"),
    })
}

pub struct StreetView {
    pub key: String,
}

impl ImageryProvider for StreetView {
    fn name(&self) -> &'static str {
        "Google Street View"
    }

    fn images(&self, lat: f64, lon: f64, headings: &[f32]) -> anyhow::Result<Vec<Picture>> {
        let meta: serde_json::Value = serde_json::from_slice(&get(
            &format!(
                "https://maps.googleapis.com/maps/api/streetview/metadata?location={lat},{lon}&radius=60&source=outdoor&key={}",
                self.key
            ),
            "Street View",
        )?)?;
        let status = meta["status"].as_str().unwrap_or("?");
        if status != "OK" {
            bail!("Street View : {status} (aucun panorama à 60 m, ou clé refusée)");
        }
        let pano = meta["pano_id"].as_str().context("pano_id absent")?;
        let from = (
            meta["location"]["lat"].as_f64().unwrap_or(lat),
            meta["location"]["lng"].as_f64().unwrap_or(lon),
        );
        let headings = if headings.is_empty() {
            vec![bearing(from, (lat, lon))]
        } else {
            headings.to_vec()
        };
        headings
            .iter()
            .map(|&h| {
                let data = get(
                    &format!("https://maps.googleapis.com/maps/api/streetview?size=640x640&pano={pano}&heading={h}&pitch=10&fov=80&key={}", self.key),
                    "Street View",
                )?;
                Ok(Picture {
                    data,
                    heading: h,
                    caption: format!("{} — {}, cap {h:.0}°", meta["copyright"].as_str().unwrap_or("© Google"), meta["date"].as_str().unwrap_or("date inconnue")),
                })
            })
            .collect()
    }
}

pub struct Mapillary {
    pub token: String,
}

struct Candidate {
    url: String,
    compass: f32,
    to_target: f32,
    dist: f64,
}

/// Choisit une image par cap demandé, sinon les plus proches qui regardent le point.
fn pick(mut c: Vec<Candidate>, headings: &[f32]) -> Vec<Candidate> {
    c.sort_by(|a, b| a.dist.total_cmp(&b.dist));
    if headings.is_empty() {
        c.retain(|x| angle_gap(x.compass, x.to_target) < 50.0);
        c.truncate(2);
        return c;
    }
    let mut out = Vec::new();
    for &h in headings {
        if let Some(i) = c.iter().position(|x| angle_gap(x.compass, h) < 45.0) {
            out.push(c.remove(i));
        }
    }
    out
}

impl ImageryProvider for Mapillary {
    fn name(&self) -> &'static str {
        "Mapillary"
    }

    fn images(&self, lat: f64, lon: f64, headings: &[f32]) -> anyhow::Result<Vec<Picture>> {
        let d = 0.0005;
        let list: serde_json::Value = serde_json::from_slice(&get(
            &format!(
                "https://graph.mapillary.com/images?access_token={}&fields=id,compass_angle,computed_geometry,thumb_1024_url&limit=200&bbox={},{},{},{}",
                self.token,
                lon - d,
                lat - d,
                lon + d,
                lat + d
            ),
            "Mapillary",
        )?)?;
        let candidates: Vec<Candidate> = list["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| {
                let c = i["computed_geometry"]["coordinates"].as_array()?;
                let at = (c.get(1)?.as_f64()?, c.first()?.as_f64()?);
                Some(Candidate {
                    url: i["thumb_1024_url"].as_str()?.to_owned(),
                    compass: i["compass_angle"].as_f64()? as f32,
                    to_target: bearing(at, (lat, lon)),
                    dist: (at.0 - lat).hypot((at.1 - lon) * lat.to_radians().cos()),
                })
            })
            .collect();
        let chosen = pick(candidates, headings);
        anyhow::ensure!(
            !chosen.is_empty(),
            "Mapillary : aucune image orientée vers ce point (essayer d'autres caps)"
        );
        chosen
            .into_iter()
            .map(|c| {
                Ok(Picture {
                    data: get(&c.url, "Mapillary")?,
                    heading: c.compass,
                    caption: format!("Mapillary CC BY-SA 4.0, cap {:.0}°", c.compass),
                })
            })
            .collect()
    }
}

pub fn providers(cfg: &Config) -> Vec<Box<dyn ImageryProvider>> {
    let mut v: Vec<Box<dyn ImageryProvider>> = Vec::new();
    if let Some(k) = cfg.google_api_key.clone().filter(|k| !k.is_empty()) {
        v.push(Box::new(StreetView { key: k }));
    }
    if let Some(t) = cfg.mapillary_token.clone().filter(|t| !t.is_empty()) {
        v.push(Box::new(Mapillary { token: t }));
    }
    v
}

const TTL: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct Cache(HashMap<String, (Instant, Vec<Picture>)>);

impl Cache {
    /// Essaie chaque fournisseur dans l'ordre (Street View puis Mapillary).
    pub fn fetch(
        &mut self,
        providers: &[Box<dyn ImageryProvider>],
        lat: f64,
        lon: f64,
        headings: &[f32],
    ) -> anyhow::Result<Vec<Picture>> {
        if providers.is_empty() {
            bail!(
                "aucune source d'images : renseigner google_api_key ou mapillary_token dans config.toml"
            );
        }
        anyhow::ensure!(headings.len() <= 4, "4 caps maximum par appel");
        self.0.retain(|_, (t, _)| t.elapsed() < TTL);
        if self.0.len() > 20 {
            self.0.clear();
        }
        let key = format!("{lat:.6},{lon:.6},{headings:?}");
        if let Some((_, p)) = self.0.get(&key) {
            return Ok(p.clone());
        }
        let mut errors = Vec::new();
        for p in providers {
            match p.images(lat, lon, headings) {
                Ok(v) => {
                    self.0.insert(key, (Instant::now(), v.clone()));
                    return Ok(v);
                }
                Err(e) => errors.push(e.to_string()),
            }
        }
        bail!("{}", errors.join(" ; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(bool);
    impl ImageryProvider for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn images(&self, _: f64, _: f64, _: &[f32]) -> anyhow::Result<Vec<Picture>> {
            anyhow::ensure!(self.0, "panne");
            Ok(vec![Picture {
                data: vec![1],
                heading: 0.0,
                caption: String::new(),
            }])
        }
    }

    #[test]
    fn fallback_and_errors() {
        let mut c = Cache::default();
        let p: Vec<Box<dyn ImageryProvider>> = vec![Box::new(Fake(false)), Box::new(Fake(true))];
        assert_eq!(c.fetch(&p, 1.0, 2.0, &[]).unwrap().len(), 1);
        assert!(c.fetch(&[], 1.0, 2.0, &[]).is_err());
    }

    #[test]
    fn headings() {
        assert!((bearing((48.0, 1.0), (48.1, 1.0)) - 0.0).abs() < 0.1);
        assert!((bearing((48.0, 1.0), (48.0, 1.1)) - 90.0).abs() < 0.1);
        assert_eq!(angle_gap(350.0, 10.0), 20.0);
        let c = |compass, dist| Candidate {
            url: String::new(),
            compass,
            to_target: 0.0,
            dist,
        };
        assert_eq!(pick(vec![c(180., 1.), c(10., 2.)], &[]).len(), 1);
        assert_eq!(
            pick(vec![c(180., 1.), c(10., 2.)], &[170.0])[0].compass,
            180.0
        );
    }
}
