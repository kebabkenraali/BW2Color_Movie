//! Vilkkumisen poisto: kohtausrajat, optiseen virtaukseen perustuva aikatasaus (keskitetty ikkuna)
//! ja värien lukitus (iho / taivas / kasvillisuus).

use std::collections::VecDeque;

use rayon::prelude::*;

use crate::kuva::{Kentta, Taso};
use crate::virtaus::{ketjuta, kohdista, kohdista_kentta, virtaus};

pub const VIRTAUS_LEVEYS: usize = 480;

/// Kirkkaus (0..100) -> pieni harmaakuva (0..255) virtausta ja leikkauksia varten.
pub fn pieni_harmaa(l: &Taso) -> Taso {
    let s = (VIRTAUS_LEVEYS as f32 / l.w as f32).min(1.0);
    let mut g = l.clone();
    g.data.iter_mut().for_each(|v| *v = (*v * 2.55).clamp(0.0, 255.0));
    if s < 1.0 {
        g = g.koon(((l.w as f32 * s) as usize / 2 * 2).max(2), ((l.h as f32 * s) as usize / 2 * 2).max(2));
    }
    g
}

pub struct Leikkaukset {
    raja: f32,
    edellinen: Option<([f32; 32], Taso)>,
}

impl Leikkaukset {
    pub fn new(raja: f32) -> Self {
        Leikkaukset { raja, edellinen: None }
    }

    /// g: harmaakuva 0..255.
    pub fn onko(&mut self, g: &Taso) -> bool {
        let mut hist = [0.0f32; 32];
        for &v in &g.data {
            hist[((v.clamp(0.0, 255.0)) as usize / 8).min(31)] += 1.0;
        }
        let n = g.data.len().max(1) as f32;
        hist.iter_mut().for_each(|x| *x /= n);
        let mut tulos = false;
        if let Some((eh, eg)) = &self.edellinen {
            let ero_hist = 0.5 * hist.iter().zip(eh).map(|(a, b)| (a - b).abs()).sum::<f32>();
            let ero_pix = if eg.data.len() == g.data.len() {
                g.data.iter().zip(&eg.data).map(|(a, b)| (a.round() - b.round()).abs()).sum::<f32>() / n / 255.0
            } else {
                1.0
            };
            tulos = ero_hist > self.raja || (ero_hist > self.raja * 0.5 && ero_pix > 0.18);
        }
        self.edellinen = Some((hist, g.clone()));
        tulos
    }
}

struct Jasen<D> {
    data: Option<D>,
    ab: Kentta,
    ab_p: Kentta,
    g: Taso,
    kohtaus: usize,
    v_ed: Option<Kentta>,
    v_seur: Option<Kentta>,
}

/// Keskitetty ikkuna: kehyksen a/b on painotettu keskiarvo naapureista, jotka on siirretty
/// optisella virtauksella samaan kohtaan. Paino pienenee, jos kohdistus ei onnistu. Ei ylitä kohtausrajoja.
/// Virtaus lasketaan vain peräkkäisille kuville (molempiin suuntiin); kauemmas ketjutetaan.
pub struct Aikatasaus<D> {
    r: usize,
    virtaus: bool,
    voima: f32,
    paino_aika: Vec<f32>,
    jono: VecDeque<Jasen<D>>,
    seuraava: usize,
    kohtaus: usize,
}

impl<D> Aikatasaus<D> {
    pub fn new(ikkuna: usize, virtaus: bool, voima: f32) -> Self {
        let r = ikkuna / 2;
        let s = (r.max(1) as f32) * 0.75;
        Aikatasaus {
            r,
            virtaus,
            voima,
            paino_aika: (0..=r).map(|d| (-0.5 * (d as f32 / s).powi(2)).exp()).collect(),
            jono: VecDeque::new(),
            seuraava: 0,
            kohtaus: 0,
        }
    }

    /// `v_ed`: valmiiksi laskettu virtaus tästä kuvasta edelliseen (värimuisti laskee sen jo), muuten lasketaan.
    pub fn lisaa(&mut self, data: D, ab: Kentta, g: Taso, leikkaus: bool, v_ed: Option<Kentta>) -> Vec<(D, Kentta)> {
        if leikkaus {
            self.kohtaus += 1;
        }
        let ab_p = ab.koon(g.w, g.h);
        let mut uusi = Jasen { data: Some(data), ab, ab_p, g, kohtaus: self.kohtaus, v_ed: None, v_seur: None };
        if self.virtaus && self.r > 0 {
            if let Some(ed) = self.jono.back_mut() {
                if ed.kohtaus == self.kohtaus {
                    let (a, b) = match v_ed {
                        Some(b) => (virtaus(&ed.g, &uusi.g), b),
                        None => rayon::join(|| virtaus(&ed.g, &uusi.g), || virtaus(&uusi.g, &ed.g)),
                    };
                    ed.v_seur = Some(a);
                    uusi.v_ed = Some(b);
                }
            }
        }
        self.jono.push_back(uusi);
        let mut ulos = Vec::new();
        while self.seuraava + self.r < self.jono.len() {
            ulos.push(self.laske(self.seuraava));
            self.seuraava += 1;
            while self.seuraava > self.r {
                self.jono.pop_front();
                self.seuraava -= 1;
            }
        }
        ulos
    }

