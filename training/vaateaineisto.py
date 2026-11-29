"""Hyväksy vaatetuskuvia koulutukseen vain lisenssi- ja sisältötarkistuksen jälkeen."""
import argparse
import hashlib
import json
import re
from datetime import date
from pathlib import Path
from urllib.parse import urlparse


CC_BY = {"CC BY 1.0", "CC BY 2.0", "CC BY 2.5", "CC BY 3.0", "CC BY 4.0"}
PUBLIC_DOMAIN = {"PUBLIC DOMAIN", "PD", "PDM"}
CC0 = {"CC0", "CC0 1.0"}


def _teksti(row, kentta):
    value = row.get(kentta)
    return value.strip() if isinstance(value, str) else ""


def _paivamaara(value):
    try:
        date.fromisoformat(value)
        return True
    except (TypeError, ValueError):
        return False


def _url(value):
    parsed = urlparse(value)
    return parsed.scheme in {"http", "https"} and bool(parsed.netloc)


def _kuvapolku(juuri, nimi):
    normalisoitu = nimi.replace("\\", "/")
    osat = normalisoitu.split("/")
    if not normalisoitu or normalisoitu.startswith("/") or re.match(r"^[A-Za-z]:", normalisoitu) or ".." in osat:
        raise ValueError("tiedosto-polun on oltava kuvat-kansion sisäinen suhteellinen polku")
    juuri = juuri.resolve()
    polku = (juuri / normalisoitu).resolve()
    if juuri not in polku.parents:
        raise ValueError("tiedosto-polku poistuu kuvat-kansiosta")
    return polku


def tarkista_rivi(row, kuvat=None):
    """Palauta syyt, joiden vuoksi lähderivi ei kelpaa koulutus- ja mallijulkaisuun."""
    if not isinstance(row, dict):
        return ["manifestirivin on oltava JSON-olio"]

    syyt = []
    if row.get("tila") != "hyvaksytty":
        syyt.append("tila ei ole hyvaksytty")
    if row.get("kuvaluokka") != "valokuva_ihmisista_vaatteissa":
        syyt.append("kuvaluokkaa ei ole manuaalisesti hyväksytty vaatetusvalokuvaksi")
    for kentta, nimi in (("koulutuskaytto", "koulutuskäyttö"),
                         ("mallijulkaisu_sallittu", "mallijulkaisu"),
                         ("oikeudet_tarkistettu", "oikeustarkistus"),
                         ("sisalto_tarkistettu", "sisällöntarkistus")):
        if row.get(kentta) is not True:
            syyt.append(f"{nimi} ei ole vahvistettu")

    for kentta in ("id", "sivu", "tekija", "lisenssi", "tiedosto", "oikeusperuste",
                   "oikeustarkastaja", "oikeustarkistettu_pvm", "sisallontarkastaja",
                   "sisalto_tarkistettu_pvm", "sha256"):
        if not _teksti(row, kentta):
            syyt.append(f"kenttä {kentta} puuttuu")

    if _teksti(row, "sivu") and not _url(_teksti(row, "sivu")):
        syyt.append("sivu ei ole kelvollinen lähde-URL")
    for kentta in ("oikeustarkistettu_pvm", "sisalto_tarkistettu_pvm"):
        if _teksti(row, kentta) and not _paivamaara(_teksti(row, kentta)):
            syyt.append(f"kenttä {kentta} ei ole ISO-päivämäärä")
    if "lisenssi_url" not in row:
        syyt.append("kenttä lisenssi_url puuttuu")

    lisenssi = _teksti(row, "lisenssi").upper()
    lisenssi_url = _teksti(row, "lisenssi_url")
    if lisenssi not in CC0 | PUBLIC_DOMAIN | CC_BY:
        syyt.append("lisenssi ei ole hyväksytyllä CC0/PD/CC BY -listalla")
    elif lisenssi in CC0:
        parsed = urlparse(lisenssi_url)
        if (not _url(lisenssi_url) or parsed.netloc.lower() != "creativecommons.org"
                or "/publicdomain/zero/1.0" not in parsed.path.lower()):
            syyt.append("CC0-lisenssin virallinen URL puuttuu tai on virheellinen")
    elif lisenssi in CC_BY:
        versio = lisenssi.split()[-1]
        parsed = urlparse(lisenssi_url)
        odotettu = f"/licenses/by/{versio}"
        if (not _url(lisenssi_url) or parsed.netloc.lower() != "creativecommons.org"
                or not parsed.path.lower().startswith(odotettu)):
            syyt.append("CC BY -lisenssin virallinen URL puuttuu tai ei vastaa versiota")
        tekija = _teksti(row, "tekija").casefold()
        if not tekija or any(sana in tekija for sana in ("unknown", "tuntematon", "uncredited", "anonymous", "anon.")):
            syyt.append("CC BY -kuvan tekijä puuttuu, joten attribuutiota ei voi täyttää")

    sha256 = _teksti(row, "sha256").lower()
    if not re.fullmatch(r"[0-9a-f]{64}", sha256):
        syyt.append("sha256 ei ole 64 merkin SHA-256-tarkiste")

    if kuvat is not None and _teksti(row, "tiedosto"):
        try:
            polku = _kuvapolku(Path(kuvat), _teksti(row, "tiedosto"))
            if not polku.is_file():
                syyt.append("kuvatiedostoa ei löydy")
            elif re.fullmatch(r"[0-9a-f]{64}", sha256):
                todellinen = hashlib.sha256(polku.read_bytes()).hexdigest()
                if todellinen != sha256:
                    syyt.append("kuvatiedoston SHA-256 ei vastaa manifestia")
        except ValueError as e:
            syyt.append(str(e))

    return syyt


