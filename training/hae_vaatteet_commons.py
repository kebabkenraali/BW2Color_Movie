# -*- coding: utf-8 -*-
"""Kerää vaatteita ja sotilasunivormuja Wikimedia Commonsista (CC0/PD/CC BY)."""
import argparse
import hashlib
import io
import json
import re
import time
from pathlib import Path

import requests
from PIL import Image

API = "https://commons.wikimedia.org/w/api.php"
UA = "BW2ColorClothingTrainer/1.0 (educational colorization research)"
SALLITUT = {"CC0", "CC0 1.0", "PUBLIC DOMAIN", "PD", "PDM",
            "CC BY 1.0", "CC BY 2.0", "CC BY 2.5", "CC BY 3.0", "CC BY 4.0"}

TERMIT = [
    "military uniform", "army uniform", "soldier coat", "greatcoat",
    "trench coat", "overcoat", "winter coat", "work jacket",
    "denim jacket", "suit jacket", "vintage clothing", "historical costume",
    "naval uniform", "police uniform", "firefighter uniform",
    "Finnish army uniform", "WWII uniform", "uniform reenactment",
    "wool coat", "leather jacket", "military greatcoat", "khaki uniform",
]


def hae(haku, sessio, max_n=30):
    q = {"action": "query", "format": "json", "generator": "search",
         "gsrsearch": haku + " filetype:bitmap", "gsrnamespace": 6,
         "gsrlimit": 50, "prop": "imageinfo",
         "iiprop": "url|extmetadata|size|mime", "iiurlwidth": 1200}
    try:
        d = sessio.get(API, params=q, timeout=40).json()
    except Exception as e:
        print('  hakuvirhe', e)
        return []
    out = []
    for p in d.get('query', {}).get('pages', {}).values():
        ii = (p.get('imageinfo') or [{}])[0]
        em = ii.get('extmetadata', {})
        lic = em.get('LicenseShortName', {}).get('value', '')
        if lic.strip().upper() not in SALLITUT:
            continue
        if ii.get('mime') not in ('image/jpeg', 'image/png'):
            continue
        w, h = ii.get('width', 0), ii.get('height', 0)
        if w < 700 or h < 500 or w / max(h, 1) > 2.6 or h / max(w, 1) > 2.0:
            continue
        url = ii.get('thumburl') or ii.get('url')
        if not url:
            continue
        out.append(dict(id=p.get('title', ''), url=url,
                        sivu=ii.get('descriptionurl', ''),
                        otsikko=re.sub(r'<[^>]+>', '', em.get('ObjectName', {}).get('value', p.get('title', ''))),
                        tekija=re.sub(r'<[^>]+>', '', em.get('Artist', {}).get('value', '')),
                        vuosi=re.sub(r'<[^>]+>', '', em.get('DateTimeOriginal', {}).get('value', ''))[:10],
                        lisenssi=lic, lisenssi_url=em.get('LicenseUrl', {}).get('value', ''),
                        haku=haku, w=w, h=h))
    return out[:max_n]


def hyva(im):
    import numpy as np
    import cv2
    a = np.asarray(im.convert('RGB').resize((160, 160)), dtype=np.uint8)
    hsv = cv2.cvtColor(a, cv2.COLOR_RGB2HSV)
    sat = hsv[:, :, 1].astype(np.float32) / 255
    lum = cv2.cvtColor(a, cv2.COLOR_RGB2GRAY).astype(np.float32)
    ka = a.astype(np.float32).mean(axis=(0, 1))
    if float((sat > 0.12).mean()) < 0.16 or float(np.abs(ka - ka.mean()).mean()) < 2.0:
        return False
    border = np.concatenate([lum[:8].ravel(), lum[-8:].ravel(), lum[:, :8].ravel(), lum[:, -8:].ravel()])
    if float((border > 238).mean()) > 0.35:
        return False
    return True


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--ulos', default=r'C:\BW2COLOR\koulutus\kuvat_vaatteet')
    p.add_argument('--meta', default=r'C:\BW2COLOR\koulutus\lahteet_vaatteet.jsonl')
    p.add_argument('--max', type=int, default=200)
    p.add_argument('--per-haku', type=int, default=25)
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
            nimi = f'vaate_{digest}.jpg'
            if nimi in seen:
                continue
            seen.add(nimi)
            im.save(out / nimi, 'JPEG', quality=92, subsampling=0)
            r['tiedosto'] = nimi
            r['sha256'] = hashlib.sha256((out / nimi).read_bytes()).hexdigest()
            r['tila'] = 'odottaa_kasitarkistusta'
            r['kuvaluokka'] = ''
            r['koulutuskaytto'] = False
            r['mallijulkaisu_sallittu'] = False
            r['oikeudet_tarkistettu'] = False
            r['sisalto_tarkistettu'] = False
            old.append(r)
            n += 1
            time.sleep(0.4)
        print(term, '->', n)
    with meta.open('w', encoding='utf-8') as f:
        for r in old:
            f.write(json.dumps(r, ensure_ascii=False) + '\n')
    print('valmis', n, 'kuvaa ->', out)


if __name__ == '__main__':
    main()