    pub fn tyhjenna(&mut self) -> Vec<(D, Kentta)> {
        let mut ulos = Vec::new();
        while self.seuraava < self.jono.len() {
            ulos.push(self.laske(self.seuraava));
            self.seuraava += 1;
        }
        self.jono.clear();
        self.seuraava = 0;
        ulos
    }

    fn laske(&mut self, i: usize) -> (D, Kentta) {
        let data = self.jono[i].data.take().expect("kehys laskettu kahdesti");
        if self.r == 0 || self.voima <= 0.0 {
            return (data, self.jono[i].ab.clone());
        }
        let j0 = &self.jono[i];
        let (gw, gh) = (j0.g.w, j0.g.h);
        let p0 = self.paino_aika[0];
        let mut sx: Vec<f32> = j0.ab_p.x.data.iter().map(|v| v * p0).collect();
        let mut sy: Vec<f32> = j0.ab_p.y.data.iter().map(|v| v * p0).collect();
        let mut sp = vec![p0; gw * gh];
        for suunta in [1i64, -1] {
            let mut v: Option<Kentta> = None;
            for d in 1..=self.r {
                let j = i as i64 + suunta * d as i64;
                if j < 0 || j as usize >= self.jono.len() || self.jono[j as usize].kohtaus != j0.kohtaus {
                    break;
                }
                let jj = &self.jono[j as usize];
                let (ab_j, g_j) = if self.virtaus {
                    let edellinen = &self.jono[(j - suunta) as usize];
                    let askel = if suunta > 0 { &edellinen.v_seur } else { &edellinen.v_ed };
                    let Some(askel) = askel else { break };
                    let uusi = match &v {
                        None => askel.clone(),
                        Some(vv) => ketjuta(vv, askel),
                    };
                    let k = (kohdista_kentta(&jj.ab_p, &uusi), kohdista(&jj.g, &uusi));
                    v = Some(uusi);
                    k
                } else {
                    (jj.ab_p.clone(), jj.g.clone())
                };
                let ero = Taso { w: gw, h: gh, data: j0.g.data.iter().zip(&g_j.data).map(|(a, b)| (a - b).abs()).collect() }.gauss(1.5);
                let pa = self.paino_aika[d];
                sx.par_iter_mut()
                    .zip(sy.par_iter_mut())
                    .zip(sp.par_iter_mut())
                    .enumerate()
                    .for_each(|(k, ((x, y), p))| {
                        let e = ero.data[k] / 6.0;
                        let l = (-0.5 * e * e).exp() * pa;
                        *x += ab_j.x.data[k] * l;
                        *y += ab_j.y.data[k] * l;
                        *p += l;
                    });
            }
        }
        let korjaus = Kentta {
            x: Taso { w: gw, h: gh, data: sx.iter().zip(&sp).zip(&j0.ab_p.x.data).map(|((s, p), a)| s / p - a).collect() },
            y: Taso { w: gw, h: gh, data: sy.iter().zip(&sp).zip(&j0.ab_p.y.data).map(|((s, p), a)| s / p - a).collect() },
        };
        let korjaus = korjaus.koon(j0.ab.w(), j0.ab.h());
        let mut ab = j0.ab.clone();
        let voima = self.voima;
        ab.x.data.par_iter_mut().zip(&korjaus.x.data).for_each(|(a, k)| *a += voima * k);
        ab.y.data.par_iter_mut().zip(&korjaus.y.data).for_each(|(a, k)| *a += voima * k);
        (data, ab)
    }
}

// --------------------------------------------------------------------------
// Värimuisti
// --------------------------------------------------------------------------
/// Kohtauksen värimuisti: väri on juokseva keskiarvo liikeradan varrella. Edellisen kuvan muisti ja
/// sen kuvamäärä kuljetetaan optisella virtauksella uuden kuvan kohdalle, ja mallin uusi väri lisätään
/// keskiarvoon samalla painolla kuin aiemmat (enintään `n_max` = voima/(1-voima) viimeistä kuvaa).
/// Näin esine pitää koko kohtauksen ajan värin, jota malli on sille enimmäkseen ehdottanut – ei ensimmäisen
/// kuvan arvausta eikä yksittäisen kuvan horjahdusta. Kohdissa, joissa kuljetettu kuva ei täsmää (esiin
/// tuleva tausta, nopea liike, kuvan reuna), keskiarvo alkaa alusta mallin väristä. Nollautuu leikkauksessa.
/// Korjaus lasketaan pienessä koossa ja lisätään täysikokoiseen väriin, joten mallin yksityiskohdat säilyvät.
pub struct Varimuisti {
    voima: f32,
    edellinen: Option<(Taso, Kentta, Taso)>, // pieni harmaa, muistin a/b ja kuvamäärä samassa koossa
    /// kohtausmuistin antama lähtöarvo seuraavan kohtauksen alkuun (a/b ja paino 0..1)
    siemen: Option<(Kentta, Taso)>,
}