def lue_hyvaksytyt(manifesti, kuvat):
    """Lue koulutukseen rajattu manifesti; hylkää koko ajo, jos yksikin rivi ei kelpaa."""
    rivit = []
    for numero, rivi in enumerate(Path(manifesti).read_text(encoding="utf-8").splitlines(), 1):
        if not rivi.strip():
            continue
        try:
            tieto = json.loads(rivi)
        except json.JSONDecodeError as e:
            raise ValueError(f"manifestin rivi {numero} ei ole kelvollista JSONia: {e}") from e
        syyt = tarkista_rivi(tieto, kuvat)
        if syyt:
            raise ValueError(f"manifestin rivi {numero} ei kelpaa: {'; '.join(syyt)}")
        rivit.append(tieto)
    if not rivit:
        raise ValueError("hyväksytty manifesti on tyhjä")
    return rivit


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ehdokkaat", type=Path, required=True, help="Lähde-JSONL, jossa ihmisen tarkistamat kentät")
    parser.add_argument("--kuvat", type=Path, required=True, help="Kansio, johon tiedosto-kentän polut viittaavat")
    parser.add_argument("--ulos", type=Path, required=True, help="Vain hyväksytyt rivit sisältävä JSONL")
    args = parser.parse_args()
    if args.ehdokkaat.resolve() == args.ulos.resolve():
        parser.error("--ulos ei saa korvata alkuperäistä ehdokasmanifestia")

    hyvaksytyt, hylatyt = [], 0
    for numero, rivi in enumerate(args.ehdokkaat.read_text(encoding="utf-8").splitlines(), 1):
        if not rivi.strip():
            continue
        try:
            tieto = json.loads(rivi)
        except json.JSONDecodeError as e:
            parser.error(f"JSON-virhe rivillä {numero}: {e}")
        syyt = tarkista_rivi(tieto, args.kuvat)
        if syyt:
            hylatyt += 1
            print(f"odottaa/hylätty rivi {numero}: {'; '.join(syyt)}")
        else:
            hyvaksytyt.append(tieto)

    args.ulos.parent.mkdir(parents=True, exist_ok=True)
    args.ulos.write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in hyvaksytyt), encoding="utf-8")
    print(f"hyväksytty {len(hyvaksytyt)}, hyväksymättä {hylatyt}; manifesti: {args.ulos}")
    return 0 if hyvaksytyt else 1


if __name__ == "__main__":
    raise SystemExit(main())