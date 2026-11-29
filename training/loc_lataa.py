"""Library of Congressin vapaiden historiallisten ihmis- ja rantakuvien lataaja.

Vain Free to Use -haun tuloksia käytetään. Jokaisen kuvan oikeustieto tallennetaan
lahteet_loc.jsonl-tiedostoon. Kuvia käytetään väritysmallin aineistona vain, jos ne
ovat aidosti värillisiä; mustavalkoiset kuvat hylätään.

Käyttö:
  python loc_lataa.py KOHDE --haku "beach swimming" --alku 1945 --loppu 1990 --enintaan 100
"""
import argparse
import io
import json
import re
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path

from PIL import Image

sys.path.insert(0, str(Path(__file__).parent))
from finna_lataa import varikuva  # noqa: E402

API = "https://www.loc.gov/pictures/"
HEADERS = {"User-Agent": "Varita-koulutusaineisto/1.0 (open-source film colorization)"}


def hae(url, yrityksia=4):
    for i in range(yrityksia):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=HEADERS), timeout=60) as r:
                return r.read()
        except Exception:
            if i == yrityksia - 1:
                raise
            time.sleep(2 * (i + 1))


def teksti(x):
    if isinstance(x, list):
        return " ".join(str(v) for v in x)
    if isinstance(x, dict):
        return " ".join(str(v) for v in x.values())
    return str(x or "")


def vuosi(s):
    m = re.search(r"(?:18|19|20)\d{2}", teksti(s))
    return int(m.group()) if m else None


def main():
    p = argparse.ArgumentParser()
    p.add_argument("kohde")
    p.add_argument("--haku", default="beach swimming")
    p.add_argument("--alku", type=int, default=1945)
    p.add_argument("--loppu", type=int, default=1990)
    p.add_argument("--enintaan", type=int, default=100)
    p.add_argument("--sivuja", type=int, default=20)
    a = p.parse_args()

    kohde = Path(a.kohde)
    (kohde / "kuvat").mkdir(parents=True, exist_ok=True)
    luettelo = kohde / "lahteet_loc.jsonl"
    tehdyt = {json.loads(r)["id"] for r in luettelo.read_text(encoding="utf-8").splitlines() if r.strip()} if luettelo.exists() else set()
    ok = hyl = virhe = 0
    print(f"LOC: {a.haku!r}, vuodet {a.alku}-{a.loppu}", flush=True)

    for sivu in range(1, a.sivuja + 1):
        if ok >= a.enintaan:
            break
        params = {
            "q": a.haku, "fo": "json", "c": 100, "sp": sivu,
            "at": "results,pagination", "fa": "online_format:photo",
        }
        try:
            data = json.loads(hae(API + "?" + urllib.parse.urlencode(params)))
        except Exception as e:
            print(f"sivu {sivu}: {e}", flush=True)
            virhe += 1
            continue
        results = data.get("results") or []
        if not results:
            break
        for r in results:
            rid = r.get("id") or r.get("url")
            if not rid or rid in tehdyt:
                continue
            oikeus = teksti(r.get("rights") or r.get("rights_information"))
            if not any(x in oikeus.lower() for x in ("free to use", "public domain")):
                hyl += 1
                continue
            y = vuosi(r.get("date") or r.get("created_published") or r.get("dates"))
            if y is not None and not a.alku <= y <= a.loppu:
                hyl += 1
                continue
            urls = r.get("image_url") or r.get("image_urls") or []
            if isinstance(urls, str):
                urls = [urls]
            if not urls:
                hyl += 1
                continue
            try:
                im = Image.open(io.BytesIO(hae(urls[-1])))
                hyva, m, _ = varikuva(im)
            except Exception:
                virhe += 1
                continue
            if not hyva:
                hyl += 1
                continue
            nimi = "loc_" + re.sub(r"[^A-Za-z0-9]", "_", rid.rsplit("/", 1)[-1])[:90] + ".jpg"
            im.convert("RGB").save(kohde / "kuvat" / nimi, quality=95)
            tieto = {"id": rid, "tiedosto": nimi, "otsikko": r.get("title"),
                     "vuosi": y, "tekija": r.get("contributor"), "lisenssi": oikeus,
                     "lahde": r.get("id") or r.get("url"), "varikkyys": round(m, 1)}
            luettelo.open("a", encoding="utf-8").write(json.dumps(tieto, ensure_ascii=False) + "\n")
            tehdyt.add(rid)
            ok += 1
            if ok >= a.enintaan:
                break
            time.sleep(0.1)
        print(f"sivu {sivu}: hyväksytty {ok}, hylätty {hyl}, virheitä {virhe}", flush=True)
    print(f"Valmis: {ok} kuvaa", flush=True)


if __name__ == "__main__":
    main()
