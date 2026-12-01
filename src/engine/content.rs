//! Contenu d'origine d'une page : textes et images du PDF ouvert, pour les modifier.
//!
//! Principe : un objet d'origine modifié est *masqué* (`PageRef::hidden`, son numéro dans
//! la page source) et remplacé par un élément ajouté équivalent (zone de texte, image),
//! que l'éditeur sait déjà déplacer, restyler et réécrire. La source n'est jamais modifiée :
//! les objets masqués sont désactivés le temps d'un rendu, et retirés de la copie de la
//! page à l'enregistrement. Annuler / rétablir fonctionne donc comme pour tout le reste.
//!
//! Les textes d'un PDF sont souvent découpés (un objet par mot, voire par lettre) : les
//! morceaux d'une même ligne sont regroupés pour être modifiés d'un coup.

use super::draw;
use crate::geometry::Matrix;
use pdfium_render::prelude::*;

/// Élément d'origine modifiable ; `rect` en fractions de la page vue (haut-gauche),
/// comme les résultats de recherche.
#[derive(Clone, Debug, PartialEq)]
pub struct ContentItem {
    /// Objets de la page source qui le composent (à masquer quand on le modifie).
    pub objects: Vec<u32>,
    pub rect: [f32; 4],
    pub kind: ContentKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ContentKind {
    Text { text: String, size: f32, serif: bool, mono: bool, bold: bool, italic: bool, color: [u8; 4] },
    /// Image : ses pixels sont demandés à part (`object_image`), seulement si on la modifie.
    Image,
}

/// Morceau de texte lu, en espace utilisateur PDF (origine en bas à gauche).
struct Piece {
    index: u32,
    left: f32,
    right: f32,
    bottom: f32,
    top: f32,
    text: String,
    size: f32,
    serif: bool,
    mono: bool,
    bold: bool,
    italic: bool,
    color: [u8; 4],
}

/// Textes (par ligne) et images de la page `index`.
pub fn page_content(doc: &PdfDocument, index: u16) -> Result<Vec<ContentItem>, PdfiumError> {
    let page = doc.pages().get(index as i32)?;
    let (w, h) = (page.width().value, page.height().value);
    let rot = page.rotation().map(draw::rotation_of).unwrap_or_default();
    let b = draw::visible_box(&page);
    // Espace utilisateur → page vue (même calcul que la recherche).
    let m = Matrix::translate(-b.0, -b.1).then(Matrix::rotate_box(rot, b.2, b.3));
    let to_view = |r: &PdfRect| -> [f32; 4] {
        let (x0, y0) = m.apply(r.left().value, r.bottom().value);
        let (x1, y1) = m.apply(r.right().value, r.top().value);
        let (l, rt, bt, t) = (x0.min(x1), x0.max(x1), y0.min(y1), y0.max(y1));
        [l / w, (h - t) / h, (rt - l) / w, (t - bt) / h]
    };

    let mut pieces = Vec::new();
    let mut items = Vec::new();
    for (i, object) in page.objects().iter().enumerate() {
        let Ok(bounds) = object.bounds().map(|q| q.to_rect()) else { continue };
        if let Some(t) = object.as_text_object() {
            let text = t.text();
            if text.is_empty() {
                continue;
            }
            let font = t.font();
            let name = font.name().to_ascii_lowercase();
            let c = object.fill_color().unwrap_or(PdfColor::BLACK);
            pieces.push(Piece {
                index: i as u32,
                left: bounds.left().value,
                right: bounds.right().value,
                bottom: bounds.bottom().value,
                top: bounds.top().value,
                size: t.scaled_font_size().value.max(1.0),
                serif: font.is_serif() || ["times", "serif", "georgia", "garamond", "cambria", "minion", "roman"].iter().any(|k| name.contains(k)),
                mono: font.is_fixed_pitch() || ["courier", "mono", "consolas"].iter().any(|k| name.contains(k)),
                bold: font.is_bold_reenforced() || name.contains("bold") || name.contains("black") || name.contains("heavy"),
                italic: font.is_italic() || name.contains("italic") || name.contains("oblique"),
                color: [c.red(), c.green(), c.blue(), c.alpha()],
                text,
            });
        } else if object.as_image_object().is_some() {
            items.push(ContentItem { objects: vec![i as u32], rect: to_view(&bounds), kind: ContentKind::Image });
        }
    }
    for line in group_lines(pieces) {
        let left = line.iter().map(|p| p.left).fold(f32::MAX, f32::min);
        let right = line.iter().map(|p| p.right).fold(f32::MIN, f32::max);
        let bottom = line.iter().map(|p| p.bottom).fold(f32::MAX, f32::min);
        let top = line.iter().map(|p| p.top).fold(f32::MIN, f32::max);
        let first = &line[0];
        let mut text = String::new();
        let mut prev_right: Option<f32> = None;
        for p in &line {
            // Espace entre deux morceaux éloignés, s'il n'y en a pas déjà un.
            if let Some(r) = prev_right {
                if p.left - r > p.size * 0.18 && !text.ends_with(' ') && !p.text.starts_with(' ') {
                    text.push(' ');
                }
            }
            text.push_str(&p.text);
            prev_right = Some(p.right);
        }
        let text = text.trim_end().to_string();
        if text.trim().is_empty() {
            continue;
        }
        items.push(ContentItem {
            objects: line.iter().map(|p| p.index).collect(),
            rect: to_view(&PdfRect::new_from_values(bottom, left, top, right)),
            kind: ContentKind::Text { text, size: first.size, serif: first.serif, mono: first.mono, bold: first.bold, italic: first.italic, color: first.color },
        });
    }
    Ok(items)
}

/// Regroupe les morceaux par ligne : même ligne de base (à un tiers de corps près), même
/// taille (à 15 % près), écart horizontal raisonnable. Chaque ligne est triée de gauche à droite.
fn group_lines(mut pieces: Vec<Piece>) -> Vec<Vec<Piece>> {
    pieces.sort_by(|a, b| b.bottom.total_cmp(&a.bottom).then(a.left.total_cmp(&b.left)));
    let mut lines: Vec<Vec<Piece>> = Vec::new();
    'next: for p in pieces {
        for line in lines.iter_mut() {
            let last = line.last().unwrap();
            let same_base = (last.bottom - p.bottom).abs() < last.size.min(p.size) * 0.35;
            let same_size = (last.size - p.size).abs() <= last.size.max(p.size) * 0.15;
            let gap = p.left - last.right;
            if same_base && same_size && gap > -last.size * 0.5 && gap < last.size * 1.5 {
                line.push(p);
                continue 'next;
            }
        }
        lines.push(vec![p]);
    }
    lines
}

