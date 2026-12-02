//! Annotation récursive (fonction historique de Rusty PDF Manager) : apposer le même
//! texte (« REÇU LE {date} », un numéro, un nom…) sur plusieurs PDF : fichiers choisis un
//! par un, tous ceux d'un dossier, ou d'un dossier et de tous ses sous-dossiers. La
//! position s'adapte au format de chaque page.
//!
//! Ce module décide *quoi* écrire et *où* ; le moteur écrit (voir `engine::stamp_file`).
//! Le texte est intégré au contenu de la page : il s'affiche et s'imprime partout.

use crate::geometry::Rect;
use crate::model::{self, Color, TextStyle};
use crate::paper::mm_to_pt;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Coin ou bord d'ancrage du texte sur la page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Anchor {
    TopLeft,
    TopCenter,
    #[default]
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

pub const ANCHORS: [Anchor; 9] =
    [Anchor::TopLeft, Anchor::TopCenter, Anchor::TopRight, Anchor::MiddleLeft, Anchor::Center, Anchor::MiddleRight, Anchor::BottomLeft, Anchor::BottomCenter, Anchor::BottomRight];

/// Pages qui reçoivent le texte.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Scope {
    #[default]
    First,
    All,
    Last,
}

impl Scope {
    pub fn includes(self, index: usize, count: usize) -> bool {
        match self {
            Scope::First => index == 0,
            Scope::All => true,
            Scope::Last => index + 1 == count,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Scope::First => "stamp.scope_first",
            Scope::All => "stamp.scope_all",
            Scope::Last => "stamp.scope_last",
        }
    }
}

/// D'où viennent les PDF à annoter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SourceMode {
    /// Fichiers choisis (boîte de dialogue ou glisser-déposer), où qu'ils soient.
    Files,
    /// Les PDF d'un dossier, sans ses sous-dossiers.
    Folder,
    /// Les PDF d'un dossier et de tous ses sous-dossiers.
    #[default]
    Tree,
}

impl SourceMode {
    pub const ALL: [SourceMode; 3] = [SourceMode::Files, SourceMode::Folder, SourceMode::Tree];
}

/// Où écrire les fichiers annotés.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Output {
    /// À côté de l'original, avec un suffixe (« contrat_annoté.pdf »).
    Suffix(String),
    /// Dans un autre dossier, sous-dossiers reproduits.
    Folder(PathBuf),
    /// Remplace l'original (copie de sécurité `.bak` gardée si demandé).
    Overwrite { backup: bool },
}

