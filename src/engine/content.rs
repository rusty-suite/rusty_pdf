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
//!
//! Beaucoup de PDF produits par des outils (rapports, navigateurs, assemblages) rangent le
//! contenu dans des formulaires (XObject) imbriqués : la page ne contient alors qu'un ou
//! deux objets « formulaire », et rien n'était modifiable. Les objets des formulaires sont
//! parcourus aussi (`walk`) : ils portent un numéro marqué `NESTED`, attribué dans l'ordre
//! d'un parcours en profondeur, identique à chaque lecture de la même page (et de sa copie
//! à l'enregistrement). Leur position est ramenée dans l'espace de la page.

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

/// Marque des numéros d'objets situés dans un formulaire (XObject), à n'importe quelle
/// profondeur ; sans elle, le numéro est l'index de l'objet dans la page.
pub const NESTED: u32 = 0x8000_0000;
/// Profondeur maximale de formulaires imbriqués parcourue (un fichier anormal reste borné).
const MAX_FORM_DEPTH: usize = 8;

/// Matrice d'un objet (espace de l'objet → espace de son parent).
fn matrix_of(object: &PdfPageObject) -> Matrix {
    object.matrix().map(|m| Matrix { a: m.a(), b: m.b(), c: m.c(), d: m.d(), e: m.e(), f: m.f() }).unwrap_or(Matrix::IDENTITY)
}

/// Parcourt tous les objets de la page, formulaires compris : `f(numéro, objet, matrice
/// de l'espace du parent vers l'espace de la page)`. Les objets de premier niveau gardent
/// leur index ; ceux des formulaires sont numérotés `NESTED | k` dans l'ordre du parcours.
pub fn walk(page: &PdfPage, f: &mut dyn FnMut(u32, &mut PdfPageObject, Matrix)) {
    let mut next = 0u32;
    for (i, mut object) in page.objects().iter().enumerate() {
        f(i as u32, &mut object, Matrix::IDENTITY);
        let m = matrix_of(&object);
        if let Some(form) = object.as_x_object_form_object() {
            walk_form(form, m, 1, &mut next, f);
        }
    }
}

fn walk_form(form: &PdfPageXObjectFormObject, to_page: Matrix, depth: usize, next: &mut u32, f: &mut dyn FnMut(u32, &mut PdfPageObject, Matrix)) {
    if depth > MAX_FORM_DEPTH {
        return;
    }
    for index in 0..form.len() {
        let Ok(mut child) = form.get(index) else { continue };
        let id = NESTED | *next;
        *next += 1;
        f(id, &mut child, to_page);
        let m = matrix_of(&child).then(to_page);
        if let Some(sub) = child.as_x_object_form_object() {
            walk_form(sub, m, depth + 1, next, f);
        }
    }
}

/// Rectangle `r` (espace du parent) ramené dans l'espace de la page par `m`.
pub(super) fn to_page_rect(r: &PdfRect, m: Matrix) -> PdfRect {
    let corners = [(r.left().value, r.bottom().value), (r.right().value, r.bottom().value), (r.left().value, r.top().value), (r.right().value, r.top().value)].map(|(x, y)| m.apply(x, y));
    let (l, rt) = corners.iter().fold((f32::MAX, f32::MIN), |(a, b), (x, _)| (a.min(*x), b.max(*x)));
    let (bt, t) = corners.iter().fold((f32::MAX, f32::MIN), |(a, b), (_, y)| (a.min(*y), b.max(*y)));
    PdfRect::new_from_values(bt, l, t, rt)
}

