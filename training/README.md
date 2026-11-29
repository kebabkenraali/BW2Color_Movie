# Training tools

> **Current training status:** `../../synteettinen/TILANNE.md` (check its date before relying on run status).
>
> **Release-clean pipeline:** `../../synteettinen/PUHDAS_KOULUTUS_JA_JAKELU.md` describes which
> existing material may be reused, how to re-download it, how each current model's function is
> retrained from CC0/PD-only data, and which upstream models to use unmodified. Follow it for any
> model intended for GitHub distribution.

Python tools that build the training data and train the two models shipped with BW2Color Movie:
the fine-tuned colorization model `ddcolor_suomi` and the uncoloured-area detector. The script names and
comments are in Finnish; this page explains the pipeline in English.

## Setup

- Python 3.12+ with PyTorch (CUDA), NumPy, Pillow, scikit-image, onnx, onnxruntime.
- For the film downloader (`elokuvat_lataa.py`): PyAV (`pip install av`) – it reads individual frames from
  Internet Archive videos without downloading whole films.
- The DDColor source code next to this folder: `git clone https://github.com/piddnad/DDColor` into the
  repository root (`DDColor/`), and the ModelScope DDColor weights (`pytorch_model.bin`) as the starting point.
  The scripts import the DDColor architecture directly and bypass its package `__init__` (which needs OpenCV).

## Clothing-photo approval gate

The clothing/uniform Commons downloader and image filters create candidates only. They do not
verify the subject, historical authenticity, or the right to publish derived model weights.
They no longer move source images or call automatically filtered images approved. The legacy
`vaatteet_valitut.json` / `univormut_valitut.json` lists and merged `kebab_vaatteet` dataset are
not cleared for new training or GitHub releases.

For every candidate, manually record the source page and creator, exact CC0/PD/CC BY licence,
rights basis, image checksum, content classification, reviewer and review date. Only a verified
photograph of people wearing clothing may enter this training set; museum objects are separate
colour references, not a substitute for historical photographs. CC BY requires usable creator
attribution. `No known copyright restrictions` is not an allowed licence by itself.

The JSONL row must set `tila` to `hyvaksytty`, `kuvaluokka` to
`valokuva_ihmisista_vaatteissa`, and `koulutuskaytto`, `mallijulkaisu_sallittu`,
`oikeudet_tarkistettu`, and `sisalto_tarkistettu` to boolean `true`. It must also
contain `id`, `sivu`, `tekija`, `lisenssi`, `lisenssi_url` (official URL for CC0/CC BY),
`tiedosto`, `sha256`, `oikeusperuste`, `oikeustarkastaja`, `oikeustarkistettu_pvm`,
`sisallontarkastaja`, and `sisalto_tarkistettu_pvm`. Dates use `YYYY-MM-DD`; a Public
Domain row needs a specific rights basis even if `lisenssi_url` is empty. The downloaders
create pending rows and checksums; they never set the review fields to approved.

Create an approved-only manifest after review:

```
python natiivi/training/vaateaineisto.py --ehdokkaat koulutus/vaatteet_kandidaatit.jsonl \
  --kuvat koulutus/kuvat_vaatteet --ulos koulutus/vaatteet_hyvaksytty.jsonl
python natiivi/training/vaateaineisto.py --ehdokkaat koulutus/univormut_kandidaatit.jsonl \
  --kuvat koulutus/kuvat_univormut --ulos koulutus/univormut_hyvaksytty.jsonl
```

Use the approved photos in a fine-tuning run only through both explicit options; the trainer
rechecks the manifest, paths and SHA-256 values before training:

```
python natiivi/training/jatkokouluta.py --aineisto DATA/finna/kuvat \
  --vaateaineisto koulutus/kuvat_vaatteet --vaate-manifest koulutus/vaatteet_hyvaksytty.jsonl \
  --vaateaineisto koulutus/kuvat_univormut --vaate-manifest koulutus/univormut_hyvaksytty.jsonl \
  --painot RUN/askel.pt --ulos RUN_UUSI
```

Publishing model weights and redistributing source images are separate decisions. Keep image
files out of GitHub unless their individual redistribution rights are verified, and include all
required attribution with any model release. This workflow is a conservative project gate, not
legal advice.

## Release-only dataset policy

The general candidate tools can collect sources beyond CC0/Public Domain, including CC BY; that
allowlist is not approval for a model release. For a new model intended for public redistribution,
create and hash a separate manifest containing only individually verified CC0 or Public Domain
images, with source and rights evidence retained. Exclude Pexels and CC BY material from that
release dataset unless a separate written rights review explicitly clears it. Do not use the
existing `ddcolor_suomi` or `kebabkenraali` weights as a release base until their full lineage is
audited; see [`AVOIMET_KYSYMYKSET.md`](../../synteettinen/AVOIMET_KYSYMYKSET.md).

## 1. Training data sources (licence-documented)

| Script | Source | Licence filter |
|---|---|---|
| `finna_lataa.py` | Finna.fi photographs 1940–2000 | usage rights A + named licence (PDM / CC0) |
| `prelinger_lataa.py` | Prelinger Archives colour films | `licenseurl` = public domain |
| `elokuvat_lataa.py` | any Internet Archive query (FedFlix, feature films, Prelinger amateur films) | `--vaadi-pd` requires a public-domain licence URL |
| `commons_lataa.py` | Wikimedia Commons photographs (year configurable) | explicit CC0 / Public Domain / CC BY allowlist, camera EXIF |
| `integroi_kebab_commons.py` | downloaded Commons batch | validates attribution/licence, merges photos and source records into Kebab's dataset |
| `hae_kebab_kuvat.py` | up to 1,000 varied Commons searches | downloads up to 1,000 photos per term from 2000 onward, imports attributions, and refreshes manifests |
| `loc_lataa.py` | Library of Congress Free to Use -kuvat | explicit Free to Use / Public Domain only; `No Known Restrictions` alone is not accepted |
| `museot_lataa.py` | Met, Art Institute of Chicago ja Cleveland Museum Open Access | CC0 / Public Domain |
| `pixabay_lataa.py` | Pixabay (API key) | records `Pixabay Content License` in `lahteet_pixabay.jsonl`; **not CC0/PD** — check current terms and document provenance before use in distributed models |
| `kuvasuodatin.py` | – | drops faded frames, title cards, empty frames |
| `piirretyt.py`, `poista_piirretyt.py` | – | drops animated films (DINOv2 kNN, decided per film) |
| `elokuvat_suodata.py` | – | drops foreign productions (URAA) and wrongly marked titles from the feature films |
| `palauta_lahteet.py` | – | rebuilds a source list from file names via Internet Archive metadata |
| `lahdeluettelo.py` | – | writes the credits list `TRAINING_DATA.txt` |

The automated Kebab search reads up to 1,000 varied general and special-situation searches from
`koulutus/tyokalut/kebab_moderni_lisakuvat.txt`. It checks capture
year, camera EXIF, colourfulness, exact file licence, personality-rights restriction metadata, and prior source
IDs. CC BY, CC0, and Public Domain are allowed; BY-SA, BY-NC, and BY-ND are excluded. Search themes are balanced
by a cap of 1,000 photos per term; there is no separate total-image cap. Keep `koulutus/lahteet.jsonl` with the
dataset and publish its per-image attribution entries
with any released model; the project Apache-2.0 licence does not replace image licences:

```
python koulutus/tyokalut/hae_kebab_kuvat.py --generoi-hakusanat --vain-hakusanat
python koulutus/tyokalut/hae_kebab_kuvat.py
```

The generated list has up to 1,000 terms. The per-term cap and capture-year range can be set through
command-line options.

## 2. Fade correction and film styles

- `haalistuma.py` computes a per-film correction for faded colour film (per-channel level stretch plus a
  partial mid-tone balance, computed over all frames of the same film so that a sunset or a forest keeps its
  own colour). The result `haalistuma.json` is applied on the fly during training.
- `tyylit.py` assigns each film a style from its Internet Archive description: 1 Technicolor, 2 Eastmancolor,
  3 Kodachrome, 4 modern (Commons), 0 automatic (Finna, and 25 % of all samples during training).

For Kebabkenraali's modern-photo benchmark, generate deterministic training and validation manifests from
2000+ images with documented compatible licences. Entire Commons search-query groups are held out from training:

```
python koulutus/tyokalut/luo_kebab_validointi.py \
  --koulutus-ulos koulutus/validaatio/kebabkenraali_moderni_koulutus_v3.jsonl \
  --validointi-ulos koulutus/validaatio/kebabkenraali_moderni_validointi_v3.jsonl
python koulutus/tyokalut/kouluta_kebabkenraali.py \
  --aineisto koulutus/kuvat \
  --aineisto-manifest koulutus/validaatio/kebabkenraali_moderni_koulutus_v3.jsonl \
  --validointi-manifest koulutus/validaatio/kebabkenraali_moderni_validointi_v3.jsonl
```

This tests modern-photo colorization, not old-film color reconstruction.

## 3. Fine-tuning `ddcolor_suomi`

`jatkokouluta.py` fine-tunes DDColor on simulated black-and-white film made from the colour images
(panchromatic/orthochromatic response, tone curve, grain, blur, scratches, video compression) with shadow,
smoke and distance augmentations. Losses: L1 (ab), VGG perceptual, GAN, colourfulness and a chroma loss on a
16×16 and 32×32 grid. The style is a learned vector added to all colour queries of the decoder.

```
python jatkokouluta.py --aineisto DATA/finna/kuvat DATA/prelinger/kuvat ... \
    --painot RUN_PREV/askel_6000.pt --ulos RUN --era 3 --koko 384 --askeleet 6000 --lr 1e-5 --kroma 0.2 \
    --avaa-enkooderi 1 --haalistuma DATA/haalistuma.json --tyylit DATA/tyylit.json \
    --tuplaa finna finna_1950_1980 kodachrome commons
python vertaa.py --painot OLD.pt --uusi RUN/askel_N.pt --ffmpeg ffmpeg.exe --video "film.mp4:300,1200" --tyylit 0 1 2 3 4 --ulos sheet.jpg
python vie_onnx.py RUN/askel_N.pt ddcolor_suomi.onnx 1.3     # ONNX with inputs "input" and "tyyli", output gain
```

### Ihon ja ihmisten lisäaineisto

Historialliset ihmis-, sauna-, uinti- ja rantakuvat lisätään väritysmalliin pienellä
lisäpainolla. Ihomaskit (`koulutus/aineisto/ihomaski`, visuAAL, CC BY 4.0) eivät ole
DDColorin värikuvia, vaan ne on tarkoitettu ihon/harmaiden alueiden tunnistimen
koulutukseen. Alkuperäisiä FashionPedia-kuvia ei ladata automaattisesti.

Esimerkkiajo uusilla lähteillä:

```
python jatkokouluta.py --aineisto \
  koulutus/aineisto/finna/kuvat \
  koulutus/aineisto/prelinger/kuvat \
  koulutus/aineisto/finna_iho/kuvat \
  koulutus/aineisto/commons_iho_ranta/kuvat \
  koulutus/aineisto/commons_iho_bathing/kuvat \
  koulutus/aineisto/museot_iho/kuvat \
  --painot koulutus/painot/ddcolor_modelscope/pytorch_model.bin \
  --ulos koulutus/ajot/ihopainotus --askeleet 6000 --koko 384 --era 4 \
  --lr 1e-5 --kroma 0.2 --avaa-enkooderi 1 \
  --tuplaa finna finna_iho commons_iho_ranta commons_iho_bathing \
  --painota museot_iho=1
```

Koulutuslokit ja validointikuvat säilytetään `koulutus/ajot/ihopainotus`-kansiossa.

The fine-tuned model desaturates slightly (colourfulness ratio ~0.8 in validation); the export multiplies
a/b by a gain (`varikkyys.py` measures the ratio).

## 4. Uncoloured-area detector

`tunnistin_aineisto.py` creates training pairs: object-sized regions (SLIC, not touching the border) and skin
are desaturated in DDColor colorizations; large grey backgrounds are desaturated without a label so that grey
walls and skies are not flagged. `tunnistin_kouluta.py` trains a small U-Net (3.2 M parameters),
`tunnistin_testi.py` / `tunnistin_etsi.py` test it on real films and `vie_tunnistin.py` exports it to ONNX.
