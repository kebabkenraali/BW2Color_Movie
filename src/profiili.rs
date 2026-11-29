//! Videokohtainen asetusprofiili: käy läpi näyteruudut ja päättää
//! parhaat esikäsittely-/vakautusasetukset mitattujen ominaisuuksien perusteella.
//!
//! Mitattavat asiat:
//!  - kohina: 3×3-laatikkokeskiarvosta poikkeavien pikselien määrä
//!    (korkeataajuinen energia; filmikohina ja pakkausartefaktit nostavat sitä)
//!  - resoluutio: alkuperäinen leveys×korkeus (pienennetty kuva vain mittausta varten)
//!  - liike: peräkkäisten näyteruutujen keskimääräinen harmaasvy-ero
//!    (ei optinen virtaus — suhteellinen vertailuun kohtausten välillä)
//!  - kohtaukset: montako leikkausta (näyteruutujen välinen ero > 28)
//!
//! Säännöt (kalibroitu Uuno/noint7/Omena-aineistolla):
//!  - kohina > 4.0 → bilateraalinen esikäsittely 0.60
//!  - kohina 2.5–4.0 → esikäsittely 0.35
//!  - kohina ≤ 2.5 → esikäsittely pois (metsätekstuurit kärsivät)
//!  - liike > 18 → aikatasausikkuna 15, tasausvoima 1.0
//!  - liike 9–18 → ikkuna 11
//!  - liike ≤ 9 → ikkuna 7
//!  - korkea resoluutio (≥900×700) → värimuisti 0.98 (muuten 0.99)

use anyhow::Result;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::kuva::Bgr;
use crate::video::{Tiedot, hae_kehys};
use crate::tuotanto::kohtausrajat;

#[derive(Clone, Debug)]
pub struct Profiili {
    /// Bilateraalinen esikohinanpoisto 0..1
    pub esikasi_voima: f32,
    /// Aikatasausikkuna (ruutua)
    pub ikkuna: usize,
    /// Tasausvoima 0..1
    pub tasaus_voima: f32,
    /// Värimuisti 0..1
    pub muisti: f32,
    /// Värilukitus 0..1
    pub lukitus: f32,
    /// Mitatut arvot käyttäjälle
    pub kohina: f32,
    pub liike: f32,
    pub leikkauksia: usize,
    pub leveys: usize,
    pub korkeus: usize,
}

impl Default for Profiili {
    fn default() -> Self {
        Profiili { esikasi_voima: 0.0, ikkuna: 9, tasaus_voima: 1.2, muisti: 0.99,
                   lukitus: 0.7, kohina: 0.0, liike: 0.0, leikkauksia: 0, leveys: 0, korkeus: 0 }
    }
}

impl Profiili {
    pub fn kuvaus(&self) -> String {
        format!("kohina {:.1}, liike {:.1}, {} leikkausta, {}×{} → esikäsittely {:.2}, ikkuna {}, tasaus {:.1}, muisti {:.2}, lukitus {:.1}",
                self.kohina, self.liike, self.leikkauksia, self.leveys, self.korkeus,
                self.esikasi_voima, self.ikkuna, self.tasaus_voima, self.muisti, self.lukitus)
    }
}

/// Yhden kohtauksen asetusprofiili.
#[derive(Clone, Debug)]
pub struct KohtausProfiili {
    /// Kohtauksen alkokehys
    pub alku: usize,
    /// Kohtauksen loppukehys
    pub loppu: usize,
    pub esikasi_voima: f32,
    pub ikkuna: usize,
    pub tasaus_voima: f32,
    pub muisti: f32,
    pub lukitus: f32,
    pub kohina: f32,
    pub liike: f32,
}

