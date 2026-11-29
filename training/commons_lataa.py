"""Wikimedia Commons photo downloader with source and licence metadata.

The default query collects CC0 Quality images from 2001 onwards. Options allow
additional search terms and explicitly permitted licences; every accepted image
must pass the year, camera-metadata, colourfulness, and restrictions checks.
Sources are written to lahteet_commons.jsonl.

Usage: python commons_lataa.py TARGET [--enintaan 4000] [--haku "dirt road"] [--kaikki]

Lisäasetukset (iho- ja ihmistyyppiseen aineistoon):
  --kategoria "Nude women by decade"   hakee suoraan nimettyyn kategoriaan kuuluvat tiedostot
  --lisenssi "CC0|PD-old|PDM"          sallii myös public domain -kuvat (vanhat alastomat ym. eivät ole CC0:ia)
  --vuosi-alku 0                       sallii kuvat joiden kuvausvuosi on tuntematon (vanhat skannaukset)
  --kamera salli                       hyväksyy kuvat ilman kameratietoa (maalaukset, veistokset, skannaukset)
"""
import argparse, io, json, re, sys, time, urllib.parse, urllib.request
from pathlib import Path

from PIL import Image

sys.path.insert(0, str(Path(__file__).parent))
from finna_lataa import varikuva  # noqa: E402

API = "https://commons.wikimedia.org/w/api.php"
OTSAKE = {"User-Agent": "Varita-koulutusaineisto/1.0 (open-source film colorization; contact via project repository)"}
HAKU = "incategory:Quality_images haswbstatement:P275=Q6938433 filetype:bitmap"


def haku_lauseke(a):
    """Muodostaa CirrusSearch-lausekkeen asetusten mukaan. Oletus vastaa vanhaa HAKU-konstanttia."""
    osat = []
    if not a.kaikki and not a.kategoria:
        osat.append("incategory:Quality_images")
    if a.kategoria:
        osat.append('incategory:"%s"' % a.kategoria)
    if [t.strip().upper() for t in a.lisenssi.split("|")] == ["CC0"]:
        # vain CC0 kysytään -> rajaa palvelinpäässä, muuten joudutaan suodattamaan täällä
        osat.append("haswbstatement:P275=Q6938433")
    osat.append("filetype:bitmap")
    return " ".join(osat)


def lisenssi_ok(lisenssi, sallitut):
    l = re.sub(r"\s+", " ", lisenssi).strip().upper()
    if l.startswith(("CC BY-SA", "CC BY-NC", "CC BY-ND", "CC-BY-SA", "CC-BY-NC", "CC-BY-ND")):
        return False
    for token in sallitut:
        t = re.sub(r"\s+", " ", token).strip().upper()
        if t in {"CC BY", "CC-BY"}:
            if re.fullmatch(r"CC BY (?:2\.0|2\.5|3\.0|4\.0)(?: [A-Z]{2,3})?", l):
                return True
        elif l == t or re.fullmatch(re.escape(t) + r" [A-Z]{2,3}", l):
            return True
    return False


def vuosi_ok(vuosi, a):
    if not vuosi:
        return a.vuosi_alku <= 0  # tuntematon vuosi sallitaan vain erikseen pyydettäessä
    return a.vuosi_alku <= int(vuosi.group()) <= a.vuosi_loppu


def hae(url, yrityksia=5):
    for i in range(yrityksia):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=OTSAKE), timeout=60) as v:
                return v.read()
        except Exception:
            if i == yrityksia - 1:
                raise
            time.sleep(5 * (i + 1))


