//! BW2Color Movie: mustavalkoelokuvan väritys natiivina Windows-sovelluksena (käyttöliittymä englanniksi).
//! Ilman argumentteja avautuu käyttöliittymä; komentorivi:  BW2Color.exe {colorize|color|repair|exemplar|models|install} ...

#![windows_subsystem = "windows"]

mod analyysi;
mod gui;
mod keskeytys;
mod kohtausmuisti;
mod korjaus;
mod korjausmalli;
mod kuva;
mod lisaosat;
mod mallit;
mod nako;
mod piirteet;
mod profiili;
mod putki;
mod resepti;
mod superres;
mod tunnistin;
mod tuotanto;
mod vakautus;
mod vari;
mod vertailu;
mod video;
mod virtaus;

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Result, anyhow, bail};

pub enum Viesti {
    Loki(String),
    Tila(String, usize, usize),
}

type Vastaanottaja = Box<dyn Fn(Viesti) + Send + Sync>;

fn vastaanottaja() -> &'static Mutex<Option<Vastaanottaja>> {
    static V: OnceLock<Mutex<Option<Vastaanottaja>>> = OnceLock::new();
    V.get_or_init(|| Mutex::new(None))
}

pub fn aseta_vastaanottaja(f: Vastaanottaja) {
    *vastaanottaja().lock().unwrap() = Some(f);
}

/// Tiedostolokki: jokainen viesti kirjoitetaan heti logs\varita_loki.txt-tiedostoon aikaleimalla
/// (sekuntia sovelluksen käynnistyksestä). Näin nähdään viimeinen vaihe, johon ohjelma pysähtyi,
/// vaikka prosessi kuolisi ilman virheilmoitusta.
pub fn kirjaa_tiedostoon(t: &str) {
    use std::io::Write;
    static ALKU: OnceLock<std::time::Instant> = OnceLock::new();
    static POLKU: OnceLock<std::path::PathBuf> = OnceLock::new();
    let alku = ALKU.get_or_init(std::time::Instant::now);
    let p = POLKU.get_or_init(|| {
        let kansio = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join("logs")))
            .unwrap_or_else(|| std::path::PathBuf::from("logs"));
        let _ = std::fs::create_dir_all(&kansio);
        kansio.join("varita_loki.txt")
    });
    let rivi = format!("[+{:>9.1} s] {t}\n", alku.elapsed().as_secs_f64());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = f.write_all(rivi.as_bytes());
        let _ = f.flush();
    }
}

/// Näytönohjaimen muistin käyttö megatavuina (nvidia-smi). Diagnostiikkaa: erottaa, kasvaako muisti
/// GPU:lla vai järjestelmämuistissa. Ei näytä konsoli-ikkunaa.
pub fn gpu_muisti_mb() -> Option<u64> {
    use std::os::windows::process::CommandExt;
    let tuloste = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=memory.used", "--format=csv,noheader,nounits"])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    String::from_utf8_lossy(&tuloste.stdout).trim().lines().next()?.trim().parse().ok()
}

/// Prosessin työjoukon koko megatavuina (muistivuodon ja loppumisen seurantaan).
pub fn muisti_mb() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) != 0 {
            Some((c.WorkingSetSize / (1024 * 1024)) as u64)
        } else {
            None
        }
    }
}

pub fn loki(t: &str) {
    kirjaa_tiedostoon(t);
    match &*vastaanottaja().lock().unwrap() {
        Some(f) => f(Viesti::Loki(t.to_string())),
        None => println!("{t}"),
    }
}

pub fn edistys(t: &str, i: usize, n: usize) {
    match &*vastaanottaja().lock().unwrap() {
        Some(f) => f(Viesti::Tila(t.to_string(), i, n)),
        None => {
            use std::io::Write;
            print!("\r{t}   ");
            let _ = std::io::stdout().flush();
            if i >= n {
                println!();
            }
        }
    }
}

// --------------------------------------------------------------------------
// Komentorivi
// --------------------------------------------------------------------------
struct Argit(Vec<String>);

