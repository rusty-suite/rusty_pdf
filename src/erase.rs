//! Gomme : efface ce que le passage du pinceau touche, parmi les éléments ajoutés à une
//! page, selon les familles choisies (dessins, surlignages, textes et images ajoutés).
//!
//! Contrairement à l'ancien « stylo effaceur », rien n'est peint en blanc par-dessus : les
//! éléments sont réellement modifiés. Un tracé à main levée est coupé là où passe la gomme
//! (les morceaux restants restent des objets séparés, modifiables) ; un surlignage est
//! coupé en deux ; une forme, un trait, un masquage, un texte ou une image touchés
//! disparaissent entiers (ce sont des objets vectoriels uniques). Le texte d'origine du PDF
//! est traité à part (`ui::content_edit`), il ne fait pas partie des éléments ajoutés.
//!
//! Toutes les coordonnées sont en points de page (origine en haut à gauche).

use crate::geometry::Rect;
use crate::model::{Overlay, ShapeKind};

/// Familles d'éléments que la gomme efface (réglage de l'outil).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Targets {
    /// Tracés à main levée, traits, rectangles, ellipses et masquages blancs.
    pub drawings: bool,
    pub highlights: bool,
    /// Zones de texte et images ajoutées.
    pub added: bool,
    /// Texte d'origine du PDF (effacé ligne par ligne, voir `ui::content_edit`).
    pub pdf_text: bool,
}

impl Default for Targets {
    /// Dessins et surlignages : ce qu'on gomme le plus souvent. Le texte du PDF, plus
    /// destructeur, est à cocher.
    fn default() -> Self {
        Targets { drawings: true, highlights: true, added: false, pdf_text: false }
    }
}

/// Largeur minimale d'un morceau de surlignage gardé (points) : en dessous il ne se voit pas.
const MIN_HIGHLIGHT: f32 = 1.0;

/// Passage de la gomme, de `from` à `to`, de rayon `radius` : modifie `overlays` et renvoie
/// vrai si quelque chose a été effacé. L'ordre des éléments restants est conservé (les
/// morceaux d'un tracé coupé prennent sa place).
pub fn erase(overlays: &mut Vec<Overlay>, from: (f32, f32), to: (f32, f32), radius: f32, targets: Targets) -> bool {
    let brush = Brush::new(from, to, radius);
    let mut changed = false;
    let old = std::mem::take(overlays);
    for o in old {
        match erase_one(o, &brush, targets) {
            Outcome::Kept(o) => overlays.push(o),
            Outcome::Changed(parts) => {
                changed = true;
                overlays.extend(parts);
            }
        }
    }
    changed
}

enum Outcome {
    Kept(Overlay),
    /// Élément effacé (liste vide) ou remplacé par ses morceaux.
    Changed(Vec<Overlay>),
}

fn erase_one(o: Overlay, b: &Brush, t: Targets) -> Outcome {
    match o {
        Overlay::Ink { ref points, stroke } if t.drawings => {
            let pieces = cut_polyline(points, b, stroke.width / 2.0);
            match pieces {
                None => Outcome::Kept(o),
                Some(pieces) => Outcome::Changed(pieces.into_iter().map(|points| Overlay::Ink { points, stroke }).collect()),
            }
        }
        Overlay::Line { a, b: end, stroke } if t.drawings => {
            if b.distance_to_segment(a, end) <= b.radius + stroke.width / 2.0 {
                Outcome::Changed(vec![])
            } else {
                Outcome::Kept(o)
            }
        }
        Overlay::Shape { rect, kind, stroke, fill } if t.drawings => {
            let half = stroke.map(|s| s.width / 2.0).unwrap_or(0.0);
            if shape_touched(rect, kind, fill.is_some(), half, b) {
                Outcome::Changed(vec![])
            } else {
                Outcome::Kept(o)
            }
        }
        Overlay::Whiteout { rect } if t.drawings => {
            if b.touches_rect(rect) {
                Outcome::Changed(vec![])
            } else {
                Outcome::Kept(o)
            }
        }
        Overlay::Highlight { rect, color } if t.highlights => match cut_highlight(rect, b) {
            None => Outcome::Kept(o),
            Some(parts) => Outcome::Changed(parts.into_iter().map(|rect| Overlay::Highlight { rect, color }).collect()),
        },
        Overlay::Text { rect, .. } | Overlay::Image { rect, .. } if t.added => {
            if b.touches_rect(rect) {
                Outcome::Changed(vec![])
            } else {
                Outcome::Kept(o)
            }
        }
        o => Outcome::Kept(o),
    }
}

