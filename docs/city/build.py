import sys
import numpy as np
from kit import *

T = 2 * np.pi


def loop3(xz, y):
    return np.stack([xz[:, 0], np.broadcast_to(y, len(xz)).astype(float), xz[:, 1]], -1)


def outward(xz):
    """Loops run so that the outside is at the right hand... checked with the middle."""
    t = np.roll(xz, -1, 0) - np.roll(xz, 1, 0)
    n = unit(np.stack([t[:, 1], -t[:, 0]], -1))
    return n if ((xz - xz.mean(0)) * n).sum() > 0 else -n


def ang(n):
    return -np.arange(n) / n * T  # with y up and z towards us this is counterclockwise from above


def polar(a, r):
    return np.stack([np.cos(a) * r, np.sin(a) * r], -1)


def superellipse(a, rx, rz, p):
    c, s = np.cos(a), np.sin(a)
    k = (np.abs(c) ** p + np.abs(s) ** p) ** (-1 / p)
    return np.stack([c * k * rx, s * k * rz], -1)


def turn(xz, w):
    c, s = np.cos(w), np.sin(w)
    return np.stack([xz[:, 0] * c + xz[:, 1] * s, -xz[:, 0] * s + xz[:, 1] * c], -1)


def nose(m, mat, xz, y, thick, under=None, top=None):
    """A floor slab with a rounded edge."""
    n = outward(xz)
    k = np.linspace(-np.pi / 2, np.pi / 2, 7)
    r = thick / 2
    m.loft(
        mat, [loop3(xz + n * (np.cos(a) - 1) * r, y - r + np.sin(a) * r) for a in k], caps=(under or mat, top or mat)
    )


def panes(m, a, b, y0, y1, mats, rng, tilt=0.004, gap=0.0, p=None):
    """A pane between each two points, each turned a tiny bit like real ones."""
    n = len(a)
    P = np.stack([loop3(a, y1), loop3(a, y0), loop3(b, y0), loop3(b, y1)], 1)
    out = unit(np.cross(P[:, 2] - P[:, 0], P[:, 3] - P[:, 1]))
    P = P + rng.normal(0, tilt, (n, 4, 1)) * out[:, None]
    if gap:
        mid = P.mean(1, keepdims=True)
        P = P + (mid - P) * gap
    pick = rng.choice(len(mats), n, p=p)
    for i, mat in enumerate(mats):
        if (pick == i).any():
            m.quads(mat, P[pick == i])


def uprights(m, mat, xz, y0, y1, wide, deep, out=0.0):
    n = outward(xz)
    c = xz + n * out
    yaw = np.arctan2(n[:, 0], n[:, 1])
    m.boxes(mat, np.stack([c[:, 0], np.full(len(c), (y0 + y1) / 2), c[:, 1]], -1), [wide, y1 - y0, deep], yaw)


G = (["glassA", "glassB", "glassC", "glassD", "room"], [0.36, 0.25, 0.24, 0.10, 0.05])


def garden_tower():
    m = Mesh("garden-tower")
    rng = np.random.default_rng(1)
    H = 3.9
    F = 40
    a = ang(144)

    def core(f):
        t = f / F
        s = 1 - 0.16 * t - 0.10 * (f > 13) - 0.12 * (f > 26)
        return turn(superellipse(a, 17.5 * s, 15.5 * s, 4.5), np.radians(3.1 * f))

    for f in range(F + 1):
        y = f * H + 5 * (f > 0)
        hi = H if f else H + 5
        w = core(min(f, F - 1))
        n = outward(w)
        swell = 2.1 + 1.7 * np.sin(2 * a + f * 0.42) + 0.8 * np.sin(3 * a - f * 0.27)
        big = 3.5 if f in (14, 27) else 0
        deep = np.maximum(swell, 0.55) + big
        if f:
            nose(m, "white", w + n * deep[:, None], y, 0.55)
        if f == F:
            break
        panes(m, w, np.roll(w, -1, 0), y, y + hi - 0.55, G[0], rng, p=G[1])
        uprights(m, "black", w[::2], y, y + hi - 0.5, 0.07, 0.16, 0.05)
        m.loft(
            "black",
            [
                loop3(w + n * 0.04, y + 1.0),
                loop3(w + n * 0.08, y + 1.0),
                loop3(w + n * 0.08, y + 1.07),
                loop3(w + n * 0.04, y + 1.07),
            ],
            smooth=False,
        )
        if not f:
            continue
        rim = w + n * (deep - 0.18)[:, None]
        wide = deep > 1.5
        for g0 in np.flatnonzero(wide & np.roll(wide, -1)):
            g1 = (g0 + 1) % 144
            p = np.array([loop3(rim[g0 : g0 + 1], y + 1.08)[0], loop3(rim[g1 : g1 + 1], y + 1.08)[0]])
            m.tube("steel", p, 0.03, 5)
        uprights(m, "steel", rim[wide][::2], y, y + 1.08, 0.03, 0.03)
        q = np.stack(
            [
                loop3(rim, y + 1.02),
                loop3(rim, y + 0.06),
                np.roll(loop3(rim, y + 0.06), -1, 0),
                np.roll(loop3(rim, y + 1.02), -1, 0),
            ],
            1,
        )[wide & np.roll(wide, -1)]
        m.quads("CLEAR", q)
        # Beds for plants on the widest parts.
        bed = deep > 2.35
        inner = w + n * (deep - 1.25)[:, None]
        outer = w + n * (deep - 0.34)[:, None]
        ok = np.flatnonzero(bed & np.roll(bed, -1))
        nx = (ok + 1) % 144
        for lo, hi2, mat in ((0, 0.5, "white"),):
            A, B, C_, D = inner[ok], outer[ok], outer[nx], inner[nx]
            m.quads(
                "soil",
                np.stack([loop3(D, y + 0.46), loop3(A, y + 0.46), loop3(B, y + 0.46), loop3(C_, y + 0.46)], 1),
                flip=False,
            )
            m.quads(mat, np.stack([loop3(D, y + 0.52), loop3(D, y), loop3(A, y), loop3(A, y + 0.52)], 1))
            m.quads(mat, np.stack([loop3(B, y + 0.52), loop3(B, y), loop3(C_, y), loop3(C_, y + 0.52)], 1))
        for i in ok[::3]:
            c = (inner[i] + outer[i]) / 2
            m.spot(
                "tree" if big and i % 2 == 0 else "shrub",
                [c[0], y + 0.45, c[1]],
                r=float(rng.uniform(0, 360)),
                s=float(rng.uniform(0.75, 1.25)),
            )
    for i in range(0, 144, 9):
        pass
    m.loft("white", [loop3(core(F) * 0.55, F * H + 5), loop3(core(F) * 0.5, F * H + 13)], caps=(0, 1))
    for i in range(28):
        p = polar(rng.uniform(0, T), rng.uniform(10, 13.0))
        m.spot("tree" if i % 2 else "shrub", [p[0], F * H + 5, p[1]], r=float(rng.uniform(0, 360)), s=1.0)
    return m


