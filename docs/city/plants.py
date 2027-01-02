"""Makes the trees and plants of the city lighter, and writes them as GLB files."""

import sys, json, struct
import numpy as np, io
from PIL import Image
from pathlib import Path
from scipy.sparse import coo_matrix
from scipy.sparse.csgraph import connected_components
import meshoptimizer as mo
from kit import C, OUT, unit

KIND = {5120: np.int8, 5121: np.uint8, 5122: np.int16, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
W = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}


class Src:
    def __init__(s, n):
        s.n = n
        s.d = C / n
        s.g = json.load(open(s.d / f"{n}.gltf"))
        s.b = [(s.d / b["uri"]).read_bytes() for b in s.g["buffers"]]

    def a(s, i):
        a = s.g["accessors"][i]
        v = s.g["bufferViews"][a["bufferView"]]
        k = KIND[a["componentType"]]
        w = W[a["type"]]
        o = v.get("byteOffset", 0) + a.get("byteOffset", 0)
        st = v.get("byteStride")
        if st and st != w * np.dtype(k).itemsize:
            r = (
                np.lib.stride_tricks.as_strided(
                    np.frombuffer(s.b[v["buffer"]], np.uint8, offset=o)[:],
                    (a["count"], w * np.dtype(k).itemsize),
                    (st, 1),
                )
                .copy()
                .view(k)
            )
        else:
            r = np.frombuffer(s.b[v["buffer"]], k, a["count"] * w, o)
        return r.reshape(-1, w).copy()

    def node(s, nd):
        out = []
        for p in s.g["meshes"][nd["mesh"]]["primitives"]:
            at = p["attributes"]
            P = s.a(at["POSITION"]).astype(float) * np.array(nd.get("scale", [1, 1, 1]))
            out.append(
                (
                    p["material"],
                    P,
                    s.a(at["NORMAL"]).astype(float),
                    s.a(at["TEXCOORD_0"]).astype(float),
                    s.a(p["indices"]).ravel().astype(np.int64),
                )
            )
        return out


def pack(P, N, UV, I):
    u, inv = np.unique(I, return_inverse=True)
    return P[u], N[u], UV[u], inv.astype(np.uint32)


def simplify(P, N, UV, I, want, err=0.05):
    if len(I) // 3 <= want:
        return P, N, UV, I
    # Weld where place and image are the same, so that it can close the gaps.
    key = np.concatenate([np.round(P, 5), np.round(UV, 4)], 1)
    _, f, inv = np.unique(key, axis=0, return_index=True, return_inverse=True)
    P, N, UV, I = P[f], N[f], UV[f], inv.ravel()[I]
    V = np.ascontiguousarray(P, np.float32)
    src = I.astype(np.uint32)
    out = np.zeros(len(src), np.uint32)
    e = np.zeros(1, np.float32)
    k = mo.simplify(out, src, V, len(src), len(V), 12, want * 3, err, 0, e)
    if k > want * 3 * 1.6 and err >= 0.03:
        out2 = np.zeros(len(src), np.uint32)
        k2 = mo.simplify_sloppy(out2, src, V, len(src), len(V), 12, want * 3, err, e)
        out, k = (out2, k2) if k2 else (out, k)
    return P, N, UV, out[:k].astype(np.int64)


def thin(P, N, UV, I, want, rng):
    t = I.reshape(-1, 3)
    if len(t) <= want:
        return P, N, UV, I
    _, w = np.unique(np.round(P, 5), axis=0, return_inverse=True)
    w = w.ravel()
    q = w[t]
    n = w.max() + 1
    _, lab = connected_components(
        coo_matrix((np.ones(len(q) * 2), (np.r_[q[:, 0], q[:, 1]], np.r_[q[:, 1], q[:, 2]])), shape=(n, n)),
        directed=False,
    )
    lv = lab[w]
    lt = lv[t[:, 0]]
    c = np.bincount(lt, minlength=lab.max() + 1)
    parts = np.flatnonzero(c)
    keep = want / len(t)
    chosen = np.zeros(len(c), bool)
    chosen[parts] = rng.random(len(parts)) < keep
    cnt = np.maximum(np.bincount(lv, minlength=len(c)), 1)
    mid = np.stack([np.bincount(lv, P[:, i], len(c)) / cnt for i in range(3)], 1)
    s = min(keep**-0.5, 2.4)
    P = mid[lv] + (P - mid[lv]) * s
    print(
        "   leaves",
        len(parts),
        "kept",
        int(chosen.sum()),
        "size",
        round(s, 2),
        "tris each",
        round(len(t) / len(parts), 1),
    )
    return P, N, UV, t[chosen[lt]].ravel()


