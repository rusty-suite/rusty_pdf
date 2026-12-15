//! Couche de texte invisible des pages numérisées (PDF « image »).
//!
//! Une page numérisée n'est qu'une image : son texte ne se sélectionne pas. Après la
//! reconnaissance (`crate::ocr`), chaque mot est posé en texte *invisible* exactement sur
//! le mot de l'image, dans le document source en mémoire : l'affichage ne change pas d'un
//! pixel, mais sélection, copie, recherche, traduction et enregistrement voient le texte
//! comme n'importe quel texte du PDF (c'est ce que font les numériseurs « PDF consultable »).
//!
//! Les objets ajoutés vont à la fin de la liste de la page : les numéros des objets déjà
//! présents (et donc les objets masqués des pages modifiées) ne bougent pas.

use super::content::walk;
use super::draw::{self, Canvas, Fonts};
use crate::geometry::Rect;
use crate::ocr;
use pdfium_render::prelude::*;

/// Contenu d'une page, pour savoir si elle est numérisée.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageScan {
    /// Caractères de texte visibles.
    pub visible_chars: usize,
    /// Caractères de texte invisibles (couche de texte déjà présente).
    pub invisible_chars: usize,
    /// Numéros des objets de texte invisibles (masqués quand la page devient modifiable).
    pub invisible_objects: Vec<u32>,
    /// Part de la page couverte par des images (0 à 1, plafonnée).
    pub image_cover: f32,
}

impl PageScan {
    /// Page numérisée sans couche de texte : une grande image et (presque) pas de texte.
    /// Quelques caractères visibles sont tolérés (tampon, numéro de page ajouté après coup).
    pub fn needs_ocr(&self) -> bool {
        self.invisible_chars == 0 && self.visible_chars < 20 && self.image_cover >= 0.5
    }

    /// Page numérisée qui a déjà sa couche de texte (ajoutée ici ou par le numériseur).
    pub fn has_text_layer(&self) -> bool {
        self.invisible_chars > 0 && self.image_cover >= 0.5
    }
}

/// Texte d'un objet rendu invisible (mode « invisible » ou « tracé de découpe seul »).
pub fn is_invisible(t: &PdfPageTextObject) -> bool {
    matches!(t.render_mode(), PdfPageTextRenderMode::Invisible | PdfPageTextRenderMode::InvisibleClipping)
}

/// Examine la page `index` : texte visible, texte invisible, surface d'images.
pub fn scan_page(doc: &PdfDocument, index: u16) -> Result<PageScan, PdfiumError> {
    let page = doc.pages().get(index as i32)?;
    let area = (page.width().value * page.height().value).max(1.0);
    let mut scan = PageScan::default();
    let mut image_area = 0.0f32;
    walk(&page, &mut |id, object, to_page| {
        if let Some(t) = object.as_text_object() {
            let n = t.text().chars().filter(|c| !c.is_whitespace()).count();
            if is_invisible(t) {
                scan.invisible_chars += n;
                scan.invisible_objects.push(id);
            } else {
                scan.visible_chars += n;
            }
        } else if object.as_image_object().is_some() {
            if let Ok(b) = object.bounds() {
                // Coins ramenés dans l'espace de la page (images dans un formulaire).
                let r = b.to_rect();
                let (x0, y0) = to_page.apply(r.left().value, r.bottom().value);
                let (x1, y1) = to_page.apply(r.right().value, r.top().value);
                image_area += ((x1 - x0) * (y1 - y0)).abs();
            }
        }
    });
    scan.image_cover = (image_area / area).min(1.0);
    Ok(scan)
}

/// Pose les lignes reconnues (`rect` des mots en fractions de la page vue) en texte
/// invisible sur la page `index`. Renvoie les numéros des objets ajoutés.
pub fn add_text_layer(doc: &mut PdfDocument<'static>, index: u16, lines: &[ocr::Line]) -> Result<Vec<u32>, PdfiumError> {
    let page = doc.pages().get(index as i32)?;
    let (w, h) = (page.width().value, page.height().value);
    let rotation = page.rotation().map(draw::rotation_of).unwrap_or_default();
    let b = draw::visible_box(&page);
    let mut fonts = Fonts::default();
    let mut canvas = Canvas::new(doc, page, &mut fonts, rotation, (b.0, b.1));
    let first = canvas.object_count();
    for line in lines {
        let count = line.words.len();
        for (k, word) in line.words.iter().enumerate() {
            let [x, y, rw, rh] = word.rect;
            // Espace finale (sauf dernier mot) : le texte copié garde ses espaces même si
            // PDFium ne les déduit pas de l'écart entre les mots.
            let text = if k + 1 < count { format!("{} ", word.text) } else { word.text.clone() };
            canvas.invisible_text(Rect::new(x * w, y * h, rw * w, rh * h), &text)?;
        }
    }
    let last = canvas.object_count();
    canvas.finish()?;
    Ok((first as u32..last as u32).collect())
}
