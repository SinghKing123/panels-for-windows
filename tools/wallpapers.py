"""Draw Glass's wallpapers: layered waves and soft colour blends, Mac style.

    python tools/wallpapers.py            -> Pictures/Glass Wallpapers (full size)
    python tools/wallpapers.py --preview  -> small previews in the given folder

Everything is drawn from scratch here, so there are no image licences to track.
"""
import os
import sys

import numpy as np
from PIL import Image, ImageFilter

W, H = 2736, 1824


def hexc(h):
    h = h.lstrip('#')
    return np.array([int(h[i:i + 2], 16) for i in (0, 2, 4)], np.float32) / 255.0


def mix(a, b, t):
    return a + (b - a) * t


def smooth(t):
    t = np.clip(t, 0.0, 1.0)
    return t * t * (3 - 2 * t)


def sky(w, h, stops, glow=None):
    """Vertical gradient through `stops` [(pos, colour)], plus an optional soft glow."""
    y = np.linspace(0, 1, h, dtype=np.float32)[:, None]
    img = np.zeros((h, w, 3), np.float32)
    for (p0, c0), (p1, c1) in zip(stops, stops[1:]):
        t = smooth((y - p0) / max(1e-6, p1 - p0))
        band = (y >= p0) & (y <= p1)
        img = np.where(band[..., None], mix(hexc(c0), hexc(c1), t[..., None]), img)
    img = np.where((y < stops[0][0])[..., None], hexc(stops[0][1]), img)
    img = np.where((y > stops[-1][0])[..., None], hexc(stops[-1][1]), img)
    if glow:
        gx, gy, r, col, k = glow
        xx = np.linspace(0, 1, w, dtype=np.float32)[None, :] * (w / h)
        d2 = (xx - gx * w / h) ** 2 + (y - gy) ** 2
        g = np.exp(-d2 / (r * r))[..., None] * k
        img = 1 - (1 - img) * (1 - hexc(col) * g)  # screen blend: light, never grey
    return img


def waves(img, layers, seed, slope=-0.12, rim=0.22, shade=0.38):
    """Paint wave layers back to front. Each layer: (base_y, colour_top, colour_bottom, amp)."""
    h, w, _ = img.shape
    rng = np.random.default_rng(seed)
    x = np.linspace(0, 1, w, dtype=np.float32)[None, :]
    y = np.linspace(0, 1, h, dtype=np.float32)[:, None]
    px = 1.0 / h
    for i, (base, ctop, cbot, amp) in enumerate(layers):
        curve = base + slope * (x - 0.5)
        for f in (0.6, 1.1, 1.9):
            curve = curve + amp * (1.6 / (f + 0.6)) * np.sin(2 * np.pi * (f * x + rng.uniform(0, 1)))
        curve = curve + amp * 0.25 * np.sin(2 * np.pi * (3.3 * x + rng.uniform(0, 1)))
        d = y - curve  # > 0 below the crest
        # The layer behind darkens a little just above this crest (depth).
        above = np.clip(-d, 0, None)
        ao = 1 - shade * np.exp(-above / 0.045) * (d < 0)
        img *= ao[..., None]
        cover = np.clip(d / (1.3 * px) + 0.5, 0, 1)[..., None]
        depth = smooth(d / 0.35)[..., None]
        col = mix(hexc(ctop), hexc(cbot), depth)
        # A lit edge along the crest.
        col = col + rim * np.exp(-np.clip(d, 0, None) / 0.006)[..., None] * (1 - col) * 0.9
        img[:] = img * (1 - cover) + col * cover
    return img


def blobs(w, h, base, spots, seed, warp=0.08):
    """A soft colour blend: big blurred colour spots on a warped plane."""
    rng = np.random.default_rng(seed)
    x = np.linspace(0, w / h, w, dtype=np.float32)[None, :]
    y = np.linspace(0, 1, h, dtype=np.float32)[:, None]
    wx = x + warp * np.sin(2 * np.pi * (y * 1.3 + rng.uniform())) + warp * 0.5 * np.sin(2 * np.pi * (x * 2.1 + y * 0.7))
    wy = y + warp * np.sin(2 * np.pi * (x * 0.9 + rng.uniform())) + warp * 0.5 * np.sin(2 * np.pi * (y * 2.4 - x * 0.8))
    num = np.zeros((h, w, 3), np.float32) + hexc(base) * 0.08
    den = np.zeros((h, w, 1), np.float32) + 0.08
    for (sx, sy, r, col) in spots:
        d2 = (wx - sx * w / h) ** 2 + (wy - sy) ** 2
        k = np.exp(-d2 / (r * r))[..., None] ** 1.35  # a little sharper, so colours stay pure
        num += hexc(col) * k
        den += k
    img = num / den
    # Richer colour: push away from grey.
    grey = img.mean(axis=2, keepdims=True)
    img = grey + (img - grey) * 1.35
    return np.clip(img, 0, 1)


