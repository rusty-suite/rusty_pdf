//! Page numérisée rendue modifiable (calcul pur, sans interface ni moteur).
//!
//! Chaque ligne reconnue devient deux éléments ajoutés ordinaires, modifiables comme les
//! autres (déplacer, réécrire, changer police et couleur, gommer) :
//! - une pièce de la couleur du papier, qui cache la ligne de l'image ;
//! - une zone de texte, à la même place, de la couleur de l'encre.
//!
//! Le reste de l'image (logos, signatures, tampons, tableaux) ne bouge pas. La mise en forme
//! peut changer (police standard à la place de celle du document, erreurs de lecture) :
//! l'utilisateur en est averti avant la conversion.

use crate::fonts::{self, FontKey};
use crate::geometry::Rect;
use crate::model::{Align, Color, Overlay, ShapeKind, TextStyle};
use crate::ocr::{Line, LineColors};
use crate::richtext::RichText;

/// Marge de la pièce autour de la ligne (points) : couvre l'anticrénelage des lettres.
const PATCH_MARGIN: f32 = 1.5;
/// Corps de texte minimal et maximal (une boîte aberrante ne donne pas un texte géant).
const MIN_SIZE: f32 = 4.0;
const MAX_SIZE: f32 = 72.0;

/// Ligne reconnue et ses couleurs (voir `ocr::line_colors`).
#[derive(Clone, Debug, PartialEq)]
pub struct ColoredLine {
    pub line: Line,
    pub colors: LineColors,
}

/// Éléments qui remplacent les lignes de la page (`page` = taille vue, en points).
pub fn overlays_for(lines: &[ColoredLine], page: (f32, f32)) -> Vec<Overlay> {
    let (pw, ph) = page;
    let mut out = Vec::with_capacity(lines.len() * 2);
    for cl in lines {
        let text = cl.line.text();
        if text.trim().is_empty() {
            continue;
        }
        let [fx, fy, fw, fh] = cl.line.rect();
        let (x, y, w, h) = (fx * pw, fy * ph, fw * pw, fh * ph);
        if w <= 0.0 || h <= 0.0 {
            continue;
        }
        let size = font_size(&cl.line, ph, w, &text);
        let [br, bg, bb] = cl.colors.background;
        let [ir, ig, ib] = cl.colors.ink;
        out.push(Overlay::Shape {
            rect: Rect::new(x - PATCH_MARGIN, y - PATCH_MARGIN, w + 2.0 * PATCH_MARGIN, h + 2.0 * PATCH_MARGIN),
            kind: ShapeKind::Rectangle,
            stroke: None,
            fill: Some(Color([br, bg, bb, 255])),
        });
        // Ligne de base au même endroit que dans l'image (78 % de la boîte du mot, comme
        // la couche invisible) ; largeur avec une marge pour que la ligne ne se coupe pas.
        let ascent = fonts::ascent(FontKey::REGULAR, size);
        let width = fonts::text_width(FontKey::REGULAR, size, &text).max(w) * 1.05 + 2.0;
        let style = TextStyle { font: FontKey::REGULAR, size, color: Color([ir, ig, ib, 255]), align: Align::Left };
        out.push(Overlay::Text { rect: Rect::new(x, y + h * 0.78 - ascent, width, h), text: RichText::plain(&text, style.into(), Align::Left) });
    }
    out
}

/// Corps du texte : d'après la hauteur médiane des mots, réduit si la ligne écrite en
/// police standard déborderait de la largeur de la ligne d'origine.
fn font_size(line: &Line, page_h: f32, width: f32, text: &str) -> f32 {
    let mut heights: Vec<f32> = line.words.iter().map(|w| w.rect[3] * page_h).collect();
    heights.sort_by(f32::total_cmp);
    let median = heights.get(heights.len() / 2).copied().unwrap_or(10.0);
    let mut size = (median * 0.85).clamp(MIN_SIZE, MAX_SIZE);
    let natural = fonts::text_width(FontKey::REGULAR, size, text);
    if natural > width * 1.02 && natural > 0.0 {
        size = (size * width / natural).max(MIN_SIZE);
    }
    size
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::Word;

    fn line(words: &[(&str, [f32; 4])]) -> ColoredLine {
        ColoredLine {
            line: Line { words: words.iter().map(|(t, r)| Word { text: t.to_string(), rect: *r }).collect() },
            colors: LineColors { background: [250, 248, 240], ink: [20, 20, 60] },
        }
    }

    #[test]
    fn each_line_becomes_patch_and_text() {
        let lines = [line(&[("Total", [0.1, 0.1, 0.1, 0.02]), ("dû", [0.22, 0.1, 0.05, 0.02])]), line(&[("Merci", [0.1, 0.2, 0.12, 0.02])])];
        let o = overlays_for(&lines, (600.0, 800.0));
        assert_eq!(o.len(), 4);
        let Overlay::Shape { rect, fill, stroke, .. } = &o[0] else { panic!("pièce attendue") };
        assert!(stroke.is_none());
        assert_eq!(*fill, Some(Color([250, 248, 240, 255])));
        // La pièce couvre toute la ligne (60 → 162 en x, 80 → 96 en y), marge comprise.
        assert!(rect.x <= 60.0 && rect.right() >= 162.0 && rect.y <= 80.0 && rect.bottom() >= 96.0);
        let Overlay::Text { rect, text } = &o[1] else { panic!("texte attendu") };
        assert_eq!(text.text(), "Total dû");
        assert!((rect.x - 60.0).abs() < 0.01);
        assert!(rect.w >= 102.0, "la ligne ne doit pas se couper : {}", rect.w);
    }

    #[test]
    fn long_text_shrinks_to_its_line() {
        // Boîte étroite pour beaucoup de lettres : le corps est réduit.
        let l = line(&[("Mmmmmmmmmmmmmmmmmmmm", [0.1, 0.1, 0.05, 0.03])]);
        let size = font_size(&l.line, 800.0, 30.0, &l.line.text());
        assert!(size < 0.03 * 800.0 * 0.85);
        assert!(fonts::text_width(FontKey::REGULAR, size, &l.line.text()) <= 30.0 * 1.03 || size == MIN_SIZE);
    }

    #[test]
    fn empty_lines_are_skipped() {
        assert!(overlays_for(&[line(&[(" ", [0.1, 0.1, 0.1, 0.02])])], (600.0, 800.0)).is_empty());
        assert!(overlays_for(&[line(&[("x", [0.1, 0.1, 0.0, 0.02])])], (600.0, 800.0)).is_empty());
    }
}
