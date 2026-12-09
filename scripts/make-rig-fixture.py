# Makes examples/assets/rig.fbx and rig.glb: one rigged scene, exported both ways, for the
# importers' skin tests (crates/zuri-import/tests/import.rs). Run with Blender:
#
#   /Applications/Blender.app/Contents/MacOS/Blender -b --factory-startup \
#       --python scripts/make-rig-fixture.py -- examples/assets
#
# A square bar 2 high up z, in four rings a half apart and a ring at each end; its lower half on
# bone "lower" (0 to 1), its upper half on "upper" (1 to 2, lower's child), the middle ring on
# both; an action "bend" turning "upper" a quarter about x from frame 1 to 25 (one second at 24).
import math
import os
import sys

import bpy

out = sys.argv[sys.argv.index("--") + 1]
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.fps = 24
scene.frame_start, scene.frame_end = 1, 25

armature = bpy.data.armatures.new("rig")
rig = bpy.data.objects.new("rig", armature)
scene.collection.objects.link(rig)
bpy.context.view_layer.objects.active = rig
bpy.ops.object.mode_set(mode="EDIT")
lower = armature.edit_bones.new("lower")
lower.head, lower.tail = (0, 0, 0), (0, 0, 1)
upper = armature.edit_bones.new("upper")
upper.head, upper.tail = (0, 0, 1), (0, 0, 2)
upper.parent, upper.use_connect = lower, True
bpy.ops.object.mode_set(mode="OBJECT")

h = 0.2
rings = [0.0, 0.5, 1.0, 1.5, 2.0]
verts = [(x, y, z) for z in rings for (x, y) in ((-h, -h), (h, -h), (h, h), (-h, h))]
faces = []
for r in range(len(rings) - 1):
    for k in range(4):
        a, b = r * 4 + k, r * 4 + (k + 1) % 4
        faces.append((a, b, b + 4, a + 4))
faces += [(3, 2, 1, 0), (16, 17, 18, 19)]
mesh = bpy.data.meshes.new("bar")
mesh.from_pydata(verts, [], faces)
bar = bpy.data.objects.new("bar", mesh)
scene.collection.objects.link(bar)
for name in ("lower", "upper"):
    group = bar.vertex_groups.new(name=name)
    for i, (_, _, z) in enumerate(verts):
        weight = 1.0 if (z < 1.0) == (name == "lower") else 0.0
        if z == 1.0:
            weight = 0.5
        if weight > 0:
            group.add([i], weight, "REPLACE")
bar.parent = rig
bar.modifiers.new("rig", "ARMATURE").object = rig

bend = bpy.data.actions.new("bend")
rig.animation_data_create().action = bend
pose = rig.pose.bones["upper"]
pose.rotation_mode = "XYZ"
for frame, angle in ((1, 0.0), (25, math.pi / 2)):
    pose.rotation_euler = (angle, 0.0, 0.0)
    pose.keyframe_insert("rotation_euler", frame=frame)

os.makedirs(out, exist_ok=True)
for obj in (rig, bar):
    obj.select_set(True)
bpy.ops.export_scene.fbx(filepath=os.path.join(out, "rig.fbx"), use_selection=True, add_leaf_bones=False, bake_anim=True, bake_anim_use_all_actions=False, bake_anim_use_nla_strips=False)
bpy.ops.export_scene.gltf(filepath=os.path.join(out, "rig.glb"), export_format="GLB", use_selection=True, export_animations=True)
print("wrote rig.fbx and rig.glb to", out)
