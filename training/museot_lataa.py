"""Museoiden avoimet kokoelmat (kaikki CC0): The Metropolitan Museum of Art, Art Institute of Chicago
ja Cleveland Museum of Art. Käytetään ihon ja värjyksien koulutusaineistona (maalaukset, piirrokset,
valokuvat) – värilliset kuvat hyväksytään, mustavalkoiset ja seepiasävytetyt hylätään (varikuva).
Lähteet kirjataan tiedostoon lahteet_museot.jsonl tekijä- ja lisenssitietoineen.

Käyttö: python museot_lataa.py KOHDEKANSIO [--haku "nude"] [--enintaan 400] [--museo kaikki|met|aic|cma]
--haku hakuosoite, esim. "nude", "bather", "Venus", "portrait" – kohdistaa kokoelman kuvat.
Museot hakuväylät: Met (collectionapi.metmuseum.org), AIC (api.artic.edu), CMA (openaccess-api.clevelandart.org).
"""
import argparse, io, json, re, sys, time, urllib.parse, urllib.request
from pathlib import Path

from PIL import Image

sys.path.insert(0, str(Path(__file__).parent))
from finna_lataa import varikuva  # noqa: E402

OTSAKE = {"User-Agent": "Varita-koulutusaineisto/1.0 (avoin varityssovellus)"}
MUSEOT = ("met", "aic", "cma")


def hae(url, yrityksia=4):
    for i in range(yrityksia):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=OTSAKE), timeout=60) as v:
                return v.read()
        except Exception:
            if i == yrityksia - 1:
                raise
            time.sleep(2 * (i + 1))


def json_hae(url):
    return json.loads(hae(url))


def met_ohjeet(haku, enintaan):
    """The Met: haku kerralla, sitten objektit yksitellen. Vain public domain -teokset."""
    q = urllib.parse.urlencode({"hasImages": "true", "q": haku})
    d = json_hae(f"https://collectionapi.metmuseum.org/public/collection/v1.1/search?{q}")
    for oid in (d.get("objectIDs") or [])[:enintaan * 4]:
        try:
            o = json_hae(f"https://collectionapi.metmuseum.org/public/collection/v1/objects/{oid}")
        except Exception:
            # Yksittäinen poistettu tai rajoitettu objekti ei saa keskeyttää hakua.
            continue
        time.sleep(0.05)
        if not o.get("isPublicDomain") or not (o.get("primaryImageSmall") or o.get("primaryImage")):
            continue
        yield {"museo": "The Metropolitan Museum of Art", "id": f"met_{oid}",
               "kuva": o.get("primaryImageSmall") or o.get("primaryImage"),
               "otsikko": o.get("title"), "tekija": o.get("artistDisplayName"),
               "vuosi": o.get("objectDate"), "lahde": o.get("objectURL"),
               "lisenssi": "CC0 (Met Open Access)"}


def aic_ohjeet(haku, enintaan):
    """Art Institute of Chicago: sivutettava haku, IIIF-kuvat."""
    sivu, tehty = 0, 0
    while tehty < enintaan:
        q = urllib.parse.urlencode({
            "q": haku, "limit": 100, "offset": sivu * 100,
            "fields": "id,title,image_id,is_public_domain,artist_title,date_display"})
        d = json_hae(f"https://api.artic.edu/api/v1/artworks/search?{q}")
        tayt = d.get("data") or []
        if not tayt:
            return
        for o in tayt:
            tehty += 1
            if not o.get("is_public_domain") or not o.get("image_id"):
                continue
            yield {"museo": "Art Institute of Chicago", "id": f"aic_{o['id']}",
                   "kuva": f"https://www.artic.edu/iiif/2/{o['image_id']}/full/843,/0/default.jpg",
                   "otsikko": o.get("title"), "tekija": o.get("artist_title"),
                   "vuosi": o.get("date_display"), "lahde": f"https://www.artic.edu/artworks/{o['id']}",
                   "lisenssi": "CC0 (Art Institute of Chicago Open Access)"}
        sivu += 1
        time.sleep(0.2)


def cma_ohjeet(haku, enintaan):
    """Cleveland Museum of Art: avoin API, suoraan cc0-rajaus."""
    siirto, tehty = 0, 0
    while tehty < enintaan:
        q = urllib.parse.urlencode({"q": haku, "cc0": 1, "has_image": 1, "limit": 100, "skip": siirto})
        d = json_hae(f"https://openaccess-api.clevelandart.org/api/artworks/?{q}")
        tayt = d.get("data") or []
        if not tayt:
            return
        for o in tayt:
            tehty += 1
            kuvat = o.get("images") or {}
            url = ((kuvat.get("web") or {}).get("url")) or ((kuvat.get("print") or {}).get("url"))
            if not url:
                continue
            tekijat = ", ".join(c.get("description") or "" for c in (o.get("creators") or [])) or None
            yield {"museo": "Cleveland Museum of Art", "id": f"cma_{o.get('id')}",
                   "kuva": url, "otsikko": o.get("title"), "tekija": tekijat,
                   "vuosi": o.get("creation_date"), "lahde": o.get("url"),
                   "lisenssi": str(o.get("share_license_status") or "CC0")}
        siirto += 100
        time.sleep(0.2)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("kohde")
    p.add_argument("--haku", default="nude", help="hakuosoite (oletus: nude)")
    p.add_argument("--enintaan", type=int, default=400, help="hyväksyttyjen kuvien enimmäismäärä")
    p.add_argument("--museo", choices=MUSEOT + ("kaikki",), default="kaikki")
    a = p.parse_args()
    kohde = Path(a.kohde)
    (kohde / "kuvat").mkdir(parents=True, exist_ok=True)
    luettelo = kohde / "lahteet_museot.jsonl"
    tehdyt = set()
    if luettelo.exists():
        tehdyt = {json.loads(r)["id"] for r in luettelo.read_text(encoding="utf-8").splitlines() if r.strip()}
    lahdeohjeet = {"met": met_ohjeet, "aic": aic_ohjeet, "cma": cma_ohjeet}
    valitut = MUSEOT if a.museo == "kaikki" else (a.museo,)
    ok, hyl, virhe = len(tehdyt), 0, 0
    print(f"haku: {a.haku!r} | museot: {', '.join(valitut)} | kohde {kohde}", flush=True)
    for m in valitut:
        if ok >= a.enintaan:
            break
        try:
            for o in lahdeohjeet[m](a.haku, max(a.enintaan - ok, 1) * 6):
                if ok >= a.enintaan:
                    break
                if o["id"] in tehdyt:
                    continue
                try:
                    im = Image.open(io.BytesIO(hae(o["kuva"])))
                    hyva, mm, _ = varikuva(im)
                except Exception:
                    virhe += 1
                    continue
                if not hyva:
                    hyl += 1
                    continue
                nimi = re.sub(r"[^A-Za-z0-9]", "_", o["id"]) + ".jpg"
                im.convert("RGB").save(kohde / "kuvat" / nimi, quality=95)
                o["tiedosto"] = nimi
                o["varikkyys"] = round(mm, 1)
                luettelo.open("a", encoding="utf-8").write(json.dumps(o, ensure_ascii=False) + "\n")
                tehdyt.add(o["id"])
                ok += 1
                time.sleep(0.1)
        except Exception as e:
            print(f"{m}: virhe {e}", flush=True)
            continue
        print(f"{m}: hyväksytty yhteensä {ok}, hylätty {hyl}, virheitä {virhe}", flush=True)
    print(f"Valmis: {ok} kuvaa (hylätty {hyl}, virheitä {virhe})", flush=True)


if __name__ == "__main__":
    sys.exit(main())
