# -*- coding: utf-8 -*-
"""Vertaa kahta kebabkenraali-painoa pidetyssä univormu-validointisarjassa.

Käyttö:
  python arvioi_univormut.py VANHA.pt UUSI.pt KANSIO
"""
import json
import sys
from pathlib import Path

# kouluta_kebabkenraali.py parses args at import time -> neutralize
_argv = sys.argv
sys.argv = [sys.argv[0], '--aineisto', 'dummy', '--pohja', 'dummy', '--ulos', 'dummy']
sys.path.insert(0, r'C:\BW2COLOR\koulutus\tyokalut')
from kouluta_kebabkenraali import Malli  # noqa: E402
sys.argv = _argv

import numpy as np
import torch
from PIL import Image
from skimage import color as skcolor


def lataa(polku):
    m = Malli()
    sd = torch.load(polku, map_location='cpu', weights_only=True)
    m.load_state_dict(sd, strict=False)
    return m.eval()


def arvioi(m, tiedostot):
    m.eval()
    err, n, kout, kgt = 0.0, 0, 0.0, 0.0
    with torch.no_grad():
        for p in tiedostot:
            im = Image.open(p).convert('RGB').resize((224, 224), Image.LANCZOS)
            a = np.asarray(im, dtype=np.float32) / 255.0
            lab = skcolor.rgb2lab(a)
            x = torch.from_numpy((lab[:, :, 0] / 50.0 - 1.0).astype(np.float32)).unsqueeze(0).unsqueeze(0)
            gt = torch.from_numpy(lab[:, :, 1:3].astype(np.float32)).permute(2, 0, 1).unsqueeze(0)
            ab = m(x)[0] * 110.0
            err += torch.abs(ab - gt).mean().item()
            kout += torch.hypot(ab[0, 0], ab[0, 1]).mean().item()
            kgt += torch.hypot(gt[0, 0], gt[0, 1]).mean().item()
            n += 1
    return err / max(n, 1), kout / max(kgt, 1e-6)


def main():
    vanha, uusi, kansio = sys.argv[1], sys.argv[2], Path(sys.argv[3])
    tiedostot = sorted(kansio.rglob('*.jpg'))
    print(f'{len(tiedostot)} validointikuvaa')
    mv, mu = lataa(vanha), lataa(uusi)
    ev, kv = arvioi(mv, tiedostot)
    eu, ku = arvioi(mu, tiedostot)
    print(f'vanha: ab-L1 {ev:.4f}, kroma-suhde {kv:.3f}')
    print(f'uusi:  ab-L1 {eu:.4f}, kroma-suhde {ku:.3f}')
    print(f'muutos: ab-L1 {(eu-ev)/ev*100:+.1f} %, kroma {(ku-kv)/kv*100:+.1f} %')


if __name__ == '__main__':
    main()