impl Default for Output {
    fn default() -> Self {
        Output::Suffix("_annote".into())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StampOptions {
    /// Texte avec variables : {date} {date_court} {heure} {fichier} {page} {pages}.
    pub template: String,
    pub style: TextStyle,
    pub anchor: Anchor,
    /// Distance au bord le plus proche, en millimètres (x, y).
    pub offset_mm: (f32, f32),
    pub scope: Scope,
    /// Cadre autour du texte (couleur du texte).
    pub frame: bool,
    /// Fond derrière le texte (masque ce qui est dessous).
    pub background: Option<Color>,
    /// Ancien réglage (« inclure les sous-dossiers »), lu pour les réglages déjà
    /// enregistrés ; remplacé par `source`.
    #[serde(default = "yes")]
    pub recursive: bool,
    /// Fichiers choisis, un dossier, ou un dossier et ses sous-dossiers.
    #[serde(default)]
    pub source: SourceMode,
    pub output: Output,
}

fn yes() -> bool {
    true
}

impl Default for StampOptions {
    fn default() -> Self {
        StampOptions {
            template: "REÇU LE {date}".into(),
            style: TextStyle { size: 14.0, color: Color::RED, font: crate::fonts::FontKey::new(crate::fonts::Family::Sans, true, false), ..TextStyle::default() },
            anchor: Anchor::TopRight,
            offset_mm: (15.0, 12.0),
            scope: Scope::First,
            frame: true,
            background: None,
            recursive: true,
            source: SourceMode::Tree,
            output: Output::default(),
        }
    }
}

/// Valeurs des variables pour une page.
pub struct Vars<'a> {
    pub now: chrono::DateTime<chrono::Local>,
    pub file: &'a str,
    pub page: usize,
    pub pages: usize,
}

/// Remplace les variables du modèle (noms français et anglais acceptés).
pub fn expand(template: &str, v: &Vars) -> String {
    let date = v.now.format("%d.%m.%Y").to_string();
    let short = v.now.format("%d.%m.%y").to_string();
    let time = v.now.format("%H:%M").to_string();
    let pairs = [
        ("{date}", date.as_str()),
        ("{date_court}", short.as_str()),
        ("{date_short}", short.as_str()),
        ("{heure}", time.as_str()),
        ("{time}", time.as_str()),
        ("{fichier}", v.file),
        ("{file}", v.file),
    ];
    let mut out = template.to_string();
    for (k, val) in pairs {
        out = out.replace(k, val);
    }
    out.replace("{page}", &v.page.to_string()).replace("{pages}", &v.pages.to_string())
}

/// Taille du bloc de texte (largeur de la plus longue ligne, hauteur des lignes).
pub fn text_box(text: &str, style: &TextStyle) -> (f32, f32) {
    let w = text.lines().map(|l| crate::fonts::text_width(style.font, style.size, l)).fold(0.0, f32::max);
    (w, model::text_box_height(text, style, w + 1.0))
}

/// Marge intérieure du cadre / du fond, en points.
pub const PADDING: f32 = 4.0;

/// Rectangle du tampon (cadre compris) sur une page de `page` points.
pub fn place(anchor: Anchor, offset_mm: (f32, f32), page: (f32, f32), content: (f32, f32)) -> Rect {
    let (w, h) = (content.0 + 2.0 * PADDING, content.1 + 2.0 * PADDING);
    let (ox, oy) = (mm_to_pt(offset_mm.0), mm_to_pt(offset_mm.1));
    use Anchor::*;
    let x = match anchor {
        TopLeft | MiddleLeft | BottomLeft => ox,
        TopCenter | Center | BottomCenter => (page.0 - w) / 2.0,
        _ => page.0 - w - ox,
    };
    let y = match anchor {
        TopLeft | TopCenter | TopRight => oy,
        MiddleLeft | Center | MiddleRight => (page.1 - h) / 2.0,
        _ => page.1 - h - oy,
    };
    // Toujours dans la page, même avec un décalage trop grand pour un petit format.
    Rect::new(x.clamp(0.0, (page.0 - w).max(0.0)), y.clamp(0.0, (page.1 - h).max(0.0)), w, h)
}

/// PDF d'un dossier (et de ses sous-dossiers), triés, sans les copies de sécurité.
pub fn scan(root: &Path, recursive: bool) -> Vec<PathBuf> {
    let walker = walkdir::WalkDir::new(root).max_depth(if recursive { usize::MAX } else { 1 }).follow_links(false);
    let mut files: Vec<PathBuf> = walker
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| p.extension().map(|x| x.eq_ignore_ascii_case("pdf")).unwrap_or(false))
        .collect();
    files.sort();
    files
}

/// Plus proche dossier commun à des fichiers choisis un par un : base des sous-dossiers
/// reproduits dans le dossier de sortie.
pub fn common_root(files: &[PathBuf]) -> PathBuf {
    let mut iter = files.iter().filter_map(|f| f.parent());
    let Some(first) = iter.next() else {
        return PathBuf::new();
    };
    let mut root = first.to_path_buf();
    for dir in iter {
        while !dir.starts_with(&root) {
            if !root.pop() {
                return PathBuf::new();
            }
        }
    }
    root
}

/// PDF parmi des chemins déposés ou choisis (les dossiers sont ignorés), sans doublon.
pub fn pdf_files(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_file() && p.extension().map(|x| x.eq_ignore_ascii_case("pdf")).unwrap_or(false)).collect();
    files.sort();
    files.dedup();
    files
}

/// Fichier produit pour `input` (trouvé sous `root`).
pub fn output_path(input: &Path, root: &Path, output: &Output) -> PathBuf {
    match output {
        Output::Overwrite { .. } => input.to_path_buf(),
        Output::Suffix(suffix) => {
            let stem = input.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            input.with_file_name(format!("{stem}{suffix}.pdf"))
        }
        Output::Folder(dir) => dir.join(input.strip_prefix(root).unwrap_or(input.file_name().map(Path::new).unwrap_or(input))),
    }
}

