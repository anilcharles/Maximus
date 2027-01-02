"""A small kit to model buildings with numpy and write them as GLB files. y is up, in meters."""

import io, json, struct
from pathlib import Path
import numpy as np
from PIL import Image, ImageFilter
from fetch import C, OUT

UP = np.array([0.0, 1, 0])


def unit(v):
    return v / np.maximum(np.linalg.norm(v, axis=-1, keepdims=True), 1e-9)


# ------------------------------------------------ materials
def tex(name, size=1024, white=None, gray=0.0, tint=(1, 1, 1), contrast=1.0):
    def get(rough_scale=1.0):
        c = (
            np.asarray(Image.open(C / "surfaces" / f"{name}_color.jpg").convert("RGB").resize((size, size), 1)).astype(
                float
            )
            / 255
        )
        if gray:
            c = c * (1 - gray) + c.mean(2, keepdims=True) * gray
        m = c.mean((0, 1))
        if contrast != 1:
            c = m + (c - m) * contrast
        if white is not None:
            c = c * (white / m.mean())
        return np.clip(c * np.array(tint), 0, 1)

    return dict(name=name, size=size, get=get)


MAT = {
    # name: (color factor, roughness, metallic, texture, meters, emissive)
    "white": dict(c=(1, 1, 1), r=0.55, tex=tex("brushed_concrete", white=0.86, gray=0.8, contrast=0.35), m=3.0),
    "concrete": dict(c=(1, 1, 1), r=0.8, tex=tex("brushed_concrete", white=0.52, gray=0.5, contrast=0.8), m=3.0),
    "stone": dict(c=(1, 1, 1), r=0.6, tex=tex("granite_tile_03", 2048, white=0.60, gray=0.7, contrast=0.7), m=2.4),
    "pave": dict(c=(1, 1, 1), r=0.6, tex=tex("concrete_pavement", 2048, white=0.62, gray=0.45, contrast=1.0), m=3.2),
    "pave2": dict(c=(1, 1, 1), r=0.6, tex=tex("concrete_pavement_02", 2048, white=0.50, gray=0.6, contrast=1.0), m=3.0),
    "dark": dict(c=(1, 1, 1), r=0.5, tex=tex("granite_tile", 2048, white=0.20, gray=0.6), m=2.0),
    "asphalt": dict(c=(1, 1, 1), r=0.9, tex=tex("clean_asphalt", 1024, white=0.2, gray=0.6), m=4.0),
    "lawn": dict(
        c=(1, 1, 1), r=0.95, tex=tex("leafy_grass", 2048, white=0.25, tint=(0.72, 1.05, 0.5), contrast=0.8), m=2.5
    ),
    "soil": dict(c=(1, 1, 1), r=1.0, tex=tex("smooth_concrete_floor", 512, white=0.12), m=2.0),
    "wood": dict(
        c=(1, 1, 1),
        r=0.5,
        tex=tex("wood_floor_deck", 2048, white=0.40, gray=0.72, contrast=0.7, tint=(1.10, 0.97, 0.82)),
        m=1.6,
    ),
    "steel": dict(c=(0.62, 0.64, 0.66), r=0.28, k=1.0),
    "black": dict(c=(0.035, 0.037, 0.04), r=0.35, k=0.0),
    "grey": dict(c=(0.25, 0.26, 0.27), r=0.45, k=0.0),
    "paint": dict(c=(0.86, 0.87, 0.87), r=0.25, k=0.0),
    "accent": dict(c=(0.75, 0.16, 0.05), r=0.35, k=0.0),
    "glassA": dict(c=(0.20, 0.27, 0.31), r=0.03, k=1.0),
    "glassB": dict(c=(0.25, 0.33, 0.37), r=0.035, k=1.0),
    "glassC": dict(c=(0.15, 0.20, 0.235), r=0.025, k=1.0),
    "glassD": dict(c=(0.30, 0.36, 0.38), r=0.05, k=1.0),
    "glassdark": dict(c=(0.03, 0.035, 0.04), r=0.02, k=0.0),
    "water": dict(c=(0.012, 0.035, 0.04), r=0.02, k=0.0, waves=1, m=9.0),
    "fabric": dict(c=(0.55, 0.50, 0.43), r=0.9, k=0.0),
    "sofa": dict(c=(0.16, 0.2, 0.24), r=0.9, k=0.0),
    "wall": dict(c=(0.72, 0.70, 0.66), r=0.8, k=0.0),
    "warm": dict(c=(1.0, 0.72, 0.42), r=0.6, k=0.0, glow=5.0),
    "cool": dict(c=(0.75, 0.9, 1.0), r=0.6, k=0.0, glow=5.0),
    "room": dict(c=(1.0, 0.70, 0.42), r=0.25, k=0.0, glow=0.55),
    "CLEAR": dict(c=(0.8, 0.88, 0.88), r=0.03, k=0.0),
}