def fin_tower():
    m = Mesh("fin-tower")
    rng = np.random.default_rng(2)
    H = 4.2
    top = 236.0
    N = 112
    a = ang(N)

    def at(y):
        t = y / top
        s = 0.84 + 0.30 * np.sin(np.pi * (t * 0.82 + 0.12)) - 0.16 * t**3
        return turn(superellipse(a, 23 * s, 15.5 * s, 2.3), np.radians(22 * t))

    crown = top - 26 * (0.5 - 0.5 * np.cos(a - 0.6))
    F = int(top / H)
    for f in range(F):
        y = f * H
        w, w2 = at(y), at(y + H)
        tall = crown > y + H * 0.5
        if not tall.any():
            break
        i = np.flatnonzero(tall & np.roll(tall, -1))
        j = (i + 1) % N
        y1 = y + H - 0.9
        pick = rng.choice(5, len(i), p=[0.38, 0.26, 0.24, 0.09, 0.03])
        v = at(y1)
        P = np.stack([loop3(v[i], y1), loop3(w[i], y), loop3(w[j], y), loop3(v[j], y1)], 1)
        o = unit(np.cross(P[:, 2] - P[:, 0], P[:, 3] - P[:, 1]))
        P += rng.normal(0, 0.005, (len(i), 4, 1)) * o[:, None]
        for k in range(5):
            if (pick == k).any():
                m.quads(G[0][k], P[pick == k])
        m.quads("grey", np.stack([loop3(w2[i], y + H), loop3(v[i], y1), loop3(v[j], y1), loop3(w2[j], y + H)], 1))
        n = outward(v)
        r = v + n * 0.28
        n2 = outward(w2)
        r2 = w2 + n2 * 0.28
        m.quads(
            "paint",
            np.stack(
                [
                    loop3(r2[i], y + H - 0.05),
                    loop3(r[i], y1 + 0.55),
                    loop3(r[j], y1 + 0.55),
                    loop3(r2[j], y + H - 0.05),
                ],
                1,
            ),
        )
        m.quads(
            "paint",
            np.stack(
                [
                    loop3(v[i], y + H - 0.05),
                    loop3(r2[i], y + H - 0.05),
                    loop3(r2[j], y + H - 0.05),
                    loop3(v[j], y + H - 0.05),
                ],
                1,
            ),
        )
        m.quads(
            "paint",
            np.stack(
                [loop3(r[i], y1 + 0.55), loop3(v[i], y1 + 0.55), loop3(v[j], y1 + 0.55), loop3(r[j], y1 + 0.55)], 1
            ),
        )
    for i in range(N):
        ys = np.linspace(0, crown[i] + 4, 58)
        w = np.array([at(y)[i] for y in ys])
        n = np.array([outward(at(y))[i] for y in ys])
        d = 0.55 + 1.15 * (0.5 + 0.5 * np.sin(3 * a[i] + ys * 0.055)) * np.clip(ys / 12, 0.15, 1)
        s = np.stack([-n[:, 1], n[:, 0]], -1) * 0.09
        L = [w - n * 0.15 - s, w + n * d[:, None] - s, w + n * d[:, None] + s, w - n * 0.15 + s]
        m.grid(
            "white", np.stack([np.stack([l[:, 0], ys, l[:, 1]], -1) for l in L + L[:1]], 1), smooth=False, flip=False
        )
    L = at(top - 30) * 0.93
    m.loft("grey", [loop3(L, top - 34), loop3(L, top - 27)], caps=(0, 1))
    return m


def diagrid_tower():
    m = Mesh("diagrid-tower")
    rng = np.random.default_rng(3)
    H = 4.0
    F = 48
    K = 15
    N = K * 8
    a = ang(N)

    def R(y):
        t = y / (F * H)
        return 15.5 + 8.5 * (2 * (t - 0.55)) ** 2 * (t < 0.55) + 5 * (2 * (t - 0.55)) ** 2 * (t >= 0.55)

    def at(y, more=0.0):
        return polar(a, (R(y) + more) * (1 + 0.07 * np.cos(3 * a + y * 0.006)))

    for f in range(F):
        y = f * H
        w, w2 = at(y), at(y + H)
        i = np.arange(N)
        j = (i + 1) % N
        y1 = y + H - 0.7
        v = at(y1)
        pick = rng.choice(5, N, p=[0.36, 0.28, 0.22, 0.10, 0.04])
        P = np.stack([loop3(v[i], y1), loop3(w[i], y), loop3(w[j], y), loop3(v[j], y1)], 1)
        o = unit(np.cross(P[:, 2] - P[:, 0], P[:, 3] - P[:, 1]))
        P += rng.normal(0, 0.006, (N, 4, 1)) * o[:, None]
        for k in range(5):
            m.quads(G[0][k], P[pick == k])
        m.quads("black", np.stack([loop3(w2, y + H), loop3(v, y1), loop3(v[j], y1), loop3(w2[j], y + H)], 1))
        uprights(m, "black", w, y, y1, 0.06, 0.14, 0.04)
    ys = np.linspace(0, F * H + 6, (F + 2) * 2 + 1)
    for k in range(K):
        for d in (1, -1):
            th = -(k / K * T) - d * ys / (8 * H) * T / K * 2
            r = (np.array([R(min(y, F * H)) for y in ys]) + 0.55) * (1 + 0.07 * np.cos(3 * th + ys * 0.006))
            m.tube("white", np.stack([np.cos(th) * r, ys, np.sin(th) * r], -1), 0.42, 10)
    for f in range(0, F + 1, 4):
        w = at(f * H, 0.5)
        L = loop3(w, f * H + 0.01)
        m.tube("white", np.concatenate([L, L[:1]]), 0.22, 8)
    w = at(F * H)
    nose(m, "white", w, F * H + 0.3, 0.5, top="pave")
    for i in range(26):
        p = polar(rng.uniform(0, T), rng.uniform(5, 14.0))
        m.spot("tree" if i % 2 else "shrub", [p[0], F * H + 0.3, p[1]], r=float(rng.uniform(0, 360)), s=1.1)
    return m


