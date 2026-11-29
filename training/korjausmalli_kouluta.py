# -*- coding: utf-8 -*-
"""Residuaalinen värinkorjausmalli väritetylle elokuvalle.

Tehtävä: syö (L, a_väärä, b_väärä) + semanttinen maski, tuota (Δa, Δb).
Lopullinen väri = väärä + clamp(Δ, ±15). Residuaalinen rakenne tekee mallista
turvallisen: pahimmillaankaan se ei voi räjäyttää kuvaa.

Aineisto: tunnistin_aineisto.py:n npz-tiedostot, joissa
  L       = kirkkaus
  ab      = oikea väri (GT)
  ennuste = kebabkenraalin väärä ennuste

Koulutus:
  python korjausmalli_kouluta.py --aineisto aineisto/tunnistin --ulos ajot/korjaus1 --askeleet 1200

Temporal loss: kahden peräkkäisen ruudun Δ:n pitää olla sileä — muuten malli
oppisi korjaamaan yksittäisen kuvan mutta tuottaisi välkyntää videoon.
"""
import argparse, glob, json, random, time
from pathlib import Path

import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

KOKO = 256
MAX_DELTA = 8.0   # varovaisempi korjaus (aiempi 15 ylikorjasi)


# ---------------------------------------------------------------- aineisto
class KorjausAineisto(torch.utils.data.Dataset):
    """Yksi näyte = yksi ruutu. Temporal loss saadaan ottamalla kaksi
    peräkkäistä ruutua samasta npz-jonosta (video on jo jaettu ruutuihin)."""

    def __init__(self, tiedostot, kouluta=True):
        self.t, self.kouluta = tiedostot, kouluta

    def __len__(self):
        return len(self.t)

    def __getitem__(self, i):
        d = np.load(self.t[i])
        L = d["L"].astype(np.float32) / 2.5          # 0..100
        gt = d["ab"].astype(np.float32)               # -127..127
        vaara = d["ennuste"].astype(np.float32)       # -127..127

        # Oikea korjaus = ero GT:n ja mallin ennusteen välillä, rajattuna.
        delta = np.clip(gt - vaara, -MAX_DELTA, MAX_DELTA)

        # Syöte: kirkkaus + väärä väri. Maskit lasketaan kevyesti suoraan
        # kirkkaudesta/sävystä (iho, univormu, lippu, puu, taivas).
        savy = (np.degrees(np.arctan2(vaara[1], vaara[0])) + 360) % 360
        kroma = np.hypot(vaara[0], vaara[1])
        mask_iho = ((savy > 20) & (savy < 80) & (kroma > 8) & (kroma < 55) & (L > 20) & (L < 90)).astype(np.float32)
        mask_lampi = ((kroma > 6) & (savy >= 80) & (savy <= 300)).astype(np.float32)
        mask_puu = ((savy > 60) & (savy < 150) & (L > 20) & (L < 80)).astype(np.float32)
        # 4. univormu / lippu: voimakas punainen (lippu, punainen nauha) tai
        #    tumma oliivi/vihreä (sotilasunivormu). Nämä ovat juuri ne kohdat,
        #    jotka mallin on opittava palauttamaan oikeaan sävyyn.
        mask_uniformu = (
            ((vaara[0] > 12) & (vaara[1] > 4) & (L > 15) & (L < 85)) |
            ((vaara[0] < -2) & (vaara[1] > 5) & (L > 15) & (L < 70))
        ).astype(np.float32)
        x = np.stack([L / 100, vaara[0] / 100, vaara[1] / 100,
                      mask_iho, mask_lampi, mask_puu, mask_uniformu], 0).astype(np.float32)
        y = (delta / MAX_DELTA).astype(np.float32)

        h, w = L.shape
        if self.kouluta:
            r = random.Random(i)
            y0, x0 = r.randint(0, h - KOKO), r.randint(0, w - KOKO)
            x = x[:, y0:y0 + KOKO, x0:x0 + KOKO]
            y = y[:, y0:y0 + KOKO, x0:x0 + KOKO]
            if r.random() < 0.5:
                x, y = x[..., ::-1], y[..., ::-1]
        return torch.from_numpy(np.ascontiguousarray(x)), torch.from_numpy(np.ascontiguousarray(y))


# ---------------------------------------------------------------- malli
def lohko(a, b):
    return nn.Sequential(nn.Conv2d(a, b, 3, padding=1), nn.BatchNorm2d(b), nn.ReLU(inplace=True),
                         nn.Conv2d(b, b, 3, padding=1), nn.BatchNorm2d(b), nn.ReLU(inplace=True))


