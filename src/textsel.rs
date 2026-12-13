//! Sélection du texte d'origine d'une page, sans la modifier : caractère sous le pointeur,
//! texte d'une plage, rectangles à surligner. Calcul pur (aucune interface), sur les
//! caractères lus par le moteur (`engine::TextChar`, coordonnées en fractions de la page
//! vue, origine en haut à gauche).

use crate::engine::TextChar;

/// Rectangle visible (un caractère ajouté par PDFium n'en a pas).
fn visible(c: &TextChar) -> bool {
    c.rect[2] > 0.0 && c.rect[3] > 0.0
}

/// Distance d'un point à un rectangle (0 dedans).
fn distance(r: &[f32; 4], p: (f32, f32)) -> f32 {
    let dx = (r[0] - p.0).max(p.0 - (r[0] + r[2])).max(0.0);
    let dy = (r[1] - p.1).max(p.1 - (r[1] + r[3])).max(0.0);
    dx.hypot(dy)
}

/// Caractère sous le point `p`, à `tolerance` près (fractions de page) : c'est là qu'une
/// sélection peut commencer (ailleurs, la souris garde son rôle habituel).
pub fn char_at(chars: &[TextChar], p: (f32, f32), tolerance: f32) -> Option<usize> {
    chars.iter().enumerate().filter(|(_, c)| visible(c)).map(|(i, c)| (i, distance(&c.rect, p))).filter(|(_, d)| *d <= tolerance).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

/// Caractère le plus proche du point (fin d'une sélection en cours) : d'abord ceux de la
/// ligne sous le pointeur, sinon le plus proche de tous.
pub fn nearest(chars: &[TextChar], p: (f32, f32)) -> Option<usize> {
    let on_line = chars
        .iter()
        .enumerate()
        .filter(|(_, c)| visible(c) && p.1 >= c.rect[1] && p.1 <= c.rect[1] + c.rect[3])
        .min_by(|a, b| distance(&a.1.rect, p).total_cmp(&distance(&b.1.rect, p)))
        .map(|(i, _)| i);
    on_line.or_else(|| chars.iter().enumerate().filter(|(_, c)| visible(c)).min_by(|a, b| distance(&a.1.rect, p).total_cmp(&distance(&b.1.rect, p))).map(|(i, _)| i))
}

/// Mot autour du caractère `i` (double-clic) : lettres, chiffres, apostrophes et traits
/// d'union qui se suivent.
pub fn word(chars: &[TextChar], i: usize) -> (usize, usize) {
    let in_word = |k: usize| chars.get(k).is_some_and(|c| c.ch.is_alphanumeric() || matches!(c.ch, '\'' | '’' | '-' | '_'));
    if !in_word(i) {
        return (i, i);
    }
    let (mut a, mut b) = (i, i);
    while a > 0 && in_word(a - 1) {
        a -= 1;
    }
    while in_word(b + 1) {
        b += 1;
    }
    (a, b)
}

/// Bornes ordonnées d'une sélection (ancre et curseur dans n'importe quel ordre).
pub fn ordered(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

/// Texte de la plage `a..=b` : retours à la ligne normalisés, espaces de bord retirés.
pub fn text(chars: &[TextChar], a: usize, b: usize) -> String {
    let (a, b) = ordered(a, b);
    let raw: String = chars.get(a..=b.min(chars.len().saturating_sub(1))).unwrap_or(&[]).iter().map(|c| c.ch).collect();
    let s = raw.replace("\r\n", "\n").replace('\r', "\n").replace('\u{2}', "");
    s.trim().to_string()
}

/// Rectangles à surligner pour la plage `a..=b` : les caractères voisins d'une même ligne
/// sont fusionnés (un bandeau par ligne plutôt qu'un rectangle par lettre).
pub fn rects(chars: &[TextChar], a: usize, b: usize) -> Vec<[f32; 4]> {
    let (a, b) = ordered(a, b);
    let mut out: Vec<[f32; 4]> = Vec::new();
    for c in chars.get(a..=b.min(chars.len().saturating_sub(1))).unwrap_or(&[]).iter().filter(|c| visible(c)) {
        let r = c.rect;
        if let Some(last) = out.last_mut() {
            let overlap = (last[1] + last[3]).min(r[1] + r[3]) - last[1].max(r[1]);
            let same_line = overlap >= last[3].min(r[3]) * 0.5;
            let near = r[0] >= last[0] - r[2] && r[0] <= last[0] + last[2] + r[3] * 1.5;
            if same_line && near {
                let (l, t) = (last[0].min(r[0]), last[1].min(r[1]));
                let (rr, bb) = ((last[0] + last[2]).max(r[0] + r[2]), (last[1] + last[3]).max(r[1] + r[3]));
                *last = [l, t, rr - l, bb - t];
                continue;
            }
        }
        out.push(r);
    }
    out
}

/// Rectangle englobant (pour placer la barre et la bulle près de la sélection).
pub fn bounds(rects: &[[f32; 4]]) -> Option<[f32; 4]> {
    let first = rects.first()?;
    let (mut l, mut t, mut r, mut b) = (first[0], first[1], first[0] + first[2], first[1] + first[3]);
    for x in rects {
        l = l.min(x[0]);
        t = t.min(x[1]);
        r = r.max(x[0] + x[2]);
        b = b.max(x[1] + x[3]);
    }
    Some([l, t, r - l, b - t])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// « Ab cd » sur une ligne, puis « ef » dessous ; PDFium ajoute espace et retour.
    fn sample() -> Vec<TextChar> {
        let c = |ch, x: f32, y: f32| TextChar { ch, rect: [x, y, 0.02, 0.02] };
        let g = |ch| TextChar { ch, rect: [0.0; 4] };
        vec![c('A', 0.10, 0.10), c('b', 0.12, 0.10), g(' '), c('c', 0.16, 0.10), c('d', 0.18, 0.10), g('\r'), g('\n'), c('e', 0.10, 0.14), c('f', 0.12, 0.14)]
    }

    #[test]
    fn selection_starts_only_on_text() {
        let s = sample();
        assert_eq!(char_at(&s, (0.125, 0.11), 0.001), Some(1));
        assert_eq!(char_at(&s, (0.5, 0.5), 0.001), None);
    }

    #[test]
    fn the_end_follows_the_line_under_the_pointer() {
        let s = sample();
        // À droite de la fin de la première ligne : son dernier caractère.
        assert_eq!(nearest(&s, (0.4, 0.11)), Some(4));
        // Sous tout le texte : le plus proche.
        assert_eq!(nearest(&s, (0.13, 0.5)), Some(8));
    }

    #[test]
    fn text_keeps_words_and_lines_in_any_direction() {
        let s = sample();
        assert_eq!(text(&s, 0, 8), "Ab cd\nef");
        assert_eq!(text(&s, 8, 3), "cd\nef");
    }

    #[test]
    fn double_click_takes_the_whole_word() {
        let s = sample();
        assert_eq!(word(&s, 4), (3, 4));
        assert_eq!(word(&s, 2), (2, 2));
    }

    #[test]
    fn highlight_is_one_band_per_line() {
        let s = sample();
        let r = rects(&s, 0, 8);
        assert_eq!(r.len(), 2, "{r:?}");
        assert!((r[0][0] - 0.10).abs() < 1e-6 && (r[0][2] - 0.10).abs() < 1e-6);
        let b = bounds(&r).unwrap();
        assert!((b[3] - 0.06).abs() < 1e-6);
    }
}