def twin_towers():
    m = Mesh("twin-towers")
    rng = np.random.default_rng(4)
    H = 4.0
    for side, F in ((-1, 50), (1, 42)):
        N = 120
        a = ang(N)

        def at(y):
            w = superellipse(a, 10.5, 21, 5.0)
            w[:, 0] += side * (24 + 5 * np.cos(y / 200 * np.pi * 1.2))
            return w

        cut = lambda w, y: w
        for f in range(F):
            y = f * H
            w = at(y)
            j = (np.arange(N) + 1) % N
            slope = F * H - 18 * (0.5 - 0.5 * np.sin((w[:, 1]) / 21 * 1.4))
            ok = slope > y + H
            if not ok.any():
                continue
            n = outward(w)
            i = np.flatnonzero(ok & ok[j])
            P = np.stack([loop3(w, y + H - 0.5), loop3(w, y), loop3(w[j], y), loop3(w[j], y + H - 0.5)], 1)[i]
            pick = rng.choice(5, len(i), p=[0.36, 0.28, 0.22, 0.11, 0.03])
            o = unit(np.cross(P[:, 2] - P[:, 0], P[:, 3] - P[:, 1]))
            P += rng.normal(0, 0.005, (len(i), 4, 1)) * o[:, None]
            for k in range(5):
                if (pick == k).any():
                    m.quads(G[0][k], P[pick == k])
            # Deep white ledges that grow towards the ends.
            deep = 0.5 + 1.1 * np.abs(w[:, 1] / 21) ** 2
            e = w + n * deep[:, None]
            for lo, hi in ((y + H - 0.55, y + H - 0.1),):
                q = lambda A, B, ya, yb: m.quads(
                    "white", np.stack([loop3(A, yb), loop3(B, ya), loop3(B[j], ya), loop3(A[j], yb)], 1)[i]
                )
                q(e, e, lo, hi)
                q(w, e, hi, hi)
                q(e, w, lo, lo)
            uprights(m, "black", w[i[::2]], y, y + H - 0.5, 0.06, 0.12, 0.04)
        top = F * H
        w = at(top)
        m.loft(
            "white",
            [
                loop3(w * [1, 1], top - 22),
                np.stack([w[:, 0], top - 18 * (0.5 - 0.5 * np.sin(w[:, 1] / 21 * 1.4)) - 0.1, w[:, 1]], -1),
            ],
            caps=(0, "lawn"),
        )
    for y0 in (96.0, 132.0):
        t = np.linspace(-1, 1, 41)
        x = t * 19
        A = np.linspace(0, T, 25)
        L = []
        for k in range(len(t)):
            L.append(
                np.stack(
                    [
                        np.full(25, x[k]),
                        y0 + 4.2 + np.sin(A) * (4.2 + 1.2 * t[k] ** 2) - 3 * (1 - t[k] ** 2) * -1,
                        np.cos(A) * (5 + 2 * t[k] ** 2),
                    ],
                    -1,
                )
            )
        L = np.array(L)
        rngp = rng.choice(4, (40, 24))
        Q = np.stack([L[:-1, :-1], L[:-1, 1:], L[1:, 1:], L[1:, :-1]], 2)
        for k in range(4):
            m.quads(G[0][k], Q[rngp == k], flip=False)
        for k in range(0, 41, 4):
            m.tube("white", L[k] * 1.0 + unit(L[k] - L[k].mean(0)) * 0.12, 0.2, 6)
        for c in range(0, 24, 6):
            m.tube("white", L[:, c] + unit(L[:, c] - L.mean(1)) * 0.12, 0.2, 6)
    return m


def slab_tower(name, seed, rx, rz, F, p, style):
    """What stands further away: simpler, still with every floor and window."""
    m = Mesh(name)
    rng = np.random.default_rng(seed)
    H = 4.0
    N = 96
    a = ang(N)
    for f in range(F):
        y = f * H
        s = 1 - 0.0 * f
        t = f / F
        if style == 0:
            w = turn(
                superellipse(
                    a, rx * (1 - 0.25 * (t > 0.55) - 0.2 * (t > 0.8)), rz * (1 - 0.18 * (t > 0.55) - 0.2 * (t > 0.8)), p
                ),
                0,
            )
        elif style == 1:
            w = turn(superellipse(a, rx * (1 - 0.35 * t**2), rz * (1 - 0.35 * t**2), p), np.radians(45 * t))
        else:
            w = superellipse(a, rx, rz * (1 - 0.5 * t), p) + [0, rz * 0.5 * t]
        j = (np.arange(N) + 1) % N
        n = outward(w)
        P = np.stack([loop3(w, y + H - 0.9), loop3(w, y), loop3(w[j], y), loop3(w[j], y + H - 0.9)], 1)
        pick = rng.choice(5, N, p=[0.34, 0.28, 0.22, 0.12, 0.04])
        o = unit(np.cross(P[:, 2] - P[:, 0], P[:, 3] - P[:, 1]))
        P += rng.normal(0, 0.007, (N, 4, 1)) * o[:, None]
        for k in range(5):
            if (pick == k).any():
                m.quads(G[0][k], P[pick == k])
        e = w + n * (0.35 if style != 2 else 0.9)
        m.loft(
            "white" if style != 1 else "paint",
            [loop3(w, y + H - 0.9), loop3(e, y + H - 0.9), loop3(e, y + H), loop3(w, y + H)],
            smooth=False,
        )
        if style == 0:
            uprights(m, "paint", w[::3], y, y + H, 0.25, 0.7, 0.2)
        if style == 2:
            uprights(m, "black", w[::2], y, y + H - 0.9, 0.07, 0.15)
    m.fan("concrete", loop3(w, F * H - 0.02), False)
    m.boxes("grey", [[0, F * H + 2, rz * 0.5 if style == 2 else 0]], [rx * 0.7, 4, rz * 0.4])
    return m


def along(p, n):
    """Points at even steps along a path, with the direction to its right."""
    p = np.asarray(p, float)
    k = np.linspace(0, 1, len(p))
    q = np.linspace(0, 1, 2000)
    from numpy.polynomial import polynomial as P_

    c = [np.polyfit(k, p[:, i], min(len(p) - 1, 5)) for i in range(p.shape[1])]
    f = np.stack([np.polyval(x, q) for x in c], -1)
    s = np.r_[0, np.cumsum(np.linalg.norm(np.diff(f, axis=0), axis=1))]
    u = np.linspace(0, s[-1], n)
    r = np.stack([np.interp(u, s, f[:, i]) for i in range(p.shape[1])], -1)
    t = unit(np.gradient(r, axis=0))
    return r, np.stack([-t[:, 1], t[:, 0]], -1), s[-1]


