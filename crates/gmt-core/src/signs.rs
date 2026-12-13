//! Enseignes, plaques de rue et affiches, écrites dans l'alphabet du pays.
//! Les lettres sont rastérisées avec les polices du système puis posées en petits rectangles.

use crate::layers::{Chunks, Poi, Terrain, chunk_at};
use crate::mesh::*;
use crate::osm::{OsmData, P2};
use parley::{FontContext, LayoutContext, PositionedLayoutItem, StyleProperty};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use swash::scale::{Render, ScaleContext, Source};

/// Ce qu'on affiche dans un pays.
pub struct Lang {
    pub words: &'static [&'static str],
    /// Fond et texte des plaques de rue.
    pub plate: (u32, u32),
}

const BLUE: (u32, u32) = (0x1c3f7c, 0xffffff);
const GREEN: (u32, u32) = (0x1f6b45, 0xffffff);
const WHITE: (u32, u32) = (0xf2f2ee, 0x1a1a1a);

/// Langue approximative d'après les coordonnées.
pub fn lang(lat: f64, lon: f64) -> Lang {
    let within = |s: f64, n: f64, w: f64, e: f64| lat >= s && lat <= n && lon >= w && lon <= e;
    let l = |words: &'static [&'static str], plate| Lang { words, plate };
    if within(30.0, 46.0, 129.3, 146.0) {
        l(
            &[
                "大売出し",
                "喫茶店",
                "ラーメン",
                "居酒屋",
                "不動産",
                "薬局",
                "歯科医院",
                "営業中",
            ],
            BLUE,
        )
    } else if within(33.0, 39.0, 124.0, 129.3) {
        l(
            &["세일", "카페", "약국", "분식", "부동산", "노래방", "영업중"],
            BLUE,
        )
    } else if within(18.0, 48.0, 97.0, 123.0) {
        l(
            &["大减价", "茶馆", "药店", "面馆", "超市", "营业中", "理发店"],
            BLUE,
        )
    } else if within(5.5, 20.5, 97.3, 105.7) {
        l(&["ลดราคา", "ร้านกาแฟ", "ร้านยา", "ตลาด", "เปิดแล้ว"], BLUE)
    } else if within(8.0, 33.0, 68.0, 89.0) {
        l(&["सेल", "चाय", "दवाखाना", "बाज़ार", "मिठाई"], GREEN)
    } else if within(34.5, 41.8, 19.5, 28.3) {
        l(
            &["ΕΚΠΤΩΣΕΙΣ", "ΚΑΦΕΝΕΙΟ", "ΦΑΡΜΑΚΕΙΟ", "ΦΟΥΡΝΟΣ", "ΤΑΒΕΡΝΑ"],
            BLUE,
        )
    } else if within(15.0, 35.8, -13.0, 60.0) {
        l(&["تخفيضات", "مقهى", "صيدلية", "مخبز", "سوق", "مطعم"], BLUE)
    } else if within(50.0, 72.0, 30.0, 180.0) {
        l(
            &["РАСПРОДАЖА", "АПТЕКА", "ПРОДУКТЫ", "КОФЕЙНЯ", "ПЕКАРНЯ"],
            BLUE,
        )
    } else if within(49.9, 60.9, -10.7, 1.6) {
        l(
            &[
                "SALE",
                "Bakery",
                "Tea Room",
                "To Let",
                "Live Music",
                "Market Day",
            ],
            WHITE,
        )
    } else if within(25.0, 72.0, -170.0, -52.0) {
        l(
            &["SALE", "OPEN 24/7", "Coffee", "Deli", "Pizza", "For Rent"],
            GREEN,
        )
    } else if within(-56.0, 5.3, -74.0, -34.0) || within(36.9, 42.2, -9.6, -6.2) {
        l(
            &["SALDOS", "Padaria", "Farmácia", "Café", "Aluga-se", "Feira"],
            BLUE,
        )
    } else if within(43.0, 51.1, -5.3, 7.5) || within(42.3, 43.0, -1.7, 3.2) {
        l(
            &[
                "SOLDES",
                "Marché samedi",
                "Concert ce soir",
                "Boulangerie",
                "À louer",
                "Cinéma",
                "Fête de la ville",
            ],
            BLUE,
        )
    } else if within(36.0, 43.8, -9.3, 3.3) || within(-56.0, 33.0, -118.0, -34.0) {
        l(
            &[
                "REBAJAS",
                "Panadería",
                "Farmacia",
                "Se alquila",
                "Mercado",
                "Cafetería",
            ],
            BLUE,
        )
    } else if within(36.0, 47.1, 6.6, 18.6) {
        l(
            &[
                "SALDI",
                "Panificio",
                "Farmacia",
                "Gelateria",
                "Affittasi",
                "Mercato",
            ],
            WHITE,
        )
    } else if within(50.7, 53.6, 3.3, 7.2) {
        l(
            &["UITVERKOOP", "Bakkerij", "Apotheek", "Te huur", "Markt"],
            BLUE,
        )
    } else if within(46.3, 55.1, 6.0, 17.2) {
        l(
            &[
                "AUSVERKAUF",
                "Bäckerei",
                "Apotheke",
                "Zu vermieten",
                "Wochenmarkt",
            ],
            WHITE,
        )
    } else {
        l(&["SALE", "Café", "Market", "Open", "Pharmacy"], BLUE)
    }
}