impl Varimuisti {
    pub fn new(voima: f32) -> Self {
        Varimuisti { voima: voima.clamp(0.0, 0.98), edellinen: None, siemen: None }
    }

    /// Kohtauksen alkuun aiemman kohtauksen värit (painon verran): ne vastaavat useaa jo nähtyä kuvaa.
    pub fn aseta_siemen(&mut self, ab: Kentta, paino: Taso) {
        self.siemen = Some((ab, paino));
    }

    /// Muistin nykyinen väri (pienessä koossa), kohtausmuistin ankkuria varten.
    pub fn muisti_ab(&self) -> Option<&Kentta> {
        self.edellinen.as_ref().map(|e| &e.1)
    }

    pub fn kaytossa(&self) -> bool {
        self.voima > 0.0
    }

    /// Virtaus kuvasta `g` edelliseen (I_g(x) ≈ I_ed(x + v)); None kohtauksen alussa.
    pub fn virtaus_edelliseen(&self, g: &Taso, leikkaus: bool) -> Option<Kentta> {
        match &self.edellinen {
            Some((ge, _, _)) if !leikkaus && ge.w == g.w && ge.h == g.h => Some(virtaus(g, ge)),
            _ => None,
        }
    }

    pub fn kasittele(&mut self, g: &Taso, ab: Kentta, v_ed: Option<&Kentta>) -> Kentta {
        if !self.kaytossa() {
            return ab;
        }
        let (gw, gh) = (g.w, g.h);
        let ab_p = ab.koon(gw, gh);
        let n_max = self.voima / (1.0 - self.voima);
        let (ulos_p, maara) = match (&self.edellinen, v_ed) {
            (Some((ge, me, ne)), Some(v)) => {
                let ((mk, nk), gk) = rayon::join(|| (kohdista_kentta(me, v), kohdista(ne, v)), || kohdista(ge, v));
                let ero = Taso { w: gw, h: gh, data: g.data.iter().zip(&gk.data).map(|(a, b)| (a - b).abs()).collect() }.gauss(1.5);
                let mut u = ab_p.clone();
                let mut maara = Taso::new(gw, gh);
                u.x.data.par_chunks_mut(gw).zip(u.y.data.par_chunks_mut(gw)).zip(maara.data.par_chunks_mut(gw)).enumerate()
                    .for_each(|(y, ((rx, ry), rn))| {
                        for x in 0..gw {
                            let i = y * gw + x;
                            let (sx, sy) = (x as f32 + v.x.data[i], y as f32 + v.y.data[i]);
                            // kuvan ulkopuolelta tuleva kohta on uutta sisältöä
                            let n = if sx < 0.0 || sy < 0.0 || sx > (gw - 1) as f32 || sy > (gh - 1) as f32 {
                                0.0
                            } else {
                                let e = ero.data[i] / 6.0;
                                (nk.data[i] * (-0.5 * e * e).exp()).min(n_max)
                            };
                            let t = n / (n + 1.0);
                            rx[x] = t * mk.x.data[i] + (1.0 - t) * rx[x];
                            ry[x] = t * mk.y.data[i] + (1.0 - t) * ry[x];
                            rn[x] = n + 1.0;
                        }
                    });
                (u, maara)
            }
            _ => match self.siemen.take().filter(|(s, _)| s.w() == gw && s.h() == gh) {
                Some((s, p)) => {
                    let n0 = n_max.min(30.0);
                    let mut u = ab_p.clone();
                    u.x.data.iter_mut().zip(&s.x.data).zip(&p.data).for_each(|((a, b), t)| *a = t * b + (1.0 - t) * *a);
                    u.y.data.iter_mut().zip(&s.y.data).zip(&p.data).for_each(|((a, b), t)| *a = t * b + (1.0 - t) * *a);
                    (u, Taso { w: gw, h: gh, data: p.data.iter().map(|t| 1.0 + n0 * t).collect() })
                }
                None => (ab_p.clone(), Taso { w: gw, h: gh, data: vec![1.0; gw * gh] }),
            },
        };
        let korjaus = Kentta {
            x: Taso { w: gw, h: gh, data: ulos_p.x.data.iter().zip(&ab_p.x.data).map(|(u, a)| u - a).collect() },
            y: Taso { w: gw, h: gh, data: ulos_p.y.data.iter().zip(&ab_p.y.data).map(|(u, a)| u - a).collect() },
        }
        .koon(ab.w(), ab.h());
        self.edellinen = Some((g.clone(), ulos_p, maara));
        let mut ab = ab;
        ab.x.data.par_iter_mut().zip(&korjaus.x.data).for_each(|(a, k)| *a += k);
        ab.y.data.par_iter_mut().zip(&korjaus.y.data).for_each(|(a, k)| *a += k);
        ab
    }

