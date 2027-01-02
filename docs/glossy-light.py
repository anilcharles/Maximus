"""Makes the two tables in src/shaders/common.wgsl for what surfaces mirror of rectangular lamps.

Smooth surfaces need none: see `from_rectangle`. The tables are how rough ones differ from that, and how much
they mirror in all. Needs numpy and scipy, and takes about half a minute:

    python3 docs/glossy-light.py
"""

import numpy as np
from scipy.optimize import minimize
from scipy.stats import qmc

SIZE = 8
UP = np.array([0, 0, 1.0])
RANDOM = qmc.Sobol(2, seed=3).random(4096)


def normalize(v):
    return v / np.linalg.norm(v, axis=-1, keepdims=True)


def visibility(n_l, n_v, alpha):
    a2 = alpha * alpha
    l = n_v * np.sqrt(n_l * n_l * (1 - a2) + a2)
    v = n_l * np.sqrt(n_v * n_v * (1 - a2) + a2)
    return 0.5 / np.maximum(l + v, 1e-6)


def matte_directions():
    radius, angle = np.sqrt(RANDOM[:, 0]), 2 * np.pi * RANDOM[:, 1]
    return np.column_stack([radius * np.cos(angle), radius * np.sin(angle), np.sqrt(1 - RANDOM[:, 0])])


def bent_matte(bend, light):
    """How much light from each direction counts, if matte light is bent like this. All of it is 1."""
    bent = light @ bend.T
    length = np.linalg.norm(bent, axis=-1)
    return np.maximum(bent[:, 2] / length, 0) / np.pi * abs(np.linalg.det(bend)) / length**3


def correction(x):
    return np.array([[x[0], 0, x[1]], [0, x[2], 0], [x[3], 0, 1]])


def fit(alpha, n_v, start):
    view = np.array([np.sqrt(max(1 - n_v * n_v, 0)), 0, n_v])
    mirrored = 2 * n_v * UP - view
    smooth = np.diag([1, 1, alpha]) @ (np.eye(3) + np.outer(view, mirrored))
    # Half of the directions as if it was smooth, and half as if it was matte.
    matte = matte_directions()
    light = np.vstack([normalize(matte @ np.linalg.inv(smooth).T), matte])
    chance = 0.5 * bent_matte(smooth, light) + 0.5 * np.maximum(light[:, 2], 0) / np.pi + 1e-12
    n_l = np.maximum(light[:, 2], 0)
    half = normalize(light + view)
    ggx = alpha**2 / (np.pi * (half[:, 2] ** 2 * (alpha**2 - 1) + 1) ** 2)
    sent = np.where(light[:, 2] > 0, ggx * visibility(n_l, n_v, alpha) * n_l, 0)
    share = (sent / chance).mean()
    grazing = (sent * (1 - np.clip(half @ view, 0, 1)) ** 5 / chance).mean()
    wanted = sent / share

    def error(x):
        if x[0] <= 0.05 or x[2] <= 0.05 or np.linalg.det(correction(x)) <= 0:
            return 1e3
        found = bent_matte(correction(x) @ smooth, light)
        return ((found - wanted) ** 2 / chance).mean() / (wanted**2 / chance).mean()

    starts = [start, [1, 0, 1, 0]]
    options = dict(maxiter=1500, xatol=1e-4, fatol=1e-9)
    tries = [minimize(error, one, method="Nelder-Mead", options=options) for one in starts]
    return [*min(tries, key=lambda one: one.fun).x, share, grazing]


def number(value):
    text = f"{round(value, 4) + 0.0:.4f}".rstrip("0")
    return text + "0" if text.endswith(".") else text


def show(name, kind, table):
    print(f"const {name} = array<{kind}, {SIZE * SIZE}>(")
    for row in table.reshape(-1, SIZE // 2, table.shape[-1]):
        print("    " + " ".join(f"{kind}({', '.join(map(number, cell))})," for cell in row))
    print(");")


table = np.zeros((SIZE, SIZE, 6))
for rough in range(SIZE):
    last = [1, 0, 1, 0]
    for flat in range(SIZE):
        roughness = rough / (SIZE - 1)
        n_v = np.cos(flat / (SIZE - 1) * 1.5)
        table[rough, flat] = fit(max(roughness**2, 0.002), n_v, last)
        last = table[rough, flat, :4]
first = table[..., :1]
show("GLOSSY_BENDS", "vec4f", np.concatenate([1 / first, table[..., 1:4] / first], -1))
show("GLOSSY_SHARES", "vec2f", table[..., 4:])
