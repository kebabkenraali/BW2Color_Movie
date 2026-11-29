//! Näkömalliavustaja (Ollama, paikallinen): suosittelee parhaan väritysehdotuksen A–F ja
//! tarkastaa valmiin videon epäluonnollisten värien varalta (laaturaportti).
//! Näkömalli ei väritä itse – se katsoo kuvia ja vastaa JSON-muodossa.

use std::io::Cursor;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::kuva::Bgr;
use crate::vari::{bgr_lab, kroma};
use crate::video::{Tiedot, aikateksti};
use crate::{edistys, loki};

const OSOITE: &str = "http://127.0.0.1:11434";
const EI_IKKUNAA: u32 = 0x0800_0000;
/// Oletusmalli: qwen2.5vl vertailee useaa kuvaa luotettavasti (qwen3-vl palautti tyhjän vastauksen monen kuvan kysymykseen).
pub const OLETUSMALLI: &str = "qwen2.5vl:7b";

fn oma_palvelin() -> &'static Mutex<Option<Child>> {
    static P: OnceLock<Mutex<Option<Child>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(None))
}

fn agentti(aikaraja: u64) -> ureq::Agent {
    ureq::Agent::new_with_config(ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(aikaraja)))
        .http_status_as_error(false)
        .build())
}

pub fn ollama_exe() -> Option<PathBuf> {
    let mut v = Vec::new();
    if let Ok(l) = std::env::var("LOCALAPPDATA") {
        v.push(PathBuf::from(l).join("Programs").join("Ollama").join("ollama.exe"));
    }
    if let Ok(path) = std::env::var("PATH") {
        v.extend(std::env::split_paths(&path).map(|p| p.join("ollama.exe")));
    }
    v.into_iter().find(|p| p.is_file())
}

pub fn kaynnissa() -> bool {
    agentti(2).get(&format!("{OSOITE}/api/version")).call().is_ok()
}

