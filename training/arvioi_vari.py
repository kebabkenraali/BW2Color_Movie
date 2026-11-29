# -*- coding: utf-8 -*-
"""Arvioi värityksen ihon ja vaatteiden laatu: näytteitä, mittarit, kontaktilehti."""
import argparse
import io
import subprocess

import cv2
import numpy as np
from PIL import Image, ImageDraw

FF = r'C:\BW2COLOR\Varita\ffmpeg\bin\ffmpeg.exe'


def analyse(im):
    lab = cv2.cvtColor(im, cv2.COLOR_RGB2LAB).astype(np.float32)
    L = lab[:, :, 0] / 2.55
    a = lab[:, :, 1] - 128
    b = lab[:, :, 2] - 128
    c = np.hypot(a, b)
    hue = (np.degrees(np.arctan2(b, a)) + 360) % 360
    # ihomaski: lämmin sävy, kohtalainen kroma, kirkkaus
    skin = (hue > 15) & (hue < 85) & (c > 6) & (c < 60) & (L > 22) & (L < 92)
    # vaate/matalakromainen: harmaa, khaki, siniharmaa
    cloth = (c < 20) & (c > 1) & (L > 15) & (L < 88)
    cold_skin = ((a < -3) | (b < -6)) & skin
    cold_cloth = ((a < -3) | (b < -6)) & cloth
    return dict(
        skin_pct=float(skin.mean() * 100),
        skin_a=float(a[skin].mean()) if skin.any() else 0,
        skin_b=float(b[skin].mean()) if skin.any() else 0,
        skin_cold=float(cold_skin.sum() / max(skin.sum(), 1) * 100),
        cloth_pct=float(cloth.mean() * 100),
        cloth_a=float(a[cloth].mean()) if cloth.any() else 0,
        cloth_b=float(b[cloth].mean()) if cloth.any() else 0,
        cloth_cold=float(cold_cloth.sum() / max(cloth.sum(), 1) * 100),
        chroma=float(c.mean()),
    )


def main():
    p = argparse.ArgumentParser()
    p.add_argument('video')
    p.add_argument('--n', type=int, default=60)
    p.add_argument('--out', default=r'C:\BW2COLOR\output\variarvio.png')
    a = p.parse_args()
    probe = subprocess.run([FF.replace('ffmpeg.exe', 'ffprobe.exe'), '-v', 'error',
                            '-show_entries', 'format=duration', '-of', 'default=nw=1', a.video],
                           capture_output=True, text=True)
    dur = float(probe.stdout.strip().split('=')[1])
    times = np.linspace(2, dur - 2, a.n)
    rows, ims = [], []
    for t in times:
        r = subprocess.run([FF, '-v', 'error', '-ss', f'{t:.2f}', '-i', a.video,
                            '-frames:v', '1', '-f', 'image2pipe', '-vcodec', 'png', '-'],
                           stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        if not r.stdout:
            continue
        im = Image.open(io.BytesIO(r.stdout)).convert('RGB')
        arr = np.asarray(im, dtype=np.uint8)
        m = analyse(arr)
        m['t'] = float(t)
        rows.append(m)
        ims.append((t, im))
    for key in ['skin_cold', 'cloth_cold', 'cloth_a', 'cloth_b', 'skin_a', 'skin_b', 'chroma']:
        v = np.array([r[key] for r in rows])
        print(f'{key:12s} ka {v.mean():7.2f}  mediaani {np.median(v):7.2f}  p95 {np.percentile(v,95):7.2f}  max {v.max():7.2f}')
    # huonot ruudut: ihon kylmyys + vaatteiden kylmyys
    def score(r):
        return r['skin_cold'] + 2.0 * r['cloth_cold']
    worst = sorted(rows, key=score, reverse=True)[:12]
    best = sorted(rows, key=score)[:6]
    print('\nhuonot:', [(round(r['t']), round(r['skin_cold'], 1), round(r['cloth_cold'], 1)) for r in worst])
    sel = worst[:9] + best[:3]
    tw, th = 240, 195
    sheet = Image.new('RGB', (tw * 6, th * 2), (20, 20, 20))
    d = ImageDraw.Draw(sheet)
    for i, r in enumerate(sel):
        t = r['t']
        im = min(ims, key=lambda x: abs(x[0] - t))[1]
        x, y = (i % 6) * tw, (i // 6) * th
        sheet.paste(im.resize((tw, th - 22)), (x, y + 22))
        d.text((x + 3, y + 3), f"{int(t)//60}:{int(t)%60:02d} s{score(r):.0f}", fill=(255, 255, 0))
    sheet.save(a.out)
    print('kontaktilehti', a.out)


if __name__ == '__main__':
    main()