def main():
    p = argparse.ArgumentParser()
    p.add_argument("kohde")
    p.add_argument("--enintaan", type=int, default=4000)
    p.add_argument("--haku", default="", help="lisähakusanat (esim. \"dirt road\")")
    p.add_argument("--hakulista", type=Path, help="UTF-8 text file with one independent Commons search per line")
    p.add_argument("--aiempi-manifest", type=Path, help="JSONL source manifest whose Commons file IDs must be skipped")
    p.add_argument("--per-haku", type=int, default=0, help="maximum number of accepted photos per search term; 0 means no limit")
    p.add_argument("--kaikki", action="store_true", help="ei vain Quality images -kategoriaa")
    p.add_argument("--kategoria", default="", help='hakee suoraan kategoriaan (korvaa Quality images -kategorian), esim. "Nude women by decade"')
    p.add_argument("--lisenssi", default="CC0", help='sallitut lisenssit |-merkillä eroteltuina, esim. "CC0|PD-old|PDM|Public domain"')
    p.add_argument("--vuosi-alku", type=int, default=2001, help="alin kuvausvuosi; 0 sallii tuntemattoman vuoden")
    p.add_argument("--vuosi-loppu", type=int, default=9999, help="ylin kuvausvuosi")
    p.add_argument("--kamera", choices=("vaadi", "salli"), default="vaadi",
                   help="vaadi = vain valokuvat (kameratieto metatiedoissa); salli = myös maalaukset ja skannaukset")
    a = p.parse_args()
    if a.per_haku < 0:
        p.error("--per-haku must be zero or a positive integer")
    a.sallitut = [t for t in a.lisenssi.split("|") if t.strip()]
    kohde = Path(a.kohde)
    (kohde / "kuvat").mkdir(parents=True, exist_ok=True)
    luettelo = kohde / "lahteet_commons.jsonl"
    tehdyt = set()
    haku_maarat = {}
    if luettelo.exists():
        rivit = [json.loads(r) for r in luettelo.read_text(encoding="utf-8").splitlines() if r.strip()]
        tehdyt = {r["id"] for r in rivit}
        for r in rivit:
            haku_maarat[r.get("haku", "")] = haku_maarat.get(r.get("haku", ""), 0) + 1
    aiemmat = set()
    if a.aiempi_manifest:
        if not a.aiempi_manifest.is_file():
            p.error(f"previous source manifest not found: {a.aiempi_manifest}")
        aiemmat = {json.loads(r)["id"] for r in a.aiempi_manifest.read_text(encoding="utf-8").splitlines() if r.strip()}
    haut = ([r.strip() for r in a.hakulista.read_text(encoding="utf-8-sig").splitlines() if r.strip()]
            if a.hakulista else [a.haku])
    if not haut or not any(haut):
        p.error("provide --haku or a non-empty --hakulista")
    ok, hyl = len(tehdyt), 0
    print(f"lisenssit: {', '.join(a.sallitut)} | vuosiraja {a.vuosi_alku}-{a.vuosi_loppu} | kamera: {a.kamera}", flush=True)
    for haku in haut:
        if ok >= a.enintaan:
            break
        jatko = {}
        print(f"haku: {haku}", flush=True)
        while ok < a.enintaan and (not a.per_haku or haku_maarat.get(haku, 0) < a.per_haku):
            q = {"action": "query", "format": "json", "generator": "search", "gsrnamespace": "6", "gsrlimit": "50",
                 "gsrsearch": haku_lauseke(a) + (f" {haku}" if haku else ""), "prop": "imageinfo",
                 "iiprop": "url|extmetadata|metadata", "iiurlwidth": "1024"}
            q.update(jatko)
            d = json.loads(hae(API + "?" + urllib.parse.urlencode(q)))
            for sivu in (d.get("query", {}).get("pages") or {}).values():
                otsikko = sivu["title"]
                if otsikko in tehdyt or otsikko in aiemmat or not sivu.get("imageinfo"):
                    continue
                ii = sivu["imageinfo"][0]
                em = {k: v.get("value") for k, v in (ii.get("extmetadata") or {}).items()}
                meta = {m["name"]: m["value"] for m in (ii.get("metadata") or []) if isinstance(m, dict) and "name" in m}
                lisenssi = str(em.get("LicenseShortName", ""))
                vuosi = re.search(r"(19|20)\d\d", str(meta.get("DateTimeOriginal") or em.get("DateTimeOriginal") or ""))
                if (not lisenssi_ok(lisenssi, a.sallitut) or (a.kamera == "vaadi" and "Model" not in meta)
                        or not vuosi_ok(vuosi, a) or em.get("Restrictions")):
                    hyl += 1
                    continue
                try:
                    im = Image.open(io.BytesIO(hae(ii["thumburl"])))
                    hyva, m, _ = varikuva(im)
                except Exception:
                    continue
                if not hyva:
                    hyl += 1
                    continue
                nimi = "commons_" + re.sub(r"[^A-Za-z0-9]", "_", otsikko[5:])[:80] + f"_{sivu.get('pageid', 0)}.jpg"
                im.convert("RGB").save(kohde / "kuvat" / nimi, quality=95)
                tekija = re.sub(r"<[^>]+>", "", str(em.get("Artist") or "")).strip()
                tieto = {"id": otsikko, "tiedosto": nimi, "otsikko": otsikko[5:], "vuosi": vuosi.group(),
                         "tekija": tekija, "lisenssi": lisenssi, "lisenssi_url": em.get("LicenseUrl"),
                         "lahde": ii.get("descriptionurl"), "haku": haku, "varikkyys": round(m, 1)}
                with luettelo.open("a", encoding="utf-8") as f:
                    f.write(json.dumps(tieto, ensure_ascii=False) + "\n")
                tehdyt.add(otsikko)
                ok += 1
                haku_maarat[haku] = haku_maarat.get(haku, 0) + 1
                time.sleep(0.2)
                if ok >= a.enintaan or (a.per_haku and haku_maarat[haku] >= a.per_haku):
                    break
            print(f"hyväksytty {ok}, hylätty {hyl}", flush=True)
            if "continue" not in d:
                break
            jatko = d["continue"]
    print(f"Valmis: {ok} uutta lähdetietuetta käsillä olevassa kansiossa", flush=True)


if __name__ == "__main__":
    main()
