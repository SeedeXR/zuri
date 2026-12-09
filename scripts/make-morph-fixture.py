# Makes examples/assets/morph.fbx and morph.glb: one scene with a shape key, exported both ways,
# for the importers' morph tests (crates/zuri-import/tests/import.rs). Run with Blender:
#
#   /Applications/Blender.app/Contents/MacOS/Blender -b --factory-startup \
#       --python scripts/make-morph-fixture.py -- examples/assets
#
# A square bar 2 high up z (rings at 0, 1 and 2); a shape key "tall" that lifts its top ring 1
# more; its value keyed from 0 at frame 1 to 1 at frame 25 (one second at 24), as action "grow".
import os
import sys

import bpy

out = sys.argv[sys.argv.index("--") + 1]
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.fps = 24
scene.frame_start, scene.frame_end = 1, 25

h = 0.2
rings = [0.0, 1.0, 2.0]
verts = [(x, y, z) for z in rings for (x, y) in ((-h, -h), (h, -h), (h, h), (-h, h))]
faces = []
for r in range(len(rings) - 1):
    for k in range(4):
        a, b = r * 4 + k, r * 4 + (k + 1) % 4
        faces.append((a, b, b + 4, a + 4))
faces += [(3, 2, 1, 0), (8, 9, 10, 11)]
mesh = bpy.data.meshes.new("bar")
mesh.from_pydata(verts, [], faces)
bar = bpy.data.objects.new("bar", mesh)
scene.collection.objects.link(bar)

bar.shape_key_add(name="Basis")
tall = bar.shape_key_add(name="tall")
for i, (x, y, z) in enumerate(verts):
    if z == 2.0:
        tall.data[i].co = (x, y, 3.0)
for frame, value in ((1, 0.0), (25, 1.0)):
    tall.value = value
    tall.keyframe_insert("value", frame=frame)
mesh.shape_keys.animation_data.action.name = "grow"

os.makedirs(out, exist_ok=True)
bar.select_set(True)
bpy.ops.export_scene.fbx(filepath=os.path.join(out, "morph.fbx"), use_selection=True, bake_anim=True, bake_anim_use_all_actions=False, bake_anim_use_nla_strips=False)
bpy.ops.export_scene.gltf(filepath=os.path.join(out, "morph.glb"), export_format="GLB", use_selection=True, export_animations=True, export_morph=True)
print("wrote morph.fbx and morph.glb to", out)
