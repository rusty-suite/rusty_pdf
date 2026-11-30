//! Polices de Rusty PDF : familles Liberation (SIL OFL 1.1) intégrées au binaire.
//!
//! Elles ont les mêmes chasses que les polices standard des PDF (Liberation Sans =
//! Helvetica/Arial, Serif = Times, Mono = Courier). D'où le choix suivant :
//!  - la mise en page (retours à la ligne, centrage) est toujours mesurée ici, avec les
//!    métriques Liberation, et le même découpage sert à l'aperçu et au PDF produit ;
//!  - si le texte ne contient que des caractères WinAnsi (latin occidental), le PDF utilise
//!    la police standard équivalente : rien n'est intégré, le fichier reste léger ;
//!  - sinon la police Liberation est intégrée au PDF (grec, cyrillique, symboles…).
//!  - l'aperçu à l'écran (egui) dessine avec ces mêmes fichiers : ce que l'on voit est
//!    ce qui sera imprimé.

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Family {
    #[default]
    Sans,
    Serif,
    Mono,
}

pub const FAMILIES: [Family; 3] = [Family::Sans, Family::Serif, Family::Mono];

impl Family {
    /// Clé de langue du nom de la famille.
    pub fn key(self) -> &'static str {
        match self {
            Family::Sans => "font.sans",
            Family::Serif => "font.serif",
            Family::Mono => "font.mono",
        }
    }
}

/// Une police précise : famille + graisse + style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct FontKey {
    pub family: Family,
    pub bold: bool,
    pub italic: bool,
}

impl FontKey {
    pub const fn new(family: Family, bold: bool, italic: bool) -> FontKey {
        FontKey { family, bold, italic }
    }

    pub const REGULAR: FontKey = FontKey::new(Family::Sans, false, false);
}

/// Police standard des PDF équivalente (aucune intégration nécessaire).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Helvetica,
    HelveticaBold,
    HelveticaOblique,
    HelveticaBoldOblique,
    Times,
    TimesBold,
    TimesItalic,
    TimesBoldItalic,
    Courier,
    CourierBold,
    CourierOblique,
    CourierBoldOblique,
}

impl FontKey {
    pub fn builtin(self) -> Builtin {
        use Builtin::*;
        match (self.family, self.bold, self.italic) {
            (Family::Sans, false, false) => Helvetica,
            (Family::Sans, true, false) => HelveticaBold,
            (Family::Sans, false, true) => HelveticaOblique,
            (Family::Sans, true, true) => HelveticaBoldOblique,
            (Family::Serif, false, false) => Times,
            (Family::Serif, true, false) => TimesBold,
            (Family::Serif, false, true) => TimesItalic,
            (Family::Serif, true, true) => TimesBoldItalic,
            (Family::Mono, false, false) => Courier,
            (Family::Mono, true, false) => CourierBold,
            (Family::Mono, false, true) => CourierOblique,
            (Family::Mono, true, true) => CourierBoldOblique,
        }
    }

    /// Fichier TrueType intégré. Mono n'a pas d'italique livré : l'italique Courier a les
    /// mêmes chasses (police à chasse fixe), la mesure reste donc exacte.
    pub fn data(self) -> &'static [u8] {
        match (self.family, self.bold, self.italic) {
            (Family::Sans, false, false) => include_bytes!("../assets/fonts/LiberationSans-Regular.ttf"),
            (Family::Sans, true, false) => include_bytes!("../assets/fonts/LiberationSans-Bold.ttf"),
            (Family::Sans, false, true) => include_bytes!("../assets/fonts/LiberationSans-Italic.ttf"),
            (Family::Sans, true, true) => include_bytes!("../assets/fonts/LiberationSans-BoldItalic.ttf"),
            (Family::Serif, false, false) => include_bytes!("../assets/fonts/LiberationSerif-Regular.ttf"),
            (Family::Serif, true, false) => include_bytes!("../assets/fonts/LiberationSerif-Bold.ttf"),
            (Family::Serif, false, true) => include_bytes!("../assets/fonts/LiberationSerif-Italic.ttf"),
            (Family::Serif, true, true) => include_bytes!("../assets/fonts/LiberationSerif-BoldItalic.ttf"),
            (Family::Mono, false, _) => include_bytes!("../assets/fonts/LiberationMono-Regular.ttf"),
            (Family::Mono, true, _) => include_bytes!("../assets/fonts/LiberationMono-Bold.ttf"),
        }
    }

    /// Nom de la famille egui qui dessine cette police dans l'aperçu.
    pub fn egui_family(self) -> egui::FontFamily {
        egui::FontFamily::Name(format!("pdf-{:?}-{}-{}", self.family, self.bold as u8, self.italic as u8).into())
    }

    fn index(self) -> usize {
        let f = match self.family {
            Family::Sans => 0,
            Family::Serif => 1,
            Family::Mono => 2,
        };
        f * 4 + (self.bold as usize) * 2 + self.italic as usize
    }
}