impl Argit {
    fn arvo(&mut self, nimi: &str) -> Option<String> {
        let i = self.0.iter().position(|a| a == nimi)?;
        if i + 1 >= self.0.len() {
            return None;
        }
        let v = self.0.remove(i + 1);
        self.0.remove(i);
        Some(v)
    }
    fn lippu(&mut self, nimi: &str) -> bool {
        match self.0.iter().position(|a| a == nimi) {
            Some(i) => {
                self.0.remove(i);
                true
            }
            None => false,
        }
    }
    fn luku<T: std::str::FromStr>(&mut self, nimi: &str, oletus: T) -> Result<T> {
        match self.arvo(nimi) {
            Some(v) => v.parse().map_err(|_| anyhow!("invalid value {nimi} {v}")),
            None => Ok(oletus),
        }
    }
}

pub const VERSIO: &str = "1.2.0";

const OHJE: &str = "Usage:
  BW2Color.exe                       graphical user interface
  BW2Color.exe colorize VIDEO [--model M] [--fill-model M] [--grey-threshold 4]   RECOMMENDED: colorize -> check -> repair
                                     (patches and grey frames are filled, colours compared with previous frames)
  BW2Color.exe check VIDEO           frame-by-frame check of a colorized video (grey frames, patches, colour jumps)
  BW2Color.exe profile VIDEO         analyse source video and recommend best settings (denoise / smoothing / memory / lock)
  BW2Color.exe profile-scenes VIDEO  per-scene settings (recommended for long films with varied scenes)
  BW2Color.exe color VIDEO [--model M] [--reference IMAGE] [--ref-strength 0.5] [--h 0] [--s 1] [--v 1]
                                     colorize only (no check/repair)
  BW2Color.exe compare VIDEO [--start S] [--duration 5]   the same clip (default: 5 s from a random spot) colorized with
                                     every installed model, side by side in labelled boxes next to the original
  BW2Color.exe repair VIDEO [--original BW-VIDEO] [--no-fill] [--fill-model M] [--grey-threshold 4]
                          [--quality-report FILE]  target repairs using quality report.json
                          Premium: [--repair-contrast 0.25] [--repair-spikes 0.6] [--repair-warmth 0.15] [--repair-shadow 0.6]
                          Optional palette transfer (if source was not colourized with the SD palette):
                          [--reference IMAGE] [--ref-strength 0.3]
  BW2Color.exe exemplar PROJECT.json
  BW2Color.exe models | install ffmpeg|dinov2_small|vision:OLLAMA-MODEL   (install add-ons from the command line)
  BW2Color.exe upscale VIDEO --out FILE [--tile 512]   2x super-resolution with Real-ESRGAN x2 (DirectML/GPU)
  BW2Color.exe quality VIDEO [--samples 40] [--vision-model qwen2.5vl:7b]   quality report with a vision model (Ollama)
  BW2Color.exe analyse PROJECT.json [--min-duration 1] [--max N] [--ddcolor M]   scene analysis for an Exemplar project
  BW2Color.exe vision-models                                            local Ollama vision models
Common: --out FILE --device auto|gpu|cpu --work-width 960 --window 9 --no-flow --smoothing 1.2 --memory 0.99 --no-scene-memory
        --lock 0.7 --lock-classes skin,sky,vegetation,uniform --lock-anchor 12 --cut-threshold 0.35 --start S --duration S
        --codec x264|x265|nvenc --crf 14 --audio FILE
colorize/color: --keep-duplicates   do not drop duplicate frames (default: e.g. 30 fps -> true 25 fps)
Film styles of the fine-tuned model: --model ddcolor_suomi | ddcolor_suomi_technicolor | ddcolor_suomi_eastmancolor
        | ddcolor_suomi_kodachrome | ddcolor_suomi_moderni";

