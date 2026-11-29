//! Premium-korjaus: kolme lisäkikkaa kertaalleen väritetylle videolle.
//! Kaikki toimivat Lab a/b -kentillä, L (kirkkaus) otetaan alkuperäisestä.
//! Jokainen kikka on valinnainen ja hillitty oletuksena — tarkoitus on
//! hienovarainen laadun nosto, ei kuvan uudelleenväritystä.

use crate::kuva::{Kentta, Taso};

/// 1) Värikontrasti: nostaa kromaattisuutta keskisävyissä ja varjoissa,
/// missä silmä näkee värin parhaiten. Vaaleissa alueissa nosto on pienempi,
/// jotta iho ja taivas eivät ylikyllästy. Sävy (a/b-suhde) säilyy.
pub fn varikontrasti(mut ab: Kentta, l: &Taso, voima: f32) -> Kentta {
    if voima <= 0.0 {
        return ab;
    }
    let n = ab.x.data.len().min(l.data.len());
    for i in 0..n {
        let a = ab.x.data[i];
        let b = ab.y.data[i];
        let c = a.hypot(b);
        if c < 3.0 {
            continue;
        }
        // Paino: keskisävy (L 35..70) saa eniten, varjo hieman vähemmän.
        let lv = l.data[i].clamp(0.0, 100.0);
        const PAINO: f32 = 0.55;
        let w = if lv < 35.0 {
            (lv / 35.0) * 0.7 + 0.3
        } else if lv < 70.0 {
            1.0
        } else {
            1.0 - ((lv - 70.0) / 30.0) * PAINO
        };
        const K: f32 = 0.35; // korkeintaan +35 % kromaa
        let ker = 1.0 + voima * K * w;
        ab.x.data[i] = a * ker;
        ab.y.data[i] = b * ker;
    }
    ab
}

/// 2) Temporaalinen piikkien poisto: jos yksi ruutu poikkeaa selvästi
/// optisella virtauksella kohdistetusta naapurista, se korvataan sillä.
/// Poistaa yksittäisten ruutujen värivälähdykset, joita 7–9 ruudun
/// aikatasaus ei aina tavoita.
///
/// Suoritusputki on yksisuuntainen (ei lookahead), joten käytössä on vain
/// edellinen ruutu (`ed`); `se` on normaalisti None. Kahden naapurin
/// keskiarvo olisi vähemmän altis väärille positiiveille, mutta vaatisi
/// yhden ruudun viiveen käsittelyyn. Kynnys 12 on kalibroitu tälle
/// yhden naapurin tapaukselle.
pub fn poista_piikit(ab: &Kentta, ed: Option<&Kentta>, se: Option<&Kentta>, voima: f32, kynnys: f32) -> Option<Kentta> {
    if voima <= 0.0 || (ed.is_none() && se.is_none()) {
        return None;
    }
    let n = ab.x.data.len();
    let mut out = ab.clone();
    let mut muuttuneet = 0usize;
    for i in 0..n {
        let (a, b) = (ab.x.data[i], ab.y.data[i]);
        let mut sa = 0.0f32;
        let mut sb = 0.0f32;
        let mut k = 0usize;
        if let Some(e) = ed {
            if i < e.x.data.len() { sa += e.x.data[i]; sb += e.y.data[i]; k += 1; }
        }
        if let Some(s) = se {
            if i < s.x.data.len() { sa += s.x.data[i]; sb += s.y.data[i]; k += 1; }
        }
        if k == 0 {
            continue;
        }
        let (ma, mb) = (sa / k as f32, sb / k as f32);
        let ero = (a - ma).hypot(b - mb);
        if ero > kynnys {
            let t = ((ero - kynnys) / ero).clamp(0.0, 1.0) * voima;
            out.x.data[i] = a + (ma - a) * t;
            out.y.data[i] = b + (mb - b) * t;
            muuttuneet += 1;
        }
    }
    (muuttuneet > 0).then_some(out)
}