/// Toutes les polices, dans l'ordre de `FontKey::index`.
fn all_keys() -> impl Iterator<Item = FontKey> {
    FAMILIES.into_iter().flat_map(|f| [(false, false), (false, true), (true, false), (true, true)].into_iter().map(move |(b, i)| FontKey::new(f, b, i)))
}

/// Métriques d'une police, lues une seule fois.
struct Metrics {
    face: ttf_parser::Face<'static>,
    upem: f32,
}

fn metrics(key: FontKey) -> &'static Metrics {
    static CACHE: OnceLock<Vec<Metrics>> = OnceLock::new();
    let all = CACHE.get_or_init(|| {
        let mut v: Vec<(usize, Metrics)> = all_keys()
            .map(|k| {
                let face = ttf_parser::Face::parse(k.data(), 0).expect("police intégrée valide");
                let upem = face.units_per_em() as f32;
                (k.index(), Metrics { face, upem })
            })
            .collect();
        v.sort_by_key(|(i, _)| *i);
        v.into_iter().map(|(_, m)| m).collect()
    });
    &all[key.index()]
}

/// Largeur d'un caractère, en points, pour une taille de 1 point.
fn char_width(m: &Metrics, c: char) -> f32 {
    let gid = m.face.glyph_index(c).or_else(|| m.face.glyph_index('?'));
    gid.and_then(|g| m.face.glyph_hor_advance(g)).map(|a| a as f32 / m.upem).unwrap_or(0.5)
}

/// Largeur d'un texte en points.
pub fn text_width(key: FontKey, size: f32, text: &str) -> f32 {
    let m = metrics(key);
    text.chars().map(|c| char_width(m, c)).sum::<f32>() * size
}

/// Hauteur au-dessus de la ligne de base, en points.
pub fn ascent(key: FontKey, size: f32) -> f32 {
    let m = metrics(key);
    m.face.ascender() as f32 / m.upem * size
}

/// Profondeur sous la ligne de base (valeur positive), en points.
pub fn descent(key: FontKey, size: f32) -> f32 {
    let m = metrics(key);
    -(m.face.descender() as f32) / m.upem * size
}

/// Interligne conseillé : 1,2 × la taille (confortable pour la lecture et l'impression).
pub fn line_height(size: f32) -> f32 {
    size * 1.2
}

/// Le caractère existe-t-il dans la police Liberation ?
#[cfg(test)]
pub fn has_glyph(key: FontKey, c: char) -> bool {
    c.is_whitespace() || metrics(key).face.glyph_index(c).is_some()
}

