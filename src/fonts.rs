//! Polices de Rusty PDF : familles Liberation (SIL OFL 1.1) intégrées au binaire, et
//! polices TrueType importées par l'utilisateur.
//!
//! Les Liberation ont les mêmes chasses que les polices standard des PDF (Liberation Sans =
//! Helvetica/Arial, Serif = Times, Mono = Courier). D'où le choix suivant :
//!  - la mise en page (retours à la ligne, centrage) est toujours mesurée ici, et le même
//!    découpage sert à l'aperçu et au PDF produit ;
//!  - si le texte ne contient que des caractères WinAnsi (latin occidental), le PDF utilise
//!    la police standard équivalente : rien n'est intégré, le fichier reste léger ;
//!  - sinon la police Liberation est intégrée au PDF (grec, cyrillique, symboles…) ;
//!  - une police importée est toujours intégrée au PDF (elle n'existe pas ailleurs) ;
//!  - l'aperçu à l'écran (egui) dessine avec ces mêmes fichiers : ce que l'on voit est
//!    ce qui sera imprimé.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Family {
    #[default]
    Sans,
    Serif,
    Mono,
    /// Police importée : identifiant stable tiré du nom de la famille.
    Custom(u32),
}

pub const FAMILIES: [Family; 3] = [Family::Sans, Family::Serif, Family::Mono];

impl Family {
    /// Clé de langue du nom d'une famille intégrée (`None` pour une police importée).
    pub fn key(self) -> Option<&'static str> {
        match self {
            Family::Sans => Some("font.sans"),
            Family::Serif => Some("font.serif"),
            Family::Mono => Some("font.mono"),
            Family::Custom(_) => None,
        }
    }
}

/// Familles proposées : les trois intégrées, puis les polices importées.
pub fn families() -> Vec<Family> {
    let mut v = FAMILIES.to_vec();
    v.extend(registry().read().map(|r| r.iter().map(|f| Family::Custom(f.id)).collect::<Vec<_>>()).unwrap_or_default());
    v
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

    /// Police importée qui n'existe plus (fichier retiré) : remplacée par Sans.
    pub fn resolved(self) -> FontKey {
        match self.family {
            Family::Custom(id) if custom_face(id, self.bold, self.italic).is_none() => FontKey { family: Family::Sans, ..self },
            _ => self,
        }
    }

    #[cfg(test)]
    pub fn is_custom(self) -> bool {
        matches!(self.resolved().family, Family::Custom(_))
    }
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
    /// Police standard équivalente ; `None` pour une police importée (toujours intégrée).
    pub fn builtin(self) -> Option<Builtin> {
        use Builtin::*;
        Some(match (self.resolved().family, self.bold, self.italic) {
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
            (Family::Custom(_), _, _) => return None,
        })
    }

    /// Fichier TrueType. Mono n'a pas d'italique livré : l'italique Courier a les mêmes
    /// chasses (police à chasse fixe), la mesure reste donc exacte.
    pub fn data(self) -> &'static [u8] {
        let k = self.resolved();
        match (k.family, k.bold, k.italic) {
            (Family::Sans, false, false) => {
                include_bytes!("../assets/fonts/LiberationSans-Regular.ttf")
            }
            (Family::Sans, true, false) => {
                include_bytes!("../assets/fonts/LiberationSans-Bold.ttf")
            }
            (Family::Sans, false, true) => {
                include_bytes!("../assets/fonts/LiberationSans-Italic.ttf")
            }
            (Family::Sans, true, true) => {
                include_bytes!("../assets/fonts/LiberationSans-BoldItalic.ttf")
            }
            (Family::Serif, false, false) => {
                include_bytes!("../assets/fonts/LiberationSerif-Regular.ttf")
            }
            (Family::Serif, true, false) => {
                include_bytes!("../assets/fonts/LiberationSerif-Bold.ttf")
            }
            (Family::Serif, false, true) => {
                include_bytes!("../assets/fonts/LiberationSerif-Italic.ttf")
            }
            (Family::Serif, true, true) => {
                include_bytes!("../assets/fonts/LiberationSerif-BoldItalic.ttf")
            }
            (Family::Mono, false, _) => {
                include_bytes!("../assets/fonts/LiberationMono-Regular.ttf")
            }
            (Family::Mono, true, _) => include_bytes!("../assets/fonts/LiberationMono-Bold.ttf"),
            (Family::Custom(id), b, i) => custom_face(id, b, i).map(|f| f.data).unwrap_or_default(),
        }
    }

    /// Nom de la famille egui qui dessine cette police dans l'aperçu.
    pub fn egui_family(self) -> egui::FontFamily {
        let k = self.resolved();
        // Police importée : une famille egui par fichier réellement utilisé.
        let (b, i) = match k.family {
            Family::Custom(id) => custom_face(id, k.bold, k.italic).map(|f| (f.bold, f.italic)).unwrap_or((false, false)),
            _ => (k.bold, k.italic),
        };
        egui::FontFamily::Name(format!("pdf-{:?}-{}-{}", k.family, b as u8, i as u8).into())
    }

    fn index(self) -> usize {
        let f = match self.family {
            Family::Sans => 0,
            Family::Serif => 1,
            Family::Mono | Family::Custom(_) => 2,
        };
        f * 4 + (self.bold as usize) * 2 + self.italic as usize
    }
}

