//! Téléchargement et parsing Overpass (`out geom`).

use crate::geo::{BBox, Frame};
use serde::Deserialize;
use std::collections::BTreeMap;

pub type Tags = BTreeMap<String, String>;
/// Point local (x est, z sud) en mètres.
pub type P2 = [f32; 2];

#[derive(Debug, Clone)]
pub struct Poly {
    pub id: String,
    pub tags: Tags,
    /// Anneau extérieur, sans répétition du premier point.
    pub outer: Vec<P2>,
    pub holes: Vec<Vec<P2>>,
}

#[derive(Debug, Clone)]
pub struct Way {
    pub tags: Tags,
    pub pts: Vec<P2>,
}

#[derive(Debug, Clone)]
pub struct Point {
    pub id: String,
    pub tags: Tags,
    pub pos: P2,
}

#[derive(Debug, Default)]
pub struct OsmData {
    pub buildings: Vec<Poly>,
    /// Volumes `building:part` des monuments, à part des bâtiments (POI, minimap).
    pub parts: Vec<Poly>,
    pub roads: Vec<Way>,
    pub areas: Vec<Poly>,
    pub waterways: Vec<Way>,
    pub points: Vec<Point>,
}

#[derive(Deserialize)]
struct Raw {
    elements: Vec<Element>,
    #[serde(default)]
    remark: Option<String>,
}

#[derive(Deserialize)]
struct LatLon {
    lat: f64,
    lon: f64,
}

#[derive(Deserialize)]
struct Element {
    #[serde(rename = "type")]
    kind: String,
    id: u64,
    #[serde(default)]
    tags: Tags,
    lat: Option<f64>,
    lon: Option<f64>,
    #[serde(default)]
    geometry: Vec<Option<LatLon>>,
    #[serde(default)]
    members: Vec<Member>,
}

#[derive(Deserialize)]
struct Member {
    #[serde(default)]
    role: String,
    #[serde(default)]
    geometry: Vec<Option<LatLon>>,
}

impl OsmData {
    fn add(&mut self, poly: Poly) {
        if poly.tags.contains_key("building") {
            self.buildings.push(poly);
        } else if let Some(v) = poly.tags.get("building:part") {
            if v != "no" {
                self.parts.push(poly);
            }
        } else {
            self.areas.push(poly);
        }
    }
}

pub fn query(b: &BBox) -> String {
    let bb = format!("{},{},{},{}", b.south, b.west, b.north, b.east);
    format!(
        "[out:json][timeout:90];(\
way[\"building\"]({bb});relation[\"building\"]({bb});\
way[\"building:part\"]({bb});relation[\"building:part\"]({bb});\
way[\"highway\"]({bb});\
way[\"landuse\"]({bb});way[\"leisure\"]({bb});way[\"natural\"]({bb});relation[\"natural\"=\"water\"]({bb});\
way[\"waterway\"]({bb});way[\"amenity\"]({bb});\
node[\"natural\"=\"tree\"]({bb});node[\"highway\"=\"street_lamp\"]({bb});\
node[\"amenity\"]({bb});node[\"shop\"]({bb});node[\"tourism\"]({bb});node[\"historic\"]({bb});\
node[\"railway\"=\"station\"]({bb});\
);out geom;"
    )
}

pub fn download(b: &BBox) -> anyhow::Result<Vec<u8>> {
    const SERVERS: [&str; 4] = [
        "https://overpass-api.de/api/interpreter",
        "https://overpass-api.de/api/interpreter",
        "https://overpass.private.coffee/api/interpreter",
        "https://maps.mail.ru/osm/tools/overpass/api/interpreter",
    ];
    let q = query(b);
    let mut last = String::new();
    for (i, url) in SERVERS.iter().enumerate() {
        // Les 502/504 passagers sont fréquents sur Overpass.
        std::thread::sleep(std::time::Duration::from_secs(i as u64 * 5));
        let res = crate::http_agent()
            .post(*url)
            .send_form([("data", q.as_str())])
            .and_then(|mut r| r.body_mut().with_config().limit(256 << 20).read_to_vec());
        match res {
            // Certains miroirs renvoient une page HTML avec un code 200.
            Ok(data) if data.trim_ascii_start().starts_with(b"{") => return Ok(data),
            Ok(_) => last = "réponse non JSON".into(),
            Err(e) => last = e.to_string(),
        }
    }
    anyhow::bail!("Overpass indisponible ({last}), réessayer dans une minute")
}

fn line(frame: &Frame, g: &[Option<LatLon>]) -> Vec<P2> {
    g.iter()
        .flatten()
        .map(|p| frame.to_local(p.lat, p.lon))
        .collect()
}