/// Englanninkieliset komennot ja valitsimet sisäisiksi (suomenkieliset toimivat edelleen).
const KOMENNOT: &[(&str, &str)] = &[
    ("colorize", "putki"), ("compare", "sbs"), ("check", "tarkista"), ("color", "vari"), ("repair", "korjaa"), ("models", "mallit"),
    ("install", "lataa"), ("quality", "laatu"), ("analyse", "analysoi"), ("analyze", "analysoi"), ("profile", "profiili"), ("profile-scenes", "profiili-kohtaukset"), ("vision-models", "nakomallit"),
    ("upscale", "yla"), ("superres", "yla"), ("resume", "jatka"), ("version", "versio"), ("help", "ohje"),
];
const VALITSIMET: &[(&str, &str)] = &[
    ("--model", "--malli"), ("--fill-model", "--tayta-malli"), ("--grey-threshold", "--harmaa-raja"), ("--gray-threshold", "--harmaa-raja"),
    ("--no-spill-suppression", "--ei-vuodonvaimennusta"),
    ("--reference", "--referenssi"), ("--ref-strength", "--ref-voima"), ("--original", "--alkuperainen"), ("--no-fill", "--ei-taytto"),
    ("--samples", "--naytteita"), ("--vision-model", "--nako-malli"), ("--min-duration", "--min-kesto"), ("--max", "--enintaan"),
    ("--out", "--ulos"), ("--device", "--laite"), ("--work-width", "--tyoleveys"), ("--window", "--ikkuna"), ("--no-flow", "--ei-virtausta"),
    ("--smoothing", "--tasaus-voima"), ("--memory", "--muisti"), ("--no-scene-memory", "--ei-kohtausmuistia"), ("--lock", "--lukitus"),
    ("--lock-classes", "--lukitus-luokat"), ("--lock-anchor", "--lukitus-ankkuri"), ("--cut-threshold", "--leikkaus-raja"), ("--start", "--alku"), ("--duration", "--kesto"),
    ("--codec", "--koodekki"), ("--audio", "--aanilahde"), ("--keep-duplicates", "--sailyta-kopiot"),
    ("--repair-contrast", "--korjaus-kontrasti"), ("--repair-spikes", "--korjaus-piikit"),
    ("--repair-warmth", "--korjaus-lampo"), ("--repair-shadow", "--korjaus-varjo"), ("--repair-unify", "--korjaus-yhtenaisyys"), ("--repair-calibrate", "--korjaus-kalibrointi"), ("--quality-report", "--korjaus-raportti"),
    ("--correction-model", "--korjaus-malli"), ("--correction-strength", "--korjaus-malli-voima"),
    ("--preprocess", "--esikasi-voima"), ("--pause-after", "--tauotus-kehys"), ("--intermediate", "--valipisteet"), ("--tile", "--pala"),
];

fn sisaiseksi(mut argit: Vec<String>) -> Vec<String> {
    if let Some((_, k)) = argit.first().and_then(|a| KOMENNOT.iter().find(|(e, _)| e == a)) {
        argit[0] = k.to_string();
    }
    for a in argit.iter_mut().skip(1) {
        if let Some((_, s)) = VALITSIMET.iter().find(|(e, _)| e == a) {
            *a = s.to_string();
        } else if let Some(m) = a.strip_prefix("vision:") {
            *a = format!("nako:{m}");
        }
    }
    // lukitusluokat englanniksi
    if let Some(i) = argit.iter().position(|a| a == "--lukitus-luokat") {
        if let Some(v) = argit.get_mut(i + 1) {
            *v = v.replace("skin", "iho").replace("sky", "taivas").replace("vegetation", "kasvit").replace("uniform", "univormu");
        }
    }
    argit
}

