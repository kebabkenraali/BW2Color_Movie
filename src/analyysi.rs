//! Kohtausanalyysi: jokaiseen kohtaukseen kiinnipiste, ehdotukset (DDColor-tyylit, referenssillä myös
//! B ja E) ja näkömallin valitsema paras väritystapa. Tulos tallennetaan Exemplar-projektiin.
//! Käsin valittuihin kiinnipisteisiin ei kosketa, ja keskeytetty analyysi jatkuu siitä mihin jäi.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, bail};

use crate::kuva::{Bgr, Kentta};
use crate::nako;
use crate::resepti::{KIRJAIMET, Kiinnipiste, Projekti, Referenssit, Resepti, ehdokkaat};
use crate::tuotanto::{Edistys, aja_resepti, kohtausrajat};
use crate::vari::lab_bgr;
use crate::video::{Tiedot, aikateksti, hae_kehys};
use crate::{edistys, loki};

#[derive(Clone)]
pub struct AnalyysiAsetukset {
    pub leikkaus_raja: f32,
    pub ddcolor: String,
    pub laite: String,
    pub nako_malli: String,
    /// lyhyemmät kohtaukset saavat värinsä naapureista (interpolointi)
    pub min_kesto_s: f64,
    /// enintään näin monta uutta analyysiä (0 = kaikki)
    pub enintaan: usize,
}

pub struct Yhteenveto {
    pub kohtauksia: usize,
    pub analysoitu: usize,
    pub lyhyita: usize,
    /// kohtaukset, joissa on jo valittu kiinnipiste (käsin tai aiemmassa analyysissä)
    pub valmiiksi_valittuja: usize,
    pub virheita: usize,
}

pub fn kuvakansio(projekti: &str) -> PathBuf {
    let p = Path::new(projekti);
    p.with_file_name(format!("{}_kuvat", p.file_stem().unwrap_or_default().to_string_lossy()))
}

