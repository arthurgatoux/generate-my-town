        ;      b. ,,,,,,,,,,,njbnnb, lw  """Génère les props urbains détaillés (lampadaire, banc, arbre) en GLB.

Lancé par l'app dans son bac à sable : écrit dans le dossier courant.
Repère Blender Z-up ; l'export glTF convertit en Y-up.
"""
import math

import bpy


def material(name, hexa):
    def lin(c):
        c /= 255
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    m = bpy.data.materials.new(name)
    m.use_nodes = True
    color = tuple(lin((hexa >> s) & 255) for s in (16, 8, 0)) + (1.0,)
    m.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = color
    return m


def clear():
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.object.delete()


def add(mat, op, **kw):
    op(**kw)
    o = bpy.context.object
    o.data.materials.append(mat)
    return o


def box(mat, pos, size, bevel=0.02):
    o = add(mat, bpy.ops.mesh.primitive_cube_add, location=pos)
    o.scale = (size[0] / 2, size[1] / 2, size[2] / 2)
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    mod = o.modifiers.new("bevel", "BEVEL")
    mod.width = bevel
    return o


def cyl(mat, pos, radius, height, sides=8):
    return add(mat, bpy.ops.mesh.primitive_cylinder_add, location=pos, radius=radius, depth=height, vertices=sides)


def export(name):
    bpy.ops.object.select_all(action="SELECT")
    bpy.context.view_layer.objects.active = bpy.context.selected_objects[0]
    bpy.ops.object.convert(target="MESH")  # applique les modificateurs
    bpy.ops.object.join()
    bpy.context.object.name = "base"
    bpy.ops.export_scene.gltf(filepath=f"{name}.glb", export_format="GLB", export_yup=True)
    clear()


clear()
metal = material("metal", 0x33383D)
wood = material("wood", 0x8A6440)
glass = material("glass", 0xFFE2A8)
bark = material("bark", 0x6B4F36)
leaves = material("leaves", 0x5C8A3C)

# Lampadaire
cyl(metal, (0, 0, 0.15), 0.16, 0.3, 12)
cyl(metal, (0, 0, 2.0), 0.06, 4.0, 10)
cyl(glass, (0, 0, 4.15), 0.17, 0.3, 6)
add(metal, bpy.ops.mesh.primitive_cone_add, location=(0, 0, 4.42), radius1=0.34, depth=0.24, vertices=6)
export("street_lamp")

# Banc à lattes
for i in range(3):
    box(wood, (0, -0.16 + i * 0.16, 0.45), (1.7, 0.12, 0.05))
for i in range(2):
    box(wood, (0, 0.27, 0.68 + i * 0.18), (1.7, 0.05, 0.13))
for x in (-0.72, 0.72):
    box(metal, (x, 0, 0.22), (0.08, 0.5, 0.44))
    box(metal, (x, 0.3, 0.65), (0.08, 0.06, 0.55))
export("bench")

# Arbre à houppier facetté
cyl(bark, (0, 0, 1.2), 0.18, 2.4, 7)
for k, (dx, dy, z, r) in enumerate([(0, 0, 3.4, 1.5), (0.8, 0.3, 3.0, 1.0), (-0.7, -0.4, 3.1, 1.1), (0.1, -0.2, 4.4, 0.9)]):
    o = add(leaves, bpy.ops.mesh.primitive_ico_sphere_add, location=(dx, dy, z), radius=r, subdivisions=2)
    o.rotation_euler = (math.radians(17 * k), math.radians(29 * k), 0)
export("tree")

print("props exportés")
