//! Modèle d'un document en cours de travail.
//!
//! Un `Project` ne contient pas de PDF : c'est une liste de pages qui *référencent* des
//! pages de documents sources (ouverts par le moteur), des pages vierges, et qui portent
//! les réglages de l'utilisateur (rotation, format cible) et les éléments ajoutés.
//! Rien n'est écrit tant que l'on n'enregistre pas ; l'annulation est une simple copie
//! de cette liste (les images sont partagées, la copie reste légère).
//!
//! Le même modèle sert à l'éditeur, à l'organisation des pages et à la fusion.

use crate::fonts::{self, FontKey};
use crate::geometry::{Fit, Rect, Rotation};
use crate::richtext::RichText;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Identifiant d'un document source chargé dans le moteur.
pub type SourceId = u32;

/// Couleur RVBA (0-255).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Color(pub [u8; 4]);

impl Color {
    pub const BLACK: Color = Color([0, 0, 0, 255]);
    pub const WHITE: Color = Color([255, 255, 255, 255]);
    pub const RED: Color = Color([220, 38, 38, 255]);
    pub const HIGHLIGHT: Color = Color([250, 204, 21, 110]);

    pub fn to_egui(self) -> egui::Color32 {
        let [r, g, b, a] = self.0;
        egui::Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    pub fn from_egui(c: egui::Color32) -> Color {
        Color(c.to_srgba_unmultiplied())
    }
}

/// Informations d'un document source (le document lui-même vit dans le moteur).
#[derive(Clone, Debug)]
pub struct SourceInfo {
    pub id: SourceId,
    pub name: String,
    pub path: Option<PathBuf>,
    /// Pages : taille vue (après la rotation propre au fichier), en points.
    pub pages: Vec<(f32, f32)>,
}

/// Origine d'une page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PageSource {
    Pdf {
        src: SourceId,
        index: u16,
    },
    /// Page vierge : sa taille est celle de `PageRef::size`.
    Blank,
}

/// Style d'un texte ajouté.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub font: FontKey,
    pub size: f32,
    pub color: Color,
    pub align: Align,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle { font: FontKey::REGULAR, size: 12.0, color: Color::BLACK, align: Align::Left }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub color: Color,
    pub width: f32,
}

impl Default for Stroke {
    fn default() -> Self {
        Stroke { color: Color::RED, width: 2.0 }
    }
}

/// Image insérée : fichier d'origine (gardé tel quel, un JPEG reste un JPEG dans le PDF)
/// et pixels décodés pour l'aperçu.
///
/// Mémoire : seuls le fichier d'origine et un aperçu réduit sont gardés. Une photo de
/// 100 mégapixels décodée occupe 400 Mo ; on ne la décode en pleine résolution qu'à
/// l'enregistrement (et pour estimer la taille compressée), une image à la fois. La
/// qualité du PDF reste donc celle de l'original.
#[derive(Debug)]
pub struct ImageData {
    pub encoded: Vec<u8>,
    pub is_jpeg: bool,
    /// Dimensions de l'image d'origine, en pixels.
    pub width: u32,
    pub height: u32,
    /// Un pixel au moins est transparent (JPEG ne garde pas la transparence).
    pub has_alpha: bool,
    /// Aperçu à l'écran, `PREVIEW_MAX` pixels au plus de côté (limite des cartes
    /// graphiques et de la mémoire) ; jamais utilisé pour le PDF.
    pub preview: image::RgbaImage,
    /// Identifiant unique : clé de la texture d'aperçu.
    pub uid: u64,
}

/// Côté maximal de l'aperçu à l'écran (net jusqu'à un zoom confortable, et sous la
/// taille de texture acceptée par toutes les cartes graphiques).
pub const PREVIEW_MAX: u32 = 2048;

/// Compression d'une image à l'enregistrement : résolution à sa taille imprimée et
/// qualité JPEG. Par défaut 200 ppp / 85 % : net à l'impression courante et à l'écran,
/// pour un fichier bien plus léger que l'original.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Compression {
    pub dpi: u16,
    pub quality: u8,
}

impl Default for Compression {
    fn default() -> Self {
        Compression { dpi: 200, quality: 85 }
    }
}

impl Compression {
    /// Résolutions proposées (écran, impression courante, haute qualité).
    pub const DPI_CHOICES: [u16; 5] = [72, 96, 150, 200, 300];
    pub const DPI_RANGE: std::ops::RangeInclusive<u16> = 36..=1200;
    pub const QUALITY_RANGE: std::ops::RangeInclusive<u8> = 30..=95;
}

impl ImageData {
    /// Résolution effective (points par pouce) à la largeur imprimée `width_pt`.
    pub fn dpi_at(&self, width_pt: f32) -> f32 {
        self.width as f32 / (width_pt.max(1.0) / 72.0)
    }

    /// Image complète, décodée depuis le fichier d'origine (sans limite de mémoire).
    pub fn decode_full(&self) -> Result<image::DynamicImage, String> {
        decode(&self.encoded)
    }

    /// Version compressée pour une taille imprimée : réduite à `c.dpi` si elle est plus
    /// fine (jamais agrandie), JPEG de qualité `c.quality`. None : image transparente
    /// (gardée sans perte) ou encodage impossible.
    pub fn compressed_jpeg(&self, width_pt: f32, height_pt: f32, c: Compression) -> Option<Vec<u8>> {
        if self.has_alpha {
            return None;
        }
        let dpi = f32::from(c.dpi.clamp(*Compression::DPI_RANGE.start(), *Compression::DPI_RANGE.end()));
        let target_w = ((width_pt / 72.0) * dpi).round().max(1.0) as u32;
        let target_h = ((height_pt / 72.0) * dpi).round().max(1.0) as u32;
        let rgb = self.decode_full().ok()?.to_rgb8();
        let rgb = if target_w < rgb.width() && target_h < rgb.height() {
            image::imageops::resize(&rgb, target_w, target_h, image::imageops::FilterType::Lanczos3)
        } else {
            rgb
        };
        let mut out = vec![];
        let quality = c.quality.clamp(*Compression::QUALITY_RANGE.start(), *Compression::QUALITY_RANGE.end());
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
        rgb.write_with_encoder(enc).ok()?;
        Some(out)
    }

    pub fn from_bytes(encoded: Vec<u8>) -> Result<ImageData, String> {
        let format = image::guess_format(&encoded).map_err(|e| e.to_string())?;
        let full = decode(&encoded)?;
        let (width, height) = (full.width(), full.height());
        // Transparence : seulement si le format en a une (un JPEG n'en a jamais).
        let has_alpha = full.color().has_alpha() && full.to_rgba8().pixels().any(|p| p.0[3] < 255);
        // Aperçu réduit ; l'image complète est libérée aussitôt.
        let preview = if width > PREVIEW_MAX || height > PREVIEW_MAX { full.thumbnail(PREVIEW_MAX, PREVIEW_MAX).to_rgba8() } else { full.to_rgba8() };
        drop(full);
        Ok(ImageData { is_jpeg: format == image::ImageFormat::Jpeg, encoded, width, height, has_alpha, preview, uid: next_uid() })
    }

    pub fn aspect(&self) -> f32 {
        self.height.max(1) as f32 / self.width.max(1) as f32
    }
}

/// Décode une image sans la limite de mémoire par défaut de la bibliothèque (512 Mo) :
/// une photo ou un scan de très grande taille est accepté tel quel.
fn decode(encoded: &[u8]) -> Result<image::DynamicImage, String> {
    let format = image::guess_format(encoded).map_err(|e| e.to_string())?;
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(encoded), format);
    reader.no_limits();
    reader.decode().map_err(|e| e.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    Rectangle,
    Ellipse,
}

/// Élément ajouté sur une page, dans l'espace affiché (points, origine en haut à gauche).
#[derive(Clone, Debug)]
pub enum Overlay {
    /// Zone de texte riche (saisie directe sur la page) ; sa hauteur suit le texte.
    Text {
        rect: Rect,
        text: RichText,
    },
    /// `keep_ratio` : les poignées gardent les proportions de l'image (Maj inverse).
    /// `compression` : à l'enregistrement, image réduite et réencodée en JPEG (voir
    /// `Compression`) ; None (par défaut) : l'original est gardé intact.
    Image {
        rect: Rect,
        image: Arc<ImageData>,
        keep_ratio: bool,
        compression: Option<Compression>,
    },
    Shape {
        rect: Rect,
        kind: ShapeKind,
        stroke: Option<Stroke>,
        fill: Option<Color>,
    },
    Line {
        a: (f32, f32),
        b: (f32, f32),
        stroke: Stroke,
    },
    /// Surlignage : couleur translucide, mélangée au contenu (mode « produit »).
    Highlight {
        rect: Rect,
        color: Color,
    },
    /// Masquage blanc (corriger un texte : masquer puis écrire par-dessus).
    Whiteout {
        rect: Rect,
    },
    /// Tracé à main levée (signature, annotation manuscrite).
    Ink {
        points: Vec<(f32, f32)>,
        stroke: Stroke,
    },
}