fn komentorivi(argit: Vec<String>) -> Result<()> {
    let mut a = Argit(sisaiseksi(argit));
    let komento = a.0.remove(0);
    match komento.as_str() {
        "versio" | "--version" => { println!("Varita {VERSIO}"); return Ok(()); }
        "jatka" => {
            return jatka_ajo(a.0.first().cloned());
        }
        "mallit" => {
            for m in mallit::MALLIT {
                println!("{:22} {:9} {}", m.nimi, if mallit::on_ladattu(m.nimi) { "installed" } else { "missing" }, m.kuvaus);
            }
            for (n, k) in mallit::nakyvät_tyyllit() {
                println!("{:22} {:9} {}", n, if mallit::on_ladattu(n) { "installed" } else { "missing" }, k);
            }
            return Ok(());
        }
        "lataa" => {
            for nimi in a.0.clone() {
                let seis = AtomicBool::new(false);
                let mut e = |s: u64, k: u64| edistys(&format!("{nimi}: {} / {} MB", s >> 20, k >> 20), s as usize, k.max(1) as usize);
                if nimi == "ffmpeg" {
                    lisaosat::asenna_ffmpeg(&mut e, &seis)?;
                } else if let Some(m) = nimi.strip_prefix("nako:") {
                    nako::veda_malli(m, &mut |t, s, k| edistys(&format!("{m}: {t}"), s as usize, k.max(1) as usize), &seis)?;
                } else if nimi == piirteet::NIMI {
                    piirteet::lataa(&mut e, &seis)?;
                } else {
                    mallit::lataa(&nimi, &mut e, &seis)?;
                }
                println!("\n{nimi}: installed");
            }
            return Ok(());
        }
        "nakomallit" => {
            for m in nako::nakomallit()? {
                println!("{m}");
            }
            nako::sammuta_oma_palvelin();
            return Ok(());
        }
        "analysoi" => {
            let projekti = a.0.first().cloned().ok_or_else(|| anyhow!("project missing\n{OHJE}"))?;
            let asetukset = analyysi::AnalyysiAsetukset {
                leikkaus_raja: a.luku("--leikkaus-raja", 0.35)?,
                ddcolor: a.arvo("--ddcolor").unwrap_or_else(|| "ddcolor_suomi".into()),
                laite: a.arvo("--laite").unwrap_or_else(|| "auto".into()),
                nako_malli: a.arvo("--nako-malli").unwrap_or_else(|| nako::OLETUSMALLI.into()),
                min_kesto_s: a.luku("--min-kesto", 1.0)?,
                enintaan: a.luku("--enintaan", 0usize)?,
            };
            let mut p = resepti::Projekti::lue(&projekti)?;
            let alkup = p.clone();
            let tulos = analyysi::kohtausanalyysi(&alkup, &analyysi::kuvakansio(&projekti), &asetukset, &AtomicBool::new(false),
                                                  &mut |kp| {
                p.kiinnipisteet.retain(|k| k.kehys != kp.kehys);
                p.kiinnipisteet.push(kp);
                p.kiinnipisteet.sort_by_key(|k| k.kehys);
                if let Err(e) = p.tallenna(&projekti) {
                    loki(&format!("Saving the project failed: {e}"));
                }
            });
            nako::sammuta_oma_palvelin();
            let y = tulos?;
            println!("Analysed {} / {} scenes, errors {}. Project: {projekti}", y.analysoitu, y.kohtauksia, y.virheita);
            return Ok(());
        }
        "laatu" => {
            let n = a.luku("--naytteita", 40usize)?;
            let malli = a.arvo("--nako-malli").unwrap_or_else(|| nako::OLETUSMALLI.into());
            let video = a.0.first().cloned().ok_or_else(|| anyhow!("video missing\n{OHJE}"))?;
            let tulos = nako::laaturaportti(&video, n, &malli, &AtomicBool::new(false));
            nako::sammuta_oma_palvelin();
            let r = tulos?;
            for h in r.havainnot.iter().filter(|h| !h.kunnossa) {
                println!("  {}  severity {}  {}  {}", h.aika, h.vakavuus, h.ongelmat.join(","), h.kuvaus);
            }
            println!("Report: {}", r.html.display());
            return Ok(());
        }
        "profiili" => {
            let video = a.0.first().cloned().ok_or_else(|| anyhow!("video missing\n{OHJE}"))?;
            let p = profiili::analysoi(&video, 32, &AtomicBool::new(false))?;
            println!("{}", p.kuvaus());
            return Ok(());
        }
        "profiili-kohtaukset" => {
            let video = a.0.first().cloned().ok_or_else(|| anyhow!("video missing\n{OHJE}"))?;
            let rajat = profiili::analysoi_kohtauksittain(&video, 6, &AtomicBool::new(false))?;
            println!("{} kohtausta:", rajat.len());
            for p in &rajat {
                println!("  {:6}–{:6}  kohina {:.1} liike {:.1} → esikasi {:.2}, ikkuna {}, tasaus {:.1}, muisti {:.2}, lukitus {:.1}",
                         p.alku, p.loppu, p.kohina, p.liike, p.esikasi_voima, p.ikkuna,
                         p.tasaus_voima, p.muisti, p.lukitus);
            }
            return Ok(());
        }
        "yla" => {
            let video = a.0.first().cloned().ok_or_else(|| anyhow!("video missing\n{OHJE}"))?;
            let ulos = a.arvo("--ulos").or_else(|| a.0.get(1).cloned())
                .ok_or_else(|| anyhow!("output path missing (--out)\n{OHJE}"))?;
            let laite = a.arvo("--laite").unwrap_or_else(|| "auto".into());
            let koodekki = a.arvo("--koodekki").unwrap_or_else(|| "x264".into());
            let crf = a.luku("--crf", 14u32)?;
            let pala = a.luku("--pala", 512usize)?;
            let tulos = superres::aja(&video, &ulos, &laite, &koodekki, crf, pala,
                                      Arc::new(AtomicBool::new(false)))?;
            println!("{tulos}");
            return Ok(());
        }
        "vari" | "korjaa" | "exemplar" | "putki" | "tarkista" | "sbs" => {}
        "-h" | "--help" | "ohje" => {
            println!("{OHJE}");
            return Ok(());
        }
        k => bail!("Unknown command {k}\n{OHJE}"),
    }
    let mut s = tuotanto::Asetukset { tila: komento.clone(), ..Default::default() };
    s.ulos = a.arvo("--ulos").unwrap_or_default();
    s.laite = a.arvo("--laite").unwrap_or_else(|| "auto".into());
    s.tyoleveys = a.luku("--tyoleveys", 960)?;
    s.ikkuna = a.luku("--ikkuna", 9)?;
    s.virtaus = !a.lippu("--ei-virtausta");
    s.tasaus_voima = a.luku("--tasaus-voima", 1.2)?;
    s.muisti = a.luku("--muisti", 0.99)?;
    s.kohtausmuisti = !a.lippu("--ei-kohtausmuistia");
    s.lukitus = a.luku("--lukitus", 0.7)?;
    s.lukitus_ankkuri = a.luku("--lukitus-ankkuri", 12)?;
    if let Some(l) = a.arvo("--lukitus-luokat") {
        s.lukitus_luokat = l.split(',').filter(|x| !x.is_empty()).map(String::from).collect();
    }
    s.leikkaus_raja = a.luku("--leikkaus-raja", 0.35)?;
    s.alku_s = a.luku("--alku", 0.0)?;
    s.kesto_s = a.luku("--kesto", 0.0)?;
    s.koodekki = a.arvo("--koodekki").unwrap_or_else(|| "x264".into());
    s.crf = a.luku("--crf", 14)?;
    s.aanilahde = a.arvo("--aanilahde").unwrap_or_default();
    s.vuotonvaimennus = if a.lippu("--ei-vuodonvaimennusta") { 0.0 } else { a.luku("--vuotonvaimennus", 0.85)? };
    s.tauotus_kehys = a.luku("--tauotus-kehys", 0usize)?;
    s.exemplar_valipisteet = a.luku("--valipisteet", 0usize)?;
    s.korjaus_kalibrointi = a.luku("--korjaus-kalibrointi", 0.0)?;
    s.korjaus_raportti = a.arvo("--korjaus-raportti").unwrap_or_default();
    s.korjaus_varjo = a.luku("--korjaus-varjo", 1.0)?;
    s.korjaus_yhtenaisyys = a.luku("--korjaus-yhtenaisyys", 0.0)?;
    match komento.as_str() {
        "vari" | "putki" | "sbs" => {
            s.tayta_malli = a.arvo("--tayta-malli").unwrap_or_else(|| "ddcolor_suomi_technicolor".into());
            s.harmaa_raja = a.luku("--harmaa-raja", 4.0)?;
            s.poista_kopiot = !a.lippu("--sailyta-kopiot");
            // Automaattinen moderni SD-paletti: nostaa kyllästyneisyyttä ~50 % ja
            // lämpimyyttä +2-4 b* ilman välkynnän heikkenemistä (mitattu 5 genrellä).
            // Käyttäjän oma --referenssi ohittaa tämän aina.
            let oletus_ref = crate::video::sovelluskansio().join("sd_paletti_referenssi.png");
            s.resepti = resepti::Resepti {
                menetelma: a.arvo("--malli").unwrap_or_else(|| "ddcolor_suomi".into()),
                referenssi: a.arvo("--referenssi").unwrap_or_else(|| {
                    if oletus_ref.is_file() { oletus_ref.to_string_lossy().into_owned() } else { String::new() }
                }),
                ref_voima: a.luku("--ref-voima", 0.5)?,
                h: a.luku("--h", 0.0)?,
                s: a.luku("--s", 1.0)?,
                v: a.luku("--v", 1.0)?,
                nimi: String::new(),
            };
            // --no-fill koskee myös väritysputkea: muuten Laadunvalvonta
            // täyttää 751 "patchia" ja raportoi ne, vaikka käyttäjä kielsikin täytön.
            s.valvonta = !a.lippu("--ei-taytto");
            s.esikasi_voima = a.luku("--esikasi-voima", 0.0)?;
        }
        "korjaa" => {
            s.alkuperainen = a.arvo("--alkuperainen").unwrap_or_default();
            s.tayta_harmaat = !a.lippu("--ei-taytto");
            s.tayta_malli = a.arvo("--tayta-malli").unwrap_or_else(|| "ddcolor_suomi_technicolor".into());
            // Jos väritetty video on Exemplar-projektista, käytä täyttöön samaa
            // mallia joka oli projektin yleisin — värien jatkuvuus säilyy.
            if a.arvo("--tayta-malli").is_none() {
                if let Some(video) = a.0.first().cloned() {
                    let p = std::path::Path::new(&video);
                    let proj = p.with_file_name(format!("{}.bw2color.json",
                        p.file_stem().unwrap_or_default().to_string_lossy()));
                    if let Ok(pr) = resepti::Projekti::lue(&proj.to_string_lossy()) {
                        let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
                        for k in &pr.kiinnipisteet {
                            *counts.entry(k.resepti.menetelma.clone()).or_default() += 1;
                        }
                        if let Some((nimi, _)) = counts.into_iter().max_by_key(|(_, n)| *n) {
                            if mallit::on_ladattu(&nimi) {
                                s.tayta_malli = nimi;
                            }
                        }
                    }
                }
            }
            s.harmaa_raja = a.luku("--harmaa-raja", 4.0)?;
            // Premium-korjaus: sama moderni paletti kuin värityksessä.
            let oletus_ref = crate::video::sovelluskansio().join("sd_paletti_referenssi.png");
            s.resepti.referenssi = a.arvo("--referenssi").unwrap_or_else(|| {
                if oletus_ref.is_file() { oletus_ref.to_string_lossy().into_owned() } else { String::new() }
            });
            // Palettisiirto on jo tehty väritysvaiheessa — repairissa se olisi
            // ylimääräinen ja ylikyllästyttäisi kuvan. Oletus 0; käyttäjä voi
            // ottaa sen käyttöön --ref-voima-valitsimella.
            s.resepti.ref_voima = a.luku("--ref-voima", 0.0)?;
            s.korjaus_kontrasti = a.luku("--korjaus-kontrasti", 0.25)?;
            s.korjaus_piikit = a.luku("--korjaus-piikit", 0.6)?;
            s.korjaus_lampo = a.luku("--korjaus-lampo", 0.15)?;
    s.korjaus_varjo = a.luku("--korjaus-varjo", 1.0)?;
    s.korjaus_yhtenaisyys = a.luku("--korjaus-yhtenaisyys", 0.0)?;
            s.korjaus_malli = a.arvo("--korjaus-malli").unwrap_or_default();
            s.korjaus_malli_voima = a.luku("--korjaus-malli-voima", 0.4)?;
        }
        _ => {
            s.projekti = String::new();
        }
    }
    let kohde = a.0.first().cloned().ok_or_else(|| anyhow!("video/project missing\n{OHJE}"))?;
    if komento == "exemplar" {
        s.projekti = kohde;
    } else {
        s.video = kohde;
    }
    if komento == "sbs" {
        // oletuksena 5 s satunnaisesta kohdasta, tulos videon viereen
        let t = video::Tiedot::lue(&s.video)?;
        if s.kesto_s <= 0.0 {
            s.kesto_s = 5.0f64.min(t.kesto);
        }
        if a.arvo("--alku").is_none() {
            s.alku_s = gui::satunnainen(0.0, (t.kesto - s.kesto_s - 0.1).max(0.0));
        }
        if s.ulos.is_empty() {
            let p = std::path::Path::new(&s.video);
            s.ulos = p.with_file_name(format!("{}_sbs.mkv", p.file_stem().unwrap().to_string_lossy())).to_string_lossy().into();
        }
    }
    if komento == "tarkista" {
        let t = putki::tarkista_video(&s.video, s.tyoleveys, a.luku("--harmaa-raja", 4.0)?, s.leikkaus_raja, &AtomicBool::new(false))?;
        println!("problem frames {} / {}", t.ongelmia(), t.kuvia);
        let (ka, p95, n) = putki::valkyntamittari(&s.video, s.leikkaus_raja, &AtomicBool::new(false))?;
        println!("colour flicker within scenes: mean {ka:.2}, 95th percentile {p95:.2} (Lab, {n} frame pairs)");
        return Ok(());
    }
    tuotanto::suorita(s, Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)))?;
    Ok(())
}