/// Écriture qui se lit aussi de haut en bas.
pub fn vertical_ok(s: &str) -> bool {
    s.chars()
        .all(|c| matches!(c as u32, 0x3040..=0x30ff | 0x4e00..=0x9fff | 0xac00..=0xd7a3))
}

/// Texte rastérisé : rectangles [x0, y0, x1, y1] en pixels.
struct Raster {
    rects: Vec<[f32; 4]>,
    w: f32,
    h: f32,
}

#[derive(Default)]
struct Fonts {
    font: FontContext,
    layout: LayoutContext<()>,
    scale: ScaleContext,
    cache: HashMap<String, Arc<Raster>>,
}

static FONTS: LazyLock<Mutex<Fonts>> = LazyLock::new(Mutex::default);

fn raster(text: &str) -> Arc<Raster> {
    let mut guard = FONTS.lock().unwrap_or_else(|e| e.into_inner());
    let f = &mut *guard;
    if let Some(r) = f.cache.get(text) {
        return r.clone();
    }
    let mut builder = f.layout.ranged_builder(&mut f.font, text, 1.0, true);
    builder.push_default(StyleProperty::FontSize(28.0));
    let mut layout = builder.build(text);
    layout.break_all_lines(None);
    let mut ink: std::collections::BTreeSet<(i32, i32)> = Default::default();
    for line in layout.lines() {
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(run) = item else {
                continue;
            };
            let font = run.run().font();
            let Some(face) = swash::FontRef::from_index(font.data.as_ref(), font.index as usize)
            else {
                continue;
            };
            let mut scaler = f.scale.builder(face).size(run.run().font_size()).build();
            for g in run.positioned_glyphs() {
                let Some(image) = Render::new(&[Source::Outline]).render(&mut scaler, g.id as u16)
                else {
                    continue;
                };
                let p = image.placement;
                for (i, &alpha) in image.data.iter().enumerate() {
                    if alpha >= 100 {
                        let (x, y) = (i as u32 % p.width, i as u32 / p.width);
                        ink.insert((
                            g.y.round() as i32 - p.top + y as i32,
                            g.x.round() as i32 + p.left + x as i32,
                        ));
                    }
                }
            }
        }
    }
    let r = Arc::new(merge(&ink));
    f.cache.insert(text.to_owned(), r.clone());
    r
}

/// Pixels (ligne, colonne) → rectangles : bandes horizontales, puis empilement des identiques.
fn merge(ink: &std::collections::BTreeSet<(i32, i32)>) -> Raster {
    let mut runs: Vec<(i32, i32, i32)> = vec![];
    for &(y, x) in ink {
        match runs.last_mut() {
            Some(r) if r.0 == y && r.2 == x => r.2 += 1,
            _ => runs.push((y, x, x + 1)),
        }
    }
    let mut boxes: Vec<[i32; 4]> = vec![];
    let mut open: HashMap<(i32, i32), usize> = HashMap::new();
    for (y, x0, x1) in runs {
        match open.get(&(x0, x1)) {
            Some(&i) if boxes[i][3] == y => boxes[i][3] = y + 1,
            _ => {
                open.insert((x0, x1), boxes.len());
                boxes.push([x0, y, x1, y + 1]);
            }
        }
    }
    let lo_x = boxes.iter().map(|b| b[0]).min().unwrap_or(0);
    let lo_y = boxes.iter().map(|b| b[1]).min().unwrap_or(0);
    let w = boxes.iter().map(|b| b[2] - lo_x).max().unwrap_or(0);
    let h = boxes.iter().map(|b| b[3] - lo_y).max().unwrap_or(0);
    Raster {
        rects: boxes
            .iter()
            .map(|b| [b[0] - lo_x, b[1] - lo_y, b[2] - lo_x, b[3] - lo_y].map(|v| v as f32))
            .collect(),
        w: w as f32,
        h: h as f32,
    }
}

/// Largeur qu'occupera le texte à cette hauteur, sans dépasser `max_w`.
fn width(text: &str, max_w: f32, height: f32) -> f32 {
    let r = raster(text);
    (r.w * (height / r.h.max(1.0))).min(max_w)
}