    /// Kohtauksen vaihtuessa muisti tyhjennetään.
    pub fn nollaa(&mut self) {
        self.edellinen = None;
        self.siemen = None;
    }
}

/// Värin välkyntä kahden peräkkäisen kuvan välillä: edellisen a/b kuljetetaan virtauksella nykyisen
/// kohdalle ja verrataan niissä kohdissa, joissa kuva täsmää (Lab-yksikköä, 0 = täysin vakaa).
pub fn valkynta(g: &Taso, ab: &Kentta, g_ed: &Taso, ab_ed: &Kentta) -> Option<f32> {
    let v = virtaus(g, g_ed);
    let gk = kohdista(g_ed, &v);
    let abk = kohdista_kentta(ab_ed, &v);
    let ero = Taso { w: g.w, h: g.h, data: g.data.iter().zip(&gk.data).map(|(a, b)| (a - b).abs()).collect() }.gauss(1.0);
    let (mut s, mut n) = (0.0f64, 0usize);
    for i in 0..g.data.len() {
        if ero.data[i] < 4.0 {
            s += ((ab.x.data[i] - abk.x.data[i]).hypot(ab.y.data[i] - abk.y.data[i])) as f64;
            n += 1;
        }
    }
    if n * 4 < g.data.len() { None } else { Some((s / n as f64) as f32) }
}

// --------------------------------------------------------------------------
// Kylmän vuodon vaimennus: syaani-/violettiläikit lämpimässä ympäristössä
// (tummalle puulle/seinälle arvattu sinipurppura heikenee; sininen vaatetus,
// taivas ja lasi säilyvät, koska niiden blokin mediaanisävy on kylmä)
// --------------------------------------------------------------------------
pub fn vaimenna_vuoto(mut ab: Kentta, voima: f32) -> Kentta {
    if voima <= 0.0 {
        return ab;
    }
    let (w, h) = (ab.x.w, ab.x.h);
    let bw = 32usize;
    for by in (0..h).step_by(bw) {
        for bx in (0..w).step_by(bw) {
            let (x1, y1) = ((bx + bw).min(w), (by + bw).min(h));
            let (mut ma, mut mb, mut n) = (0.0f32, 0.0f32, 0usize);
            for y in by..y1 {
                for x in bx..x1 {
                    let i = y * w + x;
                    let (a, b) = (ab.x.data[i], ab.y.data[i]);
                    if a.hypot(b) > 6.0 {
                        ma += a;
                        mb += b;
                        n += 1;
                    }
                }
            }
            if n < 8 {
                continue;
            }
            ma /= n as f32;
            mb /= n as f32;
            // lämmin blokki: b selvästi positiivinen, sävy 10..95 astetta
            if mb <= 2.0 {
                continue;
            }
            let blokin_savy = mb.atan2(ma).to_degrees();
            if !(10.0..95.0).contains(&blokin_savy) {
                continue;
            }
            for y in by..y1 {
                for x in bx..x1 {
                    let i = y * w + x;
                    let (a, b) = (ab.x.data[i], ab.y.data[i]);
                    let c = a.hypot(b);
                    if c < 12.0 {
                        continue;
                    }
                    let savy = b.atan2(a).to_degrees();
                    let kylma = (175.0..280.0).contains(&savy) || (280.0..340.0).contains(&savy);
                    if !kylma {
                        continue;
                    }
                    let v = c * (1.0 - 0.55 * voima) / c;
                    ab.x.data[i] = a * v;
                    ab.y.data[i] = b * v;
                }
            }
        }
    }
    ab
}

// --------------------------------------------------------------------------
// Värien lukitus: kohtausankkuri, joka ei riipu nykyisestä väristä
// --------------------------------------------------------------------------
/// (sävykulma-alue astetta, kroma-alue, L-alue, vain yläosa)
fn luokan_rajat(nimi: &str) -> ((f32, f32), (f32, f32), (f32, f32), bool) {
    match nimi {
        "iho" => ((20.0, 80.0), (5.0, 55.0), (20.0, 95.0), false),
        "taivas" => ((195.0, 290.0), (4.0, 60.0), (45.0, 100.0), true),
        "kasvit" => ((95.0, 175.0), (5.0, 70.0), (10.0, 90.0), false),
        // Univormu: harmaa/khaki/oliivi. Poista taivassävyt (195-290 = cyan/sininen).
        //
        // kylmä/lämmin vuoto halutaan korjata. Kylläinen punainen (lippu,
        // Toinen alue (290-360) käsitellään erikseen luokkamaskissa.
        "univormu" => ((0.0, 195.0), (1.5, 22.0), (15.0, 88.0), false),
        _ => ((95.0, 175.0), (5.0, 70.0), (10.0, 90.0), false),
    }
}