def terraces():
    """A long curved house with deep wavy balconies. Its front faces +x; it runs along -z from 0 to -132."""
    m = Mesh("terraces")
    rng = np.random.default_rng(5)
    F = 9
    H = 3.9
    G0 = 6.0
    n = 221
    z = np.linspace(0, -132, n)
    s = -z
    front = lambda f: 7 * np.sin(s / 132 * np.pi) - f * 0.55 - 3.0 * (f > 5)
    Z = lambda x, y: np.stack([np.broadcast_to(x, n), np.broadcast_to(y, n), z], -1).astype(float)
    back = np.full(n, -21.0)
    for f in range(F + 1):
        y = 0 if f == 0 else G0 + (f - 1) * H
        hi = G0 if f == 0 else H
        g = front(f)
        if f:
            e = g + 2.3 + 1.3 * np.sin(s * 0.095 + f * 0.9) + 0.7 * np.sin(s * 0.21 - f * 1.7)
            k = np.linspace(-np.pi / 2, np.pi / 2, 7)
            e0 = e
            r = 0.26
            m.grid("white", np.array([Z(e + (np.cos(a) - 1) * r, y - r + np.sin(a) * r) for a in k]), flip=True)
            m.grid("wood", np.array([Z(back, y - 2 * r), Z(e - r, y - 2 * r)]), flip=True, smooth=False)
            m.grid("pave" if f < F else "lawn", np.array([Z(back, y), Z(e - r, y)]), smooth=False)
            for q, zz in ((0, 0), (n - 1, -132)):
                m.quads(
                    "white", [[[-21, y, zz], [-21, y - 2 * r, zz], [e[q], y - 2 * r, zz], [e[q], y, zz]]], flip=q > 0
                )
            # railing
            rl = e - 0.2
            if f <= F:
                m.tube("steel", Z(rl, y + 1.1), 0.03, 6)
                m.boxes("steel", Z(rl, y + 0.55)[::5], [0.035, 1.1, 0.035])
                A, B = Z(rl, y + 1.04), Z(rl, y + 0.05)
                m.quads("CLEAR", np.stack([A[:-1], B[:-1], B[1:], A[1:]], 1))
            # beds
            d = e - g
            ok = (d > 2.5) if f < F else np.full(n, True)
            i = np.flatnonzero(ok[:-1] & ok[1:])
            a_, b_ = Z(e - 0.35, 0), Z(e - 1.3, 0)
            if f < F:
                lift = lambda q, h: q + [0, y + h, 0]
                m.quads(
                    "soil",
                    np.stack([lift(b_[i], 0.46), lift(a_[i], 0.46), lift(a_[i + 1], 0.46), lift(b_[i + 1], 0.46)], 1),
                )
                m.quads(
                    "white", np.stack([lift(a_[i], 0.52), lift(a_[i], 0), lift(a_[i + 1], 0), lift(a_[i + 1], 0.52)], 1)
                )
                m.quads(
                    "white", np.stack([lift(b_[i + 1], 0.52), lift(b_[i + 1], 0), lift(b_[i], 0), lift(b_[i], 0.52)], 1)
                )
                for q in i[::3]:
                    m.spot(
                        "shrub",
                        [e[q] - 0.82, y + 0.45, z[q]],
                        r=float(rng.uniform(0, 360)),
                        s=float(rng.uniform(0.7, 1.2)),
                    )
            else:
                for q in range(6, n - 4, 7):
                    m.spot(
                        "tree",
                        [e[q] - rng.uniform(3, 15), y, z[q]],
                        r=float(rng.uniform(0, 360)),
                        s=float(rng.uniform(0.8, 1.2)),
                    )
                    m.spot("shrub", [e[q] - rng.uniform(1, 3), y, z[q]], r=float(rng.uniform(0, 360)), s=1.2)
        if f == F:
            break
        # glass front with rooms behind it
        y1 = y + hi - 0.52
        g3 = Z(g, 0)
        step = 4 if f else 5
        c = g3[::step]
        A, B = c + [0, y1, 0], c + [0, y, 0]
        m.quads("CLEAR", np.stack([A[:-1], B[:-1], B[1:], A[1:]], 1))
        m.boxes("black", c + [0, (y + y1) / 2, 0], [0.16, y1 - y, 0.07])
        for h in ((y + 0.06), (y1 - 0.06)) + ((y + 3.1,) if f == 0 else ()):
            m.sweep("black", c + [0, h, 0], [(-0.08, -0.06), (0.08, -0.06), (0.08, 0.06), (-0.08, 0.06)])
        room = 3 if f else 4
        walls = c[::room]
        dx = g[::step][::room]
        m.boxes(
            "wall",
            walls * [0, 0, 1] + np.stack([dx - 3.7, np.full(len(dx), (y + y1) / 2), np.zeros(len(dx))], -1),
            [7.0, y1 - y, 0.18],
        )
        bw = g - 7.0
        m.grid("wall", np.array([Z(bw, y), Z(bw, y1)]), smooth=False, flip=False)
        for k in range(len(walls) - 1):
            zc = (walls[k, 2] + walls[k + 1, 2]) / 2
            x = (dx[k] + dx[k + 1]) / 2
            w = abs(walls[k, 2] - walls[k + 1, 2])
            kind = rng.integers(0, 5)
            lit = rng.random() < (0.45 if f else 0.9)
            if lit:
                m.boxes("warm", [[x - 3.4, y1 - 0.03, zc]], [0.12, 0.05, w * 0.7])
                m.spot("lamp", [x - 3.0, y1 - 0.5, zc], f=int(f))
            if f == 0:
                m.boxes("wood", [[x - 3.2, 0.5, zc]], [0.9, 1.0, w * 0.55], bevel=0.02)
                m.boxes("wood", [[x - 6.6, 1.5, zc]], [0.5, 3.0, w * 0.8])
                m.boxes("warm", [[x - 6.3, 2.2, zc]], [0.03, 0.05, w * 0.75])
            elif kind < 2:
                m.boxes(
                    "sofa" if kind else "fabric",
                    [[x - 2.6, y + 0.25, zc], [x - 3.0, y + 0.55, zc]],
                    [[0.95, 0.4, 2.3], [0.25, 0.7, 2.3]],
                    bevel=0.08,
                )
                m.boxes("wood", [[x - 1.5, y + 0.35, zc]], [0.6, 0.06, 1.1], bevel=0.01)
            elif kind == 2:
                m.boxes("wood", [[x - 2.6, y + 0.74, zc]], [0.95, 0.05, 2.2], bevel=0.01)
                m.boxes("black", [[x - 2.6, y + 0.36, zc - 0.9], [x - 2.6, y + 0.36, zc + 0.9]], [0.6, 0.72, 0.06])
                m.boxes(
                    "fabric",
                    [[x - 2.6 + q, y + 0.5, zc + r_] for q in (-0.75, 0.75) for r_ in (-0.6, 0.1, 0.8)],
                    [0.45, 0.9, 0.45],
                    bevel=0.08,
                )
            elif kind == 3:
                m.boxes("wood", [[x - 6.7, y + 1.1, zc]], [0.4, 2.2, w * 0.7], bevel=0.01)
            if f and rng.random() < 0.35:
                cw = rng.uniform(0.5, 1.2)
                zs = np.linspace(-cw, cw, 40)
                off = 0.05 * np.sin(np.arange(40) * 1.6)
                cc = np.stack([np.full(40, x - 0.35) + off, np.zeros(40), zc + w * 0.5 - cw - 0.2 + zs * 1], -1)
                m.grid("fabric", np.array([cc + [0, y + 0.03, 0], cc + [0, y1 - 0.03, 0]]), flip=True)
                m.grid("fabric", np.array([cc + [-0.01, y + 0.03, 0], cc + [-0.01, y1 - 0.03, 0]]))
    # columns in front of the shops, and the closed back and ends
    k = np.arange(8, n - 4, 12)
    m.loft
    for q in k:
        c = np.array([front(1)[q] + 1.9, 0, z[q]])
        A = ang(20)
        L = [
            np.stack([c[0] + np.cos(A) * r, np.full(20, h), c[2] + np.sin(A) * r], -1)
            for h, r in ((0, 0.34), (3.6, 0.30), (4.6, 0.36), (5.15, 0.62), (5.48, 1.15))
        ]
        m.loft("white", L)
    top = G0 + (F - 1) * H
    m.quads("concrete", [[[-21, top, -132], [-21, 0, -132], [-21, 0, 0], [-21, top, 0]]])
    for zz in (0.0, -132.0):
        for f in range(F):
            y = 0 if f == 0 else G0 + (f - 1) * H
            y1 = y + (G0 if f == 0 else H) - 0.52
            x = front(f)[0 if zz == 0 else -1]
            g_ = 1 if zz == 0 else -1
            m.boxes("glassC", [[(x - 21) / 2 - 0.1, (y + y1) / 2, zz - g_ * 0.3]], [x + 20.8, y1 - y, 0.2])
            k_ = np.arange(-20.8, x, 0.6)
            wv = 0.25 + 0.22 * np.sin(k_ * 0.35 + f * 0.5)
            m.boxes(
                "wood",
                np.stack([k_, np.full(len(k_), (y + y1) / 2), zz - g_ * 0.2 + g_ * wv / 2], -1),
                np.stack([np.full(len(k_), 0.09), np.full(len(k_), y1 - y), wv + 0.1], -1),
            )
    return m


