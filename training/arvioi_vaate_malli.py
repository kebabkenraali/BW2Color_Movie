# -*- coding: utf-8 -*-
"""Vertaa kahta DDColor-painoa pidetyssä vaate/univormu-aineistossa.

Käyttö:
  python arvioi_vaate_malli.py VANHA.pt UUSI.pt KANSIO
"""
import random
import sys
from pathlib import Path

import numpy as np
import torch
from PIL import Image

_argv = sys.argv
sys.argv = [_argv[0], '--aineisto', 'dummy', '--painot', 'dummy', '--ulos', 'dummy']
sys.path.insert(0, str(Path(__file__).resolve().parent))
from jatkokouluta import (TYYLEJA, aja, lab2rgb, lisaa_tyyli,  # noqa: E402
                          lataa_painot, mustavalkofilmi, tuo_ddcolor)
sys.argv = _argv

import torch.nn.functional as F  # noqa: E402
from skimage import color as skcolor  # noqa: E402


def lataa(polku, DDColor):
    g = DDColor(encoder_name='convnext-l', decoder_name='MultiScaleColorDecoder',
                input_size=(512, 512), num_output_channels=2, last_norm='Spectral',
                do_normalize=False, num_queries=100, num_scales=3, dec_layers=9)
    lisaa_tyyli(g)
    lataa_painot(g, polku)
    return g.eval()


def arvioi(g, tiedostot, laite):
    summat = {nimi: [0, 0.0, 0.0, 0.0] for nimi in ('kaikki', 'vaatteet', 'univormut')}
    with torch.no_grad(), torch.autocast('cuda', dtype=torch.bfloat16):
        for p in tiedostot:
            im = Image.open(p).convert('RGB').resize((256, 256), Image.LANCZOS)
            rgb = np.asarray(im, dtype=np.float32) / 255.0
            lab = skcolor.rgb2lab(rgb)
            gt = torch.from_numpy(lab[:, :, 1:3].astype(np.float32)).permute(2, 0, 1).unsqueeze(0) / 110.0
            L = torch.from_numpy(lab[:, :, 0:1].astype(np.float32)).permute(2, 0, 1).unsqueeze(0) / 50.0 - 1.0
            gray = mustavalkofilmi(rgb, random.Random(0))
            gl = skcolor.rgb2lab(np.repeat(gray[..., None], 3, 2))[..., :1]
            glt = torch.from_numpy(gl.astype(np.float32)).permute(2, 0, 1).unsqueeze(0)
            x = lab2rgb(torch.cat([glt, torch.zeros_like(gt)], 1)).to(laite)
            ty = F.one_hot(torch.tensor([0]), TYYLEJA).float().to(laite)
            o = aja(g, x, ty).float().cpu()
            nimet = ['kaikki']
            if p.name.startswith('vaate_'):
                nimet.append('vaatteet')
            elif p.name.startswith('uni_'):
                nimet.append('univormut')
            for nimi in nimet:
                s = summat[nimi]
                s[0] += 1
                s[1] += (o - gt).abs().mean().item()
                s[2] += torch.hypot(o[:, 0], o[:, 1]).mean().item()
                s[3] += torch.hypot(gt[:, 0], gt[:, 1]).mean().item()
    return {nimi: {'n': s[0], 'ab_l1': s[1] / max(s[0], 1),
                   'kroma': s[2] / max(s[3], 1e-6)}
            for nimi, s in summat.items()}


def main():
    vanha, uusi, kansio = sys.argv[1], sys.argv[2], Path(sys.argv[3])
    tiedostot = sorted(kansio.glob('*.jpg'))
    print(len(tiedostot), 'validointikuvaa', flush=True)
    DDColor, _, _ = tuo_ddcolor()
    laite = torch.device('cuda')
    mv, mu = lataa(vanha, DDColor).to(laite), lataa(uusi, DDColor).to(laite)
    vanha_m = arvioi(mv, tiedostot, laite)
    uusi_m = arvioi(mu, tiedostot, laite)
    ev, kv = vanha_m['kaikki']['ab_l1'], vanha_m['kaikki']['kroma']
    eu, ku = uusi_m['kaikki']['ab_l1'], uusi_m['kaikki']['kroma']
    print(f'vanha: ab-L1 {ev:.4f}, kroma {kv:.3f}', flush=True)
    print(f'uusi:  ab-L1 {eu:.4f}, kroma {ku:.3f}', flush=True)
    print(f'muutos: ab-L1 {(eu - ev) / ev * 100:+.1f} %, kroma {(ku - kv) / kv * 100:+.1f} %', flush=True)
    for nimi in ('vaatteet', 'univormut'):
        e, u = vanha_m[nimi], uusi_m[nimi]
        if not e['n']:
            continue
        print(f"{nimi} ({e['n']} kuvaa): ab-L1 {e['ab_l1']:.4f} -> {u['ab_l1']:.4f} "
              f"({(u['ab_l1'] - e['ab_l1']) / e['ab_l1'] * 100:+.1f} %), "
              f"kroma {e['kroma']:.3f} -> {u['kroma']:.3f} "
              f"({(u['kroma'] - e['kroma']) / e['kroma'] * 100:+.1f} %)", flush=True)


if __name__ == '__main__':
    main()