impl Overlay {
    /// Rectangle englobant.
    pub fn bounds(&self) -> Rect {
        match self {
            Overlay::Text { rect, .. } | Overlay::Image { rect, .. } | Overlay::Shape { rect, .. } | Overlay::Highlight { rect, .. } | Overlay::Whiteout { rect } => *rect,
            Overlay::Line { a, b, .. } => Rect::from_corners(*a, *b),
            Overlay::Ink { points, .. } => points_bounds(points),
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        match self {
            Overlay::Text { rect, .. } | Overlay::Image { rect, .. } | Overlay::Shape { rect, .. } | Overlay::Highlight { rect, .. } | Overlay::Whiteout { rect } => {
                *rect = rect.translated(dx, dy)
            }
            Overlay::Line { a, b, .. } => {
                *a = (a.0 + dx, a.1 + dy);
                *b = (b.0 + dx, b.1 + dy);
            }
            Overlay::Ink { points, .. } => points.iter_mut().for_each(|p| *p = (p.0 + dx, p.1 + dy)),
        }
    }

    /// Redimensionne vers un nouveau rectangle englobant (les points suivent).
    pub fn set_bounds(&mut self, to: Rect) {
        let from = self.bounds();
        let map = |p: (f32, f32)| {
            let sx = if from.w > 0.0 { (p.0 - from.x) / from.w } else { 0.0 };
            let sy = if from.h > 0.0 { (p.1 - from.y) / from.h } else { 0.0 };
            (to.x + sx * to.w, to.y + sy * to.h)
        };
        match self {
            Overlay::Text { rect, .. } | Overlay::Image { rect, .. } | Overlay::Shape { rect, .. } | Overlay::Highlight { rect, .. } | Overlay::Whiteout { rect } => *rect = to,
            Overlay::Line { a, b, .. } => {
                *a = map(*a);
                *b = map(*b);
            }
            Overlay::Ink { points, .. } => points.iter_mut().for_each(|p| *p = map(*p)),
        }
    }

    /// Les poignées gardent-elles les proportions par défaut ?
    pub fn keeps_ratio(&self) -> bool {
        matches!(self, Overlay::Image { keep_ratio: true, .. })
    }

    /// Clé de langue du type d'élément.
    pub fn key(&self) -> &'static str {
        match self {
            Overlay::Text { .. } => "tool.text",
            Overlay::Image { .. } => "tool.image",
            Overlay::Shape { kind: ShapeKind::Rectangle, .. } => "tool.rectangle",
            Overlay::Shape { kind: ShapeKind::Ellipse, .. } => "tool.ellipse",
            Overlay::Line { .. } => "tool.line",
            Overlay::Highlight { .. } => "tool.highlight",
            Overlay::Whiteout { .. } => "tool.whiteout",
            Overlay::Ink { .. } => "tool.ink",
        }
    }
}

pub fn points_bounds(points: &[(f32, f32)]) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in points {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    if points.is_empty() {
        Rect::default()
    } else {
        Rect::from_corners((x0, y0), (x1, y1))
    }
}

/// Une ligne d'un bloc de texte : texte, décalage horizontal, ligne de base (depuis le haut du bloc).
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub text: String,
    pub x: f32,
    pub baseline: f32,
}

/// Mise en page d'un bloc de texte dans sa largeur : partagée par l'aperçu et le PDF.
pub fn layout_text_box(text: &str, style: &TextStyle, width: f32) -> Vec<TextLine> {
    let lh = fonts::line_height(style.size);
    let ascent = fonts::ascent(style.font, style.size);
    fonts::wrap(style.font, style.size, text, width.max(style.size))
        .into_iter()
        .enumerate()
        .map(|(i, line)| {
            let w = fonts::text_width(style.font, style.size, &line);
            let x = match style.align {
                Align::Left => 0.0,
                Align::Center => (width - w) / 2.0,
                Align::Right => width - w,
            };
            TextLine { text: line, x: x.max(0.0), baseline: ascent + i as f32 * lh }
        })
        .collect()
}