/// Copie de sécurité d'un original remplacé.
pub fn backup_path(input: &Path) -> PathBuf {
    let name = input.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    input.with_file_name(format!("{name}.bak"))
}

/// Un fichier produit par une passe précédente ne doit pas être annoté à nouveau.
pub fn is_previous_output(path: &Path, output: &Output) -> bool {
    match output {
        Output::Suffix(s) if !s.is_empty() => path.file_stem().map(|n| n.to_string_lossy().ends_with(s.as_str())).unwrap_or(false),
        Output::Folder(dir) => path.starts_with(dir),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn vars() -> Vars<'static> {
        Vars { now: chrono::Local.with_ymd_and_hms(2024, 11, 15, 9, 5, 0).unwrap(), file: "contrat", page: 2, pages: 7 }
    }

    #[test]
    fn expands_variables() {
        assert_eq!(expand("RECU LE {date_court}", &vars()), "RECU LE 15.11.24");
        assert_eq!(expand("{file} p. {page}/{pages} {date} {time}", &vars()), "contrat p. 2/7 15.11.2024 09:05");
    }

    #[test]
    fn places_in_corners_of_any_format() {
        let r = place(Anchor::TopRight, (10.0, 10.0), (595.0, 842.0), (100.0, 20.0));
        assert!((r.right() - (595.0 - mm_to_pt(10.0))).abs() < 0.01);
        assert!((r.y - mm_to_pt(10.0)).abs() < 0.01);
        let r = place(Anchor::BottomCenter, (0.0, 5.0), (842.0, 595.0), (100.0, 20.0));
        assert!((r.x + r.w / 2.0 - 421.0).abs() < 0.01);
        assert!((r.bottom() - (595.0 - mm_to_pt(5.0))).abs() < 0.01);
        // Décalage trop grand : le tampon reste dans la page.
        let r = place(Anchor::BottomRight, (500.0, 500.0), (200.0, 200.0), (50.0, 10.0));
        assert!(r.x >= 0.0 && r.y >= 0.0);
    }

    #[test]
    fn common_root_of_chosen_files() {
        let files = vec![PathBuf::from("/a/b/c/x.pdf"), PathBuf::from("/a/b/y.pdf"), PathBuf::from("/a/b/d/z.pdf")];
        assert_eq!(common_root(&files), PathBuf::from("/a/b"));
        assert_eq!(common_root(&[PathBuf::from("/a/x.pdf")]), PathBuf::from("/a"));
        assert_eq!(common_root(&[]), PathBuf::new());
    }

    #[test]
    fn old_settings_without_source_still_load() {
        // Réglages d'une version précédente (TOML, sans le champ « source »).
        let text = toml::to_string(&StampOptions::default()).unwrap();
        let old: String = text.lines().filter(|l| !l.starts_with("source")).collect::<Vec<_>>().join("\n");
        let o: StampOptions = toml::from_str(&old).unwrap();
        assert_eq!(o.source, SourceMode::Tree);
    }

    #[test]
    fn scopes() {
        assert!(Scope::First.includes(0, 3) && !Scope::First.includes(1, 3));
        assert!(Scope::Last.includes(2, 3) && !Scope::Last.includes(0, 3));
        assert!(Scope::All.includes(1, 3));
    }

    #[test]
    fn scans_recursively_and_maps_outputs() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("sous")).unwrap();
        for f in ["a.pdf", "b.PDF", "c.txt", "sous/d.pdf"] {
            std::fs::write(d.path().join(f), b"x").unwrap();
        }
        assert_eq!(scan(d.path(), true).len(), 3);
        assert_eq!(scan(d.path(), false).len(), 2);
        let input = d.path().join("sous/d.pdf");
        let out = output_path(&input, d.path(), &Output::Folder(PathBuf::from("/sortie")));
        assert_eq!(out, Path::new("/sortie").join("sous").join("d.pdf"));
        let out = output_path(&input, d.path(), &Output::Suffix("_annote".into()));
        assert_eq!(out.file_name().unwrap(), "d_annote.pdf");
        assert!(is_previous_output(&out, &Output::Suffix("_annote".into())));
    }
}
