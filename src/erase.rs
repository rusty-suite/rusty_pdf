//! Gomme : efface ce que le passage du pinceau touche, parmi les éléments ajoutés à une
//! page, selon les familles choisies (dessins, surlignages, textes et images ajoutés).
//!
//! Rien n'est peint en blanc par-dessus : les éléments sont réellement modifiés, selon le
//! mode choisi (`Mode`) :
//! - **objet entier** : tout élément touché disparaît ;
//! - **partie de l'objet** : l'élément est coupé au passage et seule la partie touchée
//!   part (trait coupé, mot retiré d'un texte, tranche d'un surlignage ou d'une image) ;
//! - **sous le cercle** : seul ce que couvre le cercle part (lettres touchées, pixels d'une
//!   image, trou dans un surlignage ou une forme pleine).
//!
//! Les morceaux restants sont des éléments séparés, modifiables comme les autres. Les
//! retouches de pixels (images, ellipses pleines) coûtent un réencodage d'image : elles se
//! font une seule fois, à la fin du passage (`erase_pixels`), pas à chaque image affichée.
//! Le texte d'origine du PDF est traité à part (`ui::content_edit`).
//!
//! Toutes les coordonnées sont en points de page (origine en haut à gauche).

use crate::geometry::Rect;
use crate::model::{Color, ImageData, Overlay, ShapeKind, Stroke};
use crate::richtext::{self, Pos, RichText};
use std::sync::Arc;

/// Segment parcouru par le pinceau entre deux images affichées (de, à).
pub type Segment = ((f32, f32), (f32, f32));

/// Ce que la gomme retire d'un élément touché.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// L'élément entier.
    Whole,
    /// La partie touchée : coupe au passage (mot entier pour un texte, tranche pour un
    /// surlignage, un masquage, un rectangle plein ou une image).
    #[default]
    Piece,
    /// Exactement ce que couvre le cercle (lettres, pixels, trou dans une surface).
    Exact,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Whole, Mode::Piece, Mode::Exact];

    /// Clé de langue du nom du mode.
    pub fn key(self) -> &'static str {
        match self {
            Mode::Whole => "tool.eraser_mode_whole",
            Mode::Piece => "tool.eraser_mode_piece",
            Mode::Exact => "tool.eraser_mode_exact",
        }
    }
}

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
/// Plus petit côté d'un morceau de surface gardé en mode « sous le cercle » (points).
const MIN_PIECE: f32 = 0.5;
/// Pixels par point pour une ellipse pleine changée en image (trou au pixel près).
const RASTER_PER_PT: f32 = 4.0;
/// Côté maximal (pixels) d'une ellipse changée en image.
const RASTER_MAX: u32 = 2048;