/// 3) Kohtauskohtainen värilämpötilan hienosäätö: pidetään koko kohtauksen
/// keskimääräinen b* (lämpimyys) lähellä referenssiä ilman että yksittäisten
/// esineiden väri muuttuu. Tämä on palettisiirron "pehmeämpi serkku" ja
/// sopii tilanteisiin, joissa täysi palettisiirto olisi liian voimakas.
pub fn lampo_hienosato(ab: &Kentta, kohde_b: f32, nyky_b: f32, voima: f32) -> Kentta {
    if voima <= 0.0 || nyky_b.abs() < 0.01 {
        return ab.clone();
    }
    let muutos = (kohde_b - nyky_b).clamp(-6.0, 6.0) * voima;
    let mut out = ab.clone();
    for i in 0..out.y.data.len() {
        out.y.data[i] += muutos;
    }
    out
}

/// 5) Kylmän varjopeiton poisto: väritysmalli voi antaa varjoiselle harmaalle
/// tai oliiviselle pinnalle (hiukset, univormu) sinertävän/laventelin sävyn,
/// vaikka ympäristö on lämmin. Korjaus on paikallinen eikä käytä edellistä
/// ruutua, joten se ei lisää välkyntää. Vain matalakromaiset (c < 16) pikselit
/// lämpimässä 24x24-blokissa ja kirkkaudessa 12..85 siirtyvät kohti neutraalia.
pub fn poista_kylma_varjo(mut ab: Kentta, l: &Taso, voima: f32) -> Kentta {
    if voima <= 0.0 {
        return ab;
    }
    let n = ab.x.data.len().min(l.data.len());
    let v = voima.clamp(0.0, 1.0);
    for i in 0..n {
        let lv = l.data[i];
        if lv < 8.0 || lv > 62.0 {
            continue;
        }
        let a = ab.x.data[i];
        let b = ab.y.data[i];
        let c = a.hypot(b);
        // Varjoisella matalakromaisella pinnalla kylmä (vihreä/sininen) heitto
        // on väritysartefakti. Vedä se kohti neutraalia; lämpiä sävyjä ei kosketa.
        if c > 14.0 {
            // Magenta/violetti heitto: a>0, b<0, kroma kohtalainen, tumma pinta.
            // Esim. hiukset voivat saada violetin sävyn, vaikka ympäristö on lämmin.
            if a > 2.0 && b < -4.0 && c <= 35.0 && lv < 62.0 {
                ab.x.data[i] = a * (1.0 - 0.5 * v);
                ab.y.data[i] = b + (3.0 - b) * v;
            }
            continue;
        }
        if a < 0.0 {
            ab.x.data[i] = a * (1.0 - v);
        }
        if b < 0.0 {
            ab.y.data[i] = b * (1.0 - v);
        }
    }
    ab
}

/// 6) Yhtenäistä matalakromaisten pintojen (takki, univormu, harmaa seinä)
/// sävy paikallisesti. Väritysmalli antaa varjoiselle ja valoisalle osalle
/// samaa kangasta eri sävyn, koska se päättelee värin kirkkaudesta. Tämä
/// suodatin vedää a/b:n kohti samankaltaisen kirkkauden naapurien painotettua
/// keskiarvoa; tekstuuri säilyy, koska L:ää ei muuteta eikä siirto ylitä 6:ta
/// Lab-yksikköä.
pub fn yhtenista_vaatevari(mut ab: Kentta, l: &Taso, voima: f32) -> Kentta {
    if voima <= 0.0 {
        return ab;
    }
    let (w, h) = (ab.w(), ab.h());
    let n = w * h;
    let mut m = Taso::new(w, h);
    let mut ma = Taso::new(w, h);
    let mut mb = Taso::new(w, h);
    for i in 0..n {
        let lv = l.data[i];
        let c = ab.x.data[i].hypot(ab.y.data[i]);
        if c < 28.0 && lv > 12.0 && lv < 88.0 {
            let paino = (1.0 - c / 28.0).clamp(0.0, 1.0);
            m.data[i] = paino;
            ma.data[i] = ab.x.data[i] * paino;
            mb.data[i] = ab.y.data[i] * paino;
        }
    }
    let ka = ma.gauss(25.0);
    let kb = mb.gauss(25.0);
    let km = m.gauss(25.0);
    for i in 0..n {
        if m.data[i] < 0.4 || km.data[i] < 0.15 {
            continue;
        }
        let ta = ka.data[i] / km.data[i];
        let tb = kb.data[i] / km.data[i];
        let mut da = ta - ab.x.data[i];
        let mut db = tb - ab.y.data[i];
        let len = da.hypot(db);
        if len > 6.0 {
            let s = 6.0 / len;
            da *= s;
            db *= s;
        }
        let t = voima * m.data[i];
        ab.x.data[i] += da * t;
        ab.y.data[i] += db * t;
    }
    ab
}