/// Passage du pinceau : segment parcouru pendant l'image, épaissi de `radius`.
struct Brush {
    from: (f32, f32),
    to: (f32, f32),
    radius: f32,
}

impl Brush {
    fn new(from: (f32, f32), to: (f32, f32), radius: f32) -> Brush {
        Brush { from, to, radius: radius.max(0.1) }
    }

    /// Distance d'un point au passage (au segment parcouru).
    fn distance(&self, p: (f32, f32)) -> f32 {
        point_segment(p, self.from, self.to)
    }

    /// Distance entre le passage et un segment `a`–`b`.
    fn distance_to_segment(&self, a: (f32, f32), b: (f32, f32)) -> f32 {
        segment_segment(self.from, self.to, a, b)
    }

    /// Le passage touche-t-il le rectangle (bord ou intérieur) ?
    fn touches_rect(&self, r: Rect) -> bool {
        if r.contains(self.from.0, self.from.1) || r.contains(self.to.0, self.to.1) {
            return true;
        }
        rect_edges(r).iter().any(|&(a, b)| self.distance_to_segment(a, b) <= self.radius)
    }
}

fn point_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (p.0 - (a.0 + t * dx)).hypot(p.1 - (a.1 + t * dy))
}

/// Distance entre deux segments (nulle s'ils se croisent).
fn segment_segment(a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)) -> f32 {
    let cross = |o: (f32, f32), p: (f32, f32), q: (f32, f32)| (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0);
    let (d1, d2, d3, d4) = (cross(c, d, a), cross(c, d, b), cross(a, b, c), cross(a, b, d));
    if ((d1 > 0.0) != (d2 > 0.0)) && ((d3 > 0.0) != (d4 > 0.0)) && d1 != 0.0 && d2 != 0.0 && d3 != 0.0 && d4 != 0.0 {
        return 0.0;
    }
    point_segment(a, c, d).min(point_segment(b, c, d)).min(point_segment(c, a, b)).min(point_segment(d, a, b))
}

fn rect_edges(r: Rect) -> [((f32, f32), (f32, f32)); 4] {
    let (x0, y0, x1, y1) = (r.x, r.y, r.right(), r.bottom());
    [((x0, y0), (x1, y0)), ((x1, y0), (x1, y1)), ((x1, y1), (x0, y1)), ((x0, y1), (x0, y0))]
}

/// Contour d'une ellipse inscrite dans `r`, en segments (assez fin pour la gomme).
fn ellipse_edges(r: Rect) -> Vec<((f32, f32), (f32, f32))> {
    const STEPS: usize = 48;
    let (cx, cy, rx, ry) = (r.x + r.w / 2.0, r.y + r.h / 2.0, r.w / 2.0, r.h / 2.0);
    let pt = |i: usize| {
        let a = i as f32 / STEPS as f32 * std::f32::consts::TAU;
        (cx + rx * a.cos(), cy + ry * a.sin())
    };
    (0..STEPS).map(|i| (pt(i), pt(i + 1))).collect()
}

/// Une forme est touchée sur son contour ; à l'intérieur aussi si elle est remplie (une
/// forme vide se gomme comme un dessin : en passant sur son trait).
fn shape_touched(rect: Rect, kind: ShapeKind, filled: bool, half_stroke: f32, b: &Brush) -> bool {
    let edges = match kind {
        ShapeKind::Rectangle => rect_edges(rect).to_vec(),
        ShapeKind::Ellipse => ellipse_edges(rect),
    };
    if edges.iter().any(|&(p, q)| b.distance_to_segment(p, q) <= b.radius + half_stroke) {
        return true;
    }
    if !filled {
        return false;
    }
    let inside = |p: (f32, f32)| match kind {
        ShapeKind::Rectangle => rect.contains(p.0, p.1),
        ShapeKind::Ellipse => {
            let (cx, cy, rx, ry) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0, rect.w / 2.0, rect.h / 2.0);
            rx > 0.0 && ry > 0.0 && ((p.0 - cx) / rx).powi(2) + ((p.1 - cy) / ry).powi(2) <= 1.0
        }
    };
    inside(b.from) || inside(b.to)
}