/// Passage de la gomme, de `from` à `to`, de rayon `radius` : modifie `overlays` et renvoie
/// vrai si quelque chose a été effacé. L'ordre des éléments restants est conservé (les
/// morceaux d'un tracé coupé prennent sa place).
///
/// Les images (et les ellipses pleines) touchées en mode « partie » ou « sous le cercle »
/// ne sont pas modifiées ici : voir `erase_pixels`, appelé à la fin du passage.
pub fn erase(overlays: &mut Vec<Overlay>, from: (f32, f32), to: (f32, f32), radius: f32, targets: Targets, mode: Mode) -> bool {
    let brush = Brush::new(from, to, radius);
    let mut changed = false;
    let old = std::mem::take(overlays);
    for o in old {
        match erase_one(o, &brush, targets, mode) {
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

fn erase_one(o: Overlay, b: &Brush, t: Targets, mode: Mode) -> Outcome {
    let whole = |touched: bool, o: Overlay| if touched { Outcome::Changed(vec![]) } else { Outcome::Kept(o) };
    match o {
        Overlay::Ink { ref points, stroke } if t.drawings => {
            if mode == Mode::Whole {
                let touched = polyline_touched(points, b, stroke.width / 2.0);
                return whole(touched, o);
            }
            match cut_polyline(points, b, stroke.width / 2.0) {
                None => Outcome::Kept(o),
                Some(pieces) => Outcome::Changed(pieces.into_iter().map(|points| Overlay::Ink { points, stroke }).collect()),
            }
        }
        Overlay::Line { a, b: end, stroke } if t.drawings => {
            if mode == Mode::Whole {
                return whole(b.distance_to_segment(a, end) <= b.radius + stroke.width / 2.0, o);
            }
            match cut_polyline(&[a, end], b, stroke.width / 2.0) {
                None => Outcome::Kept(o),
                // Morceaux d'un segment : encore des segments (premier et dernier point).
                Some(pieces) => Outcome::Changed(pieces.into_iter().map(|p| Overlay::Line { a: p[0], b: p[p.len() - 1], stroke }).collect()),
            }
        }
        Overlay::Shape { rect, kind, stroke, fill } if t.drawings => {
            let half = stroke.map(|s| s.width / 2.0).unwrap_or(0.0);
            if !shape_touched(rect, kind, fill.is_some(), half, b) {
                return Outcome::Kept(o);
            }
            match (mode, kind, fill) {
                (Mode::Whole, ..) => Outcome::Changed(vec![]),
                // Ellipse pleine : retouchée au pixel près à la fin du passage.
                (_, ShapeKind::Ellipse, Some(_)) => Outcome::Kept(o),
                // Forme vide : son contour devient un tracé, coupé comme un trait de crayon.
                (_, _, None) => Outcome::Changed(cut_outline(rect, kind, stroke, b)),
                (Mode::Piece, ShapeKind::Rectangle, Some(_)) => match cut_band(rect, b) {
                    None => Outcome::Kept(o),
                    Some(parts) => Outcome::Changed(parts.into_iter().map(|rect| Overlay::Shape { rect, kind, stroke, fill }).collect()),
                },
                (Mode::Exact, ShapeKind::Rectangle, Some(_)) => {
                    // Surface trouée par morceaux, contour coupé à part.
                    let mut parts: Vec<Overlay> = carve_rect(rect, b).unwrap_or_else(|| vec![rect]).into_iter().map(|rect| Overlay::Shape { rect, kind, stroke: None, fill }).collect();
                    parts.extend(cut_outline(rect, kind, stroke, b));
                    Outcome::Changed(parts)
                }
            }
        }
        Overlay::Whiteout { rect } if t.drawings => match mode {
            Mode::Whole => whole(b.touches_rect(rect), o),
            Mode::Piece => cut_band(rect, b).map_or(Outcome::Kept(o), |p| Outcome::Changed(p.into_iter().map(|rect| Overlay::Whiteout { rect }).collect())),
            Mode::Exact => carve_rect(rect, b).map_or(Outcome::Kept(o), |p| Outcome::Changed(p.into_iter().map(|rect| Overlay::Whiteout { rect }).collect())),
        },
        Overlay::Highlight { rect, color } if t.highlights => match mode {
            Mode::Whole => whole(b.touches_rect(rect), o),
            Mode::Piece => cut_band(rect, b).map_or(Outcome::Kept(o), |p| Outcome::Changed(p.into_iter().map(|rect| Overlay::Highlight { rect, color }).collect())),
            Mode::Exact => carve_rect(rect, b).map_or(Outcome::Kept(o), |p| Outcome::Changed(p.into_iter().map(|rect| Overlay::Highlight { rect, color }).collect())),
        },
        Overlay::Text { rect, ref text } if t.added => match mode {
            Mode::Whole => whole(b.touches_rect(rect), o),
            _ => match erase_text(rect, text, b, mode == Mode::Piece) {
                None => Outcome::Kept(o),
                Some(t) if t.text().trim().is_empty() => Outcome::Changed(vec![]),
                Some(text) => Outcome::Changed(vec![Overlay::Text { rect, text }]),
            },
        },
        // Image : retouchée à la fin du passage (`erase_pixels`), sauf en mode « entier ».
        Overlay::Image { rect, .. } if t.added && mode == Mode::Whole => whole(b.touches_rect(rect), o),
        o => Outcome::Kept(o),
    }
}

/// Texte ajouté (gommé hors mode « entier », voir `erase`) : sert aussi au texte d'origine
/// du PDF, une fois changé en zone de texte. None : rien de touché.
pub fn erase_text_overlay(o: &Overlay, from: (f32, f32), to: (f32, f32), radius: f32, mode: Mode) -> Option<Vec<Overlay>> {
    let Overlay::Text { rect, text } = o else { return None };
    let b = Brush::new(from, to, radius);
    if mode == Mode::Whole {
        return b.touches_rect(*rect).then(Vec::new);
    }
    let text = erase_text(*rect, text, &b, mode == Mode::Piece)?;
    Some(if text.text().trim().is_empty() { vec![] } else { vec![Overlay::Text { rect: *rect, text }] })
}

/// Lettres touchées par le pinceau ; en mode « partie », étendues au mot entier.
fn erase_text(rect: Rect, text: &RichText, b: &Brush, words: bool) -> Option<RichText> {
    let layout = richtext::layout(text, rect.w);
    let mut ranges: Vec<(Pos, Pos)> = Vec::new();
    for line in &layout.lines {
        for k in line.start..line.end {
            let (x0, x1) = (line.carets[k - line.start], line.carets[k - line.start + 1]);
            let r = Rect::new(rect.x + x0, rect.y + line.top, x1 - x0, line.height);
            if r.w <= 0.0 || !b.touches_rect(r) {
                continue;
            }
            let at = Pos::new(line.para, k);
            let range = if words {
                let (s, e) = text.word_at(at);
                if s.offset < e.offset { (s, e) } else { (at, Pos::new(line.para, k + 1)) }
            } else {
                (at, Pos::new(line.para, k + 1))
            };
            ranges.push(range);
        }
    }
    if ranges.is_empty() {
        return None;
    }
    // Plages fusionnées puis retirées de la fin vers le début (les positions restent justes).
    ranges.sort_by_key(|r| (r.0.para, r.0.offset));
    let mut merged: Vec<(Pos, Pos)> = Vec::new();
    for r in ranges {
        match merged.last_mut() {
            Some(last) if last.1.para == r.0.para && r.0.offset <= last.1.offset => last.1.offset = last.1.offset.max(r.1.offset),
            _ => merged.push(r),
        }
    }
    let mut out = text.clone();
    for (a, e) in merged.into_iter().rev() {
        out.delete(a, e);
    }
    Some(out)
}

/// Le pinceau touche-t-il le tracé ?
fn polyline_touched(points: &[(f32, f32)], b: &Brush, half: f32) -> bool {
    let reach = b.radius + half;
    match points {
        [] => false,
        [p] => b.distance(*p) <= reach,
        _ => points.windows(2).any(|w| b.distance_to_segment(w[0], w[1]) <= reach),
    }
}

/// Contour d'une forme, en tracé fermé.
fn outline_points(rect: Rect, kind: ShapeKind) -> Vec<(f32, f32)> {
    match kind {
        ShapeKind::Rectangle => {
            let (x0, y0, x1, y1) = (rect.x, rect.y, rect.right(), rect.bottom());
            vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]
        }
        ShapeKind::Ellipse => {
            let mut pts: Vec<(f32, f32)> = ellipse_edges(rect).into_iter().map(|e| e.0).collect();
            pts.push(pts[0]);
            pts
        }
    }
}

/// Contour coupé par le pinceau : morceaux de tracé (vide si la forme n'a pas de contour).
fn cut_outline(rect: Rect, kind: ShapeKind, stroke: Option<Stroke>, b: &Brush) -> Vec<Overlay> {
    let Some(stroke) = stroke else { return vec![] };
    let pts = outline_points(rect, kind);
    match cut_polyline(&pts, b, stroke.width / 2.0) {
        None => vec![Overlay::Ink { points: pts, stroke }],
        Some(mut pieces) => {
            // Contour fermé : le dernier morceau rejoint le premier s'ils se touchent au
            // point de départ (sinon un coin intact serait coupé en deux).
            if pieces.len() >= 2 && pieces[0].first() == pts.first() && pieces[pieces.len() - 1].last() == pts.last() {
                let first = pieces.remove(0);
                pieces.last_mut().unwrap().extend(first.into_iter().skip(1));
            }
            pieces.into_iter().map(|points| Overlay::Ink { points, stroke }).collect()
        }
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

    /// Étendue horizontale du passage sur la bande horizontale de centre `y` et de
    /// demi-hauteur `half` (le passage est convexe : c'est un seul intervalle). None : la
    /// bande n'est pas touchée.
    fn x_span(&self, y: f32, half: f32) -> Option<(f32, f32)> {
        const STEPS: usize = 32;
        let reach = self.radius + half;
        let mut span: Option<(f32, f32)> = None;
        for k in 0..=STEPS {
            let t = k as f32 / STEPS as f32;
            let (px, py) = (self.from.0 + (self.to.0 - self.from.0) * t, self.from.1 + (self.to.1 - self.from.1) * t);
            let dy = (y - py).abs();
            if dy > reach {
                continue;
            }
            let w = (reach * reach - dy * dy).sqrt();
            span = Some(match span {
                None => (px - w, px + w),
                Some((a, c)) => (a.min(px - w), c.max(px + w)),
            });
        }
        span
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

/// Coupe une bande (surlignage, masquage, rectangle plein) verticalement sous la gomme :
/// on en retire une tranche. None : rien de touché.
fn cut_band(r: Rect, b: &Brush) -> Option<Vec<Rect>> {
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

/// Rectangle moins le passage du pinceau, en bandes horizontales fines (trou au plus près
/// du cercle, sans trop de morceaux) ; les bandes intactes qui se suivent sont regroupées.
/// None : rien de touché.
fn carve_rect(r: Rect, b: &Brush) -> Option<Vec<Rect>> {
    if !b.touches_rect(r) {
        return None;
    }
    let h = (b.radius / 3.0).clamp(0.5, 3.0);
    let mut out: Vec<Rect> = Vec::new();
    // Bandes intactes en attente de regroupement : (haut, bas).
    let mut intact: Option<(f32, f32)> = None;
    let mut y = r.y;
    while y < r.bottom() - 1e-4 {
        let y1 = (y + h).min(r.bottom());
        let span = b.x_span((y + y1) / 2.0, (y1 - y) / 2.0).filter(|&(a, c)| c > r.x && a < r.right());
        match span {
            None => intact = Some((intact.map_or(y, |i| i.0), y1)),
            Some((a, c)) => {
                if let Some((t, bt)) = intact.take() {
                    out.push(Rect::new(r.x, t, r.w, bt - t));
                }
                if a - r.x >= MIN_PIECE {
                    out.push(Rect::new(r.x, y, a - r.x, y1 - y));
                }
                if r.right() - c >= MIN_PIECE {
                    out.push(Rect::new(c, y, r.right() - c, y1 - y));
                }
            }
        }
        y = y1;
    }
    if let Some((t, bt)) = intact {
        out.push(Rect::new(r.x, t, r.w, bt - t));
    }
    Some(out.into_iter().filter(|p| p.h >= 0.05).collect())
}

/// Fin d'un passage : retouches au pixel près des images ajoutées et des ellipses pleines
/// (trop coûteuses pour être faites à chaque image affichée). `strokes` : segments du
/// passage. En mode « partie », une image perd la tranche verticale parcourue ; en mode
/// « sous le cercle », les pixels couverts deviennent transparents. Une ellipse pleine
/// devient une image (sa forme au pixel près), dont les pixels couverts sont retirés.
pub fn erase_pixels(overlays: &mut Vec<Overlay>, strokes: &[Segment], radius: f32, targets: Targets, mode: Mode) -> bool {
    if strokes.is_empty() || mode == Mode::Whole {
        return false;
    }
    let brushes: Vec<Brush> = strokes.iter().map(|&(a, c)| Brush::new(a, c, radius)).collect();
    let touched = |r: Rect| brushes.iter().any(|b| b.touches_rect(r));
    let mut changed = false;
    let old = std::mem::take(overlays);
    for o in old {
        let replaced = match &o {
            Overlay::Image { rect, image, keep_ratio, compression } if targets.added && touched(*rect) => {
                let parts = match mode {
                    Mode::Piece => image_slices(*rect, image, &brushes),
                    _ => image_holes(*rect, image, &brushes).map(|img| vec![(*rect, img)]),
                };
                parts.map(|p| p.into_iter().map(|(rect, img)| Overlay::Image { rect, image: Arc::new(img), keep_ratio: *keep_ratio, compression: *compression }).collect::<Vec<_>>())
            }
            Overlay::Shape { rect, kind: ShapeKind::Ellipse, stroke, fill: Some(fill) } if targets.drawings && brushes.iter().any(|b| shape_touched(*rect, ShapeKind::Ellipse, true, 0.0, b)) => {
                let raster = ellipse_image(*rect, *fill);
                let mut parts: Vec<Overlay> = raster.as_ref().and_then(|r| image_holes(*rect, r, &brushes)).map(|img| Overlay::Image { rect: *rect, image: Arc::new(img), keep_ratio: false, compression: None }).into_iter().collect();
                // Contour gardé en tracé, coupé par chaque segment du passage.
                let mut outline = stroke.map(|s| vec![Overlay::Ink { points: outline_points(*rect, ShapeKind::Ellipse), stroke: s }]).unwrap_or_default();
                for b in &brushes {
                    outline = outline.into_iter().flat_map(|o| match erase_one(o, b, Targets { drawings: true, ..Targets::default() }, Mode::Piece) {
                        Outcome::Kept(o) => vec![o],
                        Outcome::Changed(p) => p,
                    }).collect();
                }
                parts.extend(outline);
                Some(parts)
            }
            _ => None,
        };
        match replaced {
            Some(parts) => {
                changed = true;
                overlays.extend(parts);
            }
            None => overlays.push(o),
        }
    }
    changed
}

/// Image encodée en PNG (sans perte, transparence gardée).
fn to_image_data(img: image::RgbaImage) -> Option<ImageData> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img).write_to(&mut png, image::ImageFormat::Png).ok()?;
    ImageData::from_bytes(png.into_inner()).ok()
}

/// Pixels couverts par le pinceau rendus transparents. None : aucun pixel touché.
fn image_holes(rect: Rect, image: &ImageData, brushes: &[Brush]) -> Option<ImageData> {
    let mut img = image.decode_full().ok()?.to_rgba8();
    let (w, h) = (img.width() as f32, img.height() as f32);
    if w < 1.0 || h < 1.0 || rect.w <= 0.0 || rect.h <= 0.0 {
        return None;
    }
    let (sx, sy) = (w / rect.w, h / rect.h);
    let mut any = false;
    for b in brushes {
        // Cadre du passage, en pixels de l'image.
        let x0 = ((b.from.0.min(b.to.0) - b.radius - rect.x) * sx).floor().max(0.0) as u32;
        let x1 = ((b.from.0.max(b.to.0) + b.radius - rect.x) * sx).ceil().min(w) as u32;
        let y0 = ((b.from.1.min(b.to.1) - b.radius - rect.y) * sy).floor().max(0.0) as u32;
        let y1 = ((b.from.1.max(b.to.1) + b.radius - rect.y) * sy).ceil().min(h) as u32;
        for py in y0..y1 {
            for px in x0..x1 {
                let p = (rect.x + (px as f32 + 0.5) / sx, rect.y + (py as f32 + 0.5) / sy);
                if b.distance(p) <= b.radius {
                    let pix = img.get_pixel_mut(px, py);
                    if pix[3] != 0 {
                        pix[3] = 0;
                        any = true;
                    }
                }
            }
        }
    }
    if !any {
        return None;
    }
    to_image_data(img)
}

/// Image coupée verticalement sous le passage : morceaux de gauche et de droite, chacun
/// à sa place. None : rien de touché.
fn image_slices(rect: Rect, image: &ImageData, brushes: &[Brush]) -> Option<Vec<(Rect, ImageData)>> {
    let left = brushes.iter().map(|b| b.from.0.min(b.to.0) - b.radius).fold(f32::MAX, f32::min);
    let right = brushes.iter().map(|b| b.from.0.max(b.to.0) + b.radius).fold(f32::MIN, f32::max);
    if right <= rect.x || left >= rect.right() {
        return None;
    }
    let img = image.decode_full().ok()?.to_rgba8();
    let w = img.width() as f32;
    let to_px = |x: f32| (((x - rect.x) / rect.w.max(0.01)) * w).round().clamp(0.0, w) as u32;
    let mut out = Vec::new();
    if left - rect.x >= MIN_HIGHLIGHT {
        let cut = to_px(left);
        if cut > 0 {
            let piece = image::imageops::crop_imm(&img, 0, 0, cut, img.height()).to_image();
            out.push((Rect::new(rect.x, rect.y, left - rect.x, rect.h), to_image_data(piece)?));
        }
    }
    if rect.right() - right >= MIN_HIGHLIGHT {
        let cut = to_px(right);
        if cut < img.width() {
            let piece = image::imageops::crop_imm(&img, cut, 0, img.width() - cut, img.height()).to_image();
            out.push((Rect::new(right, rect.y, rect.right() - right, rect.h), to_image_data(piece)?));
        }
    }
    Some(out)
}

/// Ellipse pleine dessinée en image (anticrénelée), pour y faire un trou au pixel près.
fn ellipse_image(rect: Rect, fill: Color) -> Option<ImageData> {
    let w = ((rect.w * RASTER_PER_PT).round() as u32).clamp(1, RASTER_MAX);
    let h = ((rect.h * RASTER_PER_PT).round() as u32).clamp(1, RASTER_MAX);
    let [r, g, bl, a] = fill.0;
    let mut img = image::RgbaImage::new(w, h);
    let (cx, cy, rx, ry) = (w as f32 / 2.0, h as f32 / 2.0, w as f32 / 2.0, h as f32 / 2.0);
    for (x, y, p) in img.enumerate_pixels_mut() {
        // Distance normalisée au bord : bord adouci sur un pixel environ.
        let (dx, dy) = ((x as f32 + 0.5 - cx) / rx, (y as f32 + 0.5 - cy) / ry);
        let d = (dx * dx + dy * dy).sqrt();
        let edge = ((1.0 - d) * rx.min(ry)).clamp(0.0, 1.0);
        *p = image::Rgba([r, g, bl, (f32::from(a) * edge).round() as u8]);
    }
    to_image_data(img)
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
        assert!(erase(&mut o, (50.0, 30.0), (50.0, 70.0), 5.0, Targets::default(), Mode::Piece));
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
        assert!(!erase(&mut o, (200.0, 200.0), (210.0, 210.0), 5.0, Targets::default(), Mode::Piece));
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
        assert!(erase(&mut o, (50.0, 0.0), (50.0, 12.0), 4.0, only_highlights, Mode::Piece));
        assert_eq!(o.len(), 3);
        assert!(matches!(o[2], Overlay::Whiteout { .. }));
        let Overlay::Highlight { rect: a, .. } = o[0] else { panic!() };
        let Overlay::Highlight { rect: b, .. } = o[1] else { panic!() };
        assert_eq!((a.x, a.right()), (0.0, 46.0));
        assert_eq!((b.x, b.right()), (54.0, 100.0));
    }

    #[test]
    fn shapes_lines_and_added_items_are_removed_whole_in_whole_mode() {
        let stroke = Some(Stroke { color: Color::RED, width: 2.0 });
        let mut o = vec![
            // Rectangle vide : touché sur son bord seulement.
            Overlay::Shape { rect: Rect::new(0.0, 0.0, 100.0, 100.0), kind: ShapeKind::Rectangle, stroke, fill: None },
            Overlay::Line { a: (0.0, 200.0), b: (100.0, 200.0), stroke: Stroke::default() },
        ];
        // Au centre du rectangle vide : rien.
        assert!(!erase(&mut o, (50.0, 50.0), (51.0, 50.0), 3.0, Targets::default(), Mode::Whole));
        // Sur son bord droit, et à travers le trait.
        assert!(erase(&mut o, (100.0, 50.0), (100.0, 50.0), 3.0, Targets::default(), Mode::Whole));
        assert!(erase(&mut o, (50.0, 190.0), (50.0, 210.0), 3.0, Targets::default(), Mode::Whole));
        assert!(o.is_empty());
        // Texte ajouté : gardé par défaut, effacé si « textes et images » est coché.
        let mut t = vec![Overlay::Whiteout { rect: Rect::new(0.0, 0.0, 10.0, 10.0) }];
        let none = Targets { drawings: false, highlights: false, added: false, pdf_text: false };
        assert!(!erase(&mut t, (5.0, 5.0), (5.0, 5.0), 2.0, none, Mode::Whole));
        assert!(erase(&mut t, (5.0, 5.0), (5.0, 5.0), 2.0, Targets::default(), Mode::Whole));
    }

    #[test]
    fn filled_ellipse_is_touched_inside() {
        let mut o = vec![Overlay::Shape { rect: Rect::new(0.0, 0.0, 100.0, 50.0), kind: ShapeKind::Ellipse, stroke: None, fill: Some(Color::RED) }];
        // Coin du rectangle englobant : hors de l'ellipse.
        assert!(!erase(&mut o, (2.0, 2.0), (2.0, 2.0), 1.0, Targets::default(), Mode::Whole));
        assert!(erase(&mut o, (50.0, 25.0), (50.0, 25.0), 1.0, Targets::default(), Mode::Whole));
    }

    #[test]
    fn fast_stroke_cuts_everything_on_its_path() {
        // Trait de gomme rapide (un seul segment entre deux images) à travers trois tracés.
        let mut o: Vec<Overlay> = (0..3).map(|k| ink(vec![(10.0 * k as f32, 0.0), (10.0 * k as f32, 100.0)])).collect();
        assert!(erase(&mut o, (-5.0, 50.0), (25.0, 50.0), 2.0, Targets::default(), Mode::Piece));
        assert_eq!(o.len(), 6, "chaque tracé coupé en deux");
    }

    #[test]
    fn segments_distance() {
        assert_eq!(segment_segment((0.0, 0.0), (10.0, 10.0), (0.0, 10.0), (10.0, 0.0)), 0.0);
        assert!((segment_segment((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), (10.0, 5.0)) - 5.0).abs() < 1e-5);
    }

    fn text(t: &str, rect: Rect) -> Overlay {
        let style = crate::model::TextStyle::default();
        Overlay::Text { rect, text: RichText::plain(t, style.into(), crate::model::Align::Left) }
    }

    fn text_of(o: &Overlay) -> String {
        match o {
            Overlay::Text { text, .. } => text.text(),
            _ => panic!("texte attendu : {o:?}"),
        }
    }

    /// Position (x) du milieu de la lettre `k` d'un texte posé à x = 0.
    fn char_x(t: &str, k: usize) -> f32 {
        let key = crate::fonts::FontKey::REGULAR;
        let before: String = t.chars().take(k).collect();
        let c: String = t.chars().skip(k).take(1).collect();
        crate::fonts::text_width(key, 12.0, &before) + crate::fonts::text_width(key, 12.0, &c) / 2.0
    }

    const ALL: Targets = Targets { drawings: true, highlights: true, added: true, pdf_text: false };

    #[test]
    fn whole_mode_removes_the_entire_pencil_stroke() {
        let mut o = vec![ink(vec![(0.0, 50.0), (100.0, 50.0)])];
        assert!(erase(&mut o, (50.0, 45.0), (50.0, 55.0), 3.0, ALL, Mode::Whole));
        assert!(o.is_empty());
    }

    #[test]
    fn piece_mode_cuts_lines_and_outlines() {
        let stroke = Stroke { color: Color::RED, width: 2.0 };
        let mut o = vec![
            Overlay::Line { a: (0.0, 200.0), b: (100.0, 200.0), stroke },
            Overlay::Shape { rect: Rect::new(0.0, 0.0, 100.0, 100.0), kind: ShapeKind::Rectangle, stroke: Some(stroke), fill: None },
        ];
        assert!(erase(&mut o, (50.0, 190.0), (50.0, 210.0), 3.0, ALL, Mode::Piece));
        assert_eq!(o.iter().filter(|x| matches!(x, Overlay::Line { .. })).count(), 2, "trait coupé en deux segments");
        // Bord droit du rectangle vide touché : son contour devient un tracé ouvert.
        assert!(erase(&mut o, (100.0, 50.0), (100.0, 50.0), 3.0, ALL, Mode::Piece));
        assert!(o.iter().all(|x| !matches!(x, Overlay::Shape { .. })));
        let inks: Vec<_> = o.iter().filter_map(|x| if let Overlay::Ink { points, .. } = x { Some(points) } else { None }).collect();
        assert_eq!(inks.len(), 1);
        assert!(inks[0].iter().all(|p| (p.0 - 100.0).abs() > 3.0 || (p.1 - 50.0).abs() > 3.0));
    }

    #[test]
    fn piece_mode_removes_touched_word_exact_mode_one_letter() {
        let t = "Bonjour tout le monde";
        let r = Rect::new(0.0, 0.0, 300.0, 20.0);
        // Milieu de la lettre « u » de « tout » (index 10).
        let x = char_x(t, 10);
        let mut piece = vec![text(t, r)];
        assert!(erase(&mut piece, (x, 8.0), (x, 8.0), 0.5, ALL, Mode::Piece));
        assert_eq!(text_of(&piece[0]), "Bonjour  le monde");
        let mut exact = vec![text(t, r)];
        assert!(erase(&mut exact, (x, 8.0), (x, 8.0), 0.5, ALL, Mode::Exact));
        assert_eq!(text_of(&exact[0]), "Bonjour tot le monde");
        // Tout gommé : la zone de texte disparaît.
        let mut gone = vec![text("ab", r)];
        assert!(erase(&mut gone, (0.0, 8.0), (40.0, 8.0), 3.0, ALL, Mode::Exact));
        assert!(gone.is_empty());
    }

    #[test]
    fn exact_mode_makes_a_hole_in_a_highlight() {
        let mut o = vec![Overlay::Highlight { rect: Rect::new(0.0, 0.0, 100.0, 30.0), color: Color::HIGHLIGHT }];
        assert!(erase(&mut o, (50.0, 15.0), (50.0, 15.0), 5.0, ALL, Mode::Exact));
        let rects: Vec<Rect> = o.iter().map(|x| x.bounds()).collect();
        assert!(rects.len() > 2, "plusieurs morceaux autour du trou");
        // Centre du cercle : vide ; coins et bords loin du cercle : couverts.
        let covered = |x: f32, y: f32| rects.iter().any(|r| r.contains(x, y));
        assert!(!covered(50.0, 15.0));
        assert!(covered(1.0, 1.0) && covered(99.0, 29.0) && covered(50.0, 1.0) && covered(50.0, 29.0) && covered(40.0, 15.0));
        let area: f32 = rects.iter().map(|r| r.w * r.h).sum();
        let hole = std::f32::consts::PI * 25.0;
        assert!((3000.0 - area - hole).abs() < hole * 0.6, "surface retirée proche du disque : {}", 3000.0 - area);
    }

    fn opaque_image(w: u32, h: u32) -> Arc<ImageData> {
        Arc::new(to_image_data(image::RgbaImage::from_pixel(w, h, image::Rgba([10, 120, 200, 255]))).unwrap())
    }

    fn pixel(o: &Overlay, x: u32, y: u32) -> u8 {
        let Overlay::Image { image, .. } = o else { panic!("image attendue : {o:?}") };
        image.decode_full().unwrap().to_rgba8().get_pixel(x, y)[3]
    }

    #[test]
    fn exact_mode_clears_image_pixels_at_the_end_of_the_pass() {
        let img = Overlay::Image { rect: Rect::new(0.0, 0.0, 20.0, 20.0), image: opaque_image(40, 40), keep_ratio: true, compression: None };
        let mut o = vec![img];
        // Pendant le passage, l'image n'est pas touchée (retouche à la fin).
        assert!(!erase(&mut o, (10.0, 10.0), (10.0, 10.0), 3.0, ALL, Mode::Exact));
        assert!(erase_pixels(&mut o, &[((10.0, 10.0), (10.0, 10.0))], 3.0, ALL, Mode::Exact));
        assert_eq!(o.len(), 1);
        assert_eq!(pixel(&o[0], 20, 20), 0, "centre transparent");
        assert_eq!(pixel(&o[0], 1, 1), 255, "coin intact");
    }

    #[test]
    fn piece_mode_slices_an_image() {
        let mut o = vec![Overlay::Image { rect: Rect::new(0.0, 0.0, 100.0, 20.0), image: opaque_image(200, 40), keep_ratio: true, compression: None }];
        assert!(erase_pixels(&mut o, &[((50.0, 0.0), (50.0, 20.0))], 5.0, ALL, Mode::Piece));
        assert_eq!(o.len(), 2);
        let (a, b) = (o[0].bounds(), o[1].bounds());
        assert_eq!((a.x, a.right()), (0.0, 45.0));
        assert_eq!((b.x, b.right()), (55.0, 100.0));
        let Overlay::Image { image, .. } = &o[0] else { panic!() };
        assert_eq!(image.width, 90, "pixels gardés en proportion");
    }

    #[test]
    fn exact_mode_on_filled_ellipse_gives_an_image_with_a_hole() {
        let mut o = vec![Overlay::Shape { rect: Rect::new(0.0, 0.0, 40.0, 20.0), kind: ShapeKind::Ellipse, stroke: None, fill: Some(Color::RED) }];
        assert!(!erase(&mut o, (20.0, 10.0), (20.0, 10.0), 2.0, ALL, Mode::Exact));
        assert!(erase_pixels(&mut o, &[((20.0, 10.0), (20.0, 10.0))], 2.0, ALL, Mode::Exact));
        assert_eq!(o.len(), 1);
        // 4 pixels par point : centre (80, 40) vidé, point plein à gauche du centre gardé.
        assert_eq!(pixel(&o[0], 80, 40), 0);
        assert_eq!(pixel(&o[0], 30, 40), 255);
        assert_eq!(pixel(&o[0], 1, 1), 0, "hors de l'ellipse : transparent");
    }

    #[test]
    fn whole_mode_never_touches_pixels() {
        let mut o = vec![Overlay::Image { rect: Rect::new(0.0, 0.0, 20.0, 20.0), image: opaque_image(10, 10), keep_ratio: true, compression: None }];
        assert!(!erase_pixels(&mut o, &[((10.0, 10.0), (10.0, 10.0))], 3.0, ALL, Mode::Whole));
        assert!(erase(&mut o, (10.0, 10.0), (10.0, 10.0), 3.0, ALL, Mode::Whole));
        assert!(o.is_empty());
    }
}
