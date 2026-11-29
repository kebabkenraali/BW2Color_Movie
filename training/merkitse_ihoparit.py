# -*- coding: utf-8 -*-
"""Merkitse korjausmallin koulutusdataa: väärä iho/univormu -> kohtausankkuri.

Lukee väritetyn videon, jakaa sen kohtauksiin ja etsii ruudut, joissa iho tai
univormu poikkeaa kohtauksen alussa tallennetusta ankkurista. Tuloste on
yhteensopiva korjausmalli_kouluta.py:n npz-muodon kanssa.

Käyttö:
  python merkitse_ihoparit.py VIDEO --ulos KANSIO --classes iho,univormu --max 200

HUOM: ankkuri on pseudo-GT (itse tuotettu tavoite), ei ihmisen merkitsemä
totuus. Käytä täydentämään oikeaa koulutusdataa, älä korvaamaan sitä.
"""
import argparse
import json
from pathlib import Path

import cv2
import numpy as np

LUOKAT = {
    "iho": dict(hue=(20, 80), chroma=(5, 55), luma=(20, 95), max_delta=9.0),
    "univormu": dict(hue=(0, 195), chroma=(2, 22), luma=(15, 88), max_delta=8.0),
    "taivas": dict(hue=(195, 290), chroma=(4, 60), luma=(45, 100), max_delta=10.0),
}


def maski(lab, nimi):
    """Palauta pehmeä luokkamaski (0..1) OpenCV Lab -kuvasta."""
    c = LUOKAT[nimi]
    L, A, B = lab[:, :, 0], lab[:, :, 1].astype(np.float32) - 128, lab[:, :, 2].astype(np.float32) - 128
    hue = (np.degrees(np.arctan2(B, A)) + 360) % 360
    chroma = np.hypot(A, B)
    h0, h1 = c["hue"]
    if h1 - h0 >= 359:
        hue_m = np.ones_like(hue)
    else:
        hue_m = np.clip((np.minimum(hue - h0, h1 - hue) / 12.0) + 0.5, 0, 1)
    c0, c1 = c["chroma"]
    chroma_m = np.clip((np.minimum(chroma - c0, c1 - chroma) / 4.0) + 0.5, 0, 1)
    l0, l1 = c["luma"]
    luma_m = np.clip((np.minimum(L - l0, l1 - L) / 8.0) + 0.5, 0, 1)
    if nimi == "univormu":
        hue_m = np.maximum(hue_m, np.clip((np.minimum(hue - 290, 360 - hue) / 12.0) + 0.5, 0, 1))
    return (hue_m * chroma_m * luma_m).astype(np.float32)


def laaja(m, n=21):
    """Laajenna maskia, jotta vääränvärinen läikkä tulee mukaan."""
    k = cv2.blur(m, (n, n)) * n
    return np.clip(k, 0, 1)


def kohtausrajat(cap, kynnys=0.35):
    """Yksinkertainen histogrammipohjainen kohtausjakaja."""
    rajat = [0]
    ed = None
    i = 0
    while True:
        ok, frame = cap.read()
        if not ok:
            break
        gray = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
        h = cv2.calcHist([gray], [0], None, [32], [0, 256]).ravel()
        h /= max(h.sum(), 1)
        if ed is not None:
            d = 0.5 * np.abs(h - ed).sum()
            if d > kynnys:
                rajat.append(i)
        ed = h
        i += 1
    rajat.append(i)
    cap.set(cv2.CAP_PROP_POS_FRAMES, 0)
    return rajat