fn jatkoa_tarvitaan(kesto_s: f64, jatko_kesto: f64, kehys: usize, kehyksia: usize) -> bool {
    kehys < kehyksia && (kesto_s <= 0.0 || jatko_kesto > 0.0)
}

/// Jatka tauotettua ajoa: renderoi loppuosa ja yhdistä se jo kirjoitettuun osaan.
pub(crate) fn jatka_ajo(tiedosto: Option<String>) -> Result<()> {
    let polku = tiedosto.ok_or_else(|| anyhow!("resume needs the .tauko.json file\n{OHJE}"))?;
    let tila = keskeytys::lue(&polku)?;
    if !std::path::Path::new(&tila.video).is_file() {
        return Err(anyhow!("Source video missing: {}", tila.video));
    }
    let t = video::Tiedot::lue(&tila.video)?;
    let alku_s = t.aika(tila.kehys);
    let alku_kehys = t.kehys(tila.asetukset.alku_s);
    let jo_tehdyt = tila.kehys.saturating_sub(alku_kehys);
    let jatko_kesto = if tila.asetukset.kesto_s > 0.0 {
        (tila.asetukset.kesto_s - jo_tehdyt as f64 / t.fps).max(0.0)
    } else {
        0.0
    };
    let putki_tauko = tila.vaihe == "putki";
    let valmis_osa = if putki_tauko { putki::jatkon_valitiedosto(&tila.ulos) } else { tila.ulos.clone() };
    let jatko = format!("{}.jatko.mkv", valmis_osa);
    // clear old pause state so resume doesn't pause again after 10 frames
    let _ = std::fs::remove_file(keskeytys::polku(&jatko));
    let mut a = tila.asetukset.clone();
    a.tila = if tila.vaihe == "putki" { "vari".into() } else { tila.vaihe.clone() };
    a.alku_s = alku_s;
    a.kesto_s = jatko_kesto;
    a.tauotus_kehys = 0;
    a.ulos = jatko.clone();
    let tarvitseeko_jatkoa = jatkoa_tarvitaan(tila.asetukset.kesto_s, jatko_kesto, tila.kehys, t.n);
    if tarvitseeko_jatkoa {
        println!("Resuming {} from frame {} ({})", tila.ulos, tila.kehys, video::aikateksti(alku_s));
        tuotanto::suorita(a, Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)))?;
    } else {
        println!("Nothing left to render — finalizing.");
    }

    if tarvitseeko_jatkoa {
        // Yhdistä kaksi osaa ffmpeg concatilla (samat koodausparametrit).
        let lista = format!("{}.lista.txt", valmis_osa);
        let abs1 = std::fs::canonicalize(&valmis_osa)?.to_string_lossy().replace('\\', "/");
        let abs2 = std::fs::canonicalize(&jatko)?.to_string_lossy().replace('\\', "/");
        std::fs::write(&lista, format!("file '{abs1}'\nfile '{abs2}'\n"))?;
        let valmis = format!("{}.yhdistetty.mkv", valmis_osa);
        let ff = video::ohjelma("ffmpeg")?;
        let tulos = std::process::Command::new(ff)
            .args(["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i", &lista,
                   "-c", "copy", "-avoid_negative_ts", "make_zero", &valmis])
            .status()?;
        if !tulos.success() {
            return Err(anyhow!("ffmpeg concat failed"));
        }
        std::fs::copy(&valmis, &valmis_osa)?;
        let _ = std::fs::remove_file(&valmis);
        let _ = std::fs::remove_file(&lista);
        let _ = std::fs::remove_file(&jatko);
    }
    keskeytys::poista(&tila.ulos);

    // Putki jatkaa värityksen jälkeen normaalilla tarkistus- ja korjausvaiheella.
    if putki_tauko {
        println!("Pipeline: checking the resumed colorized video");
        let tarkistus = putki::tarkista_video(
            &valmis_osa,
            tila.asetukset.tyoleveys,
            tila.asetukset.harmaa_raja,
            tila.asetukset.leikkaus_raja,
            &AtomicBool::new(false),
        )?;
        println!("Pipeline check: {} problem frames", tarkistus.ongelmia());
        if tarkistus.ongelmia() == 0 {
            let _ = std::fs::remove_file(&tila.ulos);
            std::fs::rename(&valmis_osa, &tila.ulos)?;
        } else {
            println!("Pipeline: repairing {} problem frames", tarkistus.ongelmia());
            let mut k = tila.asetukset.clone();
            k.tila = "korjaa".into();
            k.video = valmis_osa.clone();
            k.alkuperainen = tila.video.clone();
            k.alkup_siirto_s = t.aika(alku_kehys);
            k.alku_s = 0.0;
            k.kesto_s = 0.0;
            k.ulos = tila.ulos.clone();
            k.tayta_harmaat = true;
            k.valvonta = true;
            k.resepti.ref_voima = 0.0;
            if k.aanilahde == tila.video {
                k.aanilahde.clear();
            }
            let mut korjaaja = tuotanto::Tuottaja::new(k, Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)))?;
            korjaaja.aja()?;
            if korjaaja.keskeytetty() {
                println!("Paused during pipeline repair — resume {}", keskeytys::polku(&tila.ulos).display());
                return Ok(());
            }
            let jalkeen = putki::tarkista_video(
                &tila.ulos,
                tila.asetukset.tyoleveys,
                tila.asetukset.harmaa_raja,
                tila.asetukset.leikkaus_raja,
                &AtomicBool::new(false),
            )?;
            println!("Pipeline repair: {} problem frames remain", jalkeen.ongelmia());
            let _ = std::fs::remove_file(&valmis_osa);
        }
    }
    println!("Resume done: {}", tila.ulos);
    Ok(())
}