/// Coupe un tracé là où passe la gomme. None : rien de touché (le tracé reste tel quel,
/// sans points ajoutés) ; sinon les morceaux restants d'au moins deux points.
fn cut_polyline(points: &[(f32, f32)], b: &Brush, half_stroke: f32) -> Option<Vec<Vec<(f32, f32)>>> {
    let reach = b.radius + half_stroke;
    // Tracé d'un seul point (pastille) : effacé entier s'il est touché.
    if points.len() < 2 {
        return points.iter().any(|&p| b.distance(p) <= reach).then(Vec::new);
    }
    if !points.windows(2).any(|w| b.distance_to_segment(w[0], w[1]) <= reach) {
        return None;
    }
    // Segments subdivisés près de la gomme (pas d'un quart de rayon) : la coupe suit le
    // bord du pinceau même si le tracé a peu de points à cet endroit.
    let step = (b.radius / 4.0).max(0.25);
    let mut dense: Vec<(f32, f32)> = vec![points[0]];
    for w in points.windows(2) {
        let (a, c) = (w[0], w[1]);
        let len = (c.0 - a.0).hypot(c.1 - a.1);
        let near = b.distance_to_segment(a, c) <= reach + len;
        let n = if near { (len / step).ceil().max(1.0) as usize } else { 1 };
        for k in 1..=n {
            let t = k as f32 / n as f32;
            dense.push((a.0 + (c.0 - a.0) * t, a.1 + (c.1 - a.1) * t));
        }
    }
    let mut pieces = Vec::new();
    let mut current: Vec<(f32, f32)> = Vec::new();
    for p in dense {
        if b.distance(p) <= reach {
            if current.len() >= 2 {
                pieces.push(std::mem::take(&mut current));
            }
            current.clear();
        } else {
            current.push(p);
        }
    }
    if current.len() >= 2 {
        pieces.push(current);
    }
    Some(pieces)
}