def pavilion():
    """A shell of timber ribs over a café. 40 m along x, 24 m along z."""
    m = Mesh("pavilion")

    def S(u, v):
        h = 7.2 + 2.4 * np.cos(np.pi * u * 1.0) * -1 + 1.0 * np.abs(u) ** 3
        x = 19 * u + 3.2 * np.sign(u) * np.abs(u) ** 4 * (1 - np.abs(v) ** 2)
        z = 12.5 * v * (1 - 0.10 * np.cos(np.pi * u))
        return np.stack([x, h * (1 - np.abs(v) ** 2.3) + 0.0, z], -1)

    def nrm(u, v):
        e = 1e-3
        n = unit(np.cross(S(u, v + e) - S(u, v - e), S(u + e, v) - S(u - e, v)))
        return np.where(n[..., 1:2] < 0, -n, n)

    K = 15
    ratio = 0.9
    for d in (1, -1):
        for k in range(-K, K + 1):
            t = np.linspace(-1, 1, 61)
            u = k / K * 2 + d * t * ratio
            ok = np.abs(u) <= 1.0001
            if ok.sum() < 5:
                continue
            u, v = u[ok], t[ok]
            p = S(u, v) - nrm(u, v) * 0.0
            m.sweep("wood", p, [(-0.07, -0.42), (0.07, -0.42), (0.07, 0), (-0.07, 0)], ups=nrm(u, v))
    u = np.linspace(-1, 1, 121)
    for v0 in (-1, 1):
        m.sweep(
            "white", S(u, np.full(121, v0 * 1.0)) + [0, 0.12, 0], [(-0.4, -0.3), (0.4, -0.3), (0.4, 0.3), (-0.4, 0.3)]
        )
    v = np.linspace(-1, 1, 81)
    for u0 in (-1, 1):
        uu = np.full(81, u0 * 1.0)
        m.sweep("wood", S(uu, v), [(-0.16, -0.55), (0.16, -0.55), (0.16, 0.1), (-0.16, 0.1)], ups=nrm(uu, v))
    # skin: white panels near the ground, clear glass above, following the ribs
    nu, nv = 60, 54
    U, V = np.meshgrid(np.linspace(-1, 1, nu + 1), np.linspace(-1, 1, nv + 1), indexing="ij")
    P = S(U, V) + nrm(U, V) * 0.1
    Q = np.stack([P[:-1, :-1], P[:-1, 1:], P[1:, 1:], P[1:, :-1]], 2)
    uc = (U[:-1, :-1] + U[1:, 1:]) / 2
    vc = (V[:-1, :-1] + V[1:, 1:]) / 2
    solid = np.abs(vc) > 0.56
    m.quads("white", Q[solid])
    m.quads("white", Q[solid] - np.array([0, 0.05, 0]), flip=True)
    m.quads("CLEAR", Q[~solid])
    # floor, glass walls, bar
    m.boxes("wood", [[0, 0.07, 0]], [41, 0.14, 21], bevel=0.03)
    for x in (-12.0, 12.0):
        zz = np.linspace(-9.0, 9.0, 13)
        uu = np.full(13, x / 19 * 0.985)
        hh = np.array([S(np.array([uu[i]]), np.array([zz[i] / 12.9]))[0, 1] for i in range(13)]) - 0.5
        m.boxes(
            "black",
            np.stack([np.full(13, x), hh / 2, zz], -1),
            np.stack([np.full(13, 0.14), hh, np.full(13, 0.07)], -1),
        )
        m.quads(
            "CLEAR",
            np.stack(
                [
                    np.stack([np.full(12, x), hh[:-1], zz[:-1]], -1),
                    np.stack([np.full(12, x), 0 * hh[1:] + 0.14, zz[:-1]], -1),
                    np.stack([np.full(12, x), 0 * hh[1:] + 0.14, zz[1:]], -1),
                    np.stack([np.full(12, x), hh[1:], zz[1:]], -1),
                ],
                1,
            ),
        )
    a = np.linspace(0.15 * np.pi, 0.85 * np.pi, 30)
    bar = np.stack([np.cos(a) * 6.5, np.full(30, 0.14), -1.5 - np.sin(a) * 3.0], -1)
    m.sweep("wood", bar, [(-0.35, 0), (0.35, 0), (0.35, 1.02), (-0.35, 1.02)])
    m.sweep("dark", bar, [(-0.5, 1.02), (0.45, 1.02), (0.45, 1.09), (-0.5, 1.09)])
    for i, p in enumerate(bar[2:-2:5]):
        m.tube("black", [p + [0, 2.35, 0.2], p + [0, 6.0, 0.2]], 0.008, 5)
        b = np.linspace(0, np.pi, 9)
        A = ang(20)
        m.loft(
            "warm",
            [
                np.stack(
                    [
                        p[0] + np.cos(A) * 0.16 * np.sin(x) + 0 * A,
                        np.full(20, p[1] + 2.2 - 0.16 * np.cos(x)),
                        p[2] + 0.2 + np.sin(A) * 0.16 * np.sin(x),
                    ],
                    -1,
                )
                for x in b
            ],
        )
        m.spot("lamp", p + [0, 1.9, 0.2])
    for x in (-15.5, -9, -6, 6, 9, 15.5):
        for zc in (-5.5, 1.5, 5.8):
            m.spot("table", [x, 0.14, zc], r=float((x * 37 + zc * 53) % 360))
    return m