/// Polices intégrées, dans l'ordre de `FontKey::index`.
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
    let key = key.resolved();
    if let Family::Custom(id) = key.family {
        if let Some(f) = custom_face(id, key.bold, key.italic) {
            return &f.metrics;
        }
    }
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

// ── Polices importées ────────────────────────────────────────────────────────

/// Un fichier de police importé (une graisse / un style d'une famille).
struct CustomFace {
    bold: bool,
    italic: bool,
    data: &'static [u8],
    metrics: Metrics,
    file: PathBuf,
}

/// Famille importée : ses fichiers (normal, gras, italique…).
struct CustomFamily {
    id: u32,
    name: String,
    faces: Vec<&'static CustomFace>,
}

/// Registre global (lu par l'interface et par le moteur PDF). Les polices sont gardées en
/// mémoire jusqu'à la fin du programme : un document ouvert peut encore les utiliser.
fn registry() -> &'static RwLock<Vec<CustomFamily>> {
    static REG: OnceLock<RwLock<Vec<CustomFamily>>> = OnceLock::new();
    REG.get_or_init(|| RwLock::new(vec![]))
}

/// Fichier d'une famille importée le plus proche du style demandé.
fn custom_face(id: u32, bold: bool, italic: bool) -> Option<&'static CustomFace> {
    let reg = registry().read().ok()?;
    let fam = reg.iter().find(|f| f.id == id)?;
    let pick = |b: bool, i: bool| fam.faces.iter().find(|f| f.bold == b && f.italic == i).copied();
    pick(bold, italic).or_else(|| pick(bold, false)).or_else(|| pick(false, italic)).or_else(|| pick(false, false)).or_else(|| fam.faces.first().copied())
}

/// Nom d'une famille importée.
pub fn custom_name(id: u32) -> Option<String> {
    registry().read().ok()?.iter().find(|f| f.id == id).map(|f| f.name.clone())
}

/// Identifiant stable d'une famille (FNV-1a de son nom) : le même d'un lancement à l'autre.
fn family_id(name: &str) -> u32 {
    name.to_lowercase().bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

/// Raison d'un refus d'import (clé de langue).
#[derive(Debug, PartialEq)]
pub enum ImportError {
    Unreadable,
    /// OpenType à contours CFF : PDFium ne sait pas l'intégrer comme TrueType.
    NotTrueType,
    Copy(String),
}

impl ImportError {
    pub fn key(&self) -> &'static str {
        match self {
            ImportError::Unreadable => "fonts.unreadable",
            ImportError::NotTrueType => "fonts.not_truetype",
            ImportError::Copy(_) => "fonts.copy_failed",
        }
    }
}

/// Analyse un fichier : (nom de famille, gras, italique).
fn inspect(data: &[u8]) -> Result<(String, bool, bool), ImportError> {
    let face = ttf_parser::Face::parse(data, 0).map_err(|_| ImportError::Unreadable)?;
    if face.tables().glyf.is_none() {
        return Err(ImportError::NotTrueType);
    }
    // Famille « typographique » (nom 16) en priorité : regroupe Light, Bold… sous un même nom.
    let name_of = |id: u16| face.names().into_iter().filter(|n| n.name_id == id && n.is_unicode()).find_map(|n| n.to_string());
    let family = name_of(16).or_else(|| name_of(1)).ok_or(ImportError::Unreadable)?;
    Ok((family, face.is_bold(), face.is_italic()))
}

/// Ajoute un fichier au registre (déjà présent dans le dossier des polices).
fn register(file: &Path) -> Result<String, ImportError> {
    let bytes = std::fs::read(file).map_err(|_| ImportError::Unreadable)?;
    let (name, bold, italic) = inspect(&bytes)?;
    let data: &'static [u8] = Box::leak(bytes.into_boxed_slice());
    let face = ttf_parser::Face::parse(data, 0).map_err(|_| ImportError::Unreadable)?;
    let upem = face.units_per_em() as f32;
    let face: &'static CustomFace = Box::leak(Box::new(CustomFace { bold, italic, data, metrics: Metrics { face, upem }, file: file.to_path_buf() }));
    let id = family_id(&name);
    let mut reg = registry().write().map_err(|_| ImportError::Unreadable)?;
    match reg.iter_mut().find(|f| f.id == id) {
        Some(fam) => {
            fam.faces.retain(|f| !(f.bold == bold && f.italic == italic));
            fam.faces.push(face);
        }
        None => reg.push(CustomFamily { id, name: name.clone(), faces: vec![face] }),
    }
    reg.sort_by_key(|f| f.name.to_lowercase());
    Ok(name)
}

