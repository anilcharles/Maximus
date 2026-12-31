"""The slow half of shade.mjs: follows light from every corner of a model with Embree.

    python3 shade.py WORK [FLOOR.webp]   reads points, normals and triangles, writes shade
"""

import sys
from multiprocessing import get_context
from pathlib import Path

import numpy as np
from embreex.mesh_construction import TriangleMesh
from embreex.rtcore_scene import EmbreeScene
from PIL import Image

# The same directions for every corner, so that neighbours get the same shade and nothing is grainy.
COUNT = 320
# How far away something still takes light, in metres.
REACH = 0.7
# How much light the dark floor sends back up.
FLOOR = 0.3
# Half the side of the floor picture, in metres. viewer.ts has the same number.
HALF = 1.6

work = Path(sys.argv[1])
points = np.fromfile(work / "points", "f4").reshape(-1, 3)
normals = np.fromfile(work / "normals", "f4").reshape(-1, 3)
triangles = np.fromfile(work / "triangles", "u4").reshape(-1, 3).astype("i4")
step = np.arange(COUNT) + 0.5
up = 1 - 2 * step / COUNT
around = np.pi * (1 + 5**0.5) * step
flat = np.sqrt(1 - up * up)
DIRECTIONS = np.stack([flat * np.cos(around), up, flat * np.sin(around)], 1).astype("f4")
scene = None


def light(scene, at, facing, reach, floor):
    """How much light reaches each point, from 0 to 1."""
    got, most = np.zeros(len(at), "f4"), np.zeros(len(at), "f4")
    start = at + facing * 0.0006
    for way in DIRECTIONS:
        weight = facing @ way
        seen = np.nonzero(weight > 0.02)[0]
        if not len(seen):
            continue
        far = scene.run(start[seen], np.repeat(way[None], len(seen), 0), query="DISTANCE")
        # What is further away takes less light, because something lit is behind it or on it.
        open_part = np.clip(far / reach, 0, 1) ** 1.5
        if way[1] < 0:
            ground = start[seen, 1] / -way[1]
            open_part = np.where(ground < far, floor, open_part)
        got[seen] += weight[seen] * open_part
        most[seen] += weight[seen]
    return got / np.maximum(most, 1e-6)


def part(bounds):
    return light(shared(), points[slice(*bounds)], normals[slice(*bounds)], REACH, FLOOR)


def face_part(bounds):
    """The shade a third of the way from each corner of large triangles to their middle."""
    corners = points[large[slice(*bounds)]]
    at = corners * 0.65 + corners.mean(1, keepdims=True) * 0.35
    facing = normals[large[slice(*bounds)]]
    return light(shared(), at.reshape(-1, 3), facing.reshape(-1, 3), REACH, FLOOR).reshape(-1, 3)


def shared():
    global scene
    if scene is None:
        scene = EmbreeScene()
        TriangleMesh(scene, points, triangles)
    return scene


def floor_part(rows):
    side = 512
    x = ((np.arange(side) + 0.5) / side * 2 - 1) * HALF
    z, x = np.meshgrid(x[slice(*rows)], x, indexing="ij")
    at = np.stack([x.ravel(), np.zeros(x.size), z.ravel()], 1).astype("f4")
    return light(shared(), at, np.tile(np.array([[0, 1, 0]], "f4"), (len(at), 1)), 1.6, 1).reshape(x.shape)


# The corners of a long face are often hidden inside another part, which would make all of it black.
# There the shade comes from the face instead.
sides = points[triangles] - points[np.roll(triangles, 1, 1)]
large = triangles[np.linalg.norm(sides, axis=2).max(1) > 0.015]
a, b = sides[np.linalg.norm(sides, axis=2).max(1) > 0.015][:, :2].transpose(1, 0, 2)
area = np.linalg.norm(np.cross(a, b), axis=1)

with get_context("fork").Pool() as pool:
    cuts = list(range(0, len(points), 20000)) + [len(points)]
    shade = np.concatenate(pool.map(part, zip(cuts, cuts[1:]), 1))
    if len(large):
        cuts = list(range(0, len(large), 7000)) + [len(large)]
        faces = np.concatenate(pool.map(face_part, zip(cuts, cuts[1:]), 1))
        weights = np.repeat(area, 3)
        total = np.bincount(large.ravel(), weights, len(points))
        mean = np.bincount(large.ravel(), weights * faces.ravel(), len(points)) / np.maximum(total, 1e-12)
        shade = np.where(total > 0, mean, shade)
    # In steps of 4, which packs smaller and can't be seen.
    (np.clip(np.round(shade * 63), 0, 63) * 4).astype("u1").tofile(work / "shade")
    if len(sys.argv) > 2:
        rows = np.concatenate(pool.map(floor_part, [(i, i + 32) for i in range(0, 512, 32)], 1))
        Image.fromarray(np.clip(rows * 255, 0, 255).astype("u1")).save(sys.argv[2], quality=90)
print("shade", np.percentile(shade, [5, 25, 50, 75, 95]).round(2))