#[inline]
fn pehmea(x: f32, ala: f32, yla: f32, reuna: f32) -> f32 {
    ((x - ala).min(yla - x) / reuna + 0.5).clamp(0.0, 1.0)
}

pub fn luokkamaski(nimi: &str, l: &Taso, ab: &Kentta) -> Taso {
    let ((s0, s1), (c0, c1), (l0, l1), yla) = luokan_rajat(nimi);
    let univormu_extra = nimi == "univormu";
    let koko_savy = s1 - s0 >= 359.0;
    let (w, h) = (l.w, l.h);
    let mut m = Taso::new(w, h);
    m.data.par_chunks_mut(w).enumerate().for_each(|(y, r)| {
        let yy = 1.0 - y as f32 / (h.max(2) - 1) as f32;
        let ym = if yla { ((yy - 0.35) / 0.25).clamp(0.0, 1.0) } else { 1.0 };
        for x in 0..w {
            let i = y * w + x;
            let (a, b) = (ab.x.data[i], ab.y.data[i]);
            let savy = (b.atan2(a).to_degrees() + 360.0) % 360.0;
            let c = a.hypot(b);
            let sv = if koko_savy { 1.0 } else { pehmea(savy, s0, s1, 12.0) };
            // Univormu: lisää toinen savyalue (290-360) = harmaat/vihreänharmaat
            if univormu_extra && savy >= 290.0 {
                let sv2 = pehmea(savy, 290.0, 360.0, 12.0);
                r[x] = sv2 * pehmea(c, c0, c1, 4.0) * pehmea(l.data[i], l0, l1, 8.0) * ym;
            } else {
                r[x] = sv * pehmea(c, c0, c1, 4.0) * pehmea(l.data[i], l0, l1, 8.0) * ym;
            }
        }
    });
    m.gauss(2.0)
}

/// Lukon luokkakohtaiset säätimet.
#[derive(Clone, Copy)]
struct LukkoParametrit {
    /// Kuollut alue: tätä pienempi ero ankkuriin jätetään koskematta.
    kuollut: f32,
    /// Yhden ruudun suurin sallittu siirto (Lab-yksikköä).
    eninta: f32,
    /// Iholla korjataan vain kylmään suuntaan (vihreä/laventeli), ei lämpimiin
    /// korostuksiin.
    vain_kylma: bool,
    /// Laajan korjausmaskin kroma- ja L-rajat.
    laaja_kroma: f32,
    laaja_l: (f32, f32),
    /// Laajennuksen leveys pikseleinä lukon resoluutiossa.
    laajennus: usize,
}

fn lukko_parametrit(nimi: &str) -> LukkoParametrit {
    match nimi {
        "iho" => LukkoParametrit { kuollut: 2.0, eninta: 8.0, vain_kylma: true, laaja_kroma: 30.0, laaja_l: (15.0, 95.0), laajennus: 23 },
        "univormu" => LukkoParametrit { kuollut: 2.0, eninta: 8.0, vain_kylma: false, laaja_kroma: 24.0, laaja_l: (15.0, 90.0), laajennus: 21 },
        "taivas" => LukkoParametrit { kuollut: 2.5, eninta: 10.0, vain_kylma: false, laaja_kroma: 45.0, laaja_l: (35.0, 100.0), laajennus: 21 },
        _ => LukkoParametrit { kuollut: 2.5, eninta: 10.0, vain_kylma: false, laaja_kroma: 55.0, laaja_l: (5.0, 95.0), laajennus: 21 },
    }
}

/// Laaja korjausmaski: luokan maskia laajennetaan, jotta myös sen sisällä
/// oleva vääränvärinen läikkä (esim. vihreä poski) tulee mukaan. Laajennus
/// rajataan kromalla ja kirkkaudella, jotta tausta, hiukset ja kylläiset
/// yksityiskohdat (huulet, veri) eivät siirry.
fn laaja_maski(strict: &Taso, l: &Taso, ankkuri: &Kentta, p: &LukkoParametrit) -> Taso {
    let n = p.laajennus | 1;
    let mut m = strict.laatikko(n);
    let k = n as f32;
    m.data.par_iter_mut().for_each(|v| *v = (*v * k).min(1.0));
    let w = m.w;
    m.data.par_chunks_mut(w).enumerate().for_each(|(y, r)| {
        for x in 0..w {
            let i = y * w + x;
            if r[x] <= 0.0 {
                continue;
            }
            let c = ankkuri.x.data[i].hypot(ankkuri.y.data[i]);
            let cg = pehmea(c, 0.0, p.laaja_kroma, 4.0);
            let lg = pehmea(l.data[i], p.laaja_l.0, p.laaja_l.1, 8.0);
            r[x] *= cg * lg;
        }
    });
    m.gauss(1.0)
}

