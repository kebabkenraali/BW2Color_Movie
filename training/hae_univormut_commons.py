# -*- coding: utf-8 -*-
"""Kerää korkealaatuisia värikuvia WWII-armeija-asusteista Wikimedia Commonsista.

Vain CC0 / Public domain / CC BY (ei -SA, -NC, -ND). Tallentaa JPG:t
kansioon ja metatiedot JSONL:iin, joka sopii jatkokouluta.py:n kanssa.

Käyttö:
  python hae_univormut_commons.py --ulos C:/BW2COLOR/koulutus/kuvat_univormut \
      --meta C:/BW2COLOR/koulutus/lahteet_univormut.jsonl --max 150
"""
import argparse
import hashlib
import io
import json
import re
import time
from pathlib import Path
from urllib.parse import quote

import requests
from PIL import Image

API = "https://commons.wikimedia.org/w/api.php"
UA = "BW2ColorUniformTrainer/1.0 (educational colorization research; contact: local)"
SALLITUT = {"CC0", "CC0 1.0", "PUBLIC DOMAIN", "PD", "PDM",
            "CC BY 1.0", "CC BY 2.0", "CC BY 2.5", "CC BY 3.0", "CC BY 4.0"}

HAUT = [
    "WWII military uniform grey",
    "World War II army uniform color",
    "Wehrmacht uniform grey photograph",
    "Finnish army uniform 1940s",
    "Finnish soldier World War II uniform",
    "M36 Finnish army uniform",
    "WW2 infantry uniform museum",
    "World War II uniform reenactment",
    "WWII soldiers color photograph uniform",
    "1940s army uniform khaki",
    "Wehrmacht uniforms museum display",
    "Finnish military museum World War II uniform",
    "Soviet WWII army uniform",
    "US Army World War II uniform",
    "British Army WWII uniform",
]


def __hae_kuvat(haku, max_per, sessio):
    """Palauta listan imageinfo-tietoja yhdelle haulle."""
    params = {
        "action": "query", "format": "json", "generator": "search",
        "gsrsearch": haku + " filetype:bitmap", "gsrnamespace": 6,
        "gsrlimit": 50, "prop": "imageinfo",
        "iiprop": "url|extmetadata|size|mime", "iiurlwidth": 1200,
    }
    try:
        r = sessio.get(API, params=params, timeout=40)
        r.raise_for_status()
        data = r.json()
    except Exception as e:
        print(f"  haku '{haku}' epäonnistui: {e}")
        return []
    out = []
    for p in data.get("query", {}).get("pages", {}).values():
        ii = (p.get("imageinfo") or [{}])[0]
        em = ii.get("extmetadata", {})
        lic = em.get("LicenseShortName", {}).get("value", "") or ""
        licurl = em.get("LicenseUrl", {}).get("value", "") or ""
        if lic.strip().upper() not in SALLITUT:
            continue
        if ii.get("mime") not in ("image/jpeg", "image/png"):
            continue
        w, h = ii.get("width", 0), ii.get("height", 0)
        if w < 700 or h < 500 or w / max(h, 1) > 2.6 or h / max(w, 1) > 2.0:
            continue
        url = ii.get("thumburl") or ii.get("url")
        if not url:
            continue
        out.append({
            "id": p.get("title", ""),
            "url": url,
            "sivu": ii.get("descriptionurl", ""),
            "otsikko": re.sub(r"<[^>]+>", "", em.get("ObjectName", {}).get("value", p.get("title", ""))),
            "tekija": re.sub(r"<[^>]+>", "", em.get("Artist", {}).get("value", "")),
            "vuosi": re.sub(r"<[^>]+>", "", em.get("DateTimeOriginal", {}).get("value", ""))[:10],
            "lisenssi": lic, "lisenssi_url": licurl,
            "haku": haku, "w": w, "h": h,
        })
    return out[:max_per]


def __kelvollinen(im):
    """Hylkää mustavalkoiset, vinot, tyhjät ja liian yksitoikkoiset kuvat."""
    import numpy as np
    a = np.asarray(im.convert("RGB").resize((160, 120)), dtype=np.float32)
    ka = a.mean(axis=(0, 1))
    ero = float(np.abs(ka - ka.mean()).mean())
    if ero < 1.5:            # lähes harmaa = mustavalkoinen
        return False
    lum = a.mean(axis=2)
    if lum.std() < 18:       # lähes tasainen
        return False
    # liian suuri yksivärinen alue (esim. esittelytaulu, jossa paljon taustaa)
    if float((lum > 248).mean()) > 0.45 or float((lum < 8).mean()) > 0.45:
        return False
    return True


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--ulos", required=True)
    p.add_argument("--meta", required=True)
    p.add_argument("--max", type=int, default=150)
    p.add_argument("--per-haku", type=int, default=30)
    args = p.parse_args()

    kuvat = Path(args.ulos)
    kuvat.mkdir(parents=True, exist_ok=True)
    meta = Path(args.meta)
    vanhat = []
    if meta.exists():
        vanhat = [json.loads(x) for x in meta.read_text(encoding="utf-8").splitlines() if x.strip()]
    olemassa = {r.get("tiedosto") for r in vanhat}
    sessio = requests.Session()
    sessio.headers.update({"User-Agent": UA})

    n = 0
    naytyt = []
    for haku in HAUT:
        if n >= args.max:
            break
        tulokset = __hae_kuvat(haku, args.per_haku, sessio)
        print(f"{haku}: {len(tulokset)} ehdokasta")
        for r in tulokset:
            if n >= args.max:
                break
            try:
                resp = sessio.get(r["url"], timeout=45)
                resp.raise_for_status()
                im = Image.open(io.BytesIO(resp.content)).convert("RGB")
            except Exception as e:
                print(f"  lataus epäonnistui: {e}")
                continue
            if not __kelvollinen(im):
                continue
            # rajaa koko: enintään 1400 px pisin sivu, säilytä laatu
            im.thumbnail((1400, 1400), Image.LANCZOS)
            digest = hashlib.sha1(im.tobytes()).hexdigest()[:12]
            nimi = f"univormu_{digest}.jpg"
            if nimi in olemassa:
                continue
            olemassa.add(nimi)
            polku = kuvat / nimi
            im.save(polku, "JPEG", quality=92, subsampling=0)
            tietue = dict(r)
            tietue["tiedosto"] = nimi
            tietue["sha256"] = hashlib.sha256(polku.read_bytes()).hexdigest()
            tietue["tila"] = "odottaa_kasitarkistusta"
            tietue["kuvaluokka"] = ""
            tietue["koulutuskaytto"] = False
            tietue["mallijulkaisu_sallittu"] = False
            tietue["oikeudet_tarkistettu"] = False
            tietue["sisalto_tarkistettu"] = False
            tietue["polku"] = str(polku)
            vanhat.append({k: v for k, v in tietue.items() if k != "polku"})
            naytyt.append((nimi, r["lisenssi"], r["otsikko"][:60]))
            n += 1
            time.sleep(0.25)
    with meta.open("w", encoding="utf-8") as fh:
        for rec in vanhat:
            fh.write(json.dumps(rec, ensure_ascii=False) + "\n")
    print(f"\nvalmis: {n} uutta kuvaa -> {kuvat}")
    for nimi, lic, ots in naytyt[:15]:
        print(f"  {nimi}  [{lic}] {ots}")
    if n:
        import numpy as np
        ls = [float(x["w"]) for x in vanhat[-n:]]
        print("keskimääräinen lähdeleveys", int(np.mean(ls)))


if __name__ == "__main__":
    main()