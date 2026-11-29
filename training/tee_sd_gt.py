# -*- coding: utf-8 -*-
"""Luo koulutusaineistosta versio, jossa GT on SD-paletilla.

Syy: oppiva korjausmalli oppi vetämään värit kohti raakaa CC0/PD-väriä,
mutta meidän putki tuottaa SD-palettia (siirto 0,5). Kun GT on samalla
paletilla kuin putken tulos, malli oppi korjaamaan oikeita virheitä.

Toteuttaa Rustin `siirra_tilastoon` (vari.rs:265) logiikan:
5 kirkkauskaistaa [15,35,55,75,92], sigma 12, affiininen a/b-siirto
keskiarvon ja keskihajonnan mukaan, voima 0.5.
"""
import glob
from pathlib import Path

import cv2
import numpy as np

LAHDE = Path(r"C:\BW2COLOR\natiivi\aineisto\korjaus")
KOHDE = Path(r"C:\BW2COLOR\natiivi\aineisto\korjaus_sd")
REF = r"C:\BW2COLOR\Varita\sd_paletti_referenssi.png"
KAISTAT = np.array([15.0, 35.0, 55.0, 75.0, 92.0], dtype=np.float32)
SIGMA = 12.0
VOIMA = 0.5


def kaistapainot(l):
    w = np.exp(-0.5 * ((l[..., None] - KAISTAT) / SIGMA) ** 2)
    return w / np.maximum(w.sum(-1, keepdims=True), 1e-6)


def tilasto(L, ab):
    """5 x (ka, haj) 0-keskisessä a/b:ssä."""
    w = kaistapainot(L)
    ka = np.zeros((5, 2), np.float32)
    haj = np.ones((5, 2), np.float32)
    vari = np.hypot(ab[0], ab[1]) > 3.0
    for k in range(5):
        wk = w[..., k] * vari
        s = wk.sum()
        if s < 1e-6:
            continue
        for c in range(2):
            m = (wk * ab[c]).sum() / s
            ka[k, c] = m
            haj[k, c] = max(np.sqrt((wk * (ab[c] - m) ** 2).sum() / s), 1.0)
    return ka, haj


def siirra(L, ab, lahde, kohde):
    ka_l, haj_l = lahde
    ka_k, haj_k = kohde
    skaala = np.clip(haj_k / np.maximum(haj_l, 1e-6), 0.4, 2.5)
    w = kaistapainot(L)
    out = ab.copy()
    for c in range(2):
        uusi = np.zeros_like(ab[c])
        for k in range(5):
            uusi += w[..., k] * ((ab[c] - ka_l[k, c]) * skaala[k, c] + ka_k[k, c])
        out[c] = (1 - VOIMA) * ab[c] + VOIMA * uusi
    return out


def main():
    KOHDE.mkdir(parents=True, exist_ok=True)
    img = cv2.imread(REF)
    lab = cv2.cvtColor(img, cv2.COLOR_BGR2LAB).astype(np.float32)
    L_ref = lab[..., 0] / 255.0 * 100.0
    ab_ref = np.stack([lab[..., 1] - 128.0, lab[..., 2] - 128.0])
    kohde = tilasto(L_ref, ab_ref)
    print("SD-kohdepaletti:", np.round(kohde[0], 1).tolist())

    tiedostot = sorted(glob.glob(str(LAHDE / "*.npz")))
    for i, f in enumerate(tiedostot):
        d = np.load(f)
        L = d["L"].astype(np.float32) / 2.5
        ab = d["ab"].astype(np.float32)
        ennuste = d["ennuste"].astype(np.float32)
        gt_sd = siirra(L, ab, tilasto(L, ab), kohde)
        np.savez_compressed(KOHDE / Path(f).name,
                            L=d["L"], ab=np.clip(np.round(gt_sd), -127, 127).astype(np.int8),
                            ennuste=ennuste)
        if (i + 1) % 100 == 0:
            print(f"{i+1}/{len(tiedostot)}", flush=True)
    print(f"valmis: {len(tiedostot)} näytettä -> {KOHDE}")


if __name__ == "__main__":
    main()
