# -*- coding: utf-8 -*-
"""Hae aikakauden värikuvia (1930-1960) Wikimedia Commonsista koulutukseen.

Vain CC0 / Public domain / CC BY (ei -SA/-NC/-ND). Suodattaa värikuvat
ja hyvän laadun. Lähteet: LOC Kodachrome, WWII color, autochrome, Agfacolor.
"""
import argparse
import hashlib
import io
import json
import re
import time
from pathlib import Path

import cv2
import numpy as np
import requests
from PIL import Image

API = 'https://commons.wikimedia.org/w/api.php'
UA = 'BW2ColorPeriodTrainer/1.0 (educational colorization research)'
SALLITUT = re.compile(r'^(cc0|public domain|pd-|cc by [1-4]\.0)$', re.I)
KIELLETYT = re.compile(r'(nc|nd|sa|non-commercial|no derivative|share.?alike)', re.I)

TERMIT = [
    'Kodachrome 1940 photograph', 'Kodachrome 1950 photograph',
    'color photograph 1940 uniform', '1940s color film still',
    '1950s colour photograph street', 'WWII color photograph uniform',
    'autochrome portrait color', 'Agfacolor photograph 1940',
    '1870 1900 autochrome portrait', 'colour photograph 1930 street',
]


def hae(haku, s, max_n=30):
    q = {'action': 'query', 'format': 'json', 'generator': 'search',
         'gsrsearch': haku + ' filetype:bitmap', 'gsrnamespace': 6,
         'gsrlimit': 50, 'prop': 'imageinfo',
         'iiprop': 'url|extmetadata|size|mime', 'iiurlwidth': 1200}
    try:
        d = s.get(API, params=q, timeout=40).json()
    except Exception as e:
        print('  hakuvirhe', e)
        return []
    out = []
    for p in d.get('query', {}).get('pages', {}).values():
        ii = (p.get('imageinfo') or [{}])[0]
        em = ii.get('extmetadata', {})
        lic = em.get('LicenseShortName', {}).get('value', '')
        if KIELLETYT.search(lic) or not SALLITUT.match(lic.strip()):
            continue
        if ii.get('mime') not in ('image/jpeg', 'image/png'):
            continue
        w, h = ii.get('width', 0), ii.get('height', 0)
        if w < 600 or h < 450 or w / max(h, 1) > 2.6 or h / max(w, 1) > 2.0:
            continue
        url = ii.get('thumburl') or ii.get('url')
        if not url:
            continue
        out.append(dict(id=p.get('title', ''), url=url, sivu=ii.get('descriptionurl', ''),
                        otsikko=re.sub(r'<[^>]+>', '', em.get('ObjectName', {}).get('value', p.get('title', ''))),
                        tekija=re.sub(r'<[^>]+>', '', em.get('Artist', {}).get('value', '')),
                        vuosi=re.sub(r'<[^>]+>', '', em.get('DateTimeOriginal', {}).get('value', ''))[:10],
                        lisenssi=lic, lisenssi_url=em.get('LicenseUrl', {}).get('value', ''),
                        haku=haku, w=w, h=h))
    return out[:max_n]


def hyva(im):
    a = np.asarray(im.convert('RGB').resize((160, 160)), dtype=np.uint8)
    lab = cv2.cvtColor(a, cv2.COLOR_RGB2LAB).astype(np.float32)
    ab = lab[:, :, 1:3] - 128
    # värikkyys: Hasler-Süsstrunk
    r, g, b = a[:, :, 0].astype(np.float32), a[:, :, 1].astype(np.float32), a[:, :, 2].astype(np.float32)
    rg, yb = r - g, 0.5 * (r + g) - b
    m = np.sqrt(rg.std() ** 2 + yb.std() ** 2) + 0.3 * np.sqrt(rg.mean() ** 2 + yb.mean() ** 2)
    e = np.linalg.eigvalsh(np.cov((ab.reshape(-1, 2) - ab.reshape(-1, 2).mean(0)).T))
    pieni = np.sqrt(max(e[0], 0))
    if m < 12.0 or pieni < 3.0:
        return False
    lum = cv2.cvtColor(a, cv2.COLOR_RGB2GRAY).astype(np.float32)
    if lum.std() < 18:
        return False
    border = np.concatenate([lum[:8].ravel(), lum[-8:].ravel(), lum[:, :8].ravel(), lum[:, -8:].ravel()])
    if float((border > 238).mean()) > 0.35:
        return False
    return True


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--ulos', default=r'C:\BW2COLOR\koulutus\kuvat_aikakausi')
    p.add_argument('--meta', default=r'C:\BW2COLOR\koulutus\lahteet_aikakausi.jsonl')
    p.add_argument('--max', type=int, default=250)
    p.add_argument('--per-haku', type=int, default=30)
    a = p.parse_args()
    out = Path(a.ulos)
    out.mkdir(parents=True, exist_ok=True)
    meta = Path(a.meta)
    old = [json.loads(x) for x in meta.read_text(encoding='utf-8').splitlines() if x.strip()] if meta.exists() else []
    seen = {r['tiedosto'] for r in old}
    s = requests.Session()
    s.headers.update({'User-Agent': UA})
    n = 0
    for term in TERMIT:
        if n >= a.max:
            break
        for r in hae(term, s, a.per_haku):
            if n >= a.max:
                break
            try:
                resp = s.get(r['url'], timeout=45)
                resp.raise_for_status()
                im = Image.open(io.BytesIO(resp.content)).convert('RGB')
            except Exception:
                continue
            if not hyva(im):
                continue
            im.thumbnail((1200, 1200), Image.LANCZOS)
            digest = hashlib.sha1(im.tobytes()).hexdigest()[:12]
            nimi = f'aika_{digest}.jpg'
            if nimi in seen:
                continue
            seen.add(nimi)
            im.save(out / nimi, 'JPEG', quality=92, subsampling=0)
            r['tiedosto'] = nimi
            old.append(r)
            n += 1
            time.sleep(0.25)
        print(term, '->', n, flush=True)
    with meta.open('w', encoding='utf-8') as f:
        for r in old:
            f.write(json.dumps(r, ensure_ascii=False) + '\n')
    print('valmis', n, 'kuvaa ->', out)


if __name__ == '__main__':
    main()