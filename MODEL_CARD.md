# Model card: ddcolor_suomi

`models/ddcolor_suomi/ddcolor_suomi.onnx` – the colorization model fine-tuned by the BW2Color Movie project.

## Summary

| | |
|---|---|
| Base model | DDColor (ConvNeXt-L encoder, multi-scale colour decoder), ModelScope weights – [piddnad/DDColor](https://github.com/piddnad/DDColor), Apache-2.0 |
| Task | predict the a/b colour channels of a black-and-white film frame (brightness always comes from the original) |
| Inputs | `input`: grey RGB 0..1, `[N, 3, 512, 512]`; `tyyli` (style): one-hot `[N, 5]` |
| Output | `ab`: `[N, 2, 512, 512]` (CIE Lab a/b) |
| Styles | 0 automatic, 1 Technicolor, 2 Eastmancolor, 3 Kodachrome, 4 modern |
| Base-model licence | Apache-2.0 (DDColor); downstream weight redistribution status is unverified |
| Size | 934 MB (FP32 ONNX, opset 18) |

In BW2Color Movie the styles appear as separate model names: `ddcolor_suomi`, `ddcolor_suomi_technicolor`,
`ddcolor_suomi_eastmancolor`, `ddcolor_suomi_kodachrome`, `ddcolor_suomi_moderni`.

## Installed artifact traceability (2026-11-28)

The `Varita_testiversio/models/ddcolor_suomi/ddcolor_suomi.onnx` artifact inspected on this date has
MD5 `a9a7991018d8059fe7292a3151d5631b` and SHA-256
`756321f0bc9fe297fc09f1a65069523d230bd320004349b7b7de1bd741c2ba42`. The training notes document a
round-8 export, but do not identify a checkpoint hash that can be matched to this installed ONNX file.
Treat the ONNX-to-checkpoint correspondence as unverified. Keep these weights local until the complete
training-data lineage and redistribution terms have been audited; the base-model licence alone is insufficient.

## Intended use

Colorizing black-and-white feature films and documentaries from roughly the 1930s–1980s, in particular Finnish
films, with natural, period-appropriate colours. The colours are a plausible guess, not a reconstruction of the
real colours – the model cannot know what colour a coat actually was.

## Training data

The model's source list and authors are recorded in [TRAINING_DATA.txt](TRAINING_DATA.txt),
but that list is not a blanket legal clearance for distributing derived weights. The training
lineage includes sources with terms beyond CC0/Public Domain, and its complete redistribution
compatibility has not been verified. Do not treat the base model's Apache-2.0 licence as a licence
for the training images or as confirmation that this fine-tuned model is cleared for a new release.

| Source | Amount | Licence |
|---|---|---|
| Finna.fi photographs 1940–2000 (Finnish museums and archives) | 4 538 images | PDM, CC0 |
| Prelinger Archives colour films 1950–1980 | 77 films | public domain |
| Prelinger Archives amateur / Kodachrome films | 11 films | public domain |
| FedFlix – films of US federal agencies 1950–1980 | 725 films | US federal works (17 U.S.C. § 105) |
| Internet Archive feature films 1950–1980, US productions | 215 films | marked public domain (US law) |
| Wikimedia Commons Quality images 2001– | 3 999 images | CC0 |
| Finna.fi: sand, gravel roads, beaches, riding tracks 1950–1995 (targeted) | 1 149 images | PDM, CC0 |
| Wikimedia Commons: dirt and gravel roads, sand, dunes 2001– (targeted) | 5 735 images | CC0 |
| Skin/people sets, targeted (Finna sauna/beach/bathing, museum portraits, Commons beach) | ~100 images | PDM, CC0 |
| Pixabay photos (portraits, crowds, workers, outdoors, shadows) | ~620 images | **Pixabay Content License – not PD/CC0**; current terms and downstream model-weight release compatibility require review |

### Release status

This card documents a model lineage, not legal approval. Before publishing or redistributing these
weights, audit the exact data and terms used in the released checkpoint, including Pixabay and
Internet Archive feature-film sources, preserve required attribution, and record the release decision.
The application Apache-2.0 licence and DDColor Apache-2.0 licence do not replace those checks.

About 53 000 different training images (several frames per film); with weighting about 72 000 per epoch. Filtering:

- Animated films were removed (DINOv2 classifier, decided per film) – otherwise the model learns cartoon colours.
- Frames with a strong colour cast, title cards and empty frames were removed.
- **Fade correction**: for each film a per-channel level and mid-tone correction was computed over all its
  frames and applied before training, so the model learns the colours as they were shot rather than the
  magenta or yellow cast of faded prints.
- Foreign feature films were excluded, because the URAA (1996) restored US copyright in many foreign works
  that had fallen into the US public domain through formalities, and titles known to be wrongly marked public
  domain were removed.

**Note on the feature films:** their public-domain status rests on US law (expired or unrenewed copyright,
missing notice) and on the Internet Archive's marking; in other countries some of them may still be protected.
They make up about a fifth of the training images. The model weights do not contain the images as such.

## Training

Fine-tuned from the ModelScope DDColor weights in rounds (2026-10/11):

1. Finna + Prelinger, decoder only.
2. + Finna 1940s–2000, Commons 2001–, simulated shadows, smoke and distant subjects.
3. + FedFlix and public-domain feature films (decoder only, ~45 000 images).
4. Last ConvNeXt stage unfrozen (61.6 M parameters, ¼ learning rate).
5. Fade-corrected targets, film-style conditioning (a learned vector added to all 100 colour
   queries of the decoder; 25 % of samples trained without a style), foreign feature films removed,
   Kodachrome amateur films added (first public release, v1.0.0).
6. + targeted summer sand, gravel and dust photographs: bright, untextured ground was coloured light blue like
   snow (found when testing a 1970s western).
7. Targeted sand/dust material weighted 3–4× (about 29 % of samples), 5 000 steps (run dirs
   `koulutus/ajot/suomi7`). Released as `ddcolor_suomi_kierros7.onnx`.
8. **Rounds 8–13 (2026-11, runs `suomi8`–`suomi13` in `koulutus/ajot`; historical run notes, current process state unverified).** The chain continued from
   round 7 with the skin/people sets added and, in the last pass (`suomi13`, 10 000 steps, frozen encoder,
   ~20 000 images), the full 20-source mix again: validation a/b L1 6.805 → **6.743**, colourfulness 0.79 → 0.91.
   `suomi11` (3 000 steps) reached a/b L1 6.017. Older notes describe `suomi11_ihmiset` as a continuation and
   `suomi14` as queued; neither a running process nor queue status was verified for this model-card update.
   The installed artifact is identified in the traceability section above; its exact checkpoint mapping remains unknown.
9. **Round 8 (`suomi14`, finished 2026-11-09):** continued from `suomi13/askel_10000.pt` for 8 000 more steps
   (10 000 total for this round) on the 20-source mix, encoder unfrozen. Validation: a/b L1 6.819 → **5.973**
   (best at total step 5 000) → 6.059 at the final step 10 000; colourfulness 1.03 → 0.79. Exports in
   `koulutus/julkaisut/`: `ddcolor_suomi_kierros8.onnx` (final step, **installed as the app's
   `ddcolor_suomi` model** on 2026-11-09, replacing the round-7 export kept as `ddcolor_suomi_vanha.onnx`)
   and `ddcolor_suomi_kierros8_s3000.onnx` (best-validation checkpoint, total step 5 000). Visual A/B against
   the round-7 lineage on real 8 mm film (`koulutus/ajot/suomi14/vertailu_s13_vs_s14.jpg`): round 8 gives
   calmer colours – less magenta/orange cast and glow than the earlier model.

Input: simulated black-and-white film made from the colour image (random panchromatic or orthochromatic
response, tone curve, grain, blur, scratches and dust, JPEG compression), 384×384 crops.
Losses: L1 on a/b, VGG16 perceptual loss, GAN (DDColor's U-Net discriminator, weight 0.3), colourfulness loss,
and a chroma loss on 16×16 and 32×32 grids (penalises grey patches and over-saturation). EMA of the weights.
The fine-tuned model is slightly less colourful than the ground truth in validation; the ONNX export multiplies
a/b by a fixed gain.

## Evaluation

Validation set: held-out frames of the same sources (fade-corrected targets), 512×512.

| | a/b L1 (lower is better) | colourfulness vs. ground truth |
|---|---|---|
| Round 3 release (starting point of round 5) | 6.38 | 0.95 |
| Round 5 (v1.0.0), step 3 000 of 6 000 | 5.90 | 0.79 (×1.26 gain in the ONNX export) |

Round 5: validation error rose slightly after step 3 000, so the earlier checkpoint was released. On real Finnish
black-and-white feature films (1970s) it removed the magenta cast of round 3 and gave more neutral skin, wall and
clothing colours. The film styles change the colours subtly (palette and saturation), not drastically; the
Kodachrome style has the least training data (11 films).

Rounds 6–7 (sand and dust) were measured on the ground of a 1970s Finnish western (CIE b*, negative = blue,
positive = yellow; mean over the ground area):

| Frame | Round 5 | Round 7 (current) |
|---|---|---|
| close-up of sandy ground | −7.0 | −5.5 |
| dusty riding field | −5.0 | −2.4 |
| dust cloud | −2.8 | +2.3 |
| gravel road | +5.1 | +7.4 |

The validation set changed when the targeted material was added (a/b L1 of round 7: 6.36 on the new set, same as
the starting point). Other scenes (faces, clothing, vegetation) were unchanged in side-by-side comparison; the
current model is slightly more colourful (0.80 vs. 0.77, ×1.25 gain in the export).

### Rounds 8–13 (2026-11; historical run snapshot, current status unverified)

From each run's `loki.jsonl` (`koulutus/ajot/<ajo>/`). The validation set changed again in `suomi10` and
`suomi13`, so the numbers are only comparable within one lineage (`→` = start → best checkpoint):

| Run | Validation a/b L1 | Colourfulness |
|---|---|---|
| suomi8 (4 000) | 6.446 → 6.356 | 0.75 → 0.77 |
| suomi9 (5 000) | 6.356 → 6.329 | 0.77 → 0.80 |
| suomi10 (1 000) | 6.183 → 6.150 (new val set) | 0.81 → 0.81 |
| suomi10b (3 000) | 6.150 → 6.149 | 0.80 → 0.82 |
| suomi11 (3 000) | 6.150 → 6.017 | 0.80 → 0.78 |
| suomi11_ihmiset (3 000 recorded steps; run status unverified) | 6.037 → 6.008 @ step 1 000 | 0.75 → 0.76 |
| suomi13 (10 000, new val set, frozen encoder) | 6.805 → 6.743 | 0.79 → 0.91 |
| suomi14 (8 000 more steps, continues suomi13 @ 10 000, 20-source mix, encoder unfrozen) | 6.819 → 5.973 (best, total step 5 000) → 6.059 (final, step 10 000) | 1.03 → 0.786 |

## Limitations

- Colours are plausible, not historically verified. Clothing, cars and painted walls in particular may get a
  different colour than in reality, and can change colour between shots (BW2Color Movie's colour memory and
  scene memory reduce this).
- Bright, untextured ground (sand, dust, gravel) can still turn slightly bluish in close-ups, because in black
  and white it looks like snow; rounds 6–7 reduced but did not remove this.
- The training data is mostly American 16 mm industrial, educational and government films and US feature
  films, plus Finnish photographs; the model is less reliable on other kinds of material.
- Very dark scenes, heavy smoke and very small distant faces may stay grey; the application's quality control
  and uncoloured-area detector refill such areas with another film style.
- Skin tones of the training material are mostly of light-skinned people.

## Uncoloured-area detector

`models/tunnistin/varittamaton.onnx` – a small U-Net (3.2 M parameters, project code licence) that takes a
colorized frame (L/100, a/100, b/100) and outputs a mask of object-sized areas (faces, people, objects) left grey
in an otherwise coloured frame. It was trained on DDColor colorizations with synthetic desaturated regions;
its source-data lineage is inherited from DDColor and has not been separately cleared for redistribution.
Large grey backgrounds were included as negatives. Threshold 0.65, components touching the frame border and
areas under 0.4 % of the frame are ignored. The project code licence does not automatically license the weights.