/// Ajaa analyysin. `tulos` kutsutaan jokaisesta valmiista kiinnipisteestä (tallennusta varten).
pub fn kohtausanalyysi(p: &Projekti, kuvat: &Path, a: &AnalyysiAsetukset, seis: &AtomicBool,
                       tulos: &mut dyn FnMut(Kiinnipiste)) -> Result<Yhteenveto> {
    let t = Tiedot::lue(&p.video)?;
    loki("Scene analysis: finding scene cuts…");
    let rajat = kohtausrajat(&t, a.leikkaus_raja, 0, 0, seis)?;
    let mut reunat = vec![0usize];
    reunat.extend(&rajat);
    reunat.push(t.n);
    let kohtaukset: Vec<(usize, usize)> = reunat.windows(2).filter(|w| w[1] > w[0]).map(|w| (w[0], w[1])).collect();
    let min_kuvia = (a.min_kesto_s * t.fps).round() as usize;
    let _ = std::fs::create_dir_all(kuvat);
    let refit = Referenssit::default();
    let mut y = Yhteenveto { kohtauksia: kohtaukset.len(), analysoitu: 0, lyhyita: 0, valmiiksi_valittuja: 0, virheita: 0 };
    let tehtavat: Vec<(usize, usize, Option<&Kiinnipiste>)> = kohtaukset
        .iter()
        .filter_map(|&(alku, loppu)| {
            if loppu - alku < min_kuvia {
                y.lyhyita += 1;
                return None;
            }
            let olemassa: Vec<&Kiinnipiste> = p.kiinnipisteet.iter().filter(|k| k.kehys >= alku && k.kehys < loppu).collect();
            if olemassa.iter().any(|k| !k.valinta.is_empty()) {
                y.valmiiksi_valittuja += 1;
                return None; // valinta on jo tehty (käsin tai aiemmassa analyysissä)
            }
            Some((alku, loppu, olemassa.first().copied()))
        })
        .collect();
    let n = if a.enintaan > 0 { tehtavat.len().min(a.enintaan) } else { tehtavat.len() };
    loki(&format!("Scenes {}, to analyse {} (short ones under {:.1} s: {}, already chosen: {}).",
                  y.kohtauksia, n, a.min_kesto_s, y.lyhyita, y.valmiiksi_valittuja));
    // Kaksi vaihetta, jotta väritysmallit (ONNX/DirectML) ja näkömalli (Ollama) eivät tarvitse
    // näytönohjaimen muistia yhtä aikaa: 12 Gt ei riitä molemmille.
    let ehdotuskansio = kuvat.join("analyysi");
    let _ = std::fs::create_dir_all(&ehdotuskansio);
    let koko = t.koko_enintaan(640);
    let mut valmiit: Vec<(usize, usize, String, Vec<(String, Resepti, PathBuf)>)> = Vec::new();
    let mut valitut_menetelmat: Vec<(usize, String)> = Vec::new();
    let mut ed = Edistys::new("Scene analysis 1/2 (suggestions)", n);
    for (i, &(alku, loppu, olemassa)) in tehtavat.iter().take(n).enumerate() {
        if seis.load(Ordering::Relaxed) {
            bail!("Cancelled during the suggestion step ({i}/{n}); computed suggestions are kept and resume next time.");
        }
        // kohtauksen keskikohta tai siinä jo oleva (valitsematon) kiinnipiste
        let kehys = olemassa.map(|k| k.kehys).unwrap_or((alku + loppu) / 2);
        let referenssi = olemassa.map(|k| k.referenssi.clone()).unwrap_or_default();
        match laske_ehdotukset(&t, kehys, &referenssi, koko, a, &refit, &ehdotuskansio) {
            Ok(e) => valmiit.push((kehys, loppu - alku, referenssi, e)),
            Err(e) => {
                y.virheita += 1;
                loki(&format!("  {}: suggestions failed: {e:#}", aikateksti(t.aika(kehys))));
            }
        }
        ed.paivita(i + 1);
    }
    crate::mallit::vapauta();
    let n2 = valmiit.len();
    let mut ed = Edistys::new("Scene analysis 2/2 (vision model)", n2);
    for (i, (kehys, kesto, referenssi, ehdotukset)) in valmiit.into_iter().enumerate() {
        if seis.load(Ordering::Relaxed) {
            nako::vapauta_malli(&a.nako_malli);
            bail!("Cancelled ({i}/{n2} scenes chosen, results saved; resumes next time).");
        }
        // Naapurikohtausten valitut menetelmät (edellinen + seuraava, jos jo tiedossa)
        let naapurit: Vec<(usize, String)> = valitut_menetelmat.iter()
            .filter(|(f, _)| *f != kehys)
            .rev().take(4).cloned().collect();
        match valitse(kehys, &referenssi, ehdotukset, a, &naapurit) {
            Ok((kp, kuva)) => {
                valitut_menetelmat.push((kehys, kp.resepti.menetelma.clone()));
                let _ = std::fs::copy(&kuva, kuvat.join(format!("kp_{kehys:07}.png")));
                if let Ok(i) = image::open(&kuva) {
                    let _ = i.to_rgb8().save(kuvat.join(format!("kp_{kehys:07}.jpg")));
                }
                loki(&format!("  {} ({:.1} s) {}: {} – {}", aikateksti(t.aika(kehys)), kesto as f64 / t.fps,
                              kp.valinta, kp.resepti.kuvaus(), kp.analyysi));
                tulos(kp);
                y.analysoitu += 1;
            }
            Err(e) => {
                y.virheita += 1;
                loki(&format!("  {}: the vision model's choice failed: {e:#}", aikateksti(t.aika(kehys))));
                if y.virheita >= 5 && y.analysoitu == 0 {
                    nako::vapauta_malli(&a.nako_malli);
                    bail!("The analysis failed repeatedly: {e:#}");
                }
            }
        }
        ed.paivita(i + 1);
    }
    nako::vapauta_malli(&a.nako_malli);
    edistys(&format!("Scene analysis done: {}/{n} scenes", y.analysoitu), n, n.max(1));
    Ok(y)
}

/// Laskee kohtauksen ehdotukset ja tallentaa ne kansioon (olemassa olevat käytetään uudelleen).
fn laske_ehdotukset(t: &Tiedot, kehys: usize, referenssi: &str, koko: (usize, usize), a: &AnalyysiAsetukset,
                    refit: &Referenssit, kansio: &Path) -> Result<Vec<(String, Resepti, PathBuf)>> {
    // Suodata tyhjät ehdokkaat ENSIN, jotta kirjaimet ovat A,B,C... ilman reikiä.
    let kaytettavat: Vec<Resepti> = ehdokkaat(&a.ddcolor, referenssi, 0.7)
        .into_iter().flatten().collect();
    let reseptit: Vec<(String, Resepti)> = KIRJAIMET
        .iter().take(kaytettavat.len())
        .map(|s| s.to_string())
        .zip(kaytettavat)
        .collect();
    let polku = |k: &str| kansio.join(format!("kp_{kehys:07}_{}_{k}.png", a.ddcolor));
    if reseptit.iter().all(|(k, _)| polku(k).is_file()) {
        return Ok(reseptit.into_iter().map(|(k, r)| { let p = polku(&k); (k, r, p) }).collect());
    }
    let kuva = hae_kehys(t, kehys, Some(koko))?;
    let mut ab: HashMap<String, Kentta> = HashMap::new();
    let mut ulos = Vec::new();
    for (k, r) in reseptit {
        let (l, abr) = aja_resepti(&r, &kuva, &mut ab, &a.laite, refit)?;
        let b = lab_bgr(&l, &abr);
        let p = polku(&k);
        image::save_buffer(&p, &b.rgb(), b.w as u32, b.h as u32, image::ExtendedColorType::Rgb8)?;
        ulos.push((k, r, p));
    }
    Ok(ulos)
}