def bridge():
    """Crosses a canal along x, 26 m."""
    m = Mesh("bridge")
    t = np.linspace(-1, 1, 81)
    rise = lambda t: 1.55 * (0.5 + 0.5 * np.cos(np.pi * t))
    p = np.stack([t * 14, rise(t), 1.1 * np.sin(t * np.pi / 2)], -1)
    m.sweep("white", p, [(-2.3, -0.1), (-1.2, -0.55), (1.2, -0.55), (2.3, -0.1), (2.3, 0.0), (-2.3, 0.0)], smooth=False)
    q, _ = p, 0
    s = np.linspace(0, 1, 190)
    d = np.stack([np.interp(s, (t + 1) / 2, p[:, i]) for i in range(3)], -1)
    dr = unit(np.gradient(d, axis=0))
    yaw = np.arctan2(-dr[:, 2], dr[:, 0])
    ax = np.stack([dr, unit(np.cross(unit(np.cross(dr, UP)), dr)), unit(np.cross(dr, UP))], 1)
    m.boxes("wood", d + [0, 0.03, 0], [0.135, 0.06, 4.1], axes=ax)
    side = unit(np.cross(dr, UP))
    for g in (-1, 1):
        lean = 0.32 * np.sin(s * np.pi * 1.0) + 0.12
        base = d + side * g * 2.15
        topp = base + [0, 1.12, 0] + side * g * lean[:, None]
        mid = (base + topp) / 2
        up = unit(topp - base)
        r_ = unit(np.cross(up, side * g))
        a3 = np.stack([r_, up, np.cross(r_, up)], 1)
        m.boxes("white", mid[::2], [0.035, 1.2, 0.12], axes=a3[::2])
        m.tube("wood", topp, 0.055, 10)
        m.boxes("warm", (base + [0, 0.07, 0] - side * g * 0.04)[::2], [0.1, 0.025, 0.02], axes=ax[::2])
        m.spot("lamp", d[95] + side[95] * g * 1.5 + [0, 0.5, 0])
    return m


def rail_path(n):
    t = np.linspace(-1, 1, n)
    return np.stack([t * 170, np.full(n, 15.0) + 0 * t, 22 * np.cos(t * 2.2) - 22], -1)


def monorail():
    m = Mesh("monorail-track")
    p = rail_path(161)
    m.sweep("white", p, [(-0.45, -1.5), (0.45, -1.5), (0.45, 0), (-0.45, 0)])
    m.sweep("steel", p - [0, 0.55, 0], [(-0.5, -0.12), (0.5, -0.12), (0.5, 0.12), (-0.5, 0.12)], caps=False)
    for i in range(6, 161, 15):
        c = p[i]
        if abs(c[0]) < 11:
            continue
        A = ang(24)
        L = []
        for h, rx, rz in (
            (0, 1.5, 1.1),
            (1.2, 0.95, 0.75),
            (9, 0.72, 0.62),
            (11.6, 0.95, 0.7),
            (12.9, 1.5, 0.72),
            (13.5, 1.9, 0.72),
        ):
            L.append(
                np.stack(
                    [c[0] + superellipse(A, rz, rx, 3)[:, 0], np.full(24, h), c[2] + superellipse(A, rz, rx, 3)[:, 1]],
                    -1,
                )
            )
        m.loft("white", L, caps=(0, 1))
    return m