/// Hauteur nécessaire pour un bloc de texte.
pub fn text_box_height(text: &str, style: &TextStyle, width: f32) -> f32 {
    let n = fonts::wrap(style.font, style.size, text, width.max(style.size)).len().max(1);
    fonts::line_height(style.size) * (n as f32 - 1.0) + fonts::ascent(style.font, style.size) + fonts::descent(style.font, style.size)
}

fn next_uid() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Une page du document en cours.
#[derive(Clone, Debug)]
pub struct PageRef {
    /// Identifiant stable (glisser-déposer, sélection, cache des miniatures).
    pub uid: u64,
    pub source: PageSource,
    /// Rotation ajoutée par l'utilisateur (s'ajoute à celle du fichier).
    pub rotation: Rotation,
    /// Format imposé (points) ; `None` = taille d'origine.
    pub size: Option<(f32, f32)>,
    pub fit: Fit,
    pub overlays: Vec<Overlay>,
    /// Objets d'origine de la page source masqués parce qu'ils ont été modifiés (leur
    /// remplaçant est dans `overlays`) ; numéros dans la page source.
    pub hidden: Vec<u32>,
}

impl PageRef {
    pub fn from_source(src: SourceId, index: u16) -> PageRef {
        PageRef { uid: next_uid(), source: PageSource::Pdf { src, index }, rotation: Rotation::R0, size: None, fit: Fit::Contain, overlays: vec![], hidden: vec![] }
    }

    pub fn blank(size: (f32, f32)) -> PageRef {
        PageRef { uid: next_uid(), source: PageSource::Blank, rotation: Rotation::R0, size: Some(size), fit: Fit::Contain, overlays: vec![], hidden: vec![] }
    }

    /// Copie indépendante (nouvel identifiant), pour « dupliquer ».
    pub fn duplicate(&self) -> PageRef {
        PageRef { uid: next_uid(), ..self.clone() }
    }

    /// Taille vue de la page source avec la rotation de l'utilisateur, sans format imposé.
    pub fn natural_size(&self, sources: &[SourceInfo]) -> (f32, f32) {
        match self.source {
            PageSource::Pdf { src, index } => {
                let base = sources.iter().find(|s| s.id == src).and_then(|s| s.pages.get(index as usize)).copied().unwrap_or((595.0, 842.0));
                self.rotation.apply_size(base.0, base.1)
            }
            PageSource::Blank => self.size.unwrap_or((595.0, 842.0)),
        }
    }

    /// Taille finale de la page, en points.
    pub fn display_size(&self, sources: &[SourceInfo]) -> (f32, f32) {
        match (self.source, self.size) {
            (PageSource::Pdf { .. }, Some(s)) => s,
            _ => self.natural_size(sources),
        }
    }
}

/// Document en cours.
#[derive(Clone, Debug, Default)]
pub struct Project {
    pub pages: Vec<PageRef>,
    /// Fichier d'enregistrement (`None` = nouveau document).
    pub path: Option<PathBuf>,
}

impl Project {
    /// Ajoute toutes les pages d'une source à la fin (ou à `at`).
    pub fn insert_source(&mut self, info: &SourceInfo, at: Option<usize>) {
        let pages: Vec<PageRef> = (0..info.pages.len()).map(|i| PageRef::from_source(info.id, i as u16)).collect();
        let at = at.unwrap_or(self.pages.len()).min(self.pages.len());
        self.pages.splice(at..at, pages);
    }

    /// Déplace les pages `uids` (dans leur ordre actuel) pour qu'elles commencent à `to`
    /// (index dans la liste *avant* le déplacement).
    pub fn move_pages(&mut self, uids: &[u64], to: usize) {
        let to = to.min(self.pages.len());
        let before = self.pages.iter().take(to).filter(|p| uids.contains(&p.uid)).count();
        let (moved, rest): (Vec<PageRef>, Vec<PageRef>) = std::mem::take(&mut self.pages).into_iter().partition(|p| uids.contains(&p.uid));
        let mut rest = rest;
        let at = (to - before).min(rest.len());
        rest.splice(at..at, moved);
        self.pages = rest;
    }

    pub fn remove_pages(&mut self, uids: &[u64]) {
        self.pages.retain(|p| !uids.contains(&p.uid));
    }

