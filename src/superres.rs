//! Super-resolution: Real-ESRGAN x2 (BSD-3-Clause, lähde mainittava).
//! Käyttää samaa DirectML-istuntoa kuin väri-mallit, joten se toimii GPU:lla.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, anyhow};
use ort::session::Session;
use ort::value::Tensor;

use crate::kuva::Bgr;
use crate::mallit::luo_istunto;
use crate::video::{Kirjoittaja, Kirjoitusasetukset, Lukija, Tiedot};
use crate::{edistys, loki};

const NIMI: &str = "real_esrgan_x2";

pub fn polku() -> Option<PathBuf> {
    let p = crate::mallit::mallikansio().join(NIMI).join(format!("{}.onnx", NIMI));
    p.is_file().then_some(p)
}

/// Kuva BGR -> 2x BGR. Yksi DirectML-inferenssi 512 px paloissa (16 px reuna).
pub struct Yloskertaaja {
    istunto: Session,
    pala: usize,
}

impl Yloskertaaja {
    pub fn new(laite: &str, pala: usize) -> Result<Self> {
        let p = polku().ok_or_else(|| anyhow!("Super-resolution model {} is not installed.", NIMI))?;
        let istunto = luo_istunto(&p, laite != "cpu")?;
        Ok(Yloskertaaja { istunto, pala })
    }

    fn heijasta(i: i64, n: usize) -> usize {
        let n = n as i64;
        if n <= 1 { return 0; }
        let mut i = i;
        while i < 0 || i >= n {
            if i < 0 { i = -i; }
            if i >= n { i = 2 * n - 2 - i; }
        }
        i as usize
    }

    fn pala(&mut self, k: &Bgr, sx0: usize, sy0: usize, sw: usize, sh: usize, ulos: &mut Bgr) -> Result<()> {
        let pad = 16usize;
        let (tw, th) = (self.pala, self.pala);
        let mut syote = vec![0.0f32; 3 * tw * th];
        for y in 0..th {
            for x in 0..tw {
                let ix = Self::heijasta(sx0 as i64 + x as i64 - pad as i64, k.w);
                let iy = Self::heijasta(sy0 as i64 + y as i64 - pad as i64, k.h);
                let s = (iy * k.w + ix) * 3;
                let d = y * tw + x;
                syote[d] = k.data[s + 2] as f32 / 255.0;
                syote[tw * th + d] = k.data[s + 1] as f32 / 255.0;
                syote[2 * tw * th + d] = k.data[s] as f32 / 255.0;
            }
        }
        let x = Tensor::from_array(([1usize, 3, th, tw], syote))?;
        let tulos = self.istunto.run(ort::inputs![x])?;
        let (muoto, arvot) = tulos[0].try_extract_tensor::<f32>()?;
        let oh = muoto[2] as usize;
        let ow = muoto[3] as usize;
        let t = ow * oh;
        for y in 0..sh {
            for x in 0..sw {
                let oy = y + pad;
                let ox = x + pad;
                let dy = sy0 * 2 + y;
                let dx = sx0 * 2 + x;
                if dx >= ulos.w || dy >= ulos.h { continue; }
                let s = oy * ow + ox;
                let d = (dy * ulos.w + dx) * 3;
                ulos.data[d] = (arvot[2 * t + s] * 255.0).clamp(0.0, 255.0) as u8;
                ulos.data[d + 1] = (arvot[t + s] * 255.0).clamp(0.0, 255.0) as u8;
                ulos.data[d + 2] = (arvot[s] * 255.0).clamp(0.0, 255.0) as u8;
            }
        }
        let _ = oh;
        Ok(())
    }

    pub fn suurenda(&mut self, k: &Bgr) -> Result<Bgr> {
        let (w, h) = (k.w, k.h);
        let mut ulos = Bgr::new(w * 2, h * 2);
        let step = self.pala.saturating_sub(32).max(64);
        for ty in 0..h.div_ceil(step) {
            for tx in 0..w.div_ceil(step) {
                let x0 = tx * step;
                let y0 = ty * step;
                let sw = (w - x0).min(step);
                let sh = (h - y0).min(step);
                self.pala(k, x0, y0, sw, sh, &mut ulos)?;
            }
        }
        Ok(ulos)
    }
}

/// Koko videon ylös skaalaus 2x. Ääni kopioidaan sellaisenaan.
pub fn aja(video: &str, ulos: &str, laite: &str, koodekki: &str, crf: u32, pala: usize, seis: Arc<AtomicBool>) -> Result<String> {
    if polku().is_none() {
        return Err(anyhow!("Super-resolution model {} is not installed (Add-ons).", NIMI));
    }
    let t = Tiedot::lue(video)?;
    let mut t2 = t.clone();
    t2.w = t.w * 2;
    t2.h = t.h * 2;
    let lukija = Lukija::avaa(&t, 0, 0, None)?;
    let asetukset = Kirjoitusasetukset {
        aanilahde: Some(video),
        aanilahde_ulkopuolinen: false,
        alku_s: 0.0,
        kesto_s: 0.0,
        koodekki,
        crf,
    };
    let mut kirj = Kirjoittaja::avaa(ulos, &t2, &asetukset)?;
    let mut malli = Yloskertaaja::new(laite, pala)?;
    let mut n = 0usize;
    loki(&format!("Super-resolution: {}x{} -> {}x{}, model {}", t.w, t.h, t2.w, t2.h, NIMI));
    let tulos = (|| -> Result<()> {
        for k in lukija {
            if seis.load(Ordering::Relaxed) { return Err(anyhow!("Cancelled.")); }
            let suurennus = malli.suurenda(&k)?;
            kirj.kirjoita(&suurennus)?;
            n += 1;
            edistys(&format!("Super-resolution: {n}/{}", t.n), n, t.n);
        }
        Ok(())
    })();
    match tulos {
        Ok(()) => {
            kirj.sulje()?;
            loki(&format!("Super-resolution: {} frames -> {}", n, ulos));
            Ok(format!("{} ({} frames, {}x{})", ulos, n, t2.w, t2.h))
        }
        Err(e) => {
            kirj.keskeyta();
            Err(e)
        }
    }
}