def train():
    """Along x, 3 cars, on a beam whose top is at 0."""
    m = Mesh("monorail-train")
    A = np.linspace(0, T, 49)

    def ring(x, s=1.0, low=0.0):
        w = superellipse(-A, 1.55 * s, 1.75 * s, 3.6)
        return np.stack([np.full(49, x), 1.25 + w[:, 1] * 1.0 + low, w[:, 0]], -1)

    for c in range(3):
        x0, x1 = -21 + c * 14.3, -21 + c * 14.3 + 13.6
        xs = np.linspace(x0, x1, 29)
        sc = np.ones(29)
        if c == 0:
            k = np.clip((xs - x0) / 5, 0, 1)
            sc = 0.30 + 0.70 * np.sin(k * np.pi / 2) ** 0.8
        if c == 2:
            k = np.clip((x1 - xs) / 5, 0, 1)
            sc = 0.30 + 0.70 * np.sin(k * np.pi / 2) ** 0.8
        L = np.array([ring(x, s, -(1 - s) * 0.9) for x, s in zip(xs, sc)])
        ymid = L[:, :, 1] - L[:, :, 1].mean(1, keepdims=True)
        h = (L[:, :, 1] - L[:, :, 1].min(1, keepdims=True)) / np.ptp(L[:, :, 1], axis=1)[:, None]
        cell = (h[:-1, :-1] + h[1:, 1:]) / 2
        glass = (cell > 0.48) & (cell < 0.86)
        xs2 = (xs[:-1] + xs[1:]) / 2
        door = (np.abs((xs2 - x0) % 4.5 - 2.2) < 0.28)[:, None]
        glass &= ~door
        N = unit(np.cross(np.gradient(L, axis=0), np.gradient(L, axis=1)))
        Q = np.stack([L[:-1, :-1], L[1:, :-1], L[1:, 1:], L[:-1, 1:]], 2)
        NQ = np.stack([N[:-1, :-1], N[1:, :-1], N[1:, 1:], N[:-1, 1:]], 2)
        for mask, mat in (
            (glass, "glassdark"),
            (~glass & (cell > 0.40) & (cell <= 0.48), "accent"),
            (~glass & ((cell <= 0.40) | (cell > 0.48)), "paint"),
        ):
            q, nn = Q[mask], NQ[mask]
            s = np.sign(
                (
                    np.cross(q[:, 2] - q[:, 0], q[:, 3] - q[:, 1])
                    * (q.mean(1) - np.array([0, 1.25, 0]) * 1)
                    * [0, 1, 1]
                ).sum()
            )
            if s < 0:
                q, nn = q[:, ::-1], -nn[:, ::-1]
            o = (nn.reshape(-1, 3) * ((q.reshape(-1, 3) - [0, 1.0, 0]) * [0, 1, 1])).sum()
            nn = nn if o > 0 else -nn
            I = (np.arange(len(q))[:, None] * 4 + np.array([0, 1, 2, 0, 2, 3])).ravel()
            m.add(mat, q.reshape(-1, 3), nn.reshape(-1, 3), np.zeros((len(q) * 4, 2)), I)
        if c < 2:
            m.boxes("black", [[x1 + 0.35, 1.25, 0]], [0.8, 2.9, 2.7], bevel=0.2)
    m.boxes("grey", [[0, -0.5, 0.72], [0, -0.5, -0.72]], [38, 1.0, 0.3], bevel=0.1)
    return m


def air_taxi():
    m = Mesh("air-taxi")
    t = np.linspace(0, 1, 33)
    A = np.linspace(0, T, 33)
    r = np.sin(np.pi * t**0.75) ** 0.62
    x = -3.1 + t * 6.4
    L = np.stack(
        [
            np.repeat(x[:, None], 33, 1),
            0.95 * r[:, None] * np.sin(A) * (1 + 0.15 * np.sin(A)) + 0.25 * t[:, None],
            0.98 * r[:, None] * np.cos(A),
        ],
        -1,
    )
    N = unit(np.cross(np.gradient(L, axis=0), np.gradient(L, axis=1)))
    N[[0, -1]] = [[[-1, 0, 0]], [[1, 0, 0]]]
    Q = np.stack([L[:-1, :-1], L[1:, :-1], L[1:, 1:], L[:-1, 1:]], 2)
    NQ = np.stack([N[:-1, :-1], N[1:, :-1], N[1:, 1:], N[:-1, 1:]], 2)
    mid = Q.mean(2)
    g = (mid[..., 0] < 0.9) & (mid[..., 0] > -2.95) & (mid[..., 1] > 0.12)
    for mask, mat in ((g, "glassdark"), (~g, "paint")):
        q, nn = Q[mask], NQ[mask]
        fl = (np.cross(q[:, 2] - q[:, 0], q[:, 3] - q[:, 1]) * (q.mean(1) * [0, 1, 1])).sum() < 0
        if fl:
            q = q[:, ::-1]
            nn = nn[:, ::-1]
        nn = nn if (nn.reshape(-1, 3) * (q.reshape(-1, 3) * [0, 1, 1])).sum() > 0 else -nn
        I = (np.arange(len(q))[:, None] * 4 + np.array([0, 1, 2, 0, 2, 3])).ravel()
        m.add(mat, q.reshape(-1, 3), nn.reshape(-1, 3), np.zeros((len(q) * 4, 2)), I)
    for sx in (-2.2, 2.7):
        for sz in (-1, 1):
            c = np.array([sx, 0.75, sz * 2.9])
            a = np.linspace(0, T, 49)
            m.tube(
                "paint",
                np.array([[sx, 0.45, sz * 0.7], [sx, 0.7, sz * 1.3], [sx, 0.75, sz * 1.75]]),
                [0.2, 0.14, 0.1],
                12,
            )
            P = []
            for q in np.linspace(0, T, 17):
                rr = 1.15 + 0.10 * np.cos(q)
                P.append(
                    np.stack([c[0] + np.cos(a) * rr, np.full(49, c[1] + 0.2 * np.sin(q)), c[2] + np.sin(a) * rr], -1)
                )
            m.grid("paint", np.array(P), flip=True, close=True)
            m.tube("black", [c + [-1.1, 0, 0], c + [1.1, 0, 0]], 0.05, 6)
            m.boxes("black", [c + [0.5, 0.06, 0], c - [0.5, -0.06, 0]], [1.05, 0.02, 0.13])
            m.boxes("black", [c], [0.2, 0.26, 0.2], bevel=0.05)
            m.boxes("warm" if sx > 0 else "cool", [c + [np.sign(sx) * 1.25, 0, 0]], [0.03, 0.05, 0.3])
    m.boxes("steel", [[0, -1.05, 0.8], [0, -1.05, -0.8]], [3.4, 0.07, 0.07], bevel=0.02)
    m.boxes("steel", [[x_, -0.85, z_] for x_ in (-1, 1) for z_ in (-0.75, 0.75)], [0.06, 0.5, 0.06])
    return m


def capsule(n, L, W, k=0.0):  # around its middle, long along z
    a = ang(n)
    r = W / 2
    return np.stack([np.cos(a) * r, np.sin(a) * r + np.sign(np.sin(a)) * (L - W) / 2], -1)