/// Agrandissement d'une matrice (taille de police dans un formulaire réduit ou agrandi).
pub(super) fn scale_of(m: Matrix) -> f32 {
    (m.a * m.d - m.b * m.c).abs().sqrt().max(0.01)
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
    walk(&page, &mut |i, object, to_page| {
        let Ok(bounds) = object.bounds().map(|q| q.to_rect()) else { return };
        let bounds = to_page_rect(&bounds, to_page);
        if let Some(t) = object.as_text_object() {
            // Texte invisible (couche de texte d'une page numérisée) : rien à voir ni à
            // modifier ici ; la conversion en texte modifiable passe par `ocr_edit`.
            if super::ocr_layer::is_invisible(t) {
                return;
            }
            let text = t.text();
            // Espaces seuls : rien à modifier. Texte vide : glyphes sans correspondance
            // Unicode (police sans table ToUnicode, fréquent dans les rapports générés) ; le
            // texte reste modifiable (zone de remplacement vide, à retaper).
            if !text.is_empty() && text.trim().is_empty() {
                return;
            }
            let font = t.font();
            let name = font.name().to_ascii_lowercase();
            let c = object.fill_color().unwrap_or(PdfColor::BLACK);
            pieces.push(Piece {
                index: i,
                left: bounds.left().value,
                right: bounds.right().value,
                bottom: bounds.bottom().value,
                top: bounds.top().value,
                size: (t.scaled_font_size().value * scale_of(to_page)).max(1.0),
                serif: font.is_serif() || ["times", "serif", "georgia", "garamond", "cambria", "minion", "roman"].iter().any(|k| name.contains(k)),
                mono: font.is_fixed_pitch() || ["courier", "mono", "consolas"].iter().any(|k| name.contains(k)),
                bold: font.is_bold_reenforced() || name.contains("bold") || name.contains("black") || name.contains("heavy"),
                italic: font.is_italic() || name.contains("italic") || name.contains("oblique"),
                color: [c.red(), c.green(), c.blue(), c.alpha()],
                text,
            });
        } else if object.as_image_object().is_some() {
            items.push(ContentItem { objects: vec![i], rect: to_view(&bounds), kind: ContentKind::Image });
        }
    });
    for line in group_lines(pieces) {
        let left = line.iter().map(|p| p.left).fold(f32::MAX, f32::min);
        let right = line.iter().map(|p| p.right).fold(f32::MIN, f32::max);
        let bottom = line.iter().map(|p| p.bottom).fold(f32::MAX, f32::min);
        let top = line.iter().map(|p| p.top).fold(f32::MIN, f32::max);
        let first = &line[0];
        let text = line_text(&line);
        // Ligne de glyphes illisibles : gardée (texte vide) si elle a une surface.
        if text.trim().is_empty() && (right - left < 1.0 || top - bottom < 1.0) {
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

/// Texte d'une ligne (morceaux triés de gauche à droite) : une espace entre deux morceaux
/// éloignés, s'il n'y en a pas déjà une.
fn line_text(line: &[Piece]) -> String {
    let mut text = String::new();
    let mut prev_right: Option<f32> = None;
    for p in line {
        if let Some(r) = prev_right {
            if p.left - r > p.size * 0.18 && !text.ends_with(' ') && !p.text.starts_with(' ') {
                text.push(' ');
            }
        }
        text.push_str(&p.text);
        prev_right = Some(p.right);
    }
    text.trim_end().to_string()
}

/// Recouvrement vertical de deux intervalles.
fn v_overlap(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.1.min(b.1) - a.0.max(b.0)).max(0.0)
}

/// Regroupe les morceaux par ligne, puis chaque ligne en blocs séparés par un grand écart
/// horizontal (colonnes). Chaque ligne est triée de gauche à droite, les lignes de haut en bas.
///
/// Une ligne se reconnaît au **recouvrement vertical** de ses morceaux (au moins la moitié
/// de la hauteur du plus petit) et à leur taille voisine (15 % près), jamais au seul bas
/// des morceaux : les rectangles sont ceux des glyphes, si bien que « g » descend plus bas
/// que « T » et que « o » s'arrête plus haut. Certains PDF écrivent chaque lettre dans un
/// objet à part ; comparer les bas coupait alors une ligne en morceaux superposés, et
/// « Modifier le contenu » n'en masquait qu'une partie (texte d'origine resté visible,
/// texte repris incomplet).
fn group_lines(mut pieces: Vec<Piece>) -> Vec<Vec<Piece>> {
    let center = |p: &Piece| (p.bottom + p.top) * 0.5;
    pieces.sort_by(|a, b| center(b).total_cmp(&center(a)).then(a.left.total_cmp(&b.left)));
    // Bandes : (bas, haut, taille de référence, morceaux).
    let mut bands: Vec<(f32, f32, f32, Vec<Piece>)> = Vec::new();
    for p in pieces {
        let h = (p.top - p.bottom).max(0.01);
        let found = bands.iter_mut().find(|(bottom, top, size, _)| {
            let same_size = (*size - p.size).abs() <= size.max(p.size) * 0.15;
            let need = h.min(top - bottom).max(0.01) * 0.5;
            same_size && v_overlap((*bottom, *top), (p.bottom, p.top)) >= need
        });
        match found {
            Some(band) => {
                band.0 = band.0.min(p.bottom);
                band.1 = band.1.max(p.top);
                band.3.push(p);
            }
            None => bands.push((p.bottom, p.top, p.size, vec![p])),
        }
    }
    bands.sort_by(|a, b| ((b.0 + b.1) * 0.5).total_cmp(&((a.0 + a.1) * 0.5)));
    let mut lines = Vec::new();
    for (_, _, _, mut band) in bands {
        band.sort_by(|a, b| a.left.total_cmp(&b.left));
        let mut line: Vec<Piece> = Vec::new();
        for p in band {
            // Grand écart : autre colonne, autre élément.
            if let Some(last) = line.last() {
                let right = line.iter().map(|q| q.right).fold(f32::MIN, f32::max);
                if p.left - right >= last.size.max(p.size) * 1.5 {
                    lines.push(std::mem::take(&mut line));
                }
            }
            line.push(p);
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines
}

/// Pixels d'une image d'origine (PNG), à sa résolution native.
pub fn object_image(doc: &PdfDocument, index: u16, object: u32) -> Result<Vec<u8>, String> {
    let page = doc.pages().get(index as i32).map_err(|e| e.to_string())?;
    let mut png: Option<Result<Vec<u8>, String>> = None;
    walk(&page, &mut |id, o, _| {
        if id != object || png.is_some() {
            return;
        }
        png = Some((|| {
            let image = o.as_image_object().ok_or("pas une image")?;
            // Image « traitée » : masque et couleurs appliqués, comme à l'écran ; sinon brute.
            let img = image.get_processed_image(doc).or_else(|_| image.get_raw_image()).map_err(|e| e.to_string())?;
            let mut bytes = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).map_err(|e| e.to_string())?;
            Ok(bytes)
        })());
    });
    png.unwrap_or_else(|| Err("objet introuvable".into()))
}

/// Active ou désactive les objets masqués d'une page source, le temps d'un rendu
/// (formulaires compris).
pub fn set_hidden_active(page: &PdfPage, hidden: &[u32], active: bool) {
    if hidden.is_empty() {
        return;
    }
    walk(page, &mut |id, o, _| {
        if hidden.contains(&id) {
            let _ = if active { o.set_active() } else { o.set_inactive() };
        }
    });
}

/// Retire les objets masqués de la copie d'une page (enregistrement).
///
/// Premier niveau : du plus grand numéro au plus petit, les numéros restants ne bougent
/// pas pendant la suppression. Dans un formulaire : l'objet est désactivé, ce qui l'exclut
/// du contenu régénéré de la page (le formulaire est réécrit sans lui).
pub fn remove_hidden(page: &mut PdfPage, hidden: &[u32]) -> Result<(), PdfiumError> {
    let nested: Vec<u32> = hidden.iter().copied().filter(|i| i & NESTED != 0).collect();
    if !nested.is_empty() {
        remove_nested(page, &nested)?;
    }
    let mut list: Vec<u32> = hidden.iter().copied().filter(|i| i & NESTED == 0).collect();
    list.sort_unstable();
    list.dedup();
    for &i in list.iter().rev() {
        if (i as usize) < page.objects().len() as usize {
            page.objects_mut().remove_object_at_index(i as _)?;
        }
    }
    Ok(())
}

/// Retire des objets situés dans des formulaires.
///
/// PDFium ne réécrit pas le contenu d'un formulaire modifié : on « aplatit » donc chaque
/// formulaire qui contient un objet à retirer. Ses objets sont déplacés sur la page, à sa
/// place dans l'ordre d'empilement et avec sa transformation (même apparence), puis le
/// formulaire vide est supprimé ; les objets à retirer, repérés d'abord (désactivés), sont
/// ensuite supprimés de la page. Seuls les formulaires concernés sont aplatis : le reste du
/// fichier garde sa structure. (Le découpage par le cadre du formulaire, presque toujours
/// sans effet, n'est pas conservé.)
fn remove_nested(page: &mut PdfPage, nested: &[u32]) -> Result<(), PdfiumError> {
    // 1. Repérage : la marque reste attachée aux objets quand ils changent de parent.
    walk(page, &mut |id, o, _| {
        if nested.contains(&id) {
            let _ = o.set_inactive();
        }
    });
    // 2. Aplatissement des formulaires qui contiennent un objet repéré (un formulaire
    // imbriqué devient de premier niveau et est traité au tour suivant).
    for _ in 0..10_000 {
        let Some(index) = page.objects().iter().position(|o| o.as_x_object_form_object().is_some_and(|f| contains_inactive(f, 0))) else { break };
        flatten_form(page, index as PdfPageObjectIndex)?;
    }
    // 3. Suppression des objets repérés, du dernier au premier.
    let marked: Vec<usize> = page.objects().iter().enumerate().filter(|(_, o)| !o.is_active().unwrap_or(true)).map(|(i, _)| i).collect();
    for i in marked.into_iter().rev() {
        page.objects_mut().remove_object_at_index(i as _)?;
    }
    page.regenerate_content()?;
    Ok(())
}

/// Le formulaire contient-il (à n'importe quelle profondeur) un objet désactivé ?
fn contains_inactive(form: &PdfPageXObjectFormObject, depth: usize) -> bool {
    depth <= MAX_FORM_DEPTH
        && (0..form.len()).any(|k| {
            form.get(k).is_ok_and(|c| !c.is_active().unwrap_or(true) || c.as_x_object_form_object().is_some_and(|f| contains_inactive(f, depth + 1)))
        })
}

/// Déplace les objets du formulaire `index` sur la page (juste après lui, dans l'ordre),
/// transformés comme le formulaire, puis supprime le formulaire.
fn flatten_form<'a>(page: &mut PdfPage<'a>, index: PdfPageObjectIndex) -> Result<(), PdfiumError> {
    let (m, moved) = {
        // Obtenu par `objects_mut` : l'objet vit aussi longtemps que le document, pas
        // seulement que l'emprunt de la page (il faut ensuite modifier la page).
        let mut form_object: PdfPageObject<'a> = page.objects_mut().get(index)?;
        let m = matrix_of(&form_object);
        let mut moved: Vec<PdfPageObject<'a>> = Vec::new();
        if let Some(form) = form_object.as_x_object_form_object_mut() {
            while !form.is_empty() {
                let child = form.get(0)?;
                moved.push(form.remove_object(child)?);
            }
        }
        (m, moved)
    };
    for (k, child) in moved.into_iter().enumerate() {
        let mut placed = page.objects_mut().insert_object_at_index(index + 1 + k as PdfPageObjectIndex, child)?;
        placed.transform(m.a, m.b, m.c, m.d, m.e, m.f)?;
    }
    page.objects_mut().remove_object_at_index(index)?;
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

    /// Une lettre par objet, rectangles de glyphes (ascendantes, descendantes, x-height) :
    /// toute la ligne forme un seul élément, dans l'ordre, et son texte est complet.
    #[test]
    fn one_glyph_per_object_still_makes_one_line() {
        let size = 18.0;
        let base = 700.0;
        let mut pieces = Vec::new();
        let mut x = 50.0;
        // (lettre, bas, haut) relatifs à la ligne de base.
        let shape = |c: char| -> (f32, f32) {
            match c {
                'g' | 'p' | 'q' | 'y' => (-0.22, 0.52),
                'l' | 'b' | 'd' | 'h' | 'k' | 'T' | 'E' | 'S' | 'A' | 'i' => (0.0, 0.72),
                '.' => (0.0, 0.1),
                '1' | '2' | '0' | '6' => (0.0, 0.7),
                '–' => (0.25, 0.32),
                _ => (0.0, 0.52),
            }
        };
        let text = "TEST A colleague leaving – 10.12.2026";
        for (k, c) in text.chars().enumerate() {
            let w = size * 0.5;
            if c != ' ' {
                let (b, t) = shape(c);
                let mut p = piece(k as u32, x, x + w, base + b * size, size, &c.to_string());
                p.top = base + t * size;
                pieces.push(p);
            }
            x += if c == ' ' { size * 0.28 } else { w };
        }
        // Ligne suivante, interligne serré.
        pieces.push(piece(900, 50.0, 120.0, base - size * 1.15, size, "Next"));
        // Ordre d'arrivée mélangé.
        pieces.reverse();
        let lines = group_lines(pieces);
        assert_eq!(lines.len(), 2, "{:?}", lines.iter().map(|l| line_text(l)).collect::<Vec<_>>());
        assert_eq!(line_text(&lines[0]), text);
        assert_eq!(line_text(&lines[1]), "Next");
    }
}
