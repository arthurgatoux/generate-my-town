//! Lecture/écriture GLB minimale : nœuds nommés, couleurs par sommet.

use crate::mesh::Mesh;
use anyhow::Context;
use serde_json::{Value, json};

pub fn write(nodes: &[(&str, &Mesh)]) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let (mut views, mut accessors, mut meshes, mut gnodes) = (
        Vec::<Value>::new(),
        Vec::<Value>::new(),
        Vec::new(),
        Vec::new(),
    );
    for (name, m) in nodes.iter().filter(|(_, m)| !m.is_empty()) {
        let first = accessors.len();
        for (data, is_position) in [
            (&m.positions, true),
            (&m.normals, false),
            (&m.colors, false),
        ] {
            let offset = bin.len();
            bin.extend(data.iter().flatten().flat_map(|f| f.to_le_bytes()));
            views.push(json!({"buffer":0,"byteOffset":offset,"byteLength":bin.len()-offset,"target":34962}));
            let mut acc = json!({"bufferView":views.len()-1,"componentType":5126,"count":data.len(),"type":"VEC3"});
            if is_position {
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for p in data {
                    for k in 0..3 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
                acc["min"] = json!(lo);
                acc["max"] = json!(hi);
            }
            accessors.push(acc);
        }
        let offset = bin.len();
        bin.extend(m.indices.iter().flat_map(|i| i.to_le_bytes()));
        views.push(
            json!({"buffer":0,"byteOffset":offset,"byteLength":bin.len()-offset,"target":34963}),
        );
        accessors.push(json!({"bufferView":views.len()-1,"componentType":5125,"count":m.indices.len(),"type":"SCALAR"}));
        meshes.push(json!({"name":name,"primitives":[{"attributes":{"POSITION":first,"NORMAL":first+1,"COLOR_0":first+2},"indices":first+3,"material":0}]}));
        gnodes.push(json!({"name":name,"mesh":meshes.len()-1}));
    }
    let mut doc = json!({"asset":{"version":"2.0","generator":"generate-my-town"}});
    if !gnodes.is_empty() {
        doc["scene"] = json!(0);
        doc["scenes"] = json!([{"nodes":(0..gnodes.len()).collect::<Vec<_>>()}]);
        doc["nodes"] = json!(gnodes);
        doc["meshes"] = json!(meshes);
        doc["materials"] =
            json!([{"pbrMetallicRoughness":{"metallicFactor":0.0,"roughnessFactor":0.9}}]);
        doc["accessors"] = json!(accessors);
        doc["bufferViews"] = json!(views);
        doc["buffers"] = json!([{"byteLength":bin.len()}]);
    }
    let mut js = doc.to_string().into_bytes();
    while !js.len().is_multiple_of(4) {
        js.push(b' ');
    }
    let bin_chunk = if bin.is_empty() { 0 } else { 8 + bin.len() };
    let mut out = Vec::with_capacity(20 + js.len() + bin_chunk);
    out.extend(b"glTF");
    out.extend(2u32.to_le_bytes());
    out.extend(((20 + js.len() + bin_chunk) as u32).to_le_bytes());
    out.extend((js.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(js);
    if !bin.is_empty() {
        out.extend((bin.len() as u32).to_le_bytes());
        out.extend(b"BIN\0");
        out.extend(bin);
    }
    out
}

/// Relit un GLB (le nôtre ou un export Blender simple) : un maillage par nœud.
/// Les transformations de nœuds sont appliquées, la couleur vient de COLOR_0 ou du matériau.
pub fn read(data: &[u8]) -> anyhow::Result<Vec<(String, Mesh)>> {
    let g = gltf::Gltf::from_slice(data).context("GLB illisible")?;
    let blob = g.blob.as_deref().unwrap_or(&[]);
    let mut out = Vec::new();
    let mut stack: Vec<(gltf::Node, [[f32; 4]; 4])> = g
        .scenes()
        .flat_map(|s| s.nodes())
        .map(|n| (n, IDENTITY))
        .collect();
    while let Some((node, parent)) = stack.pop() {
        let m = mul(parent, node.transform().matrix());
        stack.extend(node.children().map(|c| (c, m)));
        let Some(gm) = node.mesh() else { continue };
        let mut mesh = Mesh::default();
        for prim in gm.primitives() {
            let reader = prim.reader(|_| Some(blob));
            let Some(pos) = reader.read_positions() else {
                continue;
            };
            let base = mesh.positions.len() as u32;
            mesh.positions.extend(pos.map(|p| apply(m, p, 1.0)));
            let n = mesh.positions.len() - base as usize;
            match reader.read_normals() {
                Some(it) => mesh.normals.extend(it.map(|p| normalize(apply(m, p, 0.0)))),
                None => mesh.normals.extend(std::iter::repeat_n([0.0, 1.0, 0.0], n)),
            }
            match reader.read_colors(0) {
                Some(c) => mesh.colors.extend(c.into_rgb_f32()),
                None => {
                    let c = prim.material().pbr_metallic_roughness().base_color_factor();
                    mesh.colors
                        .extend(std::iter::repeat_n([c[0], c[1], c[2]], n));
                }
            }
            match reader.read_indices() {
                Some(it) => mesh.indices.extend(it.into_u32().map(|i| i + base)),
                None => mesh.indices.extend(base..base + n as u32),
            }
        }
        out.push((node.name().unwrap_or("mesh").to_owned(), mesh));
    }
    Ok(out)
}

const IDENTITY: [[f32; 4]; 4] = [
    [1., 0., 0., 0.],
    [0., 1., 0., 0.],
    [0., 0., 1., 0.],
    [0., 0., 0., 1.],
];

/// Matrices en colonnes (convention glTF).
fn mul(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    std::array::from_fn(|c| std::array::from_fn(|r| (0..4).map(|k| a[k][r] * b[c][k]).sum()))
}

fn apply(m: [[f32; 4]; 4], p: [f32; 3], w: f32) -> [f32; 3] {
    std::array::from_fn(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r] * w)
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-9);
    [v[0] / l, v[1] / l, v[2] / l]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut m = Mesh::default();
        m.boxed([1., 2., 3.], [1., 1., 1.], 0.0, [0.5, 0.25, 0.1]);
        let empty = Mesh::default();
        let back = read(&write(&[("base", &m), ("glow", &empty)])).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].0, "base");
        assert_eq!(back[0].1.positions, m.positions);
        assert_eq!(back[0].1.colors, m.colors);
        assert_eq!(back[0].1.indices, m.indices);
        assert!(read(&write(&[])).unwrap().is_empty());
    }
}
