//! Texte d'origine d'une page, caractère par caractère, avec la place de chacun : sert à
//! sélectionner et copier le texte d'un PDF sans le modifier (voir `crate::textsel`).

use super::{draw, EngineError, Worker};
use crate::geometry::Matrix;
use crate::model::SourceId;
use pdfium_render::prelude::*;

/// Caractère du texte d'une page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextChar {
    pub ch: char,
    /// Rectangle en fractions de la page vue (x, y depuis le haut-gauche, largeur, hauteur).
    /// Vide (largeur ou hauteur nulle) pour un caractère ajouté par PDFium (espace ou retour
    /// à la ligne déduits de la mise en page) : il compte dans le texte copié, pas à l'écran.
    pub rect: [f32; 4],
}

/// Passage de l'espace utilisateur PDF (origine en bas à gauche, boîte visible, rotation
/// propre de la page) à la page vue (origine en haut à gauche), en fractions.
pub(super) struct ViewMap {
    m: Matrix,
    w: f32,
    h: f32,
}

impl ViewMap {
    pub(super) fn of(page: &PdfPage) -> Self {
        let rot = page.rotation().map(draw::rotation_of).unwrap_or_default();
        let b = draw::visible_box(page);
        let m = Matrix::translate(-b.0, -b.1).then(Matrix::rotate_box(rot, b.2, b.3));
        Self { m, w: page.width().value, h: page.height().value }
    }

    pub(super) fn rect(&self, r: &PdfRect) -> [f32; 4] {
        let (x0, y0) = self.m.apply(r.left().value, r.bottom().value);
        let (x1, y1) = self.m.apply(r.right().value, r.top().value);
        let (l, rr, b, t) = (x0.min(x1), x0.max(x1), y0.min(y1), y0.max(y1));
        [l / self.w, (self.h - t) / self.h, (rr - l) / self.w, (t - b) / self.h]
    }
}

impl Worker {
    pub(super) fn page_text(&self, src: SourceId, index: u16) -> Result<Vec<TextChar>, EngineError> {
        let doc = self.docs.get(&src).ok_or_else(|| EngineError::Failed("document fermé".into()))?;
        let page = doc.pages().get(index as i32).map_err(EngineError::from_pdfium)?;
        let map = ViewMap::of(&page);
        let text = page.text().map_err(EngineError::from_pdfium)?;
        let mut out = Vec::new();
        for c in text.chars().iter() {
            let Some(ch) = c.unicode_char() else { continue };
            let generated = c.is_generated().unwrap_or(false);
            let rect = match c.loose_bounds() {
                Ok(r) if !generated && !ch.is_control() => map.rect(&r),
                _ => [0.0; 4],
            };
            out.push(TextChar { ch, rect });
        }
        Ok(out)
    }
}