/// Écrit `text` centré en `center` sur un plan vertical tourné vers `normal`.
pub fn write(
    m: &mut Mesh,
    text: &str,
    center: P3,
    normal: P2,
    [max_w, height]: [f32; 2],
    color: Color,
) {
    let r = raster(text);
    if r.w == 0.0 {
        return;
    }
    let k = (height / r.h).min(max_w / r.w);
    // Droite du lecteur placé face au panneau.
    let right = [normal[1], -normal[0]];
    let at = |x: f32, y: f32| {
        let s = (x - r.w / 2.0) * k;
        [
            center[0] + right[0] * s,
            center[1] + (r.h / 2.0 - y) * k,
            center[2] + right[1] * s,
        ]
    };
    for [x0, y0, x1, y1] in &r.rects {
        m.quad(
            [at(*x0, *y1), at(*x1, *y1), at(*x1, *y0), at(*x0, *y0)],
            [normal[0], 0.0, normal[1]],
            color,
        );
    }
}

/// Vrai nom du lieu : sans nom dans OSM, le POI porte sa catégorie.
pub fn named(p: &Poi) -> bool {
    !p.name.contains(':') && p.name != p.kind.replace('_', " ")
}

/// Nom à écrire au-dessus d'une porte : un seul par porte, et seulement un vrai nom.
fn boards(pois: &[Poi]) -> Vec<&Poi> {
    let mut done: Vec<[f32; 3]> = vec![];
    pois.iter()
        .filter(|p| p.building_id.is_some() && p.importance >= 2)
        .filter(|p| p.sign.is_some() || named(p))
        .filter(|p| {
            let at = p.door.pos;
            let free = done
                .iter()
                .all(|d| dist([d[0], d[2]], [at[0], at[2]]) > 2.4);
            if free {
                done.push(at);
            }
            free
        })
        .collect()
}

/// Nom du commerce sur l'enseigne au-dessus de sa porte.
pub fn shops(pois: &[Poi], chunks: &mut Chunks) {
    for p in boards(pois) {
        let n = p.door.normal;
        // L'enseigne occupe 2,65 à 3,2 m au-dessus du seuil.
        let at = [
            p.door.pos[0] + n[0] * 0.17,
            p.door.pos[1] + 2.925,
            p.door.pos[2] + n[1] * 0.17,
        ];
        let c = chunk_at(chunks, [p.door.pos[0], p.door.pos[2]]);
        // Le texte choisi par Claude (update_building) l'emporte sur le nom OSM.
        let text = p.sign.as_deref().unwrap_or(&p.name);
        write(&mut c.fine, text, at, n, [2.2, 0.4], rgb(0xffffff));
    }
}

/// Plaques aux noms des rues et panneaux d'affichage le long des trottoirs.
pub fn streets(
    osm: &OsmData,
    terrain: &Terrain,
    half: [f32; 2],
    lang: &Lang,
    words: &[String],
    chunks: &mut Chunks,
) {
    let free = |p: P2| {
        p[0].abs() < half[0]
            && p[1].abs() < half[1]
            && !osm.buildings.iter().any(|b| {
                // Rejet rapide avant le test complet.
                (b.outer[0][0] - p[0]).abs() < 150.0
                    && (b.outer[0][1] - p[1]).abs() < 150.0
                    && point_in_polygon(p, &b.outer)
            })
    };
    let mut plates: HashMap<&str, Vec<P2>> = HashMap::new();
    let mut panels: Vec<P2> = vec![];
    for road in &osm.roads {
        let kind = road.tags.get("highway").map_or("", String::as_str);
        let half_width = match kind {
            "primary" | "secondary" => 4.5,
            "tertiary" | "residential" | "unclassified" => 3.5,
            "living_street" | "pedestrian" => 3.0,
            _ => continue,
        };
        // Point tous les 8 m, avec la direction de la rue.
        let mut steps = vec![];
        for w in road.pts.windows(2) {
            let len = dist(w[0], w[1]);
            if len < 0.5 {
                continue;
            }
            let d = [(w[1][0] - w[0][0]) / len, (w[1][1] - w[0][1]) / len];
            let mut s = 4.0;
            while s < len {
                steps.push(([w[0][0] + d[0] * s, w[0][1] + d[1] * s], d));
                s += 8.0;
            }
        }
        for (i, &(p, d)) in steps.iter().enumerate() {
            let side = if i % 2 == 0 { 1.0 } else { -1.0 };
            let across = [-d[1] * side, d[0] * side];
            let off = half_width + 0.9;
            let spot = [p[0] + across[0] * off, p[1] + across[1] * off];
            if !free(spot) {
                continue;
            }
            let y = terrain.height(spot);
            if let Some(name) = road.tags.get("name") {
                let seen = plates.entry(name).or_default();
                if seen.len() < 4 && seen.iter().all(|&q| dist(q, spot) > 90.0) {
                    seen.push(spot);
                    plate(chunks, name, [spot[0], y, spot[1]], d, across, lang.plate);
                    continue;
                }
            }
            if !words.is_empty() && panels.iter().all(|&q| dist(q, spot) > 45.0) {
                panels.push(spot);
                panel(chunks, words, panels.len(), [spot[0], y, spot[1]], d);
            }
        }
    }
}