    /// Empreinte du contenu : change dès qu'une page ou un élément change (ordre,
    /// rotation, format, position, texte, style…). Sert à n'écrire une copie de
    /// récupération que si quelque chose a bougé depuis la précédente.
    pub fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let f = |h: &mut std::collections::hash_map::DefaultHasher, v: f32| v.to_bits().hash(h);
        for p in &self.pages {
            p.uid.hash(&mut h);
            match p.source {
                PageSource::Pdf { src, index } => (0u8, src, index).hash(&mut h),
                PageSource::Blank => 1u8.hash(&mut h),
            }
            p.rotation.hash(&mut h);
            if let Some((w, ht)) = p.size {
                f(&mut h, w);
                f(&mut h, ht);
            }
            (p.fit as u8).hash(&mut h);
            for o in &p.overlays {
                o.key().hash(&mut h);
                let b = o.bounds();
                for v in [b.x, b.y, b.w, b.h] {
                    f(&mut h, v);
                }
                match o {
                    Overlay::Text { text, .. } => text.hash_into(&mut h),
                    Overlay::Image { image, keep_ratio, compression, .. } => (image.uid, keep_ratio, compression).hash(&mut h),
                    Overlay::Shape { stroke, fill, .. } => {
                        stroke.map(|s| (s.color, s.width.to_bits())).hash(&mut h);
                        fill.hash(&mut h);
                    }
                    Overlay::Line { stroke, .. } => (stroke.color, stroke.width.to_bits()).hash(&mut h),
                    Overlay::Highlight { color, .. } => color.hash(&mut h),
                    Overlay::Whiteout { .. } => {}
                    Overlay::Ink { points, stroke } => {
                        points.len().hash(&mut h);
                        (stroke.color, stroke.width.to_bits()).hash(&mut h);
                    }
                }
            }
        }
        h.finish()
    }

    /// Sources encore utilisées par au moins une page.
    pub fn used_sources(&self) -> Vec<SourceId> {
        let mut v: Vec<SourceId> = self.pages.iter().filter_map(|p| if let PageSource::Pdf { src, .. } = p.source { Some(src) } else { None }).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Historique d'annulation : copies du projet avant chaque modification.
#[derive(Default)]
pub struct History {
    undo: Vec<Project>,
    redo: Vec<Project>,
}

/// Nombre de modifications que l'on peut annuler.
const HISTORY_LIMIT: usize = 100;

impl History {
    /// À appeler *avant* de modifier `current`.
    pub fn record(&mut self, current: &Project) {
        self.undo.push(current.clone());
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn undo(&mut self, current: &mut Project) -> bool {
        match self.undo.pop() {
            Some(prev) => {
                self.redo.push(std::mem::replace(current, prev));
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self, current: &mut Project) -> bool {
        match self.redo.pop() {
            Some(next) => {
                self.undo.push(std::mem::replace(current, next));
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: u32, h: u32, alpha: u8) -> ImageData {
        let rgba = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 120, 40, alpha]));
        let mut png = vec![];
        image::DynamicImage::ImageRgba8(rgba).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        ImageData::from_bytes(png).unwrap()
    }

    #[test]
    fn large_images_keep_a_small_preview_and_full_resolution() {
        let big = picture(5000, 2500, 255);
        assert_eq!((big.width, big.height), (5000, 2500));
        assert!(big.preview.width() <= PREVIEW_MAX && big.preview.height() <= PREVIEW_MAX);
        assert_eq!(big.preview.width(), PREVIEW_MAX);
        // Le PDF reçoit toujours l'image complète.
        assert_eq!(big.decode_full().unwrap().width(), 5000);
        assert!(!big.has_alpha && picture(4, 4, 10).has_alpha);
    }

    #[test]
    fn compression_reduces_but_never_enlarges() {
        // 3000 px sur 72 pt (1 pouce) = 3000 ppp : réduit à 200 ppp.
        let big = picture(3000, 1500, 255);
        let c = Compression::default();
        let jpeg = big.compressed_jpeg(72.0, 36.0, c).unwrap();
        let out = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((out.width(), out.height()), (200, 100));
        // Résolution choisie : 96 ppp sur un pouce = 96 px ; qualité plus basse = plus léger.
        let low = big.compressed_jpeg(72.0, 36.0, Compression { dpi: 96, quality: 40 }).unwrap();
        assert_eq!(image::load_from_memory(&low).unwrap().width(), 96);
        assert!(low.len() < jpeg.len());
        // Déjà sous 200 ppp à cette taille : dimensions d'origine.
        let small = picture(100, 50, 255);
        let out = image::load_from_memory(&small.compressed_jpeg(72.0, 36.0, c).unwrap()).unwrap();
        assert_eq!((out.width(), out.height()), (100, 50));
        // Transparente : pas de JPEG (gardée sans perte).
        assert!(picture(10, 10, 128).compressed_jpeg(72.0, 72.0, c).is_none());
        assert_eq!(big.dpi_at(72.0), 3000.0);
    }

    #[test]
    fn images_keep_their_natural_size_inside_the_page() {
        use crate::ui::viewer::natural_size;
        // 800 px à 96 ppp = 600 pt : tient dans une page de 595 pt de large ? non → réduite.
        let (w, h) = natural_size(&picture(800, 400, 255), (595.0, 842.0));
        assert!((w - 595.0).abs() < 0.01 && (h - 297.5).abs() < 0.01, "{w} {h}");
        // Petite image : taille naturelle, aucune limite à la moitié de la page.
        assert_eq!(natural_size(&picture(400, 200, 255), (595.0, 842.0)), (300.0, 150.0));
    }

    fn project(n: u16) -> Project {
        Project { pages: (0..n).map(|i| PageRef::from_source(1, i)).collect(), path: None }
    }

    fn order(p: &Project) -> Vec<u16> {
        p.pages.iter().map(|p| if let PageSource::Pdf { index, .. } = p.source { index } else { 99 }).collect()
    }

    #[test]
    fn move_pages_forward_and_back() {
        let mut p = project(5);
        let uids = [p.pages[0].uid, p.pages[1].uid];
        p.move_pages(&uids, 4);
        assert_eq!(order(&p), vec![2, 3, 0, 1, 4]);
        let uid = p.pages[4].uid;
        p.move_pages(&[uid], 0);
        assert_eq!(order(&p), vec![4, 2, 3, 0, 1]);
        let uid = p.pages[0].uid;
        p.move_pages(&[uid], 99);
        assert_eq!(order(&p), vec![2, 3, 0, 1, 4]);
    }

    #[test]
    fn fingerprint_follows_changes() {
        let mut p = project(2);
        let a = p.fingerprint();
        assert_eq!(a, p.clone().fingerprint());
        p.pages[0].rotation = Rotation::R90;
        let b = p.fingerprint();
        assert_ne!(a, b);
        let style = TextStyle::default();
        p.pages[1].overlays.push(Overlay::Text { rect: Rect::new(0.0, 0.0, 10.0, 10.0), text: RichText::plain("a", style.into(), Align::Left) });
        let c = p.fingerprint();
        assert_ne!(b, c);
        if let Overlay::Text { text, .. } = &mut p.pages[1].overlays[0] {
            text.insert(text.end(), "b", style.into());
        }
        assert_ne!(c, p.fingerprint());
        p.pages[1].overlays[0].translate(1.0, 0.0);
        assert_ne!(c, p.fingerprint());
    }

    #[test]
    fn history_undo_redo() {
        let mut p = project(3);
        let mut h = History::default();
        h.record(&p);
        let uid = p.pages[0].uid;
        p.remove_pages(&[uid]);
        assert_eq!(p.pages.len(), 2);
        assert!(h.undo(&mut p));
        assert_eq!(p.pages.len(), 3);
        assert!(h.redo(&mut p));
        assert_eq!(p.pages.len(), 2);
        assert!(!h.redo(&mut p));
    }

    #[test]
    fn sizes_follow_rotation_and_format() {
        let src = SourceInfo { id: 1, name: "a".into(), path: None, pages: vec![(595.0, 842.0)] };
        let mut page = PageRef::from_source(1, 0);
        page.rotation = Rotation::R90;
        assert_eq!(page.display_size(std::slice::from_ref(&src)), (842.0, 595.0));
        page.size = Some((300.0, 300.0));
        assert_eq!(page.display_size(&[src]), (300.0, 300.0));
    }

    #[test]
    fn overlay_resize_moves_points() {
        let mut o = Overlay::Line { a: (0.0, 0.0), b: (10.0, 10.0), stroke: Stroke::default() };
        o.set_bounds(Rect::new(10.0, 10.0, 20.0, 20.0));
        assert_eq!(o.bounds(), Rect::new(10.0, 10.0, 20.0, 20.0));
        o.translate(5.0, 0.0);
        assert_eq!(o.bounds().x, 15.0);
    }

    #[test]
    fn text_box_alignment() {
        let style = TextStyle { align: Align::Right, ..TextStyle::default() };
        let lines = layout_text_box("abc", &style, 200.0);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].x > 150.0);
        assert!(text_box_height("a\nb", &style, 200.0) > text_box_height("a", &style, 200.0));
    }
}