#[cfg(test)]
mod testit {
    use super::jatkoa_tarvitaan;

    #[test]
    fn valmis_jatko_ohittaa_tyhan_tulosteen_ja_concatin() {
        assert!(!jatkoa_tarvitaan(120.0, 0.0, 3000, 3000));
        assert!(!jatkoa_tarvitaan(0.0, 0.0, 3000, 3000));
        assert!(!jatkoa_tarvitaan(120.0, 5.0, 3000, 3000));
    }

    #[test]
    fn kesken_oleva_rajattu_tai_koko_videon_jatko_renderoidaan() {
        assert!(jatkoa_tarvitaan(120.0, 0.04, 2999, 3000));
        assert!(jatkoa_tarvitaan(0.0, 0.0, 2999, 3000));
    }
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let p = std::path::PathBuf::from("panic_log.txt");
        let paikka = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_default();
        let viesti = info.payload_as_str().map(|s| s.to_string()).unwrap_or_default();
        let t = std::time::SystemTime::now();
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let rivi = format!("{t:?} PANIC paikassa {paikka}: {viesti}\n{bt}\n");
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(&p)
            .and_then(|mut f| std::io::Write::write_all(&mut f, rivi.as_bytes()));
    }));
    let argit: Vec<String> = std::env::args().skip(1).collect();
    kirjaa_tiedostoon(&format!("--- start: {}", argit.join(" ")));
    if argit.is_empty() {
        if let Err(e) = gui::kaynnista() {
            rfd::MessageDialog::new().set_title("BW2Color Movie").set_description(format!("Start-up failed:\n{e}")).show();
        }
        return;
    }
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS);
    }
    if let Err(e) = komentorivi(argit) {
        eprintln!("\nERROR: {e:#}");
        std::process::exit(1);
    }
}