/// Lisää yhden luokan siirron yhteiseen korjaussummaan. Siirto lasketaan
/// 16×16 blokeittain, jotta eri alueet (taivas, tunika, poski) saavat omat
/// ankkurinsa eikä koko kuvaan tule yhtä globaalia sävyä.
fn lisaa_siirto(
    ab: &Kentta,
    ankkuri: &Kentta,
    maski: &Taso,
    p: &LukkoParametrit,
    voima: f32,
    sx: &mut [f32],
    sy: &mut [f32],
    lkm: &mut [u8],
) {
    let (w, h) = (ab.w(), ab.h());
    let bw = 16usize;
    let bxn = w.div_ceil(bw);
    let byn = h.div_ceil(bw);
    let mut da = vec![0.0f32; bxn * byn];
    let mut db = vec![0.0f32; bxn * byn];
    for by in 0..byn {
        for bx in 0..bxn {
            let (x1, y1) = ((bx + 1) * bw, (by + 1) * bw);
            let (mut sa, mut sb, mut ca, mut cb, mut sw) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for y in by * bw..y1.min(h) {
                for x in bx * bw..x1.min(w) {
                    let i = y * w + x;
                    let m = maski.data[i];
                    if m <= 0.01 {
                        continue;
                    }
                    sw += m;
                    sa += ankkuri.x.data[i] * m;
                    sb += ankkuri.y.data[i] * m;
                    ca += ab.x.data[i] * m;
                    cb += ab.y.data[i] * m;
                }
            }
            if sw <= 0.0 {
                continue;
            }
            let dda = sa / sw - ca / sw;
            let ddb = sb / sw - cb / sw;
            let len = dda.hypot(ddb);
            if len <= p.kuollut {
                continue;
            }
            if p.vain_kylma && dda <= 0.0 && ddb <= 0.0 {
                continue;
            }
            let t = ((len - p.kuollut) / 2.0).clamp(0.0, 1.0);
            let t = t * t * (3.0 - 2.0 * t);
            let k = (p.eninta / len).min(1.0) * t;
            let bi = by * bxn + bx;
            da[bi] = dda * k;
            db[bi] = ddb * k;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let m = maski.data[i];
            if m <= 0.01 {
                continue;
            }
            let bi = (y / bw) * bxn + x / bw;
            let (dda, ddb) = (da[bi], db[bi]);
            if dda == 0.0 && ddb == 0.0 {
                continue;
            }
            sx[i] += voima * m * dda;
            sy[i] += voima * m * ddb;
            lkm[i] += 1;
        }
    }
}

struct LuokkaTila {
    /// Ankkurin kertymä: painotettu summa ja paino per pikseli.
    summa: Kentta,
    maara: Taso,
    /// Viimeisin luokan maski; tästä rakennetaan laaja korjausmaski.
    viime_maski: Taso,
    kertyma: usize,
    keskiarvo: [f32; 2],
    /// Pakastettu ankkuri ja korjausmaski.
    ankkuri: Option<Kentta>,
    maski: Option<Taso>,
}

impl LuokkaTila {
    fn tyhja() -> Self {
        LuokkaTila {
            summa: Kentta::new(1, 1),
            maara: Taso::new(1, 1),
            viime_maski: Taso::new(1, 1),
            kertyma: 0,
            keskiarvo: [0.0, 0.0],
            ankkuri: None,
            maski: None,
        }
    }
}

/// Pitää valittujen alueiden värin kohtauksen alussa tallennetussa ankkurissa.
///
/// Ankkuri tallennetaan pikselikohtaisesti ensimmäisistä luotettavista
/// ruuduista (`ankkuri_ruudut`, 0 = ei pakasteta). Sen jälkeen se kuljetetaan
/// eteenpäin optisella virtauksella yhdessä laajan korjausmaskin kanssa, eikä
/// maskia enää lasketa nykyisestä väristä. Tämä katkaisee takaisinkytkennän:
/// varjostuksen mukana muuttuva väri ei siirrä ankkuria, vaan korjaus vetää
/// sen takaisin kohtauksen alkuperäiseen sävyyn. Siirto lasketaan 16×16
/// blokeittain, joten taivas, iho ja univormu saavat toisistaan riippumattomat
/// ankkurit.
pub struct Varilukitus {
    voima: f32,
    luokat: Vec<String>,
    ankkuri_ruudut: usize,
    tila: Vec<LuokkaTila>,
    edellinen_g: Option<Taso>,
}

impl Varilukitus {
    pub fn new(voima: f32, luokat: &[String], ankkuri_ruudut: usize) -> Self {
        let tila = (0..luokat.len()).map(|_| LuokkaTila::tyhja()).collect();
        Varilukitus { voima, luokat: luokat.to_vec(), ankkuri_ruudut, tila, edellinen_g: None }
    }

    pub fn kaytossa(&self) -> bool {
        self.voima > 0.0 && !self.luokat.is_empty()
    }