/// Coupe un surlignage verticalement sous la gomme (un surlignage suit une ligne de texte :
/// on en retire une tranche). None : rien de touché.
fn cut_highlight(r: Rect, b: &Brush) -> Option<Vec<Rect>> {
    if !b.touches_rect(r) {
        return None;
    }
    // Étendue horizontale du passage à la hauteur du surlignage (bornée au rectangle).
    let left = b.from.0.min(b.to.0) - b.radius;
    let right = b.from.0.max(b.to.0) + b.radius;
    let mut parts = Vec::new();
    if left - r.x >= MIN_HIGHLIGHT {
        parts.push(Rect::new(r.x, r.y, left - r.x, r.h));
    }
    if r.right() - right >= MIN_HIGHLIGHT {
        parts.push(Rect::new(right, r.y, r.right() - right, r.h));
    }
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Color, Stroke};

    fn ink(points: Vec<(f32, f32)>) -> Overlay {
        Overlay::Ink { points, stroke: Stroke { color: Color::RED, width: 2.0 } }
    }

    #[test]
    fn ink_is_cut_in_two_where_the_eraser_passes() {
        let mut o = vec![ink(vec![(0.0, 50.0), (100.0, 50.0)])];
        // Passage vertical au milieu, rayon 5.
        assert!(erase(&mut o, (50.0, 30.0), (50.0, 70.0), 5.0, Targets::default()));
        assert_eq!(o.len(), 2, "{o:?}");
        let Overlay::Ink { points: left, .. } = &o[0] else { panic!() };
        let Overlay::Ink { points: right, .. } = &o[1] else { panic!() };
        // Les bouts restent ; rien ne reste sous la gomme (rayon + demi-trait = 6).
        assert_eq!(left[0], (0.0, 50.0));
        assert_eq!(*right.last().unwrap(), (100.0, 50.0));
        assert!(left.iter().chain(right.iter()).all(|p| (p.0 - 50.0).abs() > 6.0));
    }

    #[test]
    fn untouched_elements_stay_identical() {
        let original = vec![ink(vec![(0.0, 0.0), (10.0, 0.0)]), Overlay::Highlight { rect: Rect::new(0.0, 100.0, 50.0, 10.0), color: Color::HIGHLIGHT }];
        let mut o = original.clone();
        assert!(!erase(&mut o, (200.0, 200.0), (210.0, 210.0), 5.0, Targets::default()));
        assert_eq!(format!("{o:?}"), format!("{original:?}"));
    }

    #[test]
    fn highlight_is_split_and_text_kept_unless_chosen() {
        let text_rect = Rect::new(40.0, 0.0, 30.0, 20.0);
        let mut o = vec![
            Overlay::Highlight { rect: Rect::new(0.0, 0.0, 100.0, 12.0), color: Color::HIGHLIGHT },
            Overlay::Whiteout { rect: text_rect },
        ];
        // Les dessins sont décochés : le masquage reste, le surlignage est coupé.
        let only_highlights = Targets { drawings: false, highlights: true, added: false, pdf_text: false };
        assert!(erase(&mut o, (50.0, 0.0), (50.0, 12.0), 4.0, only_highlights));
        assert_eq!(o.len(), 3);
        assert!(matches!(o[2], Overlay::Whiteout { .. }));
        let Overlay::Highlight { rect: a, .. } = o[0] else { panic!() };
        let Overlay::Highlight { rect: b, .. } = o[1] else { panic!() };
        assert_eq!((a.x, a.right()), (0.0, 46.0));
        assert_eq!((b.x, b.right()), (54.0, 100.0));
    }

    #[test]
    fn shapes_lines_and_added_items_are_removed_whole_when_chosen() {
        let stroke = Some(Stroke { color: Color::RED, width: 2.0 });
        let mut o = vec![
            // Rectangle vide : touché sur son bord seulement.
            Overlay::Shape { rect: Rect::new(0.0, 0.0, 100.0, 100.0), kind: ShapeKind::Rectangle, stroke, fill: None },
            Overlay::Line { a: (0.0, 200.0), b: (100.0, 200.0), stroke: Stroke::default() },
        ];
        // Au centre du rectangle vide : rien.
        assert!(!erase(&mut o, (50.0, 50.0), (51.0, 50.0), 3.0, Targets::default()));
        // Sur son bord droit, et à travers le trait.
        assert!(erase(&mut o, (100.0, 50.0), (100.0, 50.0), 3.0, Targets::default()));
        assert!(erase(&mut o, (50.0, 190.0), (50.0, 210.0), 3.0, Targets::default()));
        assert!(o.is_empty());
        // Texte ajouté : gardé par défaut, effacé si « textes et images » est coché.
        let mut t = vec![Overlay::Whiteout { rect: Rect::new(0.0, 0.0, 10.0, 10.0) }];
        let none = Targets { drawings: false, highlights: false, added: false, pdf_text: false };
        assert!(!erase(&mut t, (5.0, 5.0), (5.0, 5.0), 2.0, none));
        assert!(erase(&mut t, (5.0, 5.0), (5.0, 5.0), 2.0, Targets::default()));
    }

    #[test]
    fn filled_ellipse_is_touched_inside() {
        let mut o = vec![Overlay::Shape { rect: Rect::new(0.0, 0.0, 100.0, 50.0), kind: ShapeKind::Ellipse, stroke: None, fill: Some(Color::RED) }];
        // Coin du rectangle englobant : hors de l'ellipse.
        assert!(!erase(&mut o, (2.0, 2.0), (2.0, 2.0), 1.0, Targets::default()));
        assert!(erase(&mut o, (50.0, 25.0), (50.0, 25.0), 1.0, Targets::default()));
    }

    #[test]
    fn fast_stroke_cuts_everything_on_its_path() {
        // Trait de gomme rapide (un seul segment entre deux images) à travers trois tracés.
        let mut o: Vec<Overlay> = (0..3).map(|k| ink(vec![(10.0 * k as f32, 0.0), (10.0 * k as f32, 100.0)])).collect();
        assert!(erase(&mut o, (-5.0, 50.0), (25.0, 50.0), 2.0, Targets::default()));
        assert_eq!(o.len(), 6, "chaque tracé coupé en deux");
    }

    #[test]
    fn segments_distance() {
        assert_eq!(segment_segment((0.0, 0.0), (10.0, 10.0), (0.0, 10.0), (10.0, 0.0)), 0.0);
        assert!((segment_segment((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), (10.0, 5.0)) - 5.0).abs() < 1e-5);
    }
}
