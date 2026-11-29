//! Tauotus: keskeytetyn värityksen tila levylle ja jatkaminen samasta ruudusta.
//! Tila on pieni JSON-tiedosto `<ulos>.tauko.json`. Se sisältää lähtövideon,
//! tulostiedoston, vaiheen, seuraavan käsiteltävän ruudun indeksin ja asetukset.
use std::path::Path;

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

use crate::tuotanto::Asetukset;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tauko {
    pub versio: u32,
    pub video: String,
    pub ulos: String,
    pub vaihe: String,
    pub kehys: usize,
    pub asetukset: Asetukset,
    pub aika: String,
}

/// Tiedostonimi, johon tila tallennetaan.
pub fn polku(ulos: &str) -> std::path::PathBuf {
    let p = Path::new(ulos);
    p.with_extension(format!("{}.tauko.json", p.extension().and_then(|x| x.to_str()).unwrap_or("mkv")))
}

pub fn tallenna(t: &Tauko) -> Result<()> {
    let p = polku(&t.ulos);
    if let Some(k) = p.parent() {
        std::fs::create_dir_all(k).ok();
    }
    std::fs::write(&p, serde_json::to_string_pretty(t)?)
        .map_err(|e| anyhow!("Tauotuksen tallennus epäonnistui: {e}"))
}

pub fn lue(polku_tiedosto: &str) -> Result<Tauko> {
    let s = std::fs::read_to_string(polku_tiedosto)?;
    let t: Tauko = serde_json::from_str(s.trim_start_matches('\u{feff}'))?;
    if t.versio != 1 {
        return Err(anyhow!("Tuntematon tauotustiedoston versio {}", t.versio));
    }
    Ok(t)
}

pub fn poista(ulos: &str) {
    let _ = std::fs::remove_file(polku(ulos));
}
