//! Conversion de documents en PDF.
//!
//! - Markdown (.md) et texte (.txt, .log, .csv…) : mise en page par Rusty PDF, adaptée
//!   au format de papier choisi (voir `layout`) ;
//! - images (PNG, JPEG, BMP, GIF, WebP, TIFF) : une page par image ;
//! - documents bureautiques (Word, Excel, PowerPoint, OpenDocument, RTF, HTML) : confiés à
//!   LibreOffice s'il est installé, en mode sans fenêtre (sa conversion est la plus fidèle).

pub mod layout;
pub mod markdown;
pub mod office;

use crate::fonts::Family;
use crate::geometry::Fit;
use crate::paper::{Orientation, Paper};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Nature d'un fichier à convertir, d'après son extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    Pdf,
    Markdown,
    Text,
    Image,
    Office,
    Unsupported,
}

pub const MARKDOWN_EXT: &[&str] = &["md", "markdown", "mdown", "mkd"];
pub const TEXT_EXT: &[&str] = &["txt", "text", "log", "csv", "tsv", "ini", "cfg", "conf", "json", "xml", "toml", "yaml", "yml"];
pub const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "bmp", "gif", "webp", "tif", "tiff"];
pub const OFFICE_EXT: &[&str] = &["doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp", "html", "htm"];

pub fn kind_of(path: &Path) -> InputKind {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let e = ext.as_str();
    if e == "pdf" {
        InputKind::Pdf
    } else if MARKDOWN_EXT.contains(&e) {
        InputKind::Markdown
    } else if TEXT_EXT.contains(&e) {
        InputKind::Text
    } else if IMAGE_EXT.contains(&e) {
        InputKind::Image
    } else if OFFICE_EXT.contains(&e) {
        InputKind::Office
    } else {
        InputKind::Unsupported
    }
}

/// Toutes les extensions qu'on sait ouvrir ou convertir (filtre des boîtes de dialogue).
pub fn all_extensions() -> Vec<&'static str> {
    let mut v = vec!["pdf"];
    v.extend_from_slice(MARKDOWN_EXT);
    v.extend_from_slice(TEXT_EXT);
    v.extend_from_slice(IMAGE_EXT);
    v.extend_from_slice(OFFICE_EXT);
    v
}

/// Réglages de conversion (mémorisés entre deux lancements).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConvertOptions {
    pub paper: Paper,
    pub orientation: Orientation,
    /// Marges en millimètres.
    pub margin_mm: f32,
    pub base_size: f32,
    pub family: Family,
    pub page_numbers: bool,
    /// Images : page au format choisi (sinon page à la taille de l'image).
    pub image_on_paper: bool,
    pub image_fit: Fit,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        ConvertOptions {
            paper: Paper::A4,
            orientation: Orientation::Portrait,
            margin_mm: 20.0,
            base_size: 11.0,
            family: Family::Sans,
            page_numbers: true,
            image_on_paper: true,
            image_fit: Fit::Contain,
        }
    }
}

impl ConvertOptions {
    pub fn layout(&self) -> layout::LayoutOptions {
        layout::LayoutOptions {
            page: self.paper.size_pt(self.orientation),
            margin: crate::paper::mm_to_pt(self.margin_mm.clamp(0.0, 80.0)),
            base_size: self.base_size.clamp(6.0, 36.0),
            family: self.family,
            page_numbers: self.page_numbers,
        }
    }
}

/// Lit un fichier texte en tolérant les encodages hérités (Windows-1252 si pas UTF-8).
pub fn read_text(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf][..]).unwrap_or(&bytes);
    Ok(match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        // Repli Latin-1 / Windows-1252 : chaque octet est un caractère.
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    })
}

/// Blocs de mise en page d'un fichier Markdown ou texte.
pub fn blocks_for(path: &Path) -> std::io::Result<Vec<markdown::Block>> {
    let text = read_text(path)?;
    Ok(match kind_of(path) {
        InputKind::Markdown => markdown::parse(&text, path.parent().unwrap_or(Path::new("."))),
        _ => markdown::plain(&text),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_extension() {
        assert_eq!(kind_of(Path::new("a.PDF")), InputKind::Pdf);
        assert_eq!(kind_of(Path::new("notes.md")), InputKind::Markdown);
        assert_eq!(kind_of(Path::new("x.jpeg")), InputKind::Image);
        assert_eq!(kind_of(Path::new("r.docx")), InputKind::Office);
        assert_eq!(kind_of(Path::new("z.exe")), InputKind::Unsupported);
    }

    #[test]
    fn legacy_text_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        std::fs::write(&p, [0x52, 0xe9, 0x73, 0x75, 0x6d, 0xe9]).unwrap();
        assert_eq!(read_text(&p).unwrap(), "Résumé");
    }
}