/// Kohtauskohtainen analyysi: jokaiselle kohtaukselle omat asetukset.
/// Käyttää samoja sääntöjä kuin `analysoi`, mutta laskee ne erikseen
/// kunkin kohtauksen ruuduista (esim. metsäkohtaus vs. studiotaivas).
pub fn analysoi_kohtauksittain(video: &str, naytteita_per_kohtaus: usize,
                               seis: &AtomicBool) -> Result<Vec<KohtausProfiili>> {
    let t = Tiedot::lue(video)?;
    let rajat = kohtausrajat(&t, 0.35, 0, 0, seis)?;
    let mut alut = vec![0usize];
    alut.extend(rajat);
    alut.push(t.n);
    let koko = t.koko_enintaan(320);
    let (alku_w, alku_h) = (t.w, t.h);
    let korkea_res = alku_w >= 900 || alku_h >= 700;
    let mut tulokset = Vec::new();
    for ik in 0..alut.len().saturating_sub(1) {
        let (a, b) = (alut[ik], alut[ik + 1]);
        if b <= a { continue; }
        let pituus = b - a;
        let n = naytteita_per_kohtaus.clamp(3, 16).min(pituus);
        let mut kohina = 0.0f32;
        let mut liike = 0.0f32;
        let mut edellinen: Option<Vec<u8>> = None;
        let mut laskettu = 0usize;
        for i in 0..n {
            if seis.load(Ordering::Relaxed) { break; }
            let f = a + ((i as f64 + 0.5) * pituus as f64 / n as f64) as usize;
            let k = hae_kehys(&t, f.min(t.n - 1), Some(koko))?;
            kohina += kohina_mittari(&k);
            let g = k.harmaa();
            if let Some(e) = &edellinen {
                if g.len() == e.len() {
                    let ero: f64 = g.iter().zip(e).map(|(x, y)| (*x as i32 - *y as i32).abs() as f64).sum();
                    liike += (ero / g.len() as f64) as f32;
                }
            }
            edellinen = Some(g);
            laskettu += 1;
        }
        if laskettu == 0 { continue; }
        kohina /= laskettu as f32;
        liike /= laskettu.saturating_sub(1).max(1) as f32;
        tulokset.push(KohtausProfiili {
            alku: a, loppu: b,
            esikasi_voima: if kohina > 4.0 { 0.6 } else if kohina > 2.5 { 0.35 } else { 0.0 },
            ikkuna: if liike > 18.0 { 15 } else if liike > 9.0 { 11 } else { 7 },
            tasaus_voima: if liike > 18.0 { 1.0 } else { 1.2 },
            muisti: if korkea_res { 0.98 } else { 0.99 },
            lukitus: if kohina > 2.5 { 0.8 } else { 0.7 },
            kohina, liike,
        });
    }
    Ok(tulokset)
}

/// Korkeataajuisen energian määrä: kuinka paljon kuva muuttuu
/// 3×3-laatikkosuodatuksessa. Filmikohina ja pakkausartefaktit nostavat arvoa.
fn kohina_mittari(k: &Bgr) -> f32 {
    let harmaa = k.harmaa();
    let (w, h) = (k.w, k.h);
    let mut ero = 0.0f64;
    let mut n = 0usize;
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let i = y * w + x;
            let mut s = 0u32;
            for dy in -1isize..=1 {
                for dx in -1isize..=1 {
                    s += harmaa[(y as isize + dy) as usize * w + (x as isize + dx) as usize] as u32;
                }
            }
            let keski = s as f32 / 9.0;
            ero += (harmaa[i] as f32 - keski).abs() as f64;
            n += 1;
        }
    }
    if n > 0 { (ero / n as f64) as f32 } else { 0.0 }
}

/// Käy videon läpi (enintään `naytteita` ruutua tasavälein) ja päätä asetukset.
pub fn analysoi(video: &str, naytteita: usize, seis: &AtomicBool) -> Result<Profiili> {
    let t = Tiedot::lue(video)?;
    let n = naytteita.clamp(4, 60).min(t.n);
    // Alkuperäinen resoluutio laadun arviointiin; pienennetty vain mittausta varten.
    let (alku_w, alku_h) = (t.w, t.h);
    let koko = t.koko_enintaan(320);
    let mut kohina = 0.0f32;
    let mut liike = 0.0f32;
    let mut leikkauksia = 0usize;
    let mut edellinen: Option<Vec<u8>> = None;
    let mut laskettu = 0usize;
    for i in 0..n {
        if seis.load(Ordering::Relaxed) { break; }
        let f = ((i as f64 + 0.5) * t.n as f64 / n as f64) as usize;
        let k = hae_kehys(&t, f, Some(koko))?;
        kohina += kohina_mittari(&k);
        let g = k.harmaa();
        if let Some(e) = &edellinen {
            if g.len() == e.len() {
                let ero: f64 = g.iter().zip(e).map(|(a, b)| (*a as i32 - *b as i32).abs() as f64).sum();
                let ka = ero / g.len() as f64;
                if ka > 28.0 { leikkauksia += 1; } else { liike += ka as f32; }
            }
        }
        edellinen = Some(g);
        laskettu += 1;
    }
    if laskettu == 0 { return Ok(Profiili::default()); }
    kohina /= laskettu as f32;
    liike /= laskettu.saturating_sub(1).max(1) as f32;

    let korkea_res = alku_w >= 900 || alku_h >= 700; // 1080p/720p lähde
    let p = Profiili {
        esikasi_voima: if kohina > 4.0 { 0.6 } else if kohina > 2.5 { 0.35 } else { 0.0 },
        ikkuna: if liike > 18.0 { 15 } else if liike > 9.0 { 11 } else { 7 },
        tasaus_voima: if liike > 18.0 { 1.0 } else { 1.2 },
        muisti: if korkea_res { 0.98 } else { 0.99 },
        lukitus: if kohina > 2.5 { 0.8 } else { 0.7 },
        kohina, liike, leikkauksia,
        leveys: alku_w, korkeus: alku_h,
    };
    Ok(p)
}