fn valitse(kehys: usize, referenssi: &str, ehdotukset: Vec<(String, Resepti, PathBuf)>, a: &AnalyysiAsetukset,
           naapurit: &[(usize, String)])
           -> Result<(Kiinnipiste, PathBuf)> {
    // Objektiivinen mitta 1: keskikroma. Mitta 2: a/b-kroman hajonta (liian suuri = vuoto).
    let mut vertailu = Vec::new();
    let mut kromat: Vec<(String, f32, f32)> = Vec::new();
    for (k, r, p) in &ehdotukset {
        let i = image::open(p)?.to_rgb8();
        let bgr = Bgr::rgb_kuvasta(i.width() as usize, i.height() as usize, i.as_raw());
        let lab = crate::vari::bgr_lab(&bgr);
        let kr = crate::vari::kroma(&lab.ab).keskiarvo();
        // Hajonta: a/b-kenttien keskihajonta (liian suuri = värivuoto)
        let n = lab.ab.x.data.len().max(1) as f32;
        let am = lab.ab.x.data.iter().sum::<f32>() / n;
        let bm = lab.ab.y.data.iter().sum::<f32>() / n;
        let haj = ((lab.ab.x.data.iter().map(|v| (v - am).powi(2)).sum::<f32>()
                  + lab.ab.y.data.iter().map(|v| (v - bm).powi(2)).sum::<f32>())
                  / n / 2.0).sqrt();
        kromat.push((k.clone(), kr, haj));
        vertailu.push((k.clone(), r.kuvaus(), bgr));
    }
    let s = nako::suosittele_vakaasti(&a.nako_malli, &vertailu, true)?;

    // Pisteytys 50/50: vision-mallin sijoitus + objektiivinen kroma/hajonta.
    // Lisäksi temporal consistency: naapurikohtausten valinnat (menetelmä) antavat bonuksen.
    let ka: f32 = kromat.iter().map(|(_, v, _)| *v).sum::<f32>() / kromat.len().max(1) as f32;
    let visualize = |k: &str| -> f32 {
        let e = kromat.iter().find(|(n, _, _)| n == k);
        match e {
            Some((_, kr, haj)) => {
                // Ihanteellinen kroma ~ka, liian matala tai liian korkea vähentää.
                let kroma_p = (1.0 - (*kr - ka).abs() / (ka + 1.0)).clamp(0.0, 1.0);
                // Hajonta: kohtalainen (alle 2x kroma) on hyvä.
                let haj_p = (1.0 - (*haj - *kr * 1.5).abs() / (*kr * 1.5 + 1.0)).clamp(0.0, 1.0);
                0.6 * kroma_p + 0.4 * haj_p
            }
            None => 0.0,
        }
    };
    let temporal = |menetelma: &str| -> f32 {
        if naapurit.is_empty() { return 0.0; }
        let osumat = naapurit.iter().filter(|(_, m)| m == menetelma).count();
        osumat as f32 / naapurit.len() as f32
    };

    let mut parhaat: Vec<(f32, String)> = vertailu.iter().map(|(k, _, _)| {
        let obj = visualize(k);
        let men = ehdotukset.iter().find(|e| e.0 == *k).map(|e| e.1.menetelma.as_str()).unwrap_or("");
        let bon = temporal(men);
        // Vision-sijoitus: voittaja 1.0, toinen 0.6, muut 0.2
        let vis = if *k == s.paras { 1.0 } else if *k == s.toinen { 0.6 } else { 0.2 };
        (0.5 * vis + 0.35 * obj + 0.15 * bon, k.clone())
    }).collect();
    parhaat.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let voittaja = parhaat[0].1.clone();

    let (kirjain, mut r, p) = ehdotukset.into_iter().find(|e| e.0 == voittaja).expect("suositus on ehdotusten joukossa");
    let mut merkinta = if voittaja != s.paras {
        format!("(yhdistetty pisteytys: visio {:.1} + objektiivi + aikatasaisuus; valittiin {}) ", s.paras, voittaja)
    } else { String::new() };
    // Automaattinen HSV-hienosäätö Ollama-mallilta (turvalliset rajat).
    if let Some((h, sa, v)) = s.hsv {
        r.h = h; r.s = sa; r.v = v;
        r.nimi = format!("{} + auto HSV (H{:+.0} S{:.2} V{:.2})", r.nimi, h, sa, v);
        merkinta = format!("(auto HSV H{:+.0} S{:.2} V{:.2}) {}", h, sa, v, merkinta);
    }
    Ok((Kiinnipiste {
        kehys,
        referenssi: referenssi.to_string(),
        valinta: kirjain.clone(),
        resepti: r,
        f_pohja: kirjain,
        analyysi: format!("{}: {}{}", if s.kohtaus.is_empty() { "scene" } else { &s.kohtaus }, merkinta, s.perustelu),
    }, p))
}