/// Käynnistää Ollaman taustalle, jos se ei ole jo käynnissä. Sovelluksen käynnistämä palvelin sammutetaan lopuksi.
pub fn varmista_palvelin() -> Result<()> {
    if kaynnissa() {
        return Ok(());
    }
    let exe = ollama_exe().ok_or_else(|| anyhow!("Ollama not found. Install it from ollama.com."))?;
    let lapsi = Command::new(exe)
        .arg("serve")
        .creation_flags(EI_IKKUNAA)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Ollama did not start")?;
    *oma_palvelin().lock().unwrap() = Some(lapsi);
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(20) {
        if kaynnissa() {
            loki("Ollama started.");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    bail!("Ollama ei vastannut 20 sekunnissa.")
}

/// Pyytää Ollamaa vapauttamaan mallin näytönohjaimen muistista (esim. ennen väritysajoa).
pub fn vapauta_malli(malli: &str) {
    if kaynnissa() {
        let _ = agentti(10).post(&format!("{OSOITE}/api/generate")).send_json(json!({"model": malli, "keep_alive": 0}));
    }
}

pub fn sammuta_oma_palvelin() {
    if let Some(mut c) = oma_palvelin().lock().unwrap().take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// Paikalliset mallit, joilla on kuvankäsittelykyky ("vision").
pub fn nakomallit() -> Result<Vec<String>> {
    varmista_palvelin()?;
    let a = agentti(10);
    let tags: Value = a.get(&format!("{OSOITE}/api/tags")).call()?.body_mut().read_json()?;
    let mut ulos = Vec::new();
    for m in tags["models"].as_array().cloned().unwrap_or_default() {
        let nimi = m["name"].as_str().unwrap_or_default().to_string();
        let tiedot: Value = match a.post(&format!("{OSOITE}/api/show")).send_json(json!({"model": nimi})) {
            Ok(mut r) => r.body_mut().read_json().unwrap_or(Value::Null),
            Err(_) => continue,
        };
        if tiedot["capabilities"].as_array().map(|c| c.iter().any(|x| x == "vision")).unwrap_or(false) {
            ulos.push(nimi);
        }
    }
    ulos.sort();
    Ok(ulos)
}

/// Lataa mallin Ollamaan (/api/pull). `edistys(tila, saatu, koko)`.
pub fn veda_malli(malli: &str, edistys: &mut dyn FnMut(&str, u64, u64), seis: &AtomicBool) -> Result<()> {
    use std::io::BufRead;
    varmista_palvelin()?;
    let vastaus = agentti(24 * 3600)
        .post(&format!("{OSOITE}/api/pull"))
        .send_json(json!({"model": malli, "stream": true}))
        .with_context(|| format!("mallin {malli} lataus ei alkanut"))?;
    let lukija = std::io::BufReader::new(vastaus.into_body().into_reader());
    for rivi in lukija.lines() {
        if seis.load(Ordering::Relaxed) {
            bail!("Lataus keskeytettiin (Ollama jatkaa samasta kohdasta seuraavalla kerralla).");
        }
        let v: Value = serde_json::from_str(&rivi?).unwrap_or(Value::Null);
        if let Some(virhe) = v["error"].as_str() {
            bail!("Ollama: {virhe}");
        }
        edistys(v["status"].as_str().unwrap_or(""), v["completed"].as_u64().unwrap_or(0), v["total"].as_u64().unwrap_or(0));
        if v["status"] == "success" {
            return Ok(());
        }
    }
    bail!("Ollama katkaisi mallin {malli} latauksen.")
}

pub fn poista_malli(malli: &str) -> Result<()> {
    varmista_palvelin()?;
    agentti(30).delete(&format!("{OSOITE}/api/delete")).force_send_body().send_json(json!({"model": malli}))?;
    Ok(())
}

/// Kuva mallille PNG:nä. (JPEG ei kelpaa: image-kirjaston JPEGin Adobe-merkintä saa Ollaman
/// purkajan tulkitsemaan värit väärin – malli näki jokaisessa kuvassa violetin sävyn.)
fn kuva_b64(k: &Bgr, leveys: usize) -> Result<String> {
    let k = if k.w > leveys { k.koon(leveys, (k.h * leveys / k.w).max(2)) } else { k.clone() };
    let mut puskuri = Cursor::new(Vec::new());
    let kuva = image::RgbImage::from_raw(k.w as u32, k.h as u32, k.rgb()).ok_or_else(|| anyhow!("kuva"))?;
    image::DynamicImage::ImageRgb8(kuva).write_to(&mut puskuri, image::ImageFormat::Png)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(puskuri.into_inner()))
}

fn kysy(malli: &str, ohje: &str, kuvat: Vec<String>, skeema: Value) -> Result<Value> {
    varmista_palvelin()?;
    let pyynto = json!({
        "model": malli, "stream": false, "think": false, "format": skeema,
        "options": {"temperature": 0.1, "num_ctx": 8192},
        "messages": [{"role": "user", "content": ohje, "images": kuvat}],
    });
    // yksi uusi yritys: esim. HTTP 500, kun malli ei heti mahdu näytönohjaimen muistiin
    let mut vastaus = agentti(600).post(&format!("{OSOITE}/api/chat")).send_json(&pyynto);
    if vastaus.is_err() {
        std::thread::sleep(Duration::from_secs(3));
        vastaus = agentti(600).post(&format!("{OSOITE}/api/chat")).send_json(&pyynto);
    }
    let mut vastaus = vastaus.map_err(|e| anyhow!("Ollama request failed ({malli}): {e}"))?;
    let status = vastaus.status();
    if status != 200 {
        let runko = vastaus.into_body().read_to_string().unwrap_or_default();
        bail!("Ollama HTTP {status} ({malli}): {}", runko.chars().take(400).collect::<String>());
    }
    let v: Value = vastaus.body_mut().read_json()
        .map_err(|e| anyhow!("Ollama response parse failed ({malli}): {e}"))?;
    let sisalto = v["message"]["content"].as_str().unwrap_or_default().trim().to_string();
    if sisalto.is_empty() {
        bail!("Model {malli} returned an empty answer – try another vision model (default {OLETUSMALLI}).");
    }
    serde_json::from_str(&sisalto).map_err(|e| anyhow!("The model's answer was not valid JSON ({e}): {sisalto}"))
}

// --------------------------------------------------------------------------
// Ehdotusten suositus
// --------------------------------------------------------------------------
#[derive(Clone, Debug)]
pub struct Suositus {
    pub paras: String,
    pub toinen: String,
    pub perustelu: String,
    pub malli: String,
    pub aika_s: f32,
    /// kohtauksen tyyppi suomeksi (vain kohtausanalyysissa)
    pub kohtaus: String,
    /// Automaattinen HSV-säätö (hue° / saturation× / brightness×), jos malli ehdotti.
    pub hsv: Option<(f32, f32, f32)>,
}

impl Default for Suositus {
    fn default() -> Self {
        Suositus { paras: String::new(), toinen: String::new(), perustelu: String::new(),
                   malli: String::new(), aika_s: 0.0, kohtaus: String::new(), hsv: None }
    }
}

pub const KOHTAUSTYYPIT: [(&str, &str); 6] = [
    ("day_exterior", "day, exterior"), ("night_exterior", "night, exterior"), ("day_interior", "day, interior"),
    ("night_interior", "evening/night, interior"), ("close_up", "close-up of faces"), ("other", "other"),
];

/// `ehdotukset`: (kirjain, kuvaus, kuva). Palauttaa mallin valitseman parhaan kirjaimen.
pub fn suosittele(malli: &str, ehdotukset: &[(String, String, Bgr)]) -> Result<Suositus> {
    suosittele_vakaasti(malli, ehdotukset, false)
}

/// Vakaa valinta. Näkömalli suosii usein kuvaa sen paikan perusteella (koe: puolet valinnoista vaihtui, kun järjestys
/// käännettiin), joten kysytään kahdessa järjestyksessä. Samat vastaukset = varma. Ristiriidassa ehdokkaat arvioidaan
/// erikseen kalibroidulla virhetarkistuksella; vähiten virheitä voittaa, tasapelissä ensimmäinen ehdotus (DDColor).
pub fn suosittele_vakaasti(malli: &str, ehdotukset: &[(String, String, Bgr)], kohtaus: bool) -> Result<Suositus> {
    let t0 = Instant::now();
    let mut eteen = suosittele_kohtaus(malli, ehdotukset, kohtaus)?;
    let kaannetty: Vec<(String, String, Bgr)> = ehdotukset.iter().rev().cloned().collect();
    let taakse = suosittele_kohtaus(malli, &kaannetty, false)?;
    if eteen.paras == taakse.paras {
        eteen.perustelu = format!("(certain) {}", eteen.perustelu);
        eteen.aika_s = t0.elapsed().as_secs_f32();
        return Ok(eteen);
    }
    // ristiriita: ehdokkaiden virhepisteet erikseen
    let mut parhaat: Vec<(u32, usize, String)> = Vec::new();
    for (i, (k, _, kuva)) in ehdotukset.iter().enumerate() {
        if *k == eteen.paras || *k == taakse.paras {
            parhaat.push((virhepisteet(malli, kuva)?, i, k.clone()));
        }
    }
    parhaat.sort();
    let (pisteet, _, voittaja) = parhaat[0].clone();
    let toinen = if voittaja == eteen.paras { taakse.paras.clone() } else { eteen.paras.clone() };
    eteen.perustelu = format!("(uncertain: {} or {}; fewest errors {voittaja}, {pisteet} pts) {}",
                              eteen.paras, taakse.paras, eteen.perustelu);
    eteen.paras = voittaja;
    eteen.toinen = toinen;
    eteen.aika_s = t0.elapsed().as_secs_f32();
    Ok(eteen)
}

/// Kalibroitu virhetarkistus yhdelle kuvalle: väärä iho 3, harmaa ruutu 3, harmaa läikkä 1, värisävy 1 pistettä.
fn virhepisteet(malli: &str, k: &Bgr) -> Result<u32> {
    let skeema = json!({"type": "object", "properties": {
        "skin_wrong": {"type": "boolean"}, "grey_patch": {"type": "boolean"}, "whole_grey": {"type": "boolean"},
        "color_cast": {"type": "boolean"}, "note": {"type": "string"}},
        "required": ["skin_wrong", "grey_patch", "whole_grey", "color_cast", "note"]});
    let v = kysy(malli, TARKISTUSLISTA, vec![kuva_b64(k, 640)?], skeema)?;
    let kylla = |x: &str| v[x].as_bool().unwrap_or(false) as u32;
    Ok(3 * kylla("skin_wrong") + 3 * kylla("whole_grey") + kylla("grey_patch") + kylla("color_cast"))
}

/// Tarkat kyllä/ei-kysymykset (kalibroitu tunnetuilla hyvillä/huonoilla kuvilla).
const TARKISTUSLISTA: &str = "Look at this colorized film frame and answer each question strictly with true or false. \
    skin_wrong: is any visible human skin clearly an impossible color (green, blue, purple, grey)? \
    grey_patch: is there a clearly grey, uncolored patch inside an otherwise colored image? \
    whole_grey: is the whole image essentially black-and-white? \
    color_cast: is the whole image covered by one strong unnatural tint (e.g. purple, green)? \
    Answer false when unsure. JSON with these four booleans and note (short English).";

/// Kuten `suosittele`; `kohtaus` = true pyytää lisäksi kohtauksen tyypin (kysytään ensin, jotta malli
/// katsoo kohtausta ennen valintaa – Ollama täyttää kentät skeeman järjestyksessä).
pub fn suosittele_kohtaus(malli: &str, ehdotukset: &[(String, String, Bgr)], kohtaus: bool) -> Result<Suositus> {
    if ehdotukset.len() < 2 {
        bail!("At least two suggestions are needed for a comparison.");
    }
    let t0 = Instant::now();
    let kirjaimet: Vec<String> = ehdotukset.iter().map(|e| e.0.clone()).collect();
    // Yksinkertainen luettelo: vain kirjain + siisti nimi. Erikoismerkit (sulkeet, +)
    // voivat rikkoa qwen2.5vl:n JSON-generoinnin → 400.
    let luettelo: Vec<String> = ehdotukset.iter().map(|e| {
        let nimi = e.1.split(" (").next().unwrap_or(&e.1)
            .replace(['(', ')', '+', ':', '/'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
        format!("Image {} = {}", e.0, nimi)
    }).collect();
    let ohje = format!(
        "You are an expert film colorist. The {} images are colorization candidates of the SAME black-and-white \
         film frame (Finnish feature film, around the 1970s). {}.\n\
         Pick the candidate with the best skin tones and overall colour quality. Judge first: realistic skin tones (no grey, \
         blue, green or orange skin), no color bleeding across object edges, no strong unnatural color cast, enough color \
         but not oversaturated. Historical plausibility (1970s clothing, vehicle and background colours) is a secondary \
         criterion: prefer a candidate with better skin and colour even if its period colours are less plausible. Choose \
         the most historically plausible candidate only when it is clearly the best image overall, meaning the others show \
         visible colour faults. \
         Also suggest a fine adjustment for the WINNER: hue_deg = small hue rotation in degrees (-30..30, 0 if correct), \
         sat_mul = saturation multiplier (0.8..1.4, 1.0 if correct), bright_mul = brightness multiplier (0.85..1.15, 1.0 if correct). \
         Keep all three at neutral unless there is a clear problem. \
         Answer in JSON: best = letter, second = letter, reason = one short sentence in English, \
         hue_deg, sat_mul, bright_mul = numbers.",
        ehdotukset.len(), luettelo.join("; "));
    let kuvat = ehdotukset.iter().map(|e| kuva_b64(&e.2, 448)).collect::<Result<Vec<_>>>()?;
    let mut ominaisuudet = serde_json::Map::new();
    let mut pakolliset = Vec::new();
    let ohje = if kohtaus {
        let tyypit: Vec<&str> = KOHTAUSTYYPIT.iter().map(|t| t.0).collect();
        ominaisuudet.insert("scene".into(), json!({"type": "string", "enum": tyypit}));
        pakolliset.push("scene");
        format!("{ohje}\nFirst classify the scene as scene = one of {}.", tyypit.join(", "))
    } else {
        ohje
    };
    ominaisuudet.insert("best".into(), json!({"type": "string", "enum": kirjaimet}));
    ominaisuudet.insert("second".into(), json!({"type": "string", "enum": kirjaimet}));
    ominaisuudet.insert("reason".into(), json!({"type": "string"}));
    // Automaattinen HSV-säätö: malli arvioi sävyn kierron, kylläisyyden ja kirkkauden.
    ominaisuudet.insert("hue_deg".into(), json!({"type": "number", "minimum": -30, "maximum": 30}));
    ominaisuudet.insert("sat_mul".into(), json!({"type": "number", "minimum": 0.8, "maximum": 1.4}));
    ominaisuudet.insert("bright_mul".into(), json!({"type": "number", "minimum": 0.85, "maximum": 1.15}));
    pakolliset.extend(["best", "second", "reason"]);
    let skeema = json!({"type": "object", "properties": ominaisuudet, "required": pakolliset});
    let v = kysy(malli, &ohje, kuvat, skeema)?;
    let paras = v["best"].as_str().unwrap_or_default().to_string();
    if !kirjaimet.contains(&paras) {
        bail!("Malli vastasi tuntemattoman ehdotuksen: {paras}");
    }
    Ok(Suositus {
        paras,
        toinen: v["second"].as_str().unwrap_or_default().to_string(),
        perustelu: v["reason"].as_str().unwrap_or_default().to_string(),
        malli: malli.to_string(),
        aika_s: t0.elapsed().as_secs_f32(),
        kohtaus: v["scene"].as_str().and_then(|s| KOHTAUSTYYPIT.iter().find(|t| t.0 == s)).map(|t| t.1.to_string()).unwrap_or_default(),
        hsv: {
            let h = v["hue_deg"].as_f64().unwrap_or(0.0) as f32;
            let s = v["sat_mul"].as_f64().unwrap_or(1.0) as f32;
            let b = v["bright_mul"].as_f64().unwrap_or(1.0) as f32;
            if (h.abs() > 0.5) || ((s - 1.0).abs() > 0.01) || ((b - 1.0).abs() > 0.01) {
                Some((h.clamp(-30.0, 30.0), s.clamp(0.8, 1.4), b.clamp(0.85, 1.15)))
            } else { None }
        },
    })
}

// --------------------------------------------------------------------------
// Laaturaportti
// --------------------------------------------------------------------------
fn ongelman_nimi(o: &str) -> &str {
    match o {
        "iho" => "unnatural skin",
        "vuoto" => "colour bleeding over edges",
        "harmaa_alue" => "uncoloured area",
        "savy" => "strong colour cast",
        "ylikyllainen" => "oversaturated",
        _ => "other",
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Havainto {
    pub kehys: usize,
    pub aika: String,
    pub kunnossa: bool,
    pub vakavuus: u8,
    pub ongelmat: Vec<String>,
    pub kuvaus: String,
    pub kroma: f32,
    pub harmaa_osuus: f32,
    /// Ihon paikallinen värihajonta ja kylmien ihopikselien osuus
    pub iho_hajonta: f32,
    pub iho_vihrea_osuus: f32,
    pub kylma_vuoto_osuus: f32,
    pub pimea: bool,
    pub kuva: String,
}

pub struct Raportti {
    pub html: PathBuf,
    pub havainnot: Vec<Havainto>,
}

struct Mittarit {
    kroma: f32,
    kroma_p99: f32,
    harmaa: f32,
    laikku: bool,
    a_ka: f32,
    b_ka: f32,
    /// koko kuvan voimakas epäluonnollinen sävy (violetti, vihreä, sininen)
    savy: bool,
    /// Paikallinen ihonvärin poikkeama: ihomaskin sisällä olevien a/b-arvojen
    /// keskihajonta. Globaaali keskiarvo ei näe paikallista vihreää läikkää.
    iho_hajonta: f32,
    ///_IHOn vihreä/sininen poikkeama: kuinka monta ihopikseliä on selvästi
    /// kylmempiä (a < -5 tai b < -8) kuin ihon odotettu lämmin sävy.
    iho_vihrea_osuus: f32,
    /// Kuva on niin pimeä ettei väritystä voi arvioida (kroma 0).
    pimea: bool,
    /// Vihreä/sininen väri vuotaa mihin tahansa valoisaan alueeseen
    /// (hiukset, vaatteet, tausta). Ihomaski ei välttämättä peitä sitä,
    /// kuten Uunon tapauksessa (vihreä juova hiuksissa).
    kylma_vuoto_osuus: f32,
}

/// Mitatut arvot: keskikroma, kylläisimmät värit, harmaan osuus ja värittämättömät läikät.
fn mittarit(k: &Bgr) -> Mittarit {
    let lab = bgr_lab(k);
    let c = kroma(&lab.ab);
    let (mut s, mut n, mut harmaa, mut sa, mut sb) = (0.0f64, 0usize, 0usize, 0.0f64, 0.0f64);
    for (i, &l) in lab.l.data.iter().enumerate() {
        if l > 15.0 && l < 92.0 {
            s += c.data[i] as f64;
            sa += lab.ab.x.data[i] as f64;
            sb += lab.ab.y.data[i] as f64;
            n += 1;
            if c.data[i] < 3.0 {
                harmaa += 1;
            }
        }
    }
    let (a_ka, b_ka) = if n > 0 { ((sa / n as f64) as f32, (sb / n as f64) as f32) } else { (0.0, 0.0) };
    // lämmin keltainen/oranssi (b > 0) on vanhoissa väritetyissä elokuvissa tavallinen eikä ole virhe
    let savy = (a_ka > 10.0 && b_ka < 5.0) || a_ka < -8.0 || b_ka < -10.0 || a_ka.hypot(b_ka) > 40.0;
    let mut lajit = c.data.clone();
    lajit.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p99 = lajit.get(lajit.len() * 99 / 100).copied().unwrap_or(0.0);
    let kroma_ka = if n > 0 { (s / n as f64) as f32 } else { 0.0 };

    // ---- Paikallinen ihonvärin tarkistus ----
    // Käytä samaa ihomaskia kuin Varilukitus (vakautus.rs). Laske maskin
    // sisällä olevien a/b-arvojen hajonta ja kylmien poikkeavien pikselien
    // osuus. Tämä löytää paikallisen vihreän läikän, joka ei näy koko kuvan
    // keskiarvossa (Uuno 3:41, Presidentin Vävy 0:26, E03 2:56).
    let iho = crate::vakautus::luokkamaski("iho", &lab.l, &lab.ab);
    let (mut ia, mut ia2, mut im, mut ivihrea) = (0.0f64, 0.0f64, 0usize, 0usize);
    for i in 0..lab.l.data.len() {
        let w = iho.data[i];
        if w < 0.5 {
            continue;
        }
        let a = lab.ab.x.data[i] as f64;
        let b = lab.ab.y.data[i] as f64;
        ia += a; ia2 += a * a; im += 1;
        // Vihreä (a selvästi negatiivinen) tai sininen (b negatiivinen)
        // iholla on mahdoton sävy — laske nämä erikseen.
        if a < -5.0 || b < -8.0 { ivihrea += 1; }
    }
    let (iho_hajonta, iho_vihrea_osuus) = if im > 20 {
        let ma = ia / im as f64;
        ((ia2 / im as f64 - ma * ma).max(0.0).sqrt() as f32,
         ivihrea as f32 / im as f32)
    } else { (0.0, 0.0) };

    // Kylmä värivuoto missä tahansa valoisassa kohdassa (hiukset, vaatteet,
    // tausta). Laske 8×8-blokkien keskiarvot: yksittäinen vihreä juova ei
    // näy koko kuvan keskiarvossa mutta näkyy blokissa.
    let (bw, bh) = (8usize, 8usize);
    let (w, h) = (lab.l.w, lab.l.h);
    let (mut kylma_blokkeja, mut kaikkia_blokkeja) = (0usize, 0usize);
    for by in (0..h).step_by(bh) {
        for bx in (0..w).step_by(bw) {
            let (mut sa, mut n) = (0.0f32, 0usize);
            for y in by..(by + bh).min(h) {
                for x in bx..(bx + bw).min(w) {
                    let j = y * w + x;
                    if lab.l.data[j] > 20.0 && lab.l.data[j] < 95.0 {
                        sa += lab.ab.x.data[j];
                        n += 1;
                    }
                }
            }
            if n < 20 { continue; }
            kaikkia_blokkeja += 1;
            if (sa / n as f32) < -4.5 { kylma_blokkeja += 1; }
        }
    }
    let kylma_vuoto_osuus = if kaikkia_blokkeja > 0 {
        kylma_blokkeja as f32 / kaikkia_blokkeja as f32
    } else { 0.0 };

    Mittarit {
        kroma: kroma_ka,
        kroma_p99: p99,
        harmaa: if n > 0 { harmaa as f32 / n as f32 } else { 0.0 },
        laikku: kroma_ka >= 4.0 && crate::tuotanto::laikut(&lab.l, &c).is_some(),
        a_ka,
        b_ka,
        savy,
        iho_hajonta,
        iho_vihrea_osuus,
        pimea: kroma_ka < 3.0,
        kylma_vuoto_osuus,
    }
}

pub fn laaturaportti(video: &str, naytteita: usize, malli: &str, seis: &AtomicBool) -> Result<Raportti> {
    let t = Tiedot::lue(video)?;
    let p = Path::new(video);
    let kansio = p.with_file_name(format!("{}_quality_report", p.file_stem().unwrap_or_default().to_string_lossy()));
    std::fs::create_dir_all(&kansio)?;
    let n = naytteita.clamp(1, t.n);
    // Älykäs näytteenotto: puolet tasavälein, puolet Laadunvalvonnan
    // havaitsemista ongelmakohdista (harmaat, läikät, värihypyt). Näin
    // quality raportoi juuri ne kohdat, jotka kaipaavat korjausta.
    let mut kehykset: Vec<usize> = (0..n).map(|i| ((i as f64 + 0.5) * t.n as f64 / n as f64) as usize).collect();
    let ongelma_kohtia = n / 2;
    if ongelma_kohtia > 0 {
        match crate::putki::tarkista_video(video, 320, 4.0, 0.35, seis) {
            Ok(tark) => {
                let mut ehdotukset = tark.harmaat.clone();
                ehdotukset.extend(tark.laikut);
                ehdotukset.extend(tark.hypyt);
                ehdotukset.sort_unstable();
                ehdotukset.dedup();
                if !ehdotukset.is_empty() {
                    // Jaa tasaisesti ongelmalistan yli, korvaa jälkimmäinen puoli
                    for i in 0..ongelma_kohtia {
                        let idx = ((i as f64 + 0.5) * ehdotukset.len() as f64 / ongelma_kohtia as f64) as usize;
                        kehykset[n - ongelma_kohtia + i] = ehdotukset[idx.min(ehdotukset.len() - 1)];
                    }
                    loki(&format!("Quality report: {} problem frames from frame check included in samples", ehdotukset.len()));
                }
            }
            Err(e) => loki(&format!("Quality report: frame check unavailable ({e}) — using even sampling")),
        }
    }
    kehykset.sort_unstable();
    kehykset.dedup();
    // Kalibroitu tunnetuilla hyvillä/huonoilla kuvilla: tarkat kyllä/ei-kysymykset erottelevat luotettavasti,
    // yleinen "arvioi 1–10" tai "etsi virheet" -kysymys merkitsee lähes kaiken virheelliseksi.
    let ohje = TARKISTUSLISTA;
    let skeema = json!({"type": "object", "properties": {
        "skin_wrong": {"type": "boolean"}, "grey_patch": {"type": "boolean"}, "whole_grey": {"type": "boolean"},
        "color_cast": {"type": "boolean"}, "note": {"type": "string"}},
        "required": ["skin_wrong", "grey_patch", "whole_grey", "color_cast", "note"]});
    let (w, h) = t.koko_enintaan(640);
    let mut havainnot = Vec::new();
    let t0 = Instant::now();
    loki(&format!("Quality report: {n} samples from {} with model {malli}", p.file_name().unwrap_or_default().to_string_lossy()));
    for (i, &f) in kehykset.iter().enumerate() {
        if seis.load(Ordering::Relaxed) {
            bail!("Cancelled.");
        }
        let k = crate::video::hae_kehys(&t, f, Some((w, h)))?;
        let m = mittarit(&k);
        let v = kysy(malli, ohje, vec![kuva_b64(&k, 640)?], skeema.clone())?;
        let kylla = |x: &str| v[x].as_bool().unwrap_or(false);
        let mut ongelmat = Vec::new();
        let mut vakavuus = 0u8;
        let mut huomiot = Vec::new();
        let mut lisaa = |o: &str, vak: u8, h: String| {
            if !ongelmat.iter().any(|x: &String| x == o) {
                ongelmat.push(o.to_string());
            }
            vakavuus = vakavuus.max(vak);
            if !h.is_empty() {
                huomiot.push(h);
            }
        };
        // ---- Ristiriitasääntö (kroma < 3) ----
        // Mitattu kroma on luotettavampi kuin vision-malli erittäin pimeissä
        // kohdissa. Jos kuva on lähes musta (kroma 0) eikä siinä ole mitään
        // väritettävää, mallin "ylikyllästynyt purppura" / "harmaa alue" on
        // väärä positiivi. Merkitse odotetuksi pimeäksi kohtaukseksi.
        if m.pimea {
            // Vakavuus 0: ei lasketa ongelmaksi, mutta näytetään selitys.
            lisaa("pimea_kohtaus", 0, format!("dark scene (chroma {:.1}) — colour not assessable", m.kroma));
        } else {
            // näkömallin havainnot (vain jos kuva on väritetty)
            if kylla("skin_wrong") {
                lisaa("iho", 3, String::new());
            }
            if kylla("color_cast") {
                // pelkkä mallin arvio on vain "tarkista"; mitattu sävy nostaa ongelmaksi
                if m.savy {
                    lisaa("savy", 2, format!("measured colour cast (a {:.0}, b {:.0})", m.a_ka, m.b_ka));
                } else {
                    lisaa("savy", 1, String::new());
                }
            }
            if kylla("grey_patch") && !m.laikku {
                lisaa("harmaa_alue", 1, String::new());
            }
            if kylla("whole_grey") {
                lisaa("harmaa_alue", 3, String::new());
            }
        }
        // mitatut havainnot täydentävät mallia
        if m.kroma < 4.0 && !m.pimea {
            lisaa("harmaa_alue", 3, format!("frame almost uncoloured (mean chroma {:.1})", m.kroma));
        } else if m.laikku && !m.pimea {
            lisaa("harmaa_alue", 2, "uncoloured patch (measured)".into());
        }
        // Paikallinen ihonvärin poikkeama: ihomaskin a/b-hajonta tai
        // selvästi kylmien ihopikselien osuus. Löytää vihreän läikän, joka
        // ei näy koko kuvan keskiarvossa.
        if !m.pimea && (m.iho_vihrea_osuus > 0.08 || m.iho_hajonta > 9.0) {
            lisaa("iho_paikallinen", 3, format!(
                "local skin colour deviation (hajonta {:.1}, cold {:.0} % of skin)",
                m.iho_hajonta, m.iho_vihrea_osuus * 100.0));
        }
        // Kylmä värivuoto 8×8-blokissa (hiukset, vaatteet). Tarvitaan
        // vision-mallin vahvistus: mitattu vuoto yksinään antaa vääriä
        // positiiveja luonnollisesti viileissä kohtauksissa (noint7trailer
        // 1,6–2,9 %: mallin mukaan "natural colors"). Uunon vihreällä juovalla
        // malli sanoi "greenish skin" → oikea ongelma.
        if !m.pimea && m.kylma_vuoto_osuus > 0.01 {
            let vahvistus = kylla("skin_wrong") || kylla("color_cast");
            lisaa("kylma_vuoto", if vahvistus { 2 } else { 1 }, format!(
                "cold colour bleeding in {:.1} % of 8x8 blocks{}",
                m.kylma_vuoto_osuus * 100.0,
                if vahvistus { "" } else { " (not confirmed by vision model — check by eye)" }));
        }
        if m.kroma_p99 > 85.0 && !m.pimea {
            lisaa("ylikyllainen", 1, format!("very saturated colours (chroma 99th pct = {:.0})", m.kroma_p99));
        }
        let malli_huomio = v["note"].as_str().unwrap_or_default().trim().to_string();
        if !ongelmat.is_empty() && !malli_huomio.is_empty() {
            huomiot.push(format!("model: {malli_huomio}"));
        }
        let kuvaus = huomiot.join("; ");
        let (kr, harmaa) = (m.kroma, m.harmaa);
        let (ih, iv, kv, pimea) = (m.iho_hajonta, m.iho_vihrea_osuus, m.kylma_vuoto_osuus, m.pimea);
        let kunnossa = vakavuus < 2;
        let kuva = format!("k_{f:07}.jpg");
        image::save_buffer(kansio.join(&kuva), &k.rgb(), k.w as u32, k.h as u32, image::ExtendedColorType::Rgb8)?;
        havainnot.push(Havainto { kehys: f, aika: aikateksti(t.aika(f)), kunnossa, vakavuus, ongelmat, kuvaus,
                                  kroma: kr, harmaa_osuus: harmaa, iho_hajonta: ih, iho_vihrea_osuus: iv,
                                  kylma_vuoto_osuus: kv, pimea, kuva });
        let nopeus = (i + 1) as f64 / t0.elapsed().as_secs_f64().max(1e-6);
        edistys(&format!("Quality report: {}/{n} frames ({:.0} %)  remaining ~{}", i + 1, 100.0 * (i + 1) as f64 / n as f64,
                         &aikateksti((n - i - 1) as f64 / nopeus)[..7]), i + 1, n);
    }
    let html = kirjoita_html(&kansio, video, malli, &havainnot)?;
    std::fs::write(kansio.join("report.json"), serde_json::to_string_pretty(&havainnot)?)?;
    let ongelmia = havainnot.iter().filter(|h| !h.kunnossa).count();
    // `kehykset` voi supistua dedupissa, joten raportoi todellinen havaintomäärä.
    loki(&format!("Quality report done: problems in {ongelmia}/{} samples. {}", havainnot.len(), html.display()));
    Ok(Raportti { html, havainnot })
}

fn html_suojaa(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn kirjoita_html(kansio: &Path, video: &str, malli: &str, h: &[Havainto]) -> Result<PathBuf> {
    let ongelmat: Vec<&Havainto> = h.iter().filter(|x| !x.kunnossa).collect();
    let tarkista = h.iter().filter(|x| x.kunnossa && x.vakavuus == 1).count();
    let mut rivit = String::new();
    let mut lajiteltu: Vec<&Havainto> = h.iter().filter(|x| x.vakavuus >= 1).collect();
    lajiteltu.sort_by(|a, b| b.vakavuus.cmp(&a.vakavuus).then(a.kehys.cmp(&b.kehys)));
    for x in &lajiteltu {
        let nimet: Vec<&str> = x.ongelmat.iter().map(|o| ongelman_nimi(o)).collect();
        let taso = if x.vakavuus == 1 { "check".to_string() } else { "●".repeat(x.vakavuus as usize) };
        rivit += &format!(
            "<tr class=\"v{}\"><td><img src=\"{}\" loading=\"lazy\"></td><td><b>{}</b><br>frame {}</td><td>{}</td><td>{}</td><td>{}</td><td>{:.1} / {:.0} %</td><td>{:.1} / {:.0} %{}</td></tr>\n",
            x.vakavuus, x.kuva, x.aika, x.kehys, taso, html_suojaa(&nimet.join(", ")),
            html_suojaa(&x.kuvaus), x.kroma, 100.0 * x.harmaa_osuus,
            x.iho_hajonta, 100.0 * x.iho_vihrea_osuus, if x.pimea { " (dark)" } else { "" });
    }
    let kaikki: String = h.iter().map(|x| format!("<a href=\"{}\" title=\"{} {}\" class=\"{}\"><img src=\"{}\" loading=\"lazy\"></a>",
                                                   x.kuva, x.aika, html_suojaa(&x.kuvaus), if x.kunnossa { "ok" } else { "fault" }, x.kuva)).collect();
    let sivu = format!(r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Quality report</title><style>
:root{{color-scheme:light dark;--tausta:#fafafa;--teksti:#222;--reuna:#ddd;--v1:#e8b400;--v2:#e07020;--v3:#d02020}}
@media (prefers-color-scheme:dark){{:root{{--tausta:#1c1c1c;--teksti:#eee;--reuna:#444}}}}
body{{font-family:Segoe UI,system-ui,sans-serif;background:var(--tausta);color:var(--teksti);margin:0 16px 40px;max-width:1300px}}
h1{{font-size:1.4em}} table{{border-collapse:collapse;width:100%}} td,th{{border-bottom:1px solid var(--reuna);padding:6px;text-align:left;vertical-align:top}}
td img{{width:320px;border-radius:4px}} tr.v1 td:nth-child(3){{color:var(--v1)}} tr.v2 td:nth-child(3){{color:var(--v2)}} tr.v3 td:nth-child(3){{color:var(--v3)}}
.kaikki img{{width:150px;margin:2px;border:3px solid transparent;border-radius:3px}} .kaikki a.fault img{{border-color:var(--v2)}}
.yht{{opacity:.75}}</style></head><body>
<h1>Quality report</h1><p class="yht">{}<br>Vision model {} · {} samples · problems in <b>{}</b> samples · {} to check.
The rating combines the vision model's answers with measured values (grey frames, patches, colour cast); check the marked spots by eye.</p>
<h2>Findings (most severe first)</h2>
<table><tr><th>Image</th><th>Position</th><th>Severity</th><th>Problem</th><th>Description</th><th>Chroma / grey</th><th>Skin (hajonta / cold %)</th></tr>
{}</table><h2>All samples</h2><div class="kaikki">{}</div></body></html>"#,
        html_suojaa(video), html_suojaa(malli), h.len(), ongelmat.len(), tarkista, if rivit.is_empty() { "<tr><td colspan=6>No problems found.</td></tr>".into() } else { rivit }, kaikki);
    let polku = kansio.join("report.html");
    std::fs::write(&polku, sivu)?;
    Ok(polku)
}