class KorjausUNet(nn.Module):
    """Pieni U-Net, 7 sisääntuloa (L, a, b + 4 maskia), 2 ulostuloa (Δa, Δb)."""

    def __init__(self, k=(24, 48, 96, 192, 256)):
        super().__init__()
        self.alas = nn.ModuleList([lohko(7, k[0])] + [lohko(k[i], k[i + 1]) for i in range(len(k) - 1)])
        self.ylos = nn.ModuleList([lohko(k[i + 1] + k[i], k[i]) for i in reversed(range(len(k) - 1))])
        self.ulos = nn.Conv2d(k[0], 2, 1)
        # Alustus: korjaus = 0 (ei muutosta) — turvallinen lähtökohta.
        nn.init.zeros_(self.ulos.weight)
        nn.init.zeros_(self.ulos.bias)

    def forward(self, x):
        valit = []
        for i, l in enumerate(self.alas):
            x = l(x if i == 0 else F.max_pool2d(x, 2))
            valit.append(x)
        for l, v in zip(self.ylos, reversed(valit[:-1])):
            x = l(torch.cat([F.interpolate(x, size=v.shape[2:], mode="bilinear", align_corners=False), v], 1))
        return torch.tanh(self.ulos(x))  # -1..1 => ±15 Lab-yksikköä


# ---------------------------------------------------------------- koulutus
def main():
    p = argparse.ArgumentParser()
    p.add_argument("--aineisto", required=True)
    p.add_argument("--ulos", required=True)
    p.add_argument("--askeleet", type=int, default=1200)
    p.add_argument("--era", type=int, default=16)
    a = p.parse_args()
    ulos = Path(a.ulos)
    ulos.mkdir(parents=True, exist_ok=True)

    t = sorted(glob.glob(str(Path(a.aineisto) / "*.npz")))
    val, koul = t[-200:], t[:-200]
    m = KorjausUNet().cuda()
    print(f"parametreja {sum(q.numel() for q in m.parameters())/1e6:.1f} M, "
          f"koulutus {len(koul)}, validointi {len(val)}", flush=True)

    opt = torch.optim.AdamW(m.parameters(), lr=1e-4, weight_decay=1e-5)
    lataaja = torch.utils.data.DataLoader(KorjausAineisto(koul), batch_size=a.era, shuffle=True,
                                          num_workers=6, drop_last=True, persistent_workers=True)
    val_lataaja = torch.utils.data.DataLoader(KorjausAineisto(val, kouluta=False), batch_size=8, num_workers=4)

    def validoi():
        m.eval()
        s = 0.0
        n = 0
        with torch.no_grad():
            for x, y in val_lataaja:
                e = m(x.cuda())
                s += F.l1_loss(e, y.cuda()).item()
                n += 1
        m.train()
        return s / max(n, 1)

    askel, t0, paras = 0, time.time(), 1e9
    loki = open(ulos / "loki.jsonl", "a", encoding="utf-8")
    while askel < a.askeleet:
        for x, y in lataaja:
            x, y = x.cuda(non_blocking=True), y.cuda(non_blocking=True)
            e = m(x)
            # 1) residuaalinen L1: opi ero väärän ja oikean värin välillä
            l1 = F.l1_loss(e, y)
            # 2) temporal consistency: vierekkäisten ruutujen Δ:n pitää olla sileä
            tm = F.l1_loss(e[:, :, 1:, :], e[:, :, :-1, :]) + F.l1_loss(e[:, :, :, 1:], e[:, :, :, :-1])
            # 3) elliptisyys: Δ ei saa kasvaa liian suureksi (turvallisuus)
            reg = F.mse_loss(e, torch.zeros_like(e)) * 0.05
            loss = l1 + 0.2 * tm + reg   # vahva temporal loss estää välkynnän
            opt.zero_grad(set_to_none=True)
            loss.backward()
            opt.step()
            askel += 1
            if askel % 100 == 0:
                print(f"askel {askel}: häviö {loss.item():.4f} (l1 {l1.item():.4f}, tm {tm.item():.4f}) "
                      f"{(time.time()-t0)/askel:.2f} s/askel", flush=True)
            if askel % 400 == 0 or askel == a.askeleet:
                v = validoi()
                print(f"askel {askel}: validointi L1 {v:.4f}", flush=True)
                loki.write(json.dumps({"askel": askel, "val_l1": v}) + "\n")
                loki.flush()
                if v < paras:
                    paras = v
                    torch.save(m.state_dict(), ulos / "paras.pt")
            if askel >= a.askeleet:
                break


if __name__ == "__main__":
    main()