    pub fn kasittele(&mut self, g: &Taso, l: &Taso, ab: Kentta, v_ed: Option<&Kentta>, leikkaus: bool) -> Kentta {
        if !self.kaytossa() {
            self.edellinen_g = Some(g.clone());
            return ab;
        }
        if leikkaus {
            for t in &mut self.tila {
                *t = LuokkaTila::tyhja();
            }
            self.edellinen_g = None;
        }
        let (w, h) = (g.w, g.h);
        let ab_p = ab.koon(w, h);
        let l_p = l.koon(w, h);
        // Luotettavuus: missä kuljetettu edellinen kuva täsmää nykyiseen.
        let rel = match (v_ed, &self.edellinen_g) {
            (Some(v), Some(ge)) if ge.w == w && ge.h == h => {
                let gk = kohdista(ge, v);
                let ero = Taso { w, h, data: g.data.iter().zip(&gk.data).map(|(a, b)| (a - b).abs()).collect() }.gauss(1.0);
                Some(ero)
            }
            _ => None,
        };
        let mut sx = vec![0.0f32; w * h];
        let mut sy = vec![0.0f32; w * h];
        let mut lkm = vec![0u8; w * h];
        for k in 0..self.luokat.len() {
            let nimi = self.luokat[k].clone();
            let p = lukko_parametrit(&nimi);
            let t = &mut self.tila[k];
            if let Some(ank) = &t.ankkuri {
                let mut ank2 = ank.clone();
                let mut m2 = t.maski.clone().unwrap_or_else(|| Taso::new(w, h));
                if let Some(v) = v_ed {
                    ank2 = kohdista_kentta(&ank2, v);
                    m2 = kohdista(&m2, v);
                    if let Some(ero) = &rel {
                        m2.data.par_iter_mut().zip(&ero.data).for_each(|(m, e)| {
                            let q = (-0.5 * (e / 6.0).powi(2)).exp();
                            *m *= q;
                        });
                    }
                }
                t.ankkuri = Some(ank2.clone());
                t.maski = Some(m2.clone());
                lisaa_siirto(&ab_p, &ank2, &m2, &p, self.voima, &mut sx, &mut sy, &mut lkm);
                continue;
            }
            let mc = luokkamaski(&nimi, &l_p, &ab_p);
            let ala: f32 = mc.data.iter().sum();
            let kelpaa = ala >= 0.002 * (w * h) as f32;
            if t.kertyma > 0 {
                if let Some(v) = v_ed {
                    t.summa = kohdista_kentta(&t.summa, v);
                    t.maara = kohdista(&t.maara, v);
                    if let Some(ero) = &rel {
                        for (s, e) in t.summa.x.data.iter_mut().zip(&ero.data) {
                            *s *= (-0.5 * (e / 6.0).powi(2)).exp();
                        }
                        for (s, e) in t.summa.y.data.iter_mut().zip(&ero.data) {
                            *s *= (-0.5 * (e / 6.0).powi(2)).exp();
                        }
                        t.maara.data.par_iter_mut().zip(&ero.data).for_each(|(m, e)| {
                            *m *= (-0.5 * (e / 6.0).powi(2)).exp();
                        });
                    }
                }
            } else {
                t.summa = Kentta::new(w, h);
                t.maara = Taso::new(w, h);
                t.viime_maski = Taso::new(w, h);
            }
            if kelpaa {
                for i in 0..w * h {
                    let m = mc.data[i];
                    if m <= 0.001 {
                        continue;
                    }
                    t.summa.x.data[i] += ab_p.x.data[i] * m;
                    t.summa.y.data[i] += ab_p.y.data[i] * m;
                    t.maara.data[i] += m;
                }
                t.viime_maski = mc;
                t.kertyma += 1;
                let (mut sa, mut sb, mut sn) = (0.0f32, 0.0f32, 0.0f32);
                for i in 0..w * h {
                    sa += t.summa.x.data[i];
                    sb += t.summa.y.data[i];
                    sn += t.maara.data[i];
                }
                if sn > 1e-3 {
                    t.keskiarvo = [sa / sn, sb / sn];
                }
            }
            if t.kertyma == 0 {
                continue;
            }
            let mut ank = Kentta::new(w, h);
            for i in 0..w * h {
                let n = t.maara.data[i];
                let (a, b) = if n > 1e-3 {
                    (t.summa.x.data[i] / n, t.summa.y.data[i] / n)
                } else {
                    // missä maski on nolla: ankkuri = nykyinen väri -> korjaus = 0
                    (ab_p.x.data[i], ab_p.y.data[i])
                };
                ank.x.data[i] = a;
                ank.y.data[i] = b;
            }
            let m2 = laaja_maski(&t.viime_maski, &l_p, &ank, &p);
            lisaa_siirto(&ab_p, &ank, &m2, &p, self.voima, &mut sx, &mut sy, &mut lkm);
            if self.ankkuri_ruudut > 0 && t.kertyma >= self.ankkuri_ruudut {
                t.ankkuri = Some(ank);
                t.maski = Some(m2);
                t.summa = Kentta::new(1, 1);
                t.maara = Taso::new(1, 1);
                t.viime_maski = Taso::new(1, 1);
            }
        }
        let mut ulos = ab;
        if ulos.w() == w && ulos.h() == h {
            for i in 0..w * h {
                let n = lkm[i];
                if n == 0 {
                    continue;
                }
                let k = n as f32;
                ulos.x.data[i] += sx[i] / k;
                ulos.y.data[i] += sy[i] / k;
            }
        } else {
            let mut korr = Kentta::new(w, h);
            for i in 0..w * h {
                let n = lkm[i];
                if n == 0 {
                    continue;
                }
                let k = n as f32;
                korr.x.data[i] = sx[i] / k;
                korr.y.data[i] = sy[i] / k;
            }
            let korr = korr.koon(ulos.w(), ulos.h());
            ulos.x.data.par_iter_mut().zip(&korr.x.data).for_each(|(a, d)| *a += d);
            ulos.y.data.par_iter_mut().zip(&korr.y.data).for_each(|(a, d)| *a += d);
        }
        self.edellinen_g = Some(g.clone());
        ulos
    }
}

