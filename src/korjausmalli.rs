//! Residuaalinen värinkorjausmalli väritetylle videolle.
//! Oma pieni U-Net (3,2 M param) syö (L, a, b) + 3 semanttista maskia ja
//! palauttaa (Δa, Δb), joka lisätään alkuperäiseen väritykseen.
//! Ulos on rajattu ±15 Lab-yksikköön, joten malli ei voi räjäyttää kuvaa.

use std::path::PathBuf;

use anyhow::{Result, anyhow};
use ort::session::Session;
use ort::value::Tensor;

use crate::kuva::{Kentta, Taso};

const TIEDOSTO: &str = "korjausmalli/korjausmalli.onnx";
const LEVEYS: usize = 512;
const REUNA: usize = 16;
const MAX_DELTA: f32 = 8.0;   // varovaisempi korjaus (koulutettu ±8:lla)

pub fn polku() -> Option<PathBuf> {
    let p = crate::mallit::mallikansio().join(TIEDOSTO);
    p.is_file().then_some(p)
}

fn peili(i: i64, n: usize) -> usize {
    let n = n as i64;
    let mut i = i;
    if i < 0 { i = -i; }
    if i >= n { i = 2 * (n - 1) - i; }
    i.clamp(0, n - 1) as usize
}

fn sisaltoindeksi(x: usize, y: usize, sw: usize) -> usize {
    (y + REUNA) * sw + x + REUNA
}

pub struct KorjausMalli {
    istunto: Session,
    /// Edellisen ruudun korjaus (pienessä työkoossa). EMA tasaa mallin
    /// ruutukohtaista vaihtelua, joka muuten näkyy värivälkyntänä.
    edellinen_delta: Option<Kentta>,
}

impl KorjausMalli {
    pub fn lataa(laite: &str) -> Result<KorjausMalli> {
        let p = polku().ok_or_else(|| anyhow!("correction model not found ({TIEDOSTO})"))?;
        let istunto = if laite == "cpu" {
            crate::mallit::luo_istunto(&p, false)?
        } else {
            crate::mallit::luo_istunto(&p, true).or_else(|_| crate::mallit::luo_istunto(&p, false))?
        };
        Ok(KorjausMalli { istunto, edellinen_delta: None })
    }

    /// Nollaa ajallinen korjaushistoria kohtausrajan kohdalla.
    pub fn nollaa(&mut self) {
        self.edellinen_delta = None;
    }

    /// Korjaa värityksen. `l` = kirkkaus 0..100, `ab` = Lab a/b samassa koossa.
    /// Palauttaa uuden ab-kentän. `voima` 0..1 skaalaa korjauksen (0 = ei muutosta).
    pub fn korjaa(&mut self, l: &Taso, ab: &Kentta, voima: f32) -> Result<Kentta> {
        if voima <= 0.0 {
            return Ok(ab.clone());
        }
        let (w0, h0) = (l.w, l.h);
        let s = (LEVEYS as f32 / w0 as f32).min(1.0);
        let (w, h) = (((w0 as f32 * s) as usize).max(16), ((h0 as f32 * s) as usize).max(16));
        let (lp, abp) = (l.koon(w, h), ab.koon(w, h));
        let (sw, sh) = ((w + 2 * REUNA).div_ceil(16) * 16, (h + 2 * REUNA).div_ceil(16) * 16);
        let p = sw * sh;
        let mut syote = vec![0.0f32; 7 * p];

        for y in 0..sh {
            let yy = peili(y as i64 - REUNA as i64, h);
            for x in 0..sw {
                let xx = peili(x as i64 - REUNA as i64, w);
                let i = yy * w + xx;
                let o = y * sw + x;
                let lv = lp.data[i];
                let a = abp.x.data[i];
                let b = abp.y.data[i];
                let savy = (b.atan2(a).to_degrees() + 360.0) % 360.0;
                let kroma = a.hypot(b);
                let mask_iho = if savy > 20.0 && savy < 80.0 && kroma > 8.0 && kroma < 55.0 && lv > 20.0 && lv < 90.0 { 1.0 } else { 0.0 };
                let mask_lampi = if kroma > 6.0 && savy >= 80.0 && savy <= 300.0 { 1.0 } else { 0.0 };
                let mask_puu = if savy > 60.0 && savy < 150.0 && lv > 20.0 && lv < 80.0 { 1.0 } else { 0.0 };
                // 4. univormu/lippu: voimakas punainen tai tumma oliivi/vihreä
                let mask_uniformu = if (a > 12.0 && b > 4.0 && lv > 15.0 && lv < 85.0) ||
                                       (a < -2.0 && b > 5.0 && lv > 15.0 && lv < 70.0) { 1.0 } else { 0.0 };
                syote[o] = lv / 100.0;
                syote[p + o] = a / 100.0;
                syote[2 * p + o] = b / 100.0;
                syote[3 * p + o] = mask_iho;
                syote[4 * p + o] = mask_lampi;
                syote[5 * p + o] = mask_puu;
                syote[6 * p + o] = mask_uniformu;
            }
        }
        let x = Tensor::from_array(([1usize, 7, sh, sw], syote))?;
        let ulos = self.istunto.run(ort::inputs![x])?;
        let (_, arvot) = ulos[0].try_extract_tensor::<f32>()?;

        let mut raaka = Kentta::new(w0, h0);
        for y in 0..h {
            for x in 0..w {
                let o = sisaltoindeksi(x, y, sw);
                let (xx, yy) = if s == 1.0 { (x, y) } else {
                    (((x as f32 / s) as usize).min(w0 - 1), ((y as f32 / s) as usize).min(h0 - 1))
                };
                let j = yy * w0 + xx;
                raaka.x.data[j] = arvot[o] * MAX_DELTA * voima;
                raaka.y.data[j] = arvot[p + o] * MAX_DELTA * voima;
            }
        }
        // Ajallinen EMA: korjaus ei saa hyppiä ruudusta toiseen.
        // Paino 0.25 uudelle / 0.75 vanhalle => korjaus seuraa kohdetta
        // hitaasti eikä tuota värivälkyntää.
        let delta = if let Some(ed) = &self.edellinen_delta {
            let mut d = Kentta::new(w0, h0);
            for i in 0..raaka.x.data.len() {
                d.x.data[i] = 0.75 * ed.x.data[i] + 0.25 * raaka.x.data[i];
                d.y.data[i] = 0.75 * ed.y.data[i] + 0.25 * raaka.y.data[i];
            }
            d
        } else {
            raaka
        };
        self.edellinen_delta = Some(delta.clone());

        let mut tulos = ab.clone();
        for i in 0..delta.x.data.len() {
            tulos.x.data[i] += delta.x.data[i];
            tulos.y.data[i] += delta.y.data[i];
        }
        Ok(tulos)
    }
}

#[cfg(test)]
mod testit {
    use super::*;

    #[test]
    fn korjausennuste_poimitaan_peilireunan_sisalta() {
        let sw = 64;
        assert_eq!(sisaltoindeksi(0, 0, sw), REUNA * sw + REUNA);
        assert_eq!(sisaltoindeksi(3, 5, sw), (5 + REUNA) * sw + 3 + REUNA);
    }
}