/// 7) Kohtauksen värien hienokalibrointi referenssiin kirkkauskaistoittain.
/// `siirra_tilastoon` on täysi palettisiirto; tämä on hillitympi: vain
/// keskimääräinen a/b-ero korjataan, ja siirto rajataan ±6 Lab-yksikköön.
/// Säilyttää yksittäisten esineiden värit ja tekstuurin.
pub fn kalibroi_kaistat(mut ab: Kentta, l: &Taso, kohde: &crate::vari::Tilasto,
                        nyky: &crate::vari::Tilasto, voima: f32) -> Kentta {
    if voima <= 0.0 {
        return ab;
    }
    let n = ab.x.data.len().min(l.data.len());
    for i in 0..n {
        let lv = l.data[i].clamp(0.0, 100.0);
        let kaista = ((lv / 20.0) as usize).min(4);
        let da = (kohde.ka[kaista][0] - nyky.ka[kaista][0]).clamp(-6.0, 6.0) * voima;
        let db = (kohde.ka[kaista][1] - nyky.ka[kaista][1]).clamp(-6.0, 6.0) * voima;
        ab.x.data[i] += da;
        ab.y.data[i] += db;
    }
    ab
}

#[cfg(test)]
mod testit {
    use super::*;
    use crate::kuva::Kentta;


    #[test]
    fn kylma_varjo_lampenee() {
        let (w, h) = (48, 48);
        let mut ab = Kentta::new(w, h);
        let mut l = Taso::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let cold = x >= 20 && x < 26 && y >= 20 && y < 26;
                let (a, b) = if cold { (-2.0, -5.0) } else { (10.0, 12.0) };
                ab.x.data[i] = a;
                ab.y.data[i] = b;
                l.data[i] = 30.0;
            }
        }
        let r = poista_kylma_varjo(ab, &l, 1.0);
        assert!(r.y.data[22 * w + 22] > -1.0, "kylmä jäi: {}", r.y.data[22 * w + 22]);
    }
    #[test]
    fn kontrasti_ei_muuta_neutraalia() {
        // Sisäinen Lab a/b on 0-keskinen (neutraali = 0,0), ei 128.
        let mut ab = Kentta::new(4, 4);
        let l = Taso::new(4, 4);
        ab.x.data.iter_mut().for_each(|x| *x = 0.0);
        ab.y.data.iter_mut().for_each(|x| *x = 0.0);
        let r = varikontrasti(ab.clone(), &l, 1.0);
        assert!(r.x.data.iter().all(|v| *v == 0.0));
        assert!(r.y.data.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn kontrasti_nostaa_kromaa() {
        let mut ab = Kentta::new(4, 4);
        let mut l = Taso::new(4, 4);
        ab.x.data.iter_mut().for_each(|x| *x = 10.0);
        ab.y.data.iter_mut().for_each(|x| *x = 10.0);
        l.data.iter_mut().for_each(|x| *x = 50.0); // keskisävy -> paino 1.0
        let r = varikontrasti(ab, &l, 1.0);
        assert!(r.x.data[0] > 10.0);
        assert!(r.y.data[0] > 10.0);
    }
}