def jpg(a, q=88):
    b = io.BytesIO()
    Image.fromarray((np.clip(a, 0, 1) * 255).astype(np.uint8)).save(b, "JPEG", quality=q)
    return b.getvalue()


def waves(size=1024):
    rng = np.random.default_rng(2)
    x, y = np.meshgrid(np.arange(size) / size, np.arange(size) / size)
    h = 0
    for _ in range(90):
        k = rng.integers(-26, 27, 2)
        n = np.hypot(*k)
        if n < 3:
            continue
        h = h + np.sin(2 * np.pi * (k[0] * x + k[1] * y) + rng.uniform(0, 7)) * n**-1.5
    gx = np.roll(h, -1, 1) - np.roll(h, 1, 1)
    gy = np.roll(h, -1, 0) - np.roll(h, 1, 0)
    s = 1.15
    n = unit(np.stack([-gx * s, gy * s, np.full_like(h, 1.0)], -1))
    return n * 0.5 + 0.5


class Mesh:
    def __init__(s, name):
        s.name = name
        s.parts = {}
        s.spots = {}

    def spot(self, kind, p, **more):
        self.spots.setdefault(kind, []).append(dict(p=[round(float(v), 3) for v in p], **more))

    def add(s, mat, P, N, UV, I):
        d = s.parts.setdefault(mat, [[], [], [], [], 0])
        for l, v in zip(d, (P, N, UV, I + d[4])):
            l.append(v)
        d[4] += len(P)

    def quads(s, mat, P, flip=False, uv=None):
        """P: n x 4 x 3, counterclockwise seen from outside."""
        P = np.asarray(P, float).reshape(-1, 4, 3)
        if flip:
            P = P[:, ::-1]
        n = unit(np.cross(P[:, 2] - P[:, 0], P[:, 3] - P[:, 1]))
        N = np.repeat(n[:, None], 4, 1)
        UV = s.uv(mat, P, N) if uv is None else uv
        I = (np.arange(len(P))[:, None] * 4 + np.array([0, 1, 2, 0, 2, 3])).ravel()
        s.add(mat, P.reshape(-1, 3), N.reshape(-1, 3), UV.reshape(-1, 2), I)

    def uv(s, mat, P, N):
        t = np.cross(UP, N)
        flat = np.abs(N[..., 1:2]) > 0.7
        t = np.where(flat, np.array([1.0, 0, 0]), unit(t))
        u = (P * t).sum(-1)
        v = np.where(flat[..., 0], P[..., 2], -P[..., 1])
        return np.stack([u, v], -1) / MAT[mat].get("m", 2.0)

    def grid(s, mat, P, flip=False, smooth=True, close=False, uv=None):
        """P: m x n x 3 points of a surface. Normals face du x dv."""
        P = np.asarray(P, float)
        if not smooth:
            a, b, c, d = P[:-1, :-1], P[1:, :-1], P[1:, 1:], P[:-1, 1:]
            return s.quads(mat, np.stack([a, b, c, d], 2).reshape(-1, 4, 3), flip)
        du = np.gradient(P, axis=0)
        dv = np.gradient(P, axis=1)
        if close:
            dv[:, 0] = dv[:, -1] = P[:, 1] - P[:, -2]
        N = unit(np.cross(du, dv))
        m, n = P.shape[:2]
        i = np.arange(m * n).reshape(m, n)
        q = np.stack([i[:-1, :-1], i[1:, :-1], i[1:, 1:], i[:-1, :-1], i[1:, 1:], i[:-1, 1:]], -1).reshape(-1)
        if flip:
            N = -N
            q = q.reshape(-1, 3)[:, ::-1].ravel()
        UV = s.uv(mat, P, N) if uv is None else uv / MAT[mat].get("m", 2.0)
        s.add(mat, P.reshape(-1, 3), N.reshape(-1, 3), UV.reshape(-1, 2), q)

    def boxes(s, mat, c, size, yaw=0.0, axes=None, bevel=0.0):
        """c: middles, size: along right, up, back. axes: n x 3 x 3 rows, instead of a yaw in radians."""
        c = np.atleast_2d(np.asarray(c, float))
        h = np.broadcast_to(np.asarray(size, float) / 2, c.shape)
        if axes is None:
            y = np.broadcast_to(yaw, len(c))
            o = np.zeros(len(c))
            axes = np.stack(
                [
                    np.stack([np.cos(y), o, -np.sin(y)], -1),
                    np.broadcast_to(UP, c.shape),
                    np.stack([np.sin(y), o, np.cos(y)], -1),
                ],
                1,
            )
        F = [
            ((1, 1, 1), (1, -1, 1), (1, -1, -1), (1, 1, -1)),
            ((-1, 1, -1), (-1, -1, -1), (-1, -1, 1), (-1, 1, 1)),
            ((-1, 1, -1), (-1, 1, 1), (1, 1, 1), (1, 1, -1)),
            ((-1, -1, 1), (-1, -1, -1), (1, -1, -1), (1, -1, 1)),
            ((-1, 1, 1), (-1, -1, 1), (1, -1, 1), (1, 1, 1)),
            ((1, 1, -1), (1, -1, -1), (-1, -1, -1), (-1, 1, -1)),
        ]

        def put(K):
            s.quads(mat, c[:, None, None] + np.einsum("nfcj,njk->nfck", K, axes))

        F = np.array(F, float)
        if not bevel:
            return put(F[None] * h[:, None, None])
        b = np.minimum(bevel, h.min(1) * 0.49)[:, None, None, None]
        ax = np.abs(F).copy()
        face = np.zeros((6, 3))
        for i in range(6):
            face[i] = (F[i] == F[i][0]).all(0)
        put(F[None] * (h[:, None, None] - b * (1 - face[None, :, None])))
        E = []
        for i in range(3):
            j, k = (i + 1) % 3, (i + 2) % 3
            for a in (1, -1):
                for d in (1, -1):

                    def p(e, on_j):
                        v = [0.0, 0, 0]
                        w = [0.0, 0, 0]
                        v[i], v[j], v[k] = e, a, d
                        w[i] = 1
                        w[k if on_j else j] = 1
                        return v, w

                    q = [p(1, 1), p(-1, 1), p(-1, 0), p(1, 0)]
                    V = np.array([x[0] for x in q])
                    n = np.cross(V[1] * 1 - V[0], np.array([0, 0, 0]) + (-V[0]))  # unused
                    A = np.array([x[0] for x in q], float) - 0.3 * np.array([x[1] for x in q]) * np.array(
                        [x[0] for x in q]
                    )
                    nn = np.cross(A[2] - A[0], A[3] - A[1])
                    out = np.zeros(3)
                    out[j], out[k] = a, d
                    E.append(q if nn @ out > 0 else q[::-1])
        V = np.array([[x[0] for x in q] for q in E], float)
        W = np.array([[x[1] for x in q] for q in E], float)
        put(V[None] * (h[:, None, None] - b * W[None]))

    def loft(s, mat, loops, flip=False, smooth=True, caps=(0, 0)):
        """loops: m x n x 3, each closed. Going up with loops that run counterclockwise from above faces out."""
        L = np.asarray(loops, float)
        L2 = np.concatenate([L, L[:, :1]], 1)
        if smooth:
            s.grid(mat, L2, not flip, close=True)
        else:
            s.grid(mat, L2, not flip, smooth=False)
        if caps[0]:
            s.fan(caps[0] if isinstance(caps[0], str) else mat, L[0], not flip)
        if caps[1]:
            s.fan(caps[1] if isinstance(caps[1], str) else mat, L[-1], flip)

    def fan(s, mat, loop, flip=False):
        loop = np.asarray(loop, float)
        m = loop.mean(0)
        n = len(loop)
        a, b = loop, np.roll(loop, -1, 0)
        P = np.stack([np.broadcast_to(m, a.shape), a, b, (b + m) / 2], 1)
        s.quads(mat, P, flip)

    def tube(s, mat, path, r, sides=8, closed=False, squash=None):
        p = np.asarray(path, float)
        t = unit(np.gradient(p, axis=0))
        side = np.cross(t, UP)
        bad = np.linalg.norm(side, axis=1) < 0.05
        side[bad] = [1, 0, 0]
        side = unit(side)
        up = np.cross(side, t)
        a = np.linspace(0, 2 * np.pi, sides + 1)
        r = np.broadcast_to(r, len(p))[:, None, None]
        ring = np.cos(a)[None, :, None] * side[:, None] * (squash or 1) + np.sin(a)[None, :, None] * up[:, None]
        s.grid(mat, p[:, None] + ring * r, close=True)

    def sweep(s, mat, path, profile, ups=None, smooth=False, caps=True):
        """profile: k x 2 (side, up), closed. side is to the right of the way."""
        p = np.asarray(path, float)
        t = unit(np.gradient(p, axis=0))
        u = np.broadcast_to(UP, p.shape) if ups is None else ups
        side = unit(np.cross(t, u))
        up = np.cross(side, t)
        q = np.asarray(profile, float)
        L = p[:, None] + q[None, :, :1] * side[:, None] + q[None, :, 1:] * up[:, None]
        area = (q[:, 0] * np.roll(q[:, 1], -1) - np.roll(q[:, 0], -1) * q[:, 1]).sum()
        s.grid(mat, np.concatenate([L, L[:, :1]], 1), flip=area < 0, smooth=smooth, close=True)
        if caps:
            s.fan(mat, L[0], area > 0)
            s.fan(mat, L[-1], area < 0)

    def count(s):
        return sum(len(i) for p in s.parts.values() for i in p[3]) // 3

    def save(s, name=None):
        """Each group is a piece: what is solid, and the clear glass, which gets a material of Maximus."""
        name = name or s.name
        data = bytearray()
        views = []
        acc = []
        mats = []
        images = []
        textures = []

        def view(b, target=None):
            while len(data) % 4:
                data.append(0)
            views.append(
                dict(buffer=0, byteOffset=len(data), byteLength=len(b), **({"target": target} if target else {}))
            )
            data.extend(b)
            return len(views) - 1

        def image(b):
            images.append(dict(bufferView=view(b), mimeType="image/jpeg"))
            textures.append(dict(source=len(images) - 1, sampler=0))
            return len(textures) - 1

        prims = {}
        for mat, d in s.parts.items():
            P, N, UV, I = (np.concatenate(x) for x in d[:4])
            I = I.astype(np.uint32)
            tri = P[I.reshape(-1, 3)]
            ok = np.linalg.norm(np.cross(tri[:, 1] - tri[:, 0], tri[:, 2] - tri[:, 0]), axis=1) > 1e-8
            I = I.reshape(-1, 3)[ok].ravel()
            a = []
            for v, t, k in ((P, "VEC3", 5126), (N, "VEC3", 5126), (UV, "VEC2", 5126), (I, "SCALAR", 5125)):
                v = v.astype(np.float32) if k == 5126 else v
                x = dict(
                    bufferView=view(v.tobytes(), 34963 if k == 5125 else 34962), componentType=k, count=len(v), type=t
                )
                if v is not I and t == "VEC3" and not a:
                    x.update(min=P.astype(np.float32).min(0).tolist(), max=P.astype(np.float32).max(0).tolist())
                acc.append(x)
                a.append(len(acc) - 1)
            m = MAT[mat]
            pbr = dict(baseColorFactor=[*m["c"], 1], metallicFactor=m.get("k", 0.0), roughnessFactor=m["r"])
            g = dict(name=mat, pbrMetallicRoughness=pbr)
            if "tex" in m:
                t = m["tex"]
                z = t["size"]
                pbr["baseColorTexture"] = dict(index=image(jpg(t["get"]())))
                g["normalTexture"] = dict(
                    index=image(
                        jpg(
                            np.asarray(
                                Image.open(C / "surfaces" / f"{t['name']}_normal.jpg").convert("RGB").resize((z, z), 1)
                            )
                            / 255.0,
                            92,
                        )
                    )
                )
                r = (
                    np.asarray(
                        Image.open(C / "surfaces" / f"{t['name']}_roughness.jpg")
                        .convert("L")
                        .resize((z // 2, z // 2), 1)
                    )
                    / 255.0
                )
                r = np.clip(r * m["r"] / r.mean(), 0.05, 1)
                o = np.zeros((*r.shape, 3))
                o[..., 0] = 1
                o[..., 1] = r
                pbr["metallicRoughnessTexture"] = dict(index=image(jpg(o)))
                pbr["roughnessFactor"] = 1.0
            if m.get("waves"):
                g["normalTexture"] = dict(index=image(jpg(waves(), 95)))
            if m.get("glow"):
                g["emissiveFactor"] = list(m["c"])
                g["extensions"] = dict(KHR_materials_emissive_strength=dict(emissiveStrength=m["glow"]))
            mats.append(g)
            prims.setdefault("glass" if mat == "CLEAR" else "solid", []).append(
                dict(attributes=dict(POSITION=a[0], NORMAL=a[1], TEXCOORD_0=a[2]), indices=a[3], material=len(mats) - 1)
            )
        names = [k for k in ("solid", "glass") if k in prims]
        g = dict(
            asset=dict(version="2.0", generator="Maximus city kit"),
            scene=0,
            scenes=[dict(nodes=list(range(len(names))))],
            nodes=[dict(name=f"{name} {k}" if k == "glass" else name, mesh=i) for i, k in enumerate(names)],
            meshes=[dict(primitives=prims[k]) for k in names],
            materials=mats,
            accessors=acc,
            bufferViews=views,
            buffers=[dict(byteLength=len(data))],
            extensionsUsed=["KHR_materials_emissive_strength"],
        )
        if images:
            g.update(images=images, textures=textures, samplers=[dict(wrapS=10497, wrapT=10497)])
        while len(data) % 4:
            data.append(0)
        g["buffers"][0]["byteLength"] = len(data)
        j = json.dumps(g).encode()
        j += b" " * (-len(j) % 4)
        OUT.mkdir(exist_ok=True)
        f = OUT / f"{name}.glb"
        f.write_bytes(
            struct.pack("<4sII", b"glTF", 2, 28 + len(j) + len(data))
            + struct.pack("<I4s", len(j), b"JSON")
            + j
            + struct.pack("<I4s", len(data), b"BIN\0")
            + data
        )
        (OUT / f"{name}.spots.json").write_text(json.dumps(s.spots))
        print(
            name, s.count(), "triangles", f.stat().st_size // 1000, "KB", names, {k: len(v) for k, v in s.spots.items()}
        )
