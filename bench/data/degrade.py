"""Scan / photo / fax degradations with the geometric transform kept, so boxes stay exact.

degrade(img, rng, profile) -> (img, H, ops)  where H is the 3x3 homography (source -> output
pixels) and ops lists what was applied (recorded per item in the labels).

profiles: clean | scan | fax | photo | mixed (random of the others, weighted towards scan)
"""
import io
import cv2
import numpy as np
from PIL import Image


def _jpeg(a, q):
    ok, b = cv2.imencode(".jpg", a, [cv2.IMWRITE_JPEG_QUALITY, int(q)])
    return cv2.imdecode(b, cv2.IMREAD_UNCHANGED)


def _affine_to_h(m):
    return np.vstack([m, [0, 0, 1]])


def transform_points(H, pts):
    p = np.hstack([np.asarray(pts, float), np.ones((len(pts), 1))]) @ H.T
    return p[:, :2] / p[:, 2:3]


def transform_box(H, b):
    x0, y0, x1, y1 = b
    q = transform_points(H, [(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
    return [round(float(v), 1) for v in q.flatten()], [round(float(q[:, 0].min()), 1), round(float(q[:, 1].min()), 1),
                                                     round(float(q[:, 0].max()), 1), round(float(q[:, 1].max()), 1)]


def degrade(img, rng, profile="mixed"):
    if profile == "mixed":
        profile = rng.choices(["clean", "scan", "fax", "photo"], [0.15, 0.5, 0.1, 0.25])[0]
    a = np.array(img.convert("RGB"))[:, :, ::-1].copy()
    h, w = a.shape[:2]
    H = np.eye(3); ops = [profile]
    if profile == "clean":
        return img.convert("RGB"), H, ops
    if profile in ("scan", "fax"):
        ang = rng.uniform(-1.5, 1.5)
        m = cv2.getRotationMatrix2D((w / 2, h / 2), ang, 1.0)
        a = cv2.warpAffine(a, m, (w, h), borderValue=(255, 255, 255), flags=cv2.INTER_LINEAR)
        H = _affine_to_h(m) @ H; ops.append(f"rot{ang:.2f}")
        tint = np.array([rng.randint(225, 255), rng.randint(230, 255), rng.randint(232, 255)], np.float32)
        a = (a.astype(np.float32) / 255.0 * tint).clip(0, 255).astype(np.uint8)
        if rng.random() < 0.4:                                     # ink fade / bleed
            k = np.ones((2, 2), np.uint8)
            a = cv2.dilate(a, k) if rng.random() < 0.5 else cv2.erode(a, k); ops.append("ink")
        if rng.random() < 0.6:
            s = rng.uniform(0.3, 1.1); a = cv2.GaussianBlur(a, (0, 0), s); ops.append(f"blur{s:.1f}")
        n = rng.uniform(2, 12)
        a = (a.astype(np.float32) + np.random.default_rng(rng.randint(0, 2**31)).normal(0, n, a.shape)).clip(0, 255).astype(np.uint8)
        ops.append(f"noise{n:.0f}")
        if profile == "fax" or rng.random() < 0.1:
            g = cv2.cvtColor(a, cv2.COLOR_BGR2GRAY)
            g = cv2.adaptiveThreshold(g, 255, cv2.ADAPTIVE_THRESH_GAUSSIAN_C, cv2.THRESH_BINARY, 31, rng.randint(8, 20))
            a = cv2.cvtColor(g, cv2.COLOR_GRAY2BGR); ops.append("binarize")
        if rng.random() < 0.15:                                    # speckle
            m2 = np.random.default_rng(rng.randint(0, 2**31)).random(a.shape[:2]) < 0.0015
            a[m2] = 0; ops.append("speckle")
        if rng.random() < 0.2:                                     # low-res scan, upsampled again
            f = rng.uniform(0.45, 0.75)
            small = cv2.resize(a, (max(8, int(w * f)), max(8, int(h * f))), interpolation=cv2.INTER_AREA)
            a = cv2.resize(small, (w, h), interpolation=rng.choice([cv2.INTER_LINEAR, cv2.INTER_NEAREST])); ops.append(f"lowres{f:.2f}")
        if rng.random() < 0.15:                                    # paper fold / crease shadow
            x = rng.randint(w // 5, 4 * w // 5); bw = max(2, w // rng.randint(60, 150))
            band = np.clip(1 - np.abs(np.arange(w) - x) / bw, 0, 1)[None, :, None] * rng.uniform(0.1, 0.3)
            a = (a.astype(np.float32) * (1 - band)).clip(0, 255).astype(np.uint8); ops.append("fold")
        if rng.random() < 0.1:                                     # bleed-through from the back side
            ghost = cv2.GaussianBlur(cv2.flip(a, 1), (0, 0), 2.0)
            a = cv2.min(a, cv2.addWeighted(a, 0.85, ghost, 0.15, 25)); ops.append("bleed")
        q = rng.randint(35, 92); a = _jpeg(a, q); ops.append(f"jpeg{q}")
    elif profile == "photo":
        d = 0.04 * min(w, h)
        src = np.float32([[0, 0], [w, 0], [w, h], [0, h]])
        dst = np.float32([[rng.uniform(0, d), rng.uniform(0, d)], [w - rng.uniform(0, d), rng.uniform(0, d)],
                          [w - rng.uniform(0, d), h - rng.uniform(0, d)], [rng.uniform(0, d), h - rng.uniform(0, d)]])
        P = cv2.getPerspectiveTransform(src, dst)
        bg = tuple(int(v) for v in (rng.randint(60, 140),) * 3)
        a = cv2.warpPerspective(a, P, (w, h), borderValue=bg, flags=cv2.INTER_LINEAR)
        H = P @ H; ops.append("persp")
        yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
        cx, cy = rng.uniform(0, w), rng.uniform(0, h)
        r = np.sqrt((xx - cx) ** 2 + (yy - cy) ** 2) / np.hypot(w, h)
        light = (1.0 - rng.uniform(0.2, 0.45) * r)[..., None]
        cast = np.array([rng.uniform(0.85, 1.0), rng.uniform(0.9, 1.0), rng.uniform(0.9, 1.05)], np.float32)
        a = (a.astype(np.float32) * light * cast).clip(0, 255).astype(np.uint8); ops.append("light")
        if rng.random() < 0.35:
            k = rng.choice([3, 5]); kern = np.zeros((k, k), np.float32); kern[k // 2, :] = 1.0 / k
            a = cv2.filter2D(a, -1, kern); ops.append(f"motion{k}")
        else:
            s = rng.uniform(0.4, 1.2); a = cv2.GaussianBlur(a, (0, 0), s); ops.append(f"blur{s:.1f}")
        if rng.random() < 0.3:                                     # hard shadow edge (hand / phone)
            yy2, xx2 = np.mgrid[0:h, 0:w].astype(np.float32)
            ang = rng.uniform(0, np.pi); c0 = rng.uniform(0.3, 0.7) * (w * np.cos(ang) + h * np.sin(ang))
            sh = (xx2 * np.cos(ang) + yy2 * np.sin(ang) > c0)[..., None] * rng.uniform(0.15, 0.35)
            a = (a.astype(np.float32) * (1 - cv2.GaussianBlur(sh.astype(np.float32), (0, 0), 15)[..., None])).clip(0, 255).astype(np.uint8)
            ops.append("shadow")
        n = rng.uniform(3, 10)
        a = (a.astype(np.float32) + np.random.default_rng(rng.randint(0, 2**31)).normal(0, n, a.shape)).clip(0, 255).astype(np.uint8)
        q = rng.randint(45, 90); a = _jpeg(a, q); ops.append(f"jpeg{q}")
    return Image.fromarray(a[:, :, ::-1]), H, ops
