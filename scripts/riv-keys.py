#!/usr/bin/env python3
"""Writes crates/zuri-import/src/riv_keys.rs from a checkout of rive-runtime.

    python3 -I scripts/riv-keys.py <path to github.com/rive-app/rive-runtime>

Reads the generated headers (`include/rive/generated`): each class's `typeKey`, its
`...PropertyKey` constants and what it derives from; and `core_registry.hpp`: the classes
`makeCoreInstance` can make, and how `propertyFieldId` says each property is written.
Run it when Rive's format gains objects the importer should know, and commit the table.
"""
import os, re, subprocess, sys

root = sys.argv[1]
generated = os.path.join(root, "include", "rive", "generated")
commit = subprocess.run(["git", "-C", root, "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()

types = {}
for folder, _, files in os.walk(generated):
    for file in files:
        if not file.endswith("_base.hpp"):
            continue
        text = open(os.path.join(folder, file), errors="replace").read()
        named = re.search(r"class (\w+)Base\s*:\s*public\s+(\w+)", text)
        if not named:
            continue
        key = re.search(r"static const uint16_t typeKey = (\d+);", text)
        props = {n: int(v) for n, v in re.findall(r"static const uint16_t (\w+)PropertyKey\s*=\s*(\d+);", text)}
        types[named.group(1)] = {"key": int(key.group(1)) if key else None, "parent": named.group(2), "props": props}

registry = open(os.path.join(generated, "core_registry.hpp"), errors="replace").read()
# Only what the runtime can make: a key of a class it cannot make (an abstract one, or one
# that is gone, like the PathComposer that had key 9) reads as an object of no known kind.
made = set(re.findall(r"case (\w+)Base::typeKey:\s*\n\s*return new", registry))
start = registry.index("static int propertyFieldId(int propertyKey)")
written = {"Uint": 0, "Id": 0, "Int": 0, "String": 1, "Bytes": 1, "Double": 2, "Color": 3, "Bool": 4}
props, waiting = {}, []
for line in registry[start : registry.index("\n  }\n", start + 100)].split("\n"):
    case = re.search(r"case (\w+)Base::(\w+)PropertyKey:", line)
    if case:
        waiting.append(case.groups())
        continue
    kind = re.search(r"return Core(\w+)Type::id;", line)
    if kind:
        for cls, name in waiting:
            # (A class with no header of its own here has no property a file can hold.)
            key = types.get(cls, {}).get("props", {}).get(name)
            if key is not None:
                props[key] = (name, written[kind.group(1)])
        waiting = []


def derives(name, roots):
    for _ in range(40):
        if name in roots:
            return True
        if name not in types:
            return False
        name = types[name]["parent"]
    return False


rows = []
for name, t in types.items():
    if t["key"] is None or name not in made:
        continue
    if derives(name, {"Artboard", "ScrollPhysics"}):
        place = 0
    elif derives(name, {"Component"}):
        place = 2
    else:
        place = 1 if derives(name, {"KeyFrameInterpolator", "UserInput"}) else 0
    rows.append((t["key"], name, place))

out = [
    "//! The type keys and property keys of the Rive runtime format (`.riv`): which number",
    "//! is which class and which property, and how each property's value is written.",
    "//!",
    "//! Generated, not written: by `scripts/riv-keys.py` from the generated headers of",
    f"//! rive-runtime (github.com/rive-app/rive-runtime, `include/rive/generated`, commit",
    f"//! {commit[:12]}; MIT License, Copyright (c) 2020 Rive): each class's `typeKey` and",
    "//! `...PropertyKey` constants, and `CoreRegistry::makeCoreInstance` (the classes that",
    "//! can be made: no others are listed) and `propertyFieldId`.",
    "",
    "/// (type key, class, its place in its artboard's list of objects, which is what ids",
    "/// count: 0 it has none, 1 it has one (an interpolator, a user input), 2 it has one",
    "/// and a parent in that list (a Component).)",
    "pub const TYPES: &[(u16, &str, u8)] = &[",
]
out += [f'    ({key}, "{name}", {place}),' for key, name, place in sorted(rows)]
out += [
    "];",
    "",
    "/// The type keys of what a file has as an asset (what derives from FileAsset): an",
    "/// Image names its picture by its number among these, in the order of the file.",
    "pub const ASSETS: &[u16] = &[" + ", ".join(str(key) for key, name, _ in sorted(rows) if derives(name, {"FileAsset"})) + "];",
    "",
    "/// (property key, property, how its value is written: 0 a varuint, 1 a length and that",
    "/// many bytes (a string, or bytes), 2 a float of four bytes, 3 a color of four bytes, 4 a bool of one.)",
    "pub const PROPS: &[(u16, &str, u8)] = &[",
]
out += [f'    ({key}, "{props[key][0]}", {props[key][1]}),' for key in sorted(props)]
out += ["];", ""]
here = os.path.dirname(os.path.abspath(__file__))
open(os.path.join(here, "..", "crates", "zuri-import", "src", "riv_keys.rs"), "w").write("\n".join(out))
print(len(rows), "classes,", len(props), "properties")