pub fn fonts_dir(work_dir: &Path) -> PathBuf {
    work_dir.join("fonts")
}

/// Charge les polices déjà importées (au lancement). Les fichiers illisibles sont ignorés.
pub fn load_imported(work_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(fonts_dir(work_dir)) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| is_font_file(p)).collect();
    files.sort();
    for f in files {
        if let Err(e) = register(&f) {
            log::warn!("Police ignorée ({}) : {e:?}", f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        }
    }
}

pub fn is_font_file(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf")).unwrap_or(false)
}

/// Importe une police : vérifiée, copiée dans le dossier des polices, ajoutée au registre.
/// Renvoie le nom de la famille.
pub fn import(work_dir: &Path, source: &Path) -> Result<String, ImportError> {
    let bytes = std::fs::read(source).map_err(|_| ImportError::Unreadable)?;
    inspect(&bytes)?;
    let dir = fonts_dir(work_dir);
    std::fs::create_dir_all(&dir).map_err(|e| ImportError::Copy(e.to_string()))?;
    let name = source.file_name().ok_or(ImportError::Unreadable)?;
    let dest = dir.join(name);
    std::fs::write(&dest, &bytes).map_err(|e| ImportError::Copy(e.to_string()))?;
    register(&dest)
}

/// Familles importées : (identifiant, nom, nombre de fichiers).
pub fn imported() -> Vec<(u32, String, usize)> {
    registry().read().map(|r| r.iter().map(|f| (f.id, f.name.clone(), f.faces.len())).collect()).unwrap_or_default()
}

/// Retire une famille importée (ses fichiers sont supprimés du dossier des polices).
/// Les textes qui l'utilisaient passent en Sans.
pub fn remove(id: u32) {
    if let Ok(mut reg) = registry().write() {
        if let Some(fam) = reg.iter().find(|f| f.id == id) {
            for f in &fam.faces {
                let _ = std::fs::remove_file(&f.file);
            }
        }
        reg.retain(|f| f.id != id);
    }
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

/// Ajoute les polices à egui pour l'aperçu (une famille egui par police) : intégrées et
/// importées. À rappeler après un import.
pub fn install_egui(ctx: &egui::Context) {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
    if let Ok(reg) = registry().read() {
        for fam in reg.iter() {
            for f in &fam.faces {
                let key = FontKey::new(Family::Custom(fam.id), f.bold, f.italic);
                ctx.add_font(FontInsert::new(
                    &format!("rusty-pdf-custom-{}-{}-{}", fam.id, f.bold as u8, f.italic as u8),
                    egui::FontData::from_static(f.data),
                    vec![InsertFontFamily { family: key.egui_family(), priority: FontPriority::Highest }],
                ));
            }
        }
    }
    for key in all_keys() {
        let name = format!("rusty-pdf-{}", key.index());
        // Mono italique : même fichier que Mono, déjà chargé sous un autre nom ; pas grave.
        ctx.add_font(FontInsert::new(&name, egui::FontData::from_static(key.data()), vec![InsertFontFamily { family: key.egui_family(), priority: FontPriority::Highest }]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_imported_font_falls_back_to_sans() {
        let k = FontKey::new(Family::Custom(12345), true, false);
        assert_eq!(k.resolved(), FontKey::new(Family::Sans, true, false));
        assert!(!k.is_custom());
        assert!(text_width(k, 10.0, "abc") > 0.0);
        assert!(k.builtin().is_some());
    }

    #[test]
    fn imports_a_truetype_font() {
        let d = tempfile::tempdir().unwrap();
        // Une police TrueType quelconque : Liberation Serif, copiée comme si l'utilisateur l'importait.
        let src = d.path().join("MaPolice.ttf");
        std::fs::write(&src, FontKey::new(Family::Serif, false, false).data()).unwrap();
        let name = import(d.path(), &src).unwrap();
        assert_eq!(name, "Liberation Serif");
        let id = family_id(&name);
        assert!(families().contains(&Family::Custom(id)));
        let k = FontKey::new(Family::Custom(id), false, false);
        assert!(k.is_custom() && k.builtin().is_none());
        // Mêmes métriques que la police intégrée correspondante.
        let serif = FontKey::new(Family::Serif, false, false);
        assert!((text_width(k, 12.0, "Bonjour") - text_width(serif, 12.0, "Bonjour")).abs() < 0.01);
        // Gras demandé, pas de fichier gras importé : le fichier normal sert.
        assert_eq!(FontKey::new(Family::Custom(id), true, false).data().len(), k.data().len());
        assert!(fonts_dir(d.path()).join("MaPolice.ttf").is_file());
        assert_eq!(import(d.path(), &d.path().join("absent.ttf")), Err(ImportError::Unreadable));
    }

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
