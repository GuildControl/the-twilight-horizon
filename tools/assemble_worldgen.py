#!/usr/bin/env python3
"""Carry the jar's world generation for the dimension slice into the package.

Reads the mod's own jar (never a decompiled or copied class) and writes, under the port's
``data/twilightforest/``:

* the 14 biomes this slice carries, converted from the 1.21.1 biome shape to 26.3's
  (``attributes`` for the colours and the natural spawns, ``effects`` for the water colour,
  ``features``/``carvers`` empty because decoration, carvers and the mod's entities are out of
  the slice's scope);
* the jar's ``surface_rule`` as a 26.3 ``material_rule`` (same node types; ``result_state``
  becomes a block state id);
* the jar's ``twilight_noise_gen`` noise settings with 26.3's key names and a decodable density
  router standing in for the two density-function types this pin has no code for.

Everything it drops is printed, so the port's ``notes.md`` can record it. Run:

    python3 tools/assemble_worldgen.py [--jar PATH] [--out PATH] [--check]

``--check`` only compares the files on disk with what the jar produces.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import zipfile
from pathlib import Path

PORT = Path(__file__).resolve().parent.parent
DEFAULT_JAR = (
    PORT.parent / "_shared" / "licence-cache" / "twilightforest-1.21.1-4.8.3345-universal.jar"
)

# The biomes this slice carries: the jar's own surface rule names these, and they are the grid's
# landmarks and its edge. notes.md states the simplification for the eight it does not carry.
BIOMES = [
    "clearing",
    "dark_forest_center",
    "final_plateau",
    "glacier",
    "fire_swamp",
    "thornlands",
    "highlands",
    "highlands_underground",
    "lake",
    "snowy_forest",
    "stream",
    "swamp",
    "forest",
    "underground",
]

# 26.3's natural-spawn categories, in the vanilla biome files' order.
CATEGORIES = [
    "ambient",
    "axolotls",
    "creature",
    "misc",
    "monster",
    "underground_water_creature",
    "water_ambient",
    "water_creature",
]


def hex_color(value: int | str) -> str:
    return value if isinstance(value, str) else f"#{value & 0xFFFFFF:06x}"


def convert_block_state(state: dict) -> dict | str:
    """1.21.1 ``{Name, Properties}`` to 26.3 ``"id"`` or ``{id, properties}``."""
    name = state["Name"]
    properties = state.get("Properties")
    if not properties:
        return name
    return {"id": name, "properties": dict(properties)}


def convert_rule(node: dict) -> dict:
    """A ``surface_rule`` node as a 26.3 ``material_rule`` node."""
    out = {"type": node["type"]}
    for key, value in node.items():
        if key == "type":
            continue
        if key == "result_state":
            out[key] = convert_block_state(value)
        elif isinstance(value, dict) and "type" in value:
            out[key] = convert_rule(value)
        elif isinstance(value, list):
            out[key] = [convert_rule(item) if isinstance(item, dict) and "type" in item else item for item in value]
        else:
            out[key] = value
    return out


def convert_biome(name: str, source: dict) -> dict:
    effects = source.get("effects", {})
    attributes: dict = {
        # The spawners name the mod's own entity types, which this slice does not carry; the
        # overlay declares every category empty so nothing comes from the dimension's defaults.
        "minecraft:gameplay/natural_mob_spawns": {
            "argument": {
                "spawn_costs": {},
                "spawns_by_category": {category: [] for category in CATEGORIES},
            },
            "modifier": "overlay",
        },
    }
    if "sky_color" in effects:
        attributes["minecraft:visual/sky_color"] = hex_color(effects["sky_color"])
    if "fog_color" in effects:
        attributes["minecraft:visual/fog_color"] = hex_color(effects["fog_color"])
    if "water_fog_color" in effects:
        attributes["minecraft:visual/water_fog_color"] = hex_color(effects["water_fog_color"])
    out_effects: dict = {"water_color": hex_color(effects.get("water_color", 4159204))}
    for key in ("foliage_color", "grass_color", "dry_foliage_color"):
        if key in effects:
            out_effects[key] = hex_color(effects[key])
    return {
        "attributes": attributes,
        # `twilightforest:tf_caves` is a configured carver the slice does not carry.
        "carvers": [],
        "downfall": source["downfall"],
        "effects": out_effects,
        # Decoration is out of the slice's scope.
        "features": [],
        "has_precipitation": source["has_precipitation"],
        "temperature": source["temperature"],
    }


def noise_settings(source: dict, rule: str) -> dict:
    """The jar's settings with 26.3's key names.

    ``aquifers`` is omitted: the jar disables them (``"aquifers_enabled": false``) and an absent
    ``aquifers`` object is how 26.3 says the same. The router's eight roots are constants because
    the jar's two Java density-function types cannot be decoded at this pin (notes.md).
    """
    del source["noise"]["size_horizontal"], source["noise"]["size_vertical"]
    return {
        "default_block": source["default_block"]["Name"],
        "default_fluid": source["default_fluid"]["Name"],
        "disable_mob_generation": source["disable_mob_generation"],
        "legacy_random_source": source["legacy_random_source"],
        "material_rule": rule,
        "noise": source["noise"],
        "noise_router": {
            "chunk_surface_level": 0.0,
            "continents": 0.0,
            "depth": 0.0,
            "erosion": 0.0,
            "final_density": 0.0,
            "ridges": 0.0,
            "temperature": 0.0,
            "vegetation": 0.0,
        },
        "sea_level": source["sea_level"],
        "spawn_target": [],
    }


def read(jar: zipfile.ZipFile, name: str) -> dict:
    return json.loads(jar.read(name))


TREE_PLACEMENTS = {
    "tree/large_twilight_oak_tree",
    "tree/oak_bush",
    "tree/oak_bush_dense",
    "tree/savannah_oak_tree",
    "tree/twilight_oak_tree",
    "tree/selector/highlands_trees",
    "tree/selector/vanilla_trees",
    "tree/selector/vanilla_mushrooms",
}

PLANT_PLACEMENTS = {
    "dense_ferns",
    "dense_large_ferns",
    "fiddlehead",
    "flower_placer",
    "flower_placer_alt",
    "mayapple",
    "patch_grass_badlands",
    "patch_grass_forest",
    "patch_grass_jungle",
    "patch_grass_savanna",
    "patch_grass_taiga",
    "patch_grass_taiga_2",
}


def compatible_tree_feature(feature: dict) -> dict:
    if "decorators" in feature:
        # Root decorators need the port's root blocks and a native implementation.
        feature["decorators"] = [
            decorator for decorator in feature["decorators"]
            if decorator["type"] != "twilightforest:tree_roots"
        ]
    return feature


def biome_features(jar: zipfile.ZipFile, steps: list, features: dict) -> list:
    """Keep built-in placements and supported Twilight placements."""
    result = []
    for step in steps:
        identifiers = [step] if isinstance(step, str) else step
        supported = []
        for identifier in identifiers:
            namespace, name = identifier.split(":", 1)
            if namespace == "minecraft":
                supported.append(identifier)
                continue
            is_tree = name in TREE_PLACEMENTS
            is_plant = name in PLANT_PLACEMENTS
            if namespace != "twilightforest" or not (
                is_tree or is_plant or name.startswith(("legacy_", "small_"))
            ):
                continue
            placed_path = f"data/{namespace}/worldgen/placed_feature/{name}.json"
            placed = read(jar, placed_path)
            feature_namespace, feature_name = placed["feature"].split(":", 1)
            if is_tree or is_plant:
                # The pin has no decoder for the Java structure-exclusion modifier.
                placed["placement"] = [
                    modifier for modifier in placed["placement"]
                    if modifier["type"] != "twilightforest:no_structure"
                ]
            if is_plant and feature_namespace == "minecraft":
                features[placed_path] = placed
                supported.append(identifier)
                continue
            if feature_namespace != namespace:
                continue
            feature_dir = f"data/{namespace}/worldgen/feature"
            feature_path = f"{feature_dir}/{feature_name}.json"
            feature = read(jar, feature_path)
            if is_tree:
                for modifier in placed["placement"]:
                    predicate = modifier.get("predicate", {})
                    if predicate.get("state") == "twilightforest:twilight_oak_sapling":
                        predicate["state"] = "minecraft:oak_sapling"
                    if predicate.get("state") == "twilightforest:canopy_sapling":
                        predicate["state"] = "minecraft:oak_sapling"
                feature = compatible_tree_feature(feature)
                if feature["type"] == "minecraft:random_selector":
                    choices = [feature["default"], *(item["feature"] for item in feature["features"])]
                    for choice in choices:
                        choice_namespace, choice_name = choice["feature"].split(":", 1)
                        if choice_namespace == namespace:
                            path = f"{feature_dir}/{choice_name}.json"
                            features[path] = compatible_tree_feature(read(jar, path))
            elif feature["type"] != ("minecraft:simple_block" if is_plant else "minecraft:ore"):
                continue
            features[placed_path] = placed
            features[feature_path] = feature
            supported.append(identifier)
        result.append(supported)
    return result


def modern_biomes(jar_path: Path) -> dict[str, str]:
    """Carry climate, carvers and supported decoration from the Minecraft 26.3 JAR."""
    prefix = "data/twilightforest/worldgen/biome/"
    paths = {}
    features = {}
    with zipfile.ZipFile(jar_path) as jar:
        for path in sorted(jar.namelist()):
            if not path.startswith(prefix) or not path.endswith(".json"):
                continue
            source = read(jar, path)
            biome = convert_biome(Path(path).stem, source)
            biome["features"] = biome_features(jar, source["features"], features)
            spawn_key = "minecraft:gameplay/natural_mob_spawns"
            source_spawns = source["attributes"].get(spawn_key, {}).get("argument", {})
            target_spawns = biome["attributes"][spawn_key]["argument"]
            target_spawns["spawn_costs"] = {
                entity: cost for entity, cost in source_spawns.get("spawn_costs", {}).items()
                if entity.startswith("minecraft:")
            }
            for category, entries in target_spawns["spawns_by_category"].items():
                entries.extend(
                    entry for entry in source_spawns.get("spawns_by_category", {}).get(category, [])
                    if entry["type"].startswith("minecraft:")
                )
            probability_key = "minecraft:gameplay/creature_world_gen_spawn_probability"
            if probability_key in source["attributes"]:
                biome["attributes"][probability_key] = source["attributes"][probability_key]
            if source.get("carvers") == "twilightforest:tf_caves":
                biome["carvers"] = ["twilightforest:tf_caves"]
            for name in (
                "sky_color",
                "fog_color",
                "water_fog_color",
                "sky_light_factor",
                "cloud_color",
                "fog_start_distance",
                "fog_end_distance",
                "sky_fog_end_distance",
                "water_fog_end_distance",
            ):
                key = f"minecraft:visual/{name}"
                if key in source["attributes"]:
                    biome["attributes"][key] = source["attributes"][key]
            for name in ("water_color", "grass_color", "foliage_color", "dry_foliage_color"):
                if name in source["effects"]:
                    biome["effects"][name] = source["effects"][name]
            paths[f"assets/twilightforest/datapack/{path}"] = json.dumps(biome, indent=2) + "\n"
    if len(paths) != 22:
        raise ValueError(f"expected 22 Twilight Forest 4.11 biomes, found {len(paths)}")
    for path, feature in features.items():
        paths[f"assets/twilightforest/datapack/{path}"] = json.dumps(feature, indent=2) + "\n"
    with zipfile.ZipFile(jar_path) as jar:
        cave = read(jar, "data/twilightforest/worldgen/carver/tf_caves.json")
    # Horizon's public carver registry currently decodes vanilla cave/canyon.
    # Preserve the input profile; the native branch and wall algorithms differ.
    compatible_cave = {
        "type": "minecraft:cave",
        "probability": cave["probability"],
        "count": {"type": "minecraft:uniform", "min_inclusive": 0, "max_inclusive": 3},
        "y": cave["y"],
        "thickness": {"type": "minecraft:trapezoid", "min": 0.0, "max": 3.0, "plateau": 1.0},
        "weird_thickness_bias": True,
        "room_vertical_radius_multiplier": cave["yScale"],
        "horizontal_radius_multiplier": cave["horizontal_radius_multiplier"],
        "vertical_radius_multiplier": cave["vertical_radius_multiplier"],
        "floor_level": cave["floor_level"],
    }
    paths["assets/twilightforest/datapack/data/twilightforest/worldgen/carver/tf_caves.json"] = (
        json.dumps(compatible_cave, indent=2) + "\n"
    )
    return paths


def water_probe(node: object, dx: int, dz: int, raw_nodes: dict, y: int) -> object:
    """Evaluate the forest terrain graph at sea level minus one and an X/Z offset."""
    if isinstance(node, str) and node in raw_nodes:
        return {**raw_nodes[node], "offset_x": dx, "offset_z": dz}
    if not isinstance(node, dict):
        return node
    kind = node.get("type")
    if kind == "minecraft:gradient":
        if node["axis"] != "y":
            raise ValueError(f"unexpected open-water gradient: {node}")
        fraction = (y - node["from_coordinate"]) / (node["to_coordinate"] - node["from_coordinate"])
        fraction = max(0, min(1, fraction))
        return node["from_value"] + fraction * (node["to_value"] - node["from_value"])
    if kind == "minecraft:noise":
        if node["y_scale"] != 0:
            raise ValueError(f"open-water noise unexpectedly depends on Y: {node}")
        return dict(node, shift_x=dx * node["xz_scale"], shift_z=dz * node["xz_scale"])
    return {key: water_probe(value, dx, dz, raw_nodes, y) for key, value in node.items()}


def modern_density(jar_path: Path) -> dict[str, str]:
    """Carry Twilight Forest's noise, material and aquifer configuration."""
    namespace = "data/twilightforest/worldgen/"
    pack = "assets/twilightforest/datapack/"
    paths = {}
    with zipfile.ZipFile(jar_path) as jar:
        nodes = {}
        for node in ("raw_biome_terrain", "raw_biome_noise", "forested_terrain"):
            path = f"{namespace}density_function/{node}.json"
            nodes[f"twilightforest:{node}"] = read(jar, path)
            paths[pack + path] = json.dumps(nodes[f"twilightforest:{node}"], indent=2) + "\n"
        path = f"{namespace}noise_settings/twilight_noise_gen.json"
        settings = read(jar, path)
        floodedness = settings["aquifers"]["fluid_level_floodedness"]
        terrain = floodedness["terrain"]
        if terrain != {
            "type": "minecraft:add",
            "left": "twilightforest:forested_terrain",
            "right": {"type": "minecraft:beardifier"},
        }:
            raise ValueError(f"unsupported open-water terrain: {terrain}")
        # A registered density type cannot invoke its child graph at another
        # coordinate. Offset the leaf samplers in nine equivalent probes.
        forest = nodes.pop("twilightforest:forested_terrain")
        radius = floodedness["radius"]
        y = floodedness["fluid_level"] - 1
        probes = iter(
            water_probe(forest, dx, dz, nodes, y)
            for dx in range(-radius, radius + 1, 4)
            for dz in range(-radius, radius + 1, 4)
        )
        lowest = next(probes)
        for probe in probes:
            lowest = {"type": "minecraft:min", "left": lowest, "right": probe}
        # Include zero density, as the Java predicate is <= 0.
        settings["aquifers"]["fluid_level_floodedness"] = "twilightforest:open_water_proximity"
        paths[pack + f"{namespace}density_function/open_water_proximity.json"] = json.dumps(
            {
                "type": "minecraft:range_choice",
                "input": lowest,
                "min_inclusive": -1.0,
                "max_exclusive": 1.401298464e-45,
                "when_in_range": 1.0,
                "when_out_of_range": -1.0,
            },
            indent=2,
        ) + "\n"
        rule = settings["material_rule"]
        settings["material_rule"] = "twilightforest:twilight_noise_gen"
        paths[pack + f"{namespace}material_rule/twilight_noise_gen.json"] = (
            json.dumps(rule, indent=2) + "\n"
        )
        for field in ("chunk_surface_level", "final_density"):
            original = settings["noise_router"][field]
            settings["noise_router"][field] = {
                "type": "minecraft:lerp",
                "alpha": {"type": "twilightforest:arrival_plateau"},
                "first": original,
                "second": {
                    "type": "minecraft:gradient",
                    "axis": "y",
                    "from_coordinate": 9,
                    "from_value": 0.5,
                    "to_coordinate": 10,
                    "to_value": -0.5,
                },
            }
        paths[pack + path] = json.dumps(settings, indent=2) + "\n"
    return paths