/// Découpe un texte en lignes tenant dans `max_w` points. Les retours à la ligne du texte
/// sont gardés ; la coupure se fait aux espaces, et un mot trop long est coupé où il faut.
pub fn wrap(key: FontKey, size: f32, text: &str, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let para = para.trim_end_matches('\r');
        if para.is_empty() {
            lines.push(String::new());
            continue;
        }
        // Retrait de début de ligne (code, texte aligné) : gardé, et répété sur les lignes
        // de suite pour que le bloc reste lisible.
        let rest = para.trim_start_matches(' ');
        let indent = " ".repeat(para.len() - rest.len());
        let indent_w = text_width(key, size, &indent);
        let (indent, max_w) = if indent_w < max_w * 0.5 { (indent, max_w - indent_w) } else { (String::new(), max_w) };
        let first = lines.len();
        let mut line = String::new();
        for word in rest.split(' ') {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if text_width(key, size, &candidate) <= max_w || (line.is_empty() && word.is_empty()) {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            // Mot plus large que la ligne : coupé caractère par caractère.
            let mut chunk = String::new();
            for c in word.chars() {
                chunk.push(c);
                if text_width(key, size, &chunk) > max_w && chunk.chars().count() > 1 {
                    chunk.pop();
                    lines.push(std::mem::take(&mut chunk));
                    chunk.push(c);
                }
            }
            line = chunk;
        }
        lines.push(line);
        if !indent.is_empty() {
            for l in &mut lines[first..] {
                l.insert_str(0, &indent);
            }
        }
    }
    lines
}

/// Caractères codables en WinAnsi (police standard sans intégration).
pub fn is_winansi(text: &str) -> bool {
    const EXTRA: &str = "€‚ƒ„…†‡ˆ‰Š‹ŒŽ‘’“”•–—˜™š›œžŸ";
    text.chars().all(|c| matches!(c as u32, 0x20..=0x7e | 0xa0..=0xff) || c == '\n' || c == '\r' || c == '\t' || EXTRA.contains(c))
}

/// Ajoute les polices à egui pour l'aperçu (une famille egui par police).
pub fn install_egui(ctx: &egui::Context) {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
    for key in all_keys() {
        let name = format!("rusty-pdf-{}", key.index());
        // Mono italique : même fichier que Mono, déjà chargé sous un autre nom ; pas grave.
        ctx.add_font(FontInsert::new(
            &name,
            egui::FontData::from_static(key.data()),
            vec![InsertFontFamily { family: key.egui_family(), priority: FontPriority::Highest }],
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helvetica_metrics_match() {
        // Helvetica : « A » = 667/1000, espace = 278/1000.
        assert!((text_width(FontKey::REGULAR, 1000.0, "A") - 667.0).abs() < 2.0);
        assert!((text_width(FontKey::REGULAR, 1000.0, " ") - 278.0).abs() < 2.0);
        // Courier : chasse fixe 600/1000, italique compris.
        let mono = FontKey::new(Family::Mono, false, true);
        assert!((text_width(mono, 1000.0, "iW") - 1200.0).abs() < 2.0);
    }

    #[test]
    fn wrap_respects_width_and_newlines() {
        let lines = wrap(FontKey::REGULAR, 12.0, "un deux trois quatre cinq six sept\n\nhuit", 80.0);
        assert!(lines.len() >= 4);
        assert!(lines.iter().all(|l| text_width(FontKey::REGULAR, 12.0, l) <= 80.0));
        assert!(lines.contains(&String::new()));
        assert_eq!(lines.last().unwrap(), "huit");
    }

    #[test]
    fn wrap_keeps_indentation() {
        let mono = FontKey::new(Family::Mono, false, false);
        let lines = wrap(mono, 10.0, "fn main() {\n    println!(\"bonjour\");\n}", 400.0);
        assert_eq!(lines[1], "    println!(\"bonjour\");");
        // Ligne de suite d'une ligne en retrait : même retrait.
        let lines = wrap(mono, 10.0, "    un deux trois quatre cinq six", 100.0);
        assert!(lines.len() > 1 && lines.iter().all(|l| l.starts_with("    ")));
    }

    #[test]
    fn wrap_breaks_long_words() {
        let lines = wrap(FontKey::REGULAR, 12.0, &"x".repeat(100), 50.0);
        assert!(lines.len() > 1);
        assert_eq!(lines.concat().len(), 100);
    }

    #[test]
    fn winansi_detection() {
        assert!(is_winansi("Reçu le 15.11.24 — 20 €"));
        assert!(!is_winansi("Привет"));
        assert!(!is_winansi("→"));
    }

    #[test]
    fn liberation_covers_cyrillic() {
        assert!("Привет".chars().all(|c| has_glyph(FontKey::REGULAR, c)));
    }
}
