//! Maillages à couleurs par sommet et primitives low-poly.

use crate::osm::P2;

pub type P3 = [f32; 3];
pub type Color = [f32; 3];

/// Couleur sRGB hexadécimale → linéaire (ce qu'attendent glTF et le shader).
pub fn rgb(hex: u32) -> Color {
    let f = |v: u32| {
        let c = (v & 0xff) as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    [f(hex >> 16), f(hex >> 8), f(hex)]
}

/// « #rrggbb » → linéaire.
pub fn parse_color(s: &str) -> Option<Color> {
    let h = s.strip_prefix('#')?;
    (h.len() == 6)
        .then(|| u32::from_str_radix(h, 16).ok().map(rgb))
        .flatten()
}

#[derive(Debug, Clone, Default)]
pub struct Mesh {
    pub positions: Vec<P3>,
    pub normals: Vec<P3>,
    pub colors: Vec<Color>,
    pub indices: Vec<u32>,
}

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: P3, b: P3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Mesh {
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// Triangle à normale plate, orienté vers `facing` (évite toute erreur d'enroulement).
    pub fn tri(&mut self, a: P3, b: P3, c: P3, facing: P3, color: Color) {
        let mut n = cross(sub(b, a), sub(c, a));
        let len = dot(n, n).sqrt();
        if len < 1e-9 {
            return;
        }
        let (mut b, mut c) = (b, c);
        if dot(n, facing) < 0.0 {
            std::mem::swap(&mut b, &mut c);
            n = [-n[0], -n[1], -n[2]];
        }
        let n = [n[0] / len, n[1] / len, n[2] / len];
        let i = self.positions.len() as u32;
        self.positions.extend([a, b, c]);
        self.normals.extend([n; 3]);
        self.colors.extend([color; 3]);
        self.indices.extend([i, i + 1, i + 2]);
    }

    pub fn quad(&mut self, q: [P3; 4], facing: P3, color: Color) {
        self.tri(q[0], q[1], q[2], facing, color);
        self.tri(q[0], q[2], q[3], facing, color);
    }

    /// Boîte posée en `base` (centre de la face du bas), tournée de `rot` radians autour de Y.
    pub fn boxed(&mut self, base: P3, size: P3, rot: f32, color: Color) {
        let (s, c) = rot.sin_cos();
        let [w, h, d] = size;
        let p = |x: f32, y: f32, z: f32| {
            let (x, z) = (x * w / 2.0, z * d / 2.0);
            [
                base[0] + x * c + z * s,
                base[1] + y * h,
                base[2] - x * s + z * c,
            ]
        };
        let ax = [c, 0.0, -s];
        let az = [s, 0.0, c];
        let neg = |v: P3| [-v[0], -v[1], -v[2]];
        self.quad(
            [p(1., 0., -1.), p(1., 0., 1.), p(1., 1., 1.), p(1., 1., -1.)],
            ax,
            color,
        );
        self.quad(
            [
                p(-1., 0., -1.),
                p(-1., 0., 1.),
                p(-1., 1., 1.),
                p(-1., 1., -1.),
            ],
            neg(ax),
            color,
        );
        self.quad(
            [p(-1., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(-1., 1., 1.)],
            az,
            color,
        );
        self.quad(
            [
                p(-1., 0., -1.),
                p(1., 0., -1.),
                p(1., 1., -1.),
                p(-1., 1., -1.),
            ],
            neg(az),
            color,
        );
        self.quad(
            [
                p(-1., 1., -1.),
                p(1., 1., -1.),
                p(1., 1., 1.),
                p(-1., 1., 1.),
            ],
            [0., 1., 0.],
            color,
        );
        self.quad(
            [
                p(-1., 0., -1.),
                p(1., 0., -1.),
                p(1., 0., 1.),
                p(-1., 0., 1.),
            ],
            [0., -1., 0.],
            color,
        );
    }

    /// Cône/pyramide à `sides` faces (feuillages, toits de clochers).
    pub fn cone(&mut self, base: P3, radius: f32, height: f32, sides: u32, color: Color) {
        let apex = [base[0], base[1] + height, base[2]];
        let pt = |i: u32| {
            let a = i as f32 / sides as f32 * std::f32::consts::TAU;
            [
                base[0] + radius * a.cos(),
                base[1],
                base[2] + radius * a.sin(),
            ]
        };
        for i in 0..sides {
            let (p, q) = (pt(i), pt(i + 1));
            let out = [
                p[0] + q[0] - 2.0 * base[0],
                radius,
                p[2] + q[2] - 2.0 * base[2],
            ];
            self.tri(p, q, apex, out, color);
            self.tri(p, q, base, [0.0, -1.0, 0.0], color);
        }
    }

    /// Ajoute un autre maillage, tourné autour de Y puis translaté.
    pub fn append_at(&mut self, other: &Mesh, pos: P3, rot: f32, scale: f32) {
        let (s, c) = rot.sin_cos();
        let turn = |p: P3| [p[0] * c + p[2] * s, p[1], -p[0] * s + p[2] * c];
        let start = self.positions.len() as u32;
        for p in &other.positions {
            let t = turn([p[0] * scale, p[1] * scale, p[2] * scale]);
            self.positions
                .push([t[0] + pos[0], t[1] + pos[1], t[2] + pos[2]]);
        }
        self.normals.extend(other.normals.iter().map(|&n| turn(n)));
        self.colors.extend_from_slice(&other.colors);
        self.indices.extend(other.indices.iter().map(|i| i + start));
    }
}

pub fn point_in_polygon(p: P2, poly: &[P2]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Aire signée dans le plan (x, z).
pub fn signed_area(poly: &[P2]) -> f32 {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f32>()
        / 2.0
}

pub fn centroid(poly: &[P2]) -> P2 {
    let n = poly.len().max(1) as f32;
    let s = poly
        .iter()
        .fold([0.0, 0.0], |a, p| [a[0] + p[0], a[1] + p[1]]);
    [s[0] / n, s[1] / n]
}

/// Point du segment [a,b] le plus proche de p.
pub fn closest_on_segment(p: P2, a: P2, b: P2) -> P2 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if l2 < 1e-9 {
        0.0
    } else {
        (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0)
    };
    [a[0] + ab[0] * t, a[1] + ab[1] * t]
}

pub fn dist(a: P2, b: P2) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Triangulation d'un polygone avec trous ; renvoie des triplets de points.
pub fn triangulate(outer: &[P2], holes: &[Vec<P2>]) -> Vec<[P2; 3]> {
    let mut pts: Vec<P2> = outer.to_vec();
    let mut starts = Vec::new();
    for h in holes {
        starts.push(pts.len());
        pts.extend_from_slice(h);
    }
    let flat: Vec<f64> = pts
        .iter()
        .flat_map(|p| [p[0] as f64, p[1] as f64])
        .collect();
    earcutr::earcut(&flat, &starts, 2)
        .unwrap_or_default()
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [pts[t[0]], pts[t[1]], pts[t[2]]])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangulates_with_hole() {
        let outer = vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.]];
        let hole = vec![[3., 3.], [7., 3.], [7., 7.], [3., 7.]];
        let area: f32 = triangulate(&outer, &[hole])
            .iter()
            .map(|t| signed_area(t).abs())
            .sum();
        assert!((area - 84.0).abs() < 1e-3, "{area}");
    }

    #[test]
    fn box_normals_point_outward() {
        let mut m = Mesh::default();
        m.boxed([0., 0., 0.], [2., 2., 2.], 0.7, [1.; 3]);
        assert_eq!(m.indices.len(), 36);
        for (p, n) in m.positions.iter().zip(&m.normals) {
            assert!(dot(sub(*p, [0., 1., 0.]), *n) > 0.0);
        }
    }

    #[test]
    fn color_parsing() {
        assert_eq!(parse_color("#ffffff"), Some([1.0; 3]));
        assert!(parse_color("red").is_none() && parse_color("#12345").is_none());
    }
}