def build(jar_path: Path) -> dict[str, str]:
    """The files this carry writes, as ``relative path -> text``."""
    files: dict[str, str] = {}
    with zipfile.ZipFile(jar_path) as jar:
        for name in BIOMES:
            source = read(jar, f"data/twilightforest/worldgen/biome/{name}.json")
            files[f"data/twilightforest/worldgen/biome/{name}.json"] = json.dumps(
                convert_biome(name, source), indent=2
            ) + "\n"
        settings = read(jar, "data/twilightforest/worldgen/noise_settings/twilight_noise_gen.json")
        files["data/twilightforest/worldgen/material_rule/twilight_noise_gen.json"] = (
            json.dumps(convert_rule(settings["surface_rule"]), indent=2) + "\n"
        )
        files["data/twilightforest/worldgen/noise_settings/twilight_noise_gen.json"] = (
            json.dumps(
                noise_settings(settings, "twilightforest:twilight_noise_gen"), indent=2
            )
            + "\n"
        )
    return files


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--jar", type=Path, default=DEFAULT_JAR)
    parser.add_argument("--out", type=Path, default=PORT)
    parser.add_argument("--check", action="store_true")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--modern-biomes", action="store_true")
    modes.add_argument("--modern-density", action="store_true")
    args = parser.parse_args()
    if not args.jar.is_file():
        print(f"missing jar: {args.jar}", file=sys.stderr)
        return 1
    if args.modern_density:
        files = modern_density(args.jar)
    elif args.modern_biomes:
        files = modern_biomes(args.jar)
    else:
        files = build(args.jar)
    if args.check:
        differences = [
            name
            for name, text in files.items()
            if not (args.out / name).is_file() or (args.out / name).read_text() != text
        ]
        print(f"{len(files)} files carried; {len(differences)} differ")
        for name in differences:
            print(f"  differs: {name}")
        return 1 if differences else 0
    for name, text in files.items():
        target = args.out / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)
    print(f"wrote {len(files)} files into {args.out}")
    if args.modern_biomes or args.modern_density:
        return 0
    print("not carried: the 8 other biomes, the jar's carver, its features and its spawners,")
    print("its client grass-colour modifiers, its fixed-time value and its effects id, and the")
    print("density functions whose types this pin cannot decode (notes.md).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