fn ring(mut pts: Vec<P2>) -> Option<Vec<P2>> {
    if pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    (pts.len() >= 3).then_some(pts)
}

/// Recoud les morceaux d'un multipolygone en anneaux fermés.
fn stitch(mut parts: Vec<Vec<P2>>) -> Vec<Vec<P2>> {
    let mut rings = Vec::new();
    parts.retain(|p| p.len() > 1);
    while let Some(mut cur) = parts.pop() {
        while cur.first() != cur.last() {
            let end = *cur.last().unwrap();
            let Some(i) = parts
                .iter()
                .position(|p| p.first() == Some(&end) || p.last() == Some(&end))
            else {
                break;
            };
            let mut next = parts.swap_remove(i);
            if next.first() != Some(&end) {
                next.reverse();
            }
            cur.extend(next.into_iter().skip(1));
        }
        if cur.first() == cur.last()
            && let Some(r) = ring(cur)
        {
            rings.push(r);
        }
    }
    rings
}

pub fn parse(data: &[u8], frame: &Frame) -> anyhow::Result<OsmData> {
    let raw: Raw = serde_json::from_slice(data)?;
    if let Some(r) = raw.remark.filter(|r| r.contains("error")) {
        anyhow::bail!("Overpass a tronqué la réponse : {r}");
    }
    let mut out = OsmData::default();
    for e in raw.elements {
        match e.kind.as_str() {
            "node" => {
                if let (Some(lat), Some(lon)) = (e.lat, e.lon) {
                    out.points.push(Point {
                        id: format!("n{}", e.id),
                        tags: e.tags,
                        pos: frame.to_local(lat, lon),
                    });
                }
            }
            "way" => {
                let pts = line(frame, &e.geometry);
                let closed = pts.len() > 3 && pts.first() == pts.last();
                if e.tags.contains_key("highway") && !e.tags.contains_key("area") {
                    out.roads.push(Way { tags: e.tags, pts });
                } else if e.tags.contains_key("waterway") && !closed {
                    out.waterways.push(Way { tags: e.tags, pts });
                } else if closed {
                    let Some(outer) = ring(pts) else { continue };
                    let poly = Poly {
                        id: format!("w{}", e.id),
                        tags: e.tags,
                        outer,
                        holes: vec![],
                    };
                    out.add(poly);
                }
            }
            "relation" => {
                let by_role = |inner: bool| {
                    stitch(
                        e.members
                            .iter()
                            .filter(|m| (m.role == "inner") == inner)
                            .map(|m| line(frame, &m.geometry))
                            .collect(),
                    )
                };
                let holes = by_role(true);
                for (i, outer) in by_role(false).into_iter().enumerate() {
                    let poly = Poly {
                        id: format!("r{}_{i}", e.id),
                        tags: e.tags.clone(),
                        holes: holes
                            .iter()
                            .filter(|h| crate::mesh::point_in_polygon(h[0], &outer))
                            .cloned()
                            .collect(),
                        outer,
                    };
                    out.add(poly);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fixture() {
        let data = include_bytes!("../tests/fixtures/osm_small.json");
        let frame = Frame {
            lat0: 48.0,
            lon0: 1.0,
        };
        let d = parse(data, &frame).unwrap();
        assert_eq!(d.buildings.len(), 3);
        assert_eq!(d.roads.len(), 1);
        assert_eq!(d.points.len(), 3);
        assert_eq!(d.areas.len(), 1);
        let rel = d.buildings.iter().find(|b| b.id.starts_with('r')).unwrap();
        assert_eq!(rel.outer.len(), 4);
        assert_eq!(rel.holes.len(), 1);
    }

    #[test]
    fn building_parts_are_kept_apart() {
        let square = r#""geometry":[{"lat":48,"lon":1},{"lat":48,"lon":1.001},{"lat":48.001,"lon":1.001},{"lat":48.001,"lon":1},{"lat":48,"lon":1}]"#;
        let data = format!(
            r#"{{"elements":[{{"type":"way","id":1,"tags":{{"building:part":"yes"}},{square}}},{{"type":"way","id":2,"tags":{{"building:part":"no"}},{square}}}]}}"#
        );
        let d = parse(
            data.as_bytes(),
            &Frame {
                lat0: 48.0,
                lon0: 1.0,
            },
        )
        .unwrap();
        assert_eq!((d.parts.len(), d.buildings.len(), d.areas.len()), (1, 0, 0));
    }

    #[test]
    fn truncated_response_is_an_error() {
        let data = br#"{"elements":[],"remark":"runtime error: timed out"}"#;
        assert!(
            parse(
                data,
                &Frame {
                    lat0: 0.0,
                    lon0: 0.0
                }
            )
            .is_err()
        );
    }
}