def write(name, pieces, src, px=1024, tint=None, rough=None):
    """pieces: [(piece name, [(material, P,N,UV,I)])]"""
    g = src.g
    data = bytearray()
    views = []
    acc = []
    images = []
    tex = []
    known = {}

    def view(b, t=None):
        while len(data) % 4:
            data.append(0)
        views.append(dict(buffer=0, byteOffset=len(data), byteLength=len(b), **({"target": t} if t else {})))
        data.extend(b)
        return len(views) - 1

    def image(ti, alpha, color=False):
        k = (g["textures"][ti]["source"], alpha)
        if k in known:
            return known[k]
        im = Image.open(src.d / g["images"][k[0]]["uri"])
        im = im.convert("RGBA" if alpha else "RGB")
        z = min(px, im.size[0])
        im = im.resize((z, z), 1)
        if color and tint is not None:
            a = np.asarray(im).astype(float)
            a[..., :3] = np.clip(a[..., :3] * tint, 0, 255)
            im = Image.fromarray(a.astype(np.uint8))
        b = io.BytesIO()
        im.save(b, "PNG" if alpha else "JPEG", **({} if alpha else dict(quality=88)))
        images.append(dict(bufferView=view(b.getvalue()), mimeType="image/png" if alpha else "image/jpeg"))
        tex.append(dict(source=len(images) - 1))
        known[k] = len(tex) - 1
        return known[k]

    mats = []
    for m in g["materials"]:
        p = m["pbrMetallicRoughness"]
        leaf = m.get("alphaMode", "OPAQUE") != "OPAQUE"
        q = dict(metallicFactor=0.0, roughnessFactor=rough or p.get("roughnessFactor", 1.0))
        h = dict(name=m["name"], pbrMetallicRoughness=q, doubleSided=m.get("doubleSided", False))
        if "baseColorTexture" in p:
            q["baseColorTexture"] = dict(index=image(p["baseColorTexture"]["index"], leaf, True))
        if "metallicRoughnessTexture" in p and not rough:
            q["metallicRoughnessTexture"] = dict(index=image(p["metallicRoughnessTexture"]["index"], False))
        if "normalTexture" in m:
            h["normalTexture"] = dict(index=image(m["normalTexture"]["index"], False))
        if leaf:
            h.update(alphaMode="MASK", alphaCutoff=0.4)
        mats.append(h)
    meshes = []
    nodes = []
    total = 0
    for pn, parts in pieces:
        pr = []
        for mi, P, N, UV, I in parts:
            P, N, UV, I = pack(P, N, UV, I)
            N = unit(N)
            a = []
            total += len(I) // 3
            if not len(I):
                continue
            for v, t, k in ((P, "VEC3", 5126), (N, "VEC3", 5126), (UV, "VEC2", 5126), (I, "SCALAR", 5125)):
                v = v.astype(np.float32) if k == 5126 else v
                x = dict(
                    bufferView=view(v.tobytes(), 34963 if k == 5125 else 34962), componentType=k, count=len(v), type=t
                )
                if not a:
                    x.update(min=v.min(0).tolist(), max=v.max(0).tolist())
                acc.append(x)
                a.append(len(acc) - 1)
            pr.append(dict(attributes=dict(POSITION=a[0], NORMAL=a[1], TEXCOORD_0=a[2]), indices=a[3], material=mi))
        nodes.append(dict(name=pn, mesh=len(meshes)))
        meshes.append(dict(primitives=pr))
    while len(data) % 4:
        data.append(0)
    j = json.dumps(
        dict(
            asset=dict(version="2.0"),
            scene=0,
            scenes=[dict(nodes=list(range(len(nodes))))],
            nodes=nodes,
            meshes=meshes,
            materials=mats,
            accessors=acc,
            bufferViews=views,
            images=images,
            textures=tex,
            buffers=[dict(byteLength=len(data))],
        )
    ).encode()
    j += b" " * (-len(j) % 4)
    (OUT / f"{name}.glb").write_bytes(
        struct.pack("<4sII", b"glTF", 2, 28 + len(j) + len(data))
        + struct.pack("<I4s", len(j), b"JSON")
        + j
        + struct.pack("<I4s", len(data), b"BIN\0")
        + data
    )
    print(name, len(nodes), "pieces", total, "triangles", (OUT / f"{name}.glb").stat().st_size // 1000, "KB")


def centre(parts):
    P = np.concatenate([p[1] for p in parts])
    low = P[:, 1].min()
    b = P[P[:, 1] < low + 0.05 * np.ptp(P[:, 1])]
    o = np.array([b[:, 0].mean(), max(low, 0) if abs(low) < 0.5 else low, b[:, 2].mean()])
    return [(m, P - o, N, UV, I) for m, P, N, UV, I in parts]


TREES = {
    "jacaranda_tree": ("tree-canopy", 520000, 1.0, None),
    "island_tree_01": ("tree-round", 260000, 2.0, None),
    "island_tree_02": ("tree-young", 200000, 2.1, None),
    "tree_small_02": ("tree-slim", 300000, 1.7, None),
}


def tree(n):
    out, total, scale, tint = TREES[n]
    s = Src(n)
    rng = np.random.default_rng(1)
    parts = s.node(s.g["nodes"][0])
    r = []
    for m, P, N, UV, I in parts:
        mm = s.g["materials"][m]
        leaf = "leaves" in mm["name"]
        mm["alphaMode"] = "MASK" if leaf else "OPAQUE"
        P, N, UV, I = (
            thin(*simplify(P, N, UV, I, len(I) // 3 // 5, 0.02), int(total * 0.72), rng)
            if leaf
            else simplify(P, N, UV, I, int(total * (0.2 if "branch" in mm["name"] else 0.08)), 0.03)
        )
        print("  ", mm["name"], len(I) // 3)
        r.append((m, P * scale, N, UV, I))
    write(out, [(out, centre(r))], s, 2048, tint)


def shrubs():
    for n, out, sc, want, names in (
        ("shrub_02", "shrub-broad", 0.62, 7000, None),
        ("searsia_lucida", "shrub-tall", 0.8, 22000, None),
        ("wild_rooibos_bush", "shrub-fine", 1.9, 12000, None),
        ("flower_gazania", "flowers", 0.55, 3000, None),
        ("calathea_orbifolia_01", "leaves-striped", 1.0, 6000, None),
        ("fern_02", "fern", 1.0, 3000, None),
        ("periwinkle_plant", "periwinkle", 1.5, 4000, None),
        ("outdoor_table_chair_set_01", "table-set", 1.0, 9000, None),
        ("grass_medium_02", "grass", 1.0, 3000, None),
        ("shrub_sorrel_01", "sorrel", 1.3, 2000, None),
        ("pachira_aquatica_01", "pachira", 1.0, 30000, None),
        ("anthurium_botany_01", "anthurium", 1.0, 20000, None),
    ):
        s = Src(n)
        rng = np.random.default_rng(2)
        pieces = []
        if n == "pachira_aquatica_01":
            groups = None
        for nd in s.g["nodes"]:
            if "mesh" not in nd:
                continue
            r = []
            for m, P, N, UV, I in s.node(nd):
                mm = s.g["materials"][m]
                leaf = mm.get("alphaMode", "OPAQUE") != "OPAQUE" or "leaves" in mm["name"]
                P, N, UV, I = (
                    thin(P, N, UV, I, want, rng)
                    if leaf and len(I) // 3 > want
                    else (
                        (P, N, UV, I)
                        if leaf
                        else simplify(P, N, UV, I, want // 3 if n != "outdoor_table_chair_set_01" else 4000, 0.02)
                    )
                )
                r.append((m, P * sc, N, UV, I))
            pieces.append((nd["name"].replace("_LOD0", ""), centre(r)))
        write(out, pieces, s, 1024)


if __name__ == "__main__":
    for n in sys.argv[1:] or [*TREES, "shrubs"]:
        shrubs() if n == "shrubs" else tree(n)