/// Plaque parallèle à la rue, lisible des deux côtés.
fn plate(chunks: &mut Chunks, name: &str, base: P3, d: P2, across: P2, (back, ink): (u32, u32)) {
    let c = chunk_at(chunks, [base[0], base[2]]);
    let w = width(name, 2.4, 0.26) + 0.24;
    let rot = -d[1].atan2(d[0]);
    c.detail.boxed(base, [0.08, 2.5, 0.08], rot, rgb(0x55585c));
    c.detail.boxed(
        [base[0], base[1] + 2.5, base[2]],
        [w, 0.42, 0.05],
        rot,
        rgb(back),
    );
    for k in [-1.0, 1.0] {
        let n = [across[0] * k, across[1] * k];
        let at = [
            base[0] + n[0] * 0.035,
            base[1] + 2.71,
            base[2] + n[1] * 0.035,
        ];
        write(&mut c.fine, name, at, n, [2.4, 0.26], rgb(ink));
    }
}

/// Panneau d'affichage face à la circulation.
fn panel(chunks: &mut Chunks, words: &[String], i: usize, base: P3, d: P2) {
    const PAPER: [u32; 4] = [0xc0392b, 0x1f5fa8, 0xe0a626, 0x1f7a5a];
    let c = chunk_at(chunks, [base[0], base[2]]);
    let rot = -d[1].atan2(d[0]) + std::f32::consts::FRAC_PI_2;
    let up = |y: f32| [base[0], base[1] + y, base[2]];
    c.detail.boxed(base, [0.12, 0.8, 0.1], rot, rgb(0x2f3236));
    c.detail.boxed(up(0.8), [1.3, 1.8, 0.1], rot, rgb(0x2f3236));
    c.detail
        .boxed(up(0.9), [1.14, 1.6, 0.12], rot, rgb(PAPER[i % 4]));
    // Deux mots différents dès que la liste en compte deux.
    let skip = 1 + (words.len() / 2).saturating_sub(1);
    let (big, small) = (&words[i % words.len()], &words[(i + skip) % words.len()]);
    for k in [-1.0, 1.0] {
        let n = [d[0] * k, d[1] * k];
        let at = |y: f32| [base[0] + n[0] * 0.07, base[1] + y, base[2] + n[1] * 0.07];
        write(&mut c.fine, big, at(2.05), n, [1.0, 0.36], rgb(0xffffff));
        write(&mut c.fine, small, at(1.35), n, [0.95, 0.2], rgb(0xfdf1d0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_every_alphabet_facing_the_reader() {
        for text in ["Boulangerie", "ラーメン", "مخبز", "ΦΟΥΡΝΟΣ"] {
            let mut m = Mesh::default();
            write(
                &mut m,
                text,
                [0.0, 2.0, 0.0],
                [0.0, 1.0],
                [2.0, 0.4],
                [1.0; 3],
            );
            assert!(!m.is_empty(), "{text}");
            assert!(
                m.positions
                    .iter()
                    .all(|p| p[0].abs() <= 1.01 && (p[1] - 2.0).abs() <= 0.21 && p[2].abs() < 1e-4)
            );
            assert!(m.normals.iter().all(|n| n[2] > 0.99));
        }
    }

    #[test]
    fn one_real_name_per_door() {
        let poi = |name: &str, kind: &str, x: f32| Poi {
            id: name.into(),
            name: name.into(),
            kind: kind.into(),
            importance: 2,
            lat: 0.0,
            lon: 0.0,
            building_id: Some("w1".into()),
            door: crate::layers::Door {
                pos: [x, 0.0, 0.0],
                normal: [0.0, 1.0],
            },
            sign: None,
        };
        let pois = [
            poi("Chez Pierre", "restaurant", 0.0),
            poi("Le Magic", "bar", 0.5),
            poi("place of worship", "place_of_worship", 10.0),
            poi("Au Coin", "cafe", 20.0),
        ];
        let names: Vec<_> = boards(&pois).iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Chez Pierre", "Au Coin"]);
    }

    #[test]
    fn language_follows_the_country() {
        assert_eq!(lang(35.66, 139.7).words[2], "ラーメン");
        assert_eq!(lang(31.6, -8.0).words[1], "مقهى");
        assert_eq!(lang(48.1, -1.2).words[0], "SOLDES");
        assert_eq!(lang(40.7, -74.0).words[2], "Coffee");
    }
}