def planter(L=13.0, W=4.6):
    """A bed with a seat around it."""
    m = Mesh("planter")
    o = capsule(96, L, W)
    i = capsule(96, L - 1.3, W - 1.3)
    n = outward(o)
    m.loft("dark", [loop3(o - n * 0.12, 0), loop3(o - n * 0.12, 0.10)], smooth=False)
    m.loft(
        "white",
        [
            loop3(o - n * 0.02, 0.10),
            loop3(o, 0.13),
            loop3(o, 0.41),
            loop3(o - n * 0.03, 0.44),
            loop3(i, 0.44),
            loop3(i, 0.36),
        ],
        smooth=False,
    )
    m.fan("lawn", loop3(i, 0.40))
    a = np.arange(8, 41)
    s = (o + i) / 2
    w = s[a]
    yaw = np.arctan2(outward(s)[a][:, 0], outward(s)[a][:, 1])
    ok = np.abs(w[:, 1]) < 99
    k = np.linspace(-(L - W) / 2, (L - W) / 2, 76)
    for g in (-1, 1):
        m.boxes(
            "wood",
            np.stack([np.full(76, g * (W / 2 - 0.33)), np.full(76, 0.475), k], -1),
            [0.56, 0.05, 0.095],
            bevel=0.008,
        )
        m.boxes("warm", [[g * (W / 2 - 0.10), 0.06, 0]], [0.03, 0.03, L - W])
    m.spot("bed", [0, 0.40, 0], L=L - 2.4, W=W - 2.2)
    return m


def light_pole():
    m = Mesh("light-pole")
    t = np.linspace(0, 1, 40)
    b = np.clip((t - 0.62) / 0.38, 0, 1)
    p = np.stack([1.7 * b**1.7 * 1.0, 6.3 * np.minimum(t / 0.62, 1) * 0.74 + 1.75 * np.sin(b * np.pi / 2), 0 * t], -1)
    m.tube("white", p, 0.085 - 0.045 * t, 14)
    m.loft("white", [loop3(polar(ang(24), 0.2), 0), loop3(polar(ang(24), 0.2), 0.05), loop3(polar(ang(24), 0.1), 0.12)])
    h = p[-1]
    m.boxes("white", [h + [0.35, 0.0, 0]], [1.0, 0.06, 0.2], bevel=0.02)
    m.boxes("warm", [h + [0.35, -0.035, 0]], [0.85, 0.012, 0.14])
    m.spot("lamp", h + [0.35, -0.3, 0])
    return m


def bollard():
    m = Mesh("bollard")
    w = polar(ang(28), 0.085)
    m.loft("steel", [loop3(w, 0), loop3(w, 0.72)])
    m.loft("warm", [loop3(w * 0.9, 0.72), loop3(w * 0.9, 0.80)])
    m.loft("steel", [loop3(w, 0.80), loop3(w, 0.86), loop3(w * 0.85, 0.875)], caps=(1, 1))
    return m


CANAL = lambda z: 7 * np.sin((z + 20) / 62)


def ground():
    m = Mesh("ground")
    z = np.linspace(60, -330, 261)
    c = CANAL(z)
    Z = lambda x, y: np.stack([np.broadcast_to(x, len(z)), np.broadcast_to(y, len(z)).astype(float), z], -1).astype(
        float
    )
    W = 8.5

    def band(mat, a, b, y):
        m.grid(mat, np.array([Z(a, y), Z(b, y)]), smooth=False, flip=False)

    band("water", c - W, c + W, -0.95)
    band("dark", c - W, c + W, -2.6)
    for g in (-1, 1):

        def b(mat, a_, b_, y, a_abs=False, b_abs=False):
            A = g * a_ if a_abs else c + g * a_
            B = g * b_ if b_abs else c + g * b_
            A, B = (A, B) if g > 0 else (B, A)
            band(mat, A, B, y)

        def wall(mat, at, y0, y1, face):
            x = c + g * at
            m.grid(mat, np.array([Z(x, y0), Z(x, y1)]), smooth=False, flip=(face * g > 0) == False)

        wall("stone", W, -2.6, -0.28, -1)
        b("stone", W, W + 2.2, -0.28)
        wall("stone", W + 2.2, -0.28, -0.0, -1)  # a lower quay to sit at
        b("stone", W + 2.2, W + 3.0, 0.0)
        b("pave", W + 3.0, W + 7.4, 0.0)
        b("dark", W + 7.4, W + 7.8, 0.0)
        b("pave2", W + 7.8, W + 14.6, 0.0)
        b("dark", W + 14.6, W + 15.0, 0.0)
        b("pave", W + 15.0, 75, 0.0, b_abs=True)
        x0, x1 = (75, 330) if g > 0 else (-330, -75)
        m.quads("pave2", [[[x0, 0, -330], [x0, 0, 60], [x1, 0, 60], [x1, 0, -330]]])
        for xs in (82, 180, 262):
            a_, b_ = sorted((g * xs, g * (xs + 13)))
            m.boxes("asphalt", [[(a_ + b_) / 2, 0.0, -135]], [13, 0.03, 390])
            m.boxes(
                "paint",
                np.stack([np.full(64, (a_ + b_) / 2), np.full(64, 0.02), np.linspace(56, -326, 64)], -1),
                [0.15, 0.012, 2.5],
            )
            for e in (a_ - 0.3, b_ + 0.3):
                m.boxes("stone", [[e, 0.05, -135]], [0.5, 0.16, 390])
            for w_ in (a_ - 5, b_ + 5):
                for zc in np.arange(40, -320, -45):
                    m.boxes("white", [[w_, 0.2, zc]], [3.4, 0.4, 26], bevel=0.05)
                    m.boxes("lawn", [[w_, 0.36, zc]], [3.0, 0.12, 25.6])
                    m.spot("street", [w_, 0.42, zc])
    for zc, w in ((-330, 900),):
        m.quads("pave2", [[[-w, -0.01, -1100], [-w, -0.01, zc], [w, -0.01, zc], [w, -0.01, -1100]]])
    m.quads(
        "pave2",
        [
            [[-900, -0.02, -330], [-900, -0.02, 400], [-330, -0.02, 400], [-330, -0.02, -330]],
            [[330, -0.02, -330], [330, -0.02, 400], [900, -0.02, 400], [900, -0.02, -330]],
        ],
    )
    m.quads("pave2", [[[-330, 0, 60], [-330, 0, 400], [330, 0, 400], [330, 0, 60]]])
    return m


ALL = dict(
    garden=garden_tower,
    fin=fin_tower,
    diagrid=diagrid_tower,
    twin=twin_towers,
    t0=lambda: slab_tower("tower-setback", 6, 15, 13, 44, 6, 0),
    t1=lambda: slab_tower("tower-twist", 7, 14, 14, 56, 4, 1),
    t2=lambda: slab_tower("tower-wedge", 8, 17, 12, 36, 7, 2),
    terraces=terraces,
    pavilion=pavilion,
    bridge=bridge,
    track=monorail,
    train=train,
    taxi=air_taxi,
    planter=planter,
    pole=light_pole,
    bollard=bollard,
    ground=ground,
)
if __name__ == "__main__":
    for n in sys.argv[1:] or ALL:
        ALL[n]().save()