def finish(img, seed, grain=1.6):
    rng = np.random.default_rng(seed)
    img = img + rng.normal(0, grain / 255.0, img.shape).astype(np.float32)
    return Image.fromarray((np.clip(img, 0, 1) * 255 + 0.5).astype(np.uint8))


def dusk(w, h):
    img = sky(w, h, [(0.0, '#16133d'), (0.32, '#4b2483'), (0.58, '#c4467c'), (0.72, '#ff9a62')],
              glow=(0.68, 0.56, 0.17, '#ff9440', 0.5))
    layers = [
        (0.56, '#ff9566', '#d2486e', 0.030),
        (0.63, '#d2507f', '#8a2c74', 0.034),
        (0.70, '#9a3486', '#5e2177', 0.036),
        (0.77, '#6a2a8c', '#3a1867', 0.038),
        (0.85, '#45207a', '#22114a', 0.040),
        (0.93, '#2a1658', '#120a2e', 0.036),
    ]
    return finish(waves(img, layers, 11), 1)


def lagoon(w, h):
    img = sky(w, h, [(0.0, '#0a2a5e'), (0.35, '#1f6fd1'), (0.62, '#6fd0ff'), (0.75, '#c8f4ff')],
              glow=(0.3, 0.62, 0.25, '#ffffff', 0.35))
    layers = [
        (0.58, '#8fe6ff', '#38b2e6', 0.028),
        (0.65, '#4cc4ef', '#1a86d2', 0.032),
        (0.72, '#2a9be0', '#1460b8', 0.036),
        (0.80, '#1a74cc', '#0d3f92', 0.038),
        (0.88, '#12509f', '#082a6b', 0.040),
        (0.95, '#0b3478', '#051a48', 0.034),
    ]
    return finish(waves(img, layers, 23, slope=0.1), 2)


def night(w, h):
    img = sky(w, h, [(0.0, '#04060c'), (0.4, '#0d1630'), (0.7, '#1d3266')],
              glow=(0.55, 0.72, 0.3, '#4a78d8', 0.4))
    layers = [
        (0.60, '#3e5fa8', '#1c2d5c', 0.030),
        (0.68, '#2c4886', '#142247', 0.034),
        (0.76, '#203665', '#0e1834', 0.036),
        (0.84, '#172849', '#0a1124', 0.038),
        (0.92, '#0f1a31', '#05080f', 0.034),
    ]
    return finish(waves(img, layers, 37, slope=-0.08, rim=0.16, shade=0.45), 3)


def bloom(w, h):
    a = w / h
    img = blobs(w, h, '#1a0f45', [
        (0.12 * a, 0.18, 0.48, '#ff3d7f'),
        (0.80 * a, 0.12, 0.50, '#ff8a2a'),
        (0.50 * a, 0.55, 0.55, '#6a3dff'),
        (0.10 * a, 0.88, 0.48, '#1f7bff'),
        (0.95 * a, 0.80, 0.46, '#e83cff'),
        (0.48 * a, 0.02, 0.32, '#ffcf4a'),
        (0.70 * a, 0.95, 0.36, '#2fd5ff'),
    ], seed=5, warp=0.14)
    return finish(img, 4, grain=2.2)


WALLS = [('1 Dusk', dusk), ('2 Lagoon', lagoon), ('3 Bloom', bloom), ('4 Night', night)]


def main():
    if '--preview' in sys.argv:
        out = sys.argv[sys.argv.index('--preview') + 1]
        os.makedirs(out, exist_ok=True)
        for name, fn in WALLS:
            fn(912, 608).save(os.path.join(out, name + '.png'))
        return
    pics = os.path.join(os.environ['USERPROFILE'], 'Pictures', 'Glass Wallpapers')
    thumbs = os.path.join(pics, 'thumbs')
    os.makedirs(thumbs, exist_ok=True)
    for name, fn in WALLS:
        im = fn(W, H)
        im.save(os.path.join(pics, name + '.jpg'), quality=93, subsampling=0)
        im.resize((240, 160), Image.LANCZOS).save(os.path.join(thumbs, name + '.jpg'), quality=90)
        print('wrote', name)
    # A thumbnail of the Windows wallpaper too, so it can be picked again.
    if len(sys.argv) > 1 and os.path.isfile(sys.argv[1]):
        o = Image.open(sys.argv[1]).convert('RGB')
        o.thumbnail((480, 320))
        o = o.resize((240, 160), Image.LANCZOS)
        o.save(os.path.join(thumbs, 'original.jpg'), quality=90)
        print('wrote original thumbnail')


if __name__ == '__main__':
    main()