#[cfg(test)]
mod lukko_testit {
    use super::*;

    fn kehys(w: usize, h: usize, sisalla: (f32, f32), ulkona: (f32, f32)) -> (Taso, Kentta) {
        let mut l = Taso::new(w, h);
        let mut ab = Kentta::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let s = (x as f32 - w as f32 / 2.0).hypot(y as f32 - h as f32 / 2.0) < (w.min(h) as f32 * 0.3);
                let (a, b) = if s { sisalla } else { ulkona };
                l.data[i] = if s { 65.0 } else { 40.0 };
                ab.x.data[i] = a;
                ab.y.data[i] = b;
            }
        }
        (l, ab)
    }

    fn keski(ab: &Kentta, w: usize, h: usize) -> (f32, f32) {
        let (mut a, mut b, mut n) = (0.0f32, 0.0f32, 0.0f32);
        for y in 0..h {
            for x in 0..w {
                let d = (x as f32 - w as f32 / 2.0).hypot(y as f32 - h as f32 / 2.0);
                if d < w.min(h) as f32 * 0.2 {
                    let i = y * w + x;
                    a += ab.x.data[i];
                    b += ab.y.data[i];
                    n += 1.0;
                }
            }
        }
        (a / n, b / n)
    }

    #[test]
    fn ankkuri_pitaa_ihon_varin() {
        let (w, h) = (96, 96);
        let (l, ab) = kehys(w, h, (10.0, 15.0), (0.0, -20.0));
        let mut lukko = Varilukitus::new(1.0, &["iho".to_string()], 4);
        for _ in 0..5 {
            let _ = lukko.kasittele(&l, &l, ab.clone(), None, false);
        }
        let (l2, mut kylma) = kehys(w, h, (2.0, 5.0), (0.0, -20.0));
        let _ = lukko.kasittele(&l2, &l2, kylma.clone(), None, false);
        let ulos = lukko.kasittele(&l2, &l2, kylma.clone(), None, false);
        let (ka, kb) = keski(&ulos, w, h);
        assert!(ka > 6.0, "a jäi kylmäksi: {ka}");
        assert!(kb > 10.0, "b jäi kylmäksi: {kb}");
        let (la, lb) = keski(&kylma, w, h);
        kylma.x.data[0] = 0.0; // hiljennä varoitus
        assert!(ka > la && kb > lb);
    }

    #[test]
    fn leikkaus_nollaa_ankkurin() {
        let (w, h) = (64, 64);
        let (l, ab) = kehys(w, h, (10.0, 15.0), (0.0, -20.0));
        let mut lukko = Varilukitus::new(1.0, &["iho".to_string()], 4);
        for _ in 0..5 {
            let _ = lukko.kasittele(&l, &l, ab.clone(), None, false);
        }
        let (l2, uusi) = kehys(w, h, (-8.0, 20.0), (0.0, 0.0));
        let ulos = lukko.kasittele(&l2, &l2, uusi.clone(), None, true);
        let (ka, kb) = keski(&ulos, w, h);
        assert!((ka - uusi.x.data[(h / 2) * w + w / 2]).abs() < 0.01);
        assert!((kb - uusi.y.data[(h / 2) * w + w / 2]).abs() < 0.01);
    }

    #[test]
    fn univormu_maski_osuu_harmaaseen_mutta_ei_punaiseen() {
        let mut l = Taso::new(8, 8);
        l.data.fill(55.0);
        let mut ab = Kentta::new(8, 8);
        ab.x.data.fill(2.0);
        ab.y.data.fill(10.0);
        let m = luokkamaski("univormu", &l, &ab);
        assert!(m.data[0] > 0.5, "khaki ei osunut: {}", m.data[0]);
        ab.x.data.fill(30.0);
        ab.y.data.fill(20.0);
        let m = luokkamaski("univormu", &l, &ab);
        assert!(m.data[0] < 0.1, "kylläinen punainen osui: {}", m.data[0]);
    }
}
