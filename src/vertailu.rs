//! Mallivertailu (SBS): sama pätkä väritetään jokaisella asennetulla mallilla ja kootaan yhdeksi videoksi,
//! jossa jokainen tulos on omassa nimetyssä ruudussaan (ensimmäisenä mustavalkoinen alkuperäinen).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, bail};

use crate::tuotanto::{Asetukset, Tuottaja};
use crate::video::{Tiedot, komento};
use crate::{loki, mallit};

/// Ruudun leveys enintään (kuvapistettä); 6 ruutua 3 × 2 -ruudukossa = 1920 leveä video.
const RUUTU_MAX: usize = 640;

/// Lyhyt nimi ruutuun: "DDColor Suomi – Technicolor", pohjamalli "DDColor Suomi" (ei "automatic"-liitettä,
/// koska se sekoitettiin automaattiseen tilaan).
pub fn ruudun_nimi(malli: &str) -> String {
    let k = mallit::kuvaus(malli).unwrap_or_else(|| malli.to_string());
    k.split(" (").next().unwrap_or(&k).to_string()
}

/// `a.alku_s`/`a.kesto_s` = pätkä, `a.ulos` = koottu video, `a.resepti` = muut väriasetukset (malli vaihdetaan).
pub fn aja(a: Asetukset, seis: Arc<AtomicBool>) -> Result<String> {
    let mallit: Vec<&str> = mallit::ddcolor_mallit().into_iter().filter(|m| mallit::on_ladattu(m)).collect();
    if mallit.is_empty() {
        bail!("No colorization model is installed.");
    }
    if a.kesto_s <= 0.0 {
        bail!("The model comparison needs a clip length.");
    }
    let mut osat: Vec<(String, String)> = Vec::new();
    let tulos = (|| -> Result<String> {
        for (i, m) in mallit.iter().enumerate() {
            if seis.load(Ordering::Relaxed) {
                bail!("Cancelled.");
            }
            loki(&format!("━━ Model comparison {}/{}: {m}", i + 1, mallit.len()));
            let mut v = a.clone();
            v.tila = "vari".into();
            v.resepti.menetelma = m.to_string();
            v.ulos = format!("{}.{m}.mkv", a.ulos.trim_end_matches(".mkv"));
            let polku = Tuottaja::new(v, seis.clone(), Arc::new(AtomicBool::new(false)))?.aja()?;
            osat.push((ruudun_nimi(m), polku));
        }
        kokoa(&a, &osat)
    })();
    for (_, p) in &osat {
        let _ = std::fs::remove_file(p);
        let _ = std::fs::remove_file(format!("{p}.ffmpeg.log"));
    }
    tulos
}

/// Kokoaa ruudukon: alkuperäinen + väritetyt, kukin nimettynä. Ääni ensimmäisestä väritetystä (sama pätkä).
fn kokoa(a: &Asetukset, osat: &[(String, String)]) -> Result<String> {
    loki("━━ Model comparison: assembling the side-by-side video");
    let lahde = Tiedot::lue(&a.video)?;
    let ensimmainen = Tiedot::lue(&osat[0].1)?;
    let rw = lahde.w.min(RUUTU_MAX) / 2 * 2;
    let rh = ((lahde.h * rw / lahde.w.max(1)) / 2 * 2).max(2);
    let n = osat.len() + 1;
    let sarakkeita = (n as f64).sqrt().ceil() as usize;
    let fonttikoko = (rh / 16).max(12);
    let mut c = komento("ffmpeg")?;
    c.args(["-v", "error", "-y"]);
    c.args(["-ss", &format!("{:.6}", a.alku_s), "-t", &format!("{:.6}", a.kesto_s)]).arg("-i").arg(&a.video);
    for (_, p) in osat {
        c.arg("-i").arg(p);
    }
    let nimet: Vec<String> = std::iter::once("Original (black-and-white)".to_string()).chain(osat.iter().map(|o| o.0.clone())).collect();
    let mut suodin = String::new();
    for (i, nimi) in nimet.iter().enumerate() {
        // drawtext: vain turvalliset merkit tekstiin (ei lainausmerkkejä, kaksoispisteitä tai kenoviivoja)
        let teksti: String = nimi.chars().filter(|c| c.is_alphanumeric() || " –-().,".contains(*c)).collect();
        suodin.push_str(&format!(
            "[{i}:v]fps={},scale={rw}:{rh},setsar=1,format=yuv420p,\
             drawtext=fontfile='C\\:/Windows/Fonts/arial.ttf':text='{teksti}':x=10:y=10:fontsize={fonttikoko}:\
             fontcolor=white:box=1:boxcolor=black@0.65:boxborderw=6[r{i}];",
            ensimmainen.fps_teksti()));
    }
    let asettelu: Vec<String> = (0..n).map(|i| format!("{}_{}", (i % sarakkeita) * rw, (i / sarakkeita) * rh)).collect();
    for i in 0..n {
        suodin.push_str(&format!("[r{i}]"));
    }
    suodin.push_str(&format!("xstack=inputs={n}:layout={}:fill=black[v]", asettelu.join("|")));
    c.args(["-filter_complex", &suodin, "-map", "[v]", "-map", "1:a?"]);
    c.args(["-c:v", "libx264", "-preset", "medium", "-crf", "18", "-c:a", "aac", "-b:a", "192k"]);
    c.args(["-t", &format!("{:.6}", a.kesto_s)]).arg(&a.ulos);
    let ulos = c.output()?;
    if !ulos.status.success() {
        bail!("Assembling the comparison video failed: {}", String::from_utf8_lossy(&ulos.stderr).trim());
    }
    loki(&format!("Model comparison: {} ({} models + original).", a.ulos, osat.len()));
    Ok(a.ulos.clone())
}