def main():
    p = argparse.ArgumentParser()
    p.add_argument("video")
    p.add_argument("--ulos", required=True)
    p.add_argument("--classes", default="iho,univormu")
    p.add_argument("--samples", type=int, default=12, help="ankkuriruutua/kohtaus")
    p.add_argument("--every", type=int, default=25, help="tarkistusväli ruuduissa")
    p.add_argument("--max", type=int, default=200)
    p.add_argument("--patch", type=int, default=256)
    p.add_argument("--kynnys", type=float, default=4.0)
    a = p.parse_args()

    ulos = Path(a.ulos)
    (ulos / "npz").mkdir(parents=True, exist_ok=True)
    luokat = [x.strip() for x in a.classes.split(",") if x.strip() in LUOKAT]
    cap = cv2.VideoCapture(a.video)
    if not cap.isOpened():
        raise SystemExit(f"Ei voida avata: {a.video}")
    fps = cap.get(cv2.CAP_PROP_FPS) or 25.0
    rajat = kohtausrajat(cap)
    print(f"{len(rajat) - 1} kohtausta, {fps:.2f} fps")

    manifest = []
    n = 0
    for sc in range(len(rajat) - 1):
        alku, loppu = rajat[sc], rajat[sc + 1]
        if loppu - alku < a.samples + a.every:
            continue
        # 1) ankkuri: ensimmäiset --samples ruutua, luokkien mediaani
        ankkuri = {}
        cap.set(cv2.CAP_PROP_POS_FRAMES, alku)
        for j in range(a.samples):
            ok, frame = cap.read()
            if not ok:
                break
            lab = cv2.cvtColor(frame, cv2.COLOR_BGR2LAB).astype(np.float32)
            for nimi in luokat:
                m = maski(lab, nimi)
                if m.sum() < 0.002 * m.size:
                    continue
                ab = lab[:, :, 1:3] - 128
                vals = ab[m > 0.5]
                if len(vals) == 0:
                    continue
                med = np.median(vals, axis=0)
                prev = ankkuri.get(nimi)
                ankkuri[nimi] = med if prev is None else 0.8 * prev + 0.2 * med
        if not ankkuri:
            continue
        # 2) etsi poikkeavat ruudut
        for f in range(alku + a.samples, loppu, a.every):
            cap.set(cv2.CAP_PROP_POS_FRAMES, f)
            ok, frame = cap.read()
            if not ok:
                break
            lab = cv2.cvtColor(frame, cv2.COLOR_BGR2LAB).astype(np.float32)
            ab = lab[:, :, 1:3] - 128
            L = lab[:, :, 0]
            h, w = L.shape
            for nimi in luokat:
                tavoite = ankkuri[nimi]
                m = laaja(maski(lab, nimi))
                poikkeama = np.hypot(ab[:, :, 0] - tavoite[0], ab[:, :, 1] - tavoite[1]) * m
                if poikkeama.max() < a.kynnys:
                    continue
                # valitse poikkeaman painopiste
                yy, xx = np.unravel_index(np.argmax(cv2.blur(poikkeama, (33, 33))), poikkeama.shape)
                x0 = max(0, min(w - a.patch, xx - a.patch // 2))
                y0 = max(0, min(h - a.patch, yy - a.patch // 2))
                Lp = L[y0:y0 + a.patch, x0:x0 + a.patch]
                ap = ab[y0:y0 + a.patch, x0:x0 + a.patch]
                tp = np.zeros_like(ap)
                tp[:, :, 0] = tavoite[0]
                tp[:, :, 1] = tavoite[1]
                # vain luokan alueella; muualla tavoite = nykyinen (ei korjausta)
                mp = m[y0:y0 + a.patch, x0:x0 + a.patch]
                tp = ap * (1 - mp[:, :, None]) + tp * mp[:, :, None]
                dev = float(poikkeama[yy, xx])
                np.savez_compressed(
                    ulos / "npz" / f"{n:05d}.npz",
                    L=np.round(Lp / 2.5).astype(np.uint8),
                    ab=np.clip(np.round(tp), -127, 127).astype(np.int8),
                    ennuste=np.clip(np.round(ap), -127, 127).astype(np.int8),
                )
                manifest.append(dict(tiedosto=f"npz/{n:05d}.npz", aika=round(f / fps, 2),
                                     luokka=nimi, poikkeama=round(dev, 2), x=int(x0), y=int(y0)))
                n += 1
                if n >= a.max:
                    break
            if n >= a.max:
                break
        if n >= a.max:
            break
    cap.release()
    (ulos / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"valmis: {n} paria -> {ulos}")
    if manifest:
        for nimi in luokat:
            v = [x["poikkeama"] for x in manifest if x["luokka"] == nimi]
            if v:
                print(f"  {nimi}: {len(v)} paria, keskipoikkeama {np.mean(v):.1f} Lab")


if __name__ == "__main__":
    main()