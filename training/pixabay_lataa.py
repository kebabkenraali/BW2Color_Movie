"""Pixabay-kuvahaku ja lataus koulutusaineistoksi (erikoistilanteet, esim. ihmiset).

HUOM lisenssi: Pixabayn nykyinen Content License ei ole sama kuin CC0/Public Domain.
Tämä lataaja tallentaa lähdetiedot ja merkitsee lisenssin muodossa
"Pixabay Content License" tiedostoon lahteet_pixabay.jsonl. Tarkista aina Pixabayn
ajantasaiset käyttöehdot ennen aineiston käyttöä mallin koulutuksessa/jakelussa,
ja päivitä projektin aineisto-/mallidokumentaatio vastaamaan todellista lisenssiä.

Vaatii Pixabay API -avaimen: ympäristömuuttuja PIXABAY_API_KEY tai --api-key.

Käyttö:
  python pixabay_lataa.py KOHDE --haku "portrait person" --enintaan 200
  python pixabay_lataa.py KOHDE --haku "market crowd people" --enintaan 500 --jarjestys latest
"""
import argparse
import io
import json
import os
import re
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path

from PIL import Image

sys.path.insert(0, str(Path(__file__).parent))
from finna_lataa import varikuva  # noqa: E402

API = "https://pixabay.com/api/"
OTSAKE = {"User-Agent": "Varita-koulutusaineisto/1.0 (open-source film colorization)"}
LISENSSI = "Pixabay Content License"
LISENSSI_URL = "https://pixabay.com/service/license-summary/"


def hae(url, yrityksia=4):
    for i in range(yrityksia):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=OTSAKE), timeout=60) as v:
                return v.read()
        except Exception:
            if i == yrityksia - 1:
                raise
            time.sleep(2 * (i + 1))


def kuvan_url(h):
    for k in ("largeImageURL", "fullHDURL", "imageURL", "webformatURL"):
        u = h.get(k)
        if u:
            return u
    return None


def main():
    p = argparse.ArgumentParser()
    p.add_argument("kohde")
    p.add_argument("--haku", required=True, help='hakusanat, esim. "portrait person face" (välilyönnillä eroteltuna)')
    p.add_argument("--api-key", default=None, help="Pixabay API -avain (oletus: $env:PIXABAY_API_KEY)")
    p.add_argument("--enintaan", type=int, default=200, help="hyväksyttyjen värikuvien enimmäismäärä")
    p.add_argument("--sivuja", type=int, default=0, help="haettavien API-sivujen yläraja (0 = kunnes enintaan täynnä/tulokset loppuvat)")
    p.add_argument("--per-sivu", type=int, default=200, help="tuloksia per sivu (Pixabay: 3-200)")
    p.add_argument("--jarjestys", choices=("popular", "latest"), default="popular")
    p.add_argument("--kategoria", default="", help="Pixabay-kategoria, esim. people, travel, buildings")
    p.add_argument("--turvallinen", choices=("true", "false"), default="true")
    p.add_argument("--kieli", default="fi", help="haun kieli (vaikuttaa hakusanojen tulkintaan)")
    a = p.parse_args()

    avain = a.api_key or os.environ.get("PIXABAY_API_KEY")
    if not avain:
        print("Virhe: anna Pixabay API -avain --api-key tai aseta $env:PIXABAY_API_KEY", file=sys.stderr)
        return 2
    per_sivu = max(3, min(200, a.per_sivu))

    kohde = Path(a.kohde)
    (kohde / "kuvat").mkdir(parents=True, exist_ok=True)
    luettelo = kohde / "lahteet_pixabay.jsonl"
    tehdyt = set()
    if luettelo.exists():
        for rivi in luettelo.read_text(encoding="utf-8").splitlines():
            if not rivi.strip():
                continue
            try:
                tehdyt.add(str(json.loads(rivi).get("id")))
            except Exception:
                pass

    ok = hyl = virhe = len([0 for _ in ()])  # 0
    ok = sum(1 for _ in luettelo.read_text(encoding="utf-8").splitlines() if _.strip()) if luettelo.exists() else 0
    sivu = 1
    print(f"Pixabay: haku={a.haku!r}, enintään {a.enintaan} värikuvaa (lisenssi: {LISENSSI})", flush=True)
    while ok < a.enintaan:
        if a.sivuja and sivu > a.sivuja:
            break
        q = {
            "key": avain, "q": a.haku, "image_type": "photo", "per_page": str(per_sivu),
            "page": str(sivu), "safesearch": a.turvallinen, "order": a.jarjestys, "lang": a.kieli,
        }
        if a.kategoria:
            q["category"] = a.kategoria
        try:
            d = json.loads(hae(API + "?" + urllib.parse.urlencode(q)))
        except Exception as e:
            print(f"sivu {sivu}: {e}", flush=True)
            virhe += 1
            break
        hits = d.get("hits") or []
        if not hits:
            print(f"sivu {sivu}: ei enempää tuloksia", flush=True)
            break
        for h in hits:
            rid = str(h.get("id"))
            if not rid or rid in tehdyt:
                continue
            url = kuvan_url(h)
            if not url:
                hyl += 1
                continue
            try:
                im = Image.open(io.BytesIO(hae(url)))
                hyva, m, _ = varikuva(im)
            except Exception:
                virhe += 1
                continue
            if not hyva:
                hyl += 1
                continue
            nimi = "pixabay_" + re.sub(r"[^A-Za-z0-9]", "_", rid)[:80] + ".jpg"
            im.convert("RGB").save(kohde / "kuvat" / nimi, quality=95)
            tieto = {
                "id": "pixabay_" + rid, "pixabay_id": h.get("id"), "tiedosto": nimi,
                "otsikko": (h.get("tags") or "")[:200], "tekija": h.get("user"),
                "kayttaja_id": h.get("user_id"), "lahde": h.get("pageURL"),
                "kuva_url": url, "lisenssi": LISENSSI, "lisenssi_url": LISENSSI_URL,
                "leveys": h.get("imageWidth"), "korkeus": h.get("imageHeight"),
                "varikkyys": round(m, 1), "haku": a.haku,
            }
            luettelo.open("a", encoding="utf-8").write(json.dumps(tieto, ensure_ascii=False) + "\n")
            tehdyt.add(rid)
            ok += 1
            time.sleep(0.1)
            if ok >= a.enintaan:
                break
        print(f"sivu {sivu}: hyväksytty {ok}, hylätty {hyl}, virheitä {virhe}", flush=True)
        sivu += 1
        if len(hits) < per_sivu:
            break
    print(f"Valmis: värikuvia {ok}, hylätty {hyl}, virheitä {virhe} -> {kohde}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