/// Pixels d'une image d'origine (PNG), à sa résolution native.
pub fn object_image(doc: &PdfDocument, index: u16, object: u32) -> Result<Vec<u8>, String> {
    let page = doc.pages().get(index as i32).map_err(|e| e.to_string())?;
    let object = page.objects().get(object as _).map_err(|e| e.to_string())?;
    let image = object.as_image_object().ok_or("pas une image")?;
    // Image « traitée » : masque et couleurs appliqués, comme à l'écran ; sinon brute.
    let img = image.get_processed_image(doc).or_else(|_| image.get_raw_image()).map_err(|e| e.to_string())?;
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(png)
}

/// Active ou désactive les objets masqués d'une page source, le temps d'un rendu.
pub fn set_hidden_active(page: &PdfPage, hidden: &[u32], active: bool) {
    for &i in hidden {
        if let Ok(mut o) = page.objects().get(i as _) {
            let _ = if active { o.set_active() } else { o.set_inactive() };
        }
    }
}

/// Retire les objets masqués de la copie d'une page (enregistrement). Du plus grand numéro
/// au plus petit : les numéros restants ne bougent pas pendant la suppression.
pub fn remove_hidden(page: &mut PdfPage, hidden: &[u32]) -> Result<(), PdfiumError> {
    let mut list = hidden.to_vec();
    list.sort_unstable();
    list.dedup();
    for &i in list.iter().rev() {
        if (i as usize) < page.objects().len() as usize {
            page.objects_mut().remove_object_at_index(i as _)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(index: u32, left: f32, right: f32, bottom: f32, size: f32, text: &str) -> Piece {
        Piece { index, left, right, bottom, top: bottom + size, text: text.into(), size, serif: false, mono: false, bold: false, italic: false, color: [0, 0, 0, 255] }
    }

    #[test]
    fn pieces_of_a_line_are_grouped() {
        let lines = group_lines(vec![
            piece(2, 60.0, 90.0, 700.0, 12.0, "monde"),
            piece(1, 10.0, 55.0, 700.5, 12.0, "Bonjour"),
            piece(3, 10.0, 80.0, 680.0, 12.0, "Ligne 2"),
            // Même hauteur mais très loin : autre colonne.
            piece(4, 400.0, 450.0, 700.0, 12.0, "Colonne"),
            // Même ligne de base mais taille très différente : titre à part.
            piece(5, 95.0, 200.0, 700.0, 24.0, "Titre"),
        ]);
        let texts: Vec<Vec<u32>> = lines.iter().map(|l| l.iter().map(|p| p.index).collect()).collect();
        assert!(texts.contains(&vec![1, 2]), "{texts:?}");
        assert!(texts.contains(&vec![3]));
        assert!(texts.contains(&vec![4]));
        assert!(texts.contains(&vec![5]));
    }
}
