//! Géométrie des pages : rotations par quart de tour, matrices affines PDF et placement
//! d'une page source dans une page d'un autre format.
//!
//! Conventions :
//!  - espace PDF : origine en bas à gauche, y vers le haut, unités en points ;
//!  - espace « affiché » (éléments ajoutés, interface) : origine en haut à gauche, y vers
//!    le bas, toujours dans la page telle qu'elle est vue (après rotation et changement
//!    de format). Les conversions sont faites ici et nulle part ailleurs.

use serde::{Deserialize, Serialize};

/// Rotation d'affichage, dans le sens horaire (comme la clé /Rotate des PDF).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Rotation {
    #[default]
    R0,
    R90,
    R180,
    R270,
}

impl Rotation {
    pub fn degrees(self) -> u16 {
        match self {
            Rotation::R0 => 0,
            Rotation::R90 => 90,
            Rotation::R180 => 180,
            Rotation::R270 => 270,
        }
    }

    pub fn from_degrees(d: i32) -> Rotation {
        match d.rem_euclid(360) {
            90 => Rotation::R90,
            180 => Rotation::R180,
            270 => Rotation::R270,
            _ => Rotation::R0,
        }
    }

    pub fn add(self, other: Rotation) -> Rotation {
        Rotation::from_degrees(self.degrees() as i32 + other.degrees() as i32)
    }

    pub fn clockwise(self) -> Rotation {
        self.add(Rotation::R90)
    }

    pub fn counter_clockwise(self) -> Rotation {
        self.add(Rotation::R270)
    }

    /// Un quart de tour échange largeur et hauteur.
    pub fn swaps(self) -> bool {
        matches!(self, Rotation::R90 | Rotation::R270)
    }

    /// Taille vue d'un rectangle `w` × `h` après la rotation.
    pub fn apply_size(self, w: f32, h: f32) -> (f32, f32) {
        if self.swaps() {
            (h, w)
        } else {
            (w, h)
        }
    }
}

/// Matrice affine PDF [a b c d e f] : x' = a·x + c·y + e ; y' = b·x + d·y + f.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Matrix {
    pub const IDENTITY: Matrix = Matrix { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn translate(x: f32, y: f32) -> Matrix {
        Matrix { e: x, f: y, ..Matrix::IDENTITY }
    }

    pub fn scale(s: f32) -> Matrix {
        Matrix { a: s, d: s, ..Matrix::IDENTITY }
    }

    /// Applique `self`, puis `next`.
    pub fn then(self, next: Matrix) -> Matrix {
        Matrix {
            a: self.a * next.a + self.b * next.c,
            b: self.a * next.b + self.b * next.d,
            c: self.c * next.a + self.d * next.c,
            d: self.c * next.b + self.d * next.d,
            e: self.e * next.a + self.f * next.c + next.e,
            f: self.e * next.b + self.f * next.d + next.f,
        }
    }

    pub fn apply(self, x: f32, y: f32) -> (f32, f32) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    /// Rotation horaire du rectangle [0,w]×[0,h] (espace PDF), qui retombe sur [0,w']×[0,h'].
    pub fn rotate_box(rotation: Rotation, w: f32, h: f32) -> Matrix {
        match rotation {
            Rotation::R0 => Matrix::IDENTITY,
            Rotation::R90 => Matrix { a: 0.0, b: -1.0, c: 1.0, d: 0.0, e: 0.0, f: w },
            Rotation::R180 => Matrix { a: -1.0, b: 0.0, c: 0.0, d: -1.0, e: w, f: h },
            Rotation::R270 => Matrix { a: 0.0, b: 1.0, c: -1.0, d: 0.0, e: h, f: 0.0 },
        }
    }
}

/// Comment une page entre dans un format différent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Fit {
    /// Agrandie ou réduite pour occuper le format, proportions gardées, centrée.
    #[default]
    Contain,
    /// Taille réelle, centrée (peut déborder si le format est plus petit).
    Actual,
}

/// Facteur d'échelle et décalage pour centrer un contenu `w` × `h` dans `dw` × `dh`.
pub fn fit_into(w: f32, h: f32, dw: f32, dh: f32, fit: Fit) -> (f32, f32, f32) {
    let s = match fit {
        Fit::Contain if w > 0.0 && h > 0.0 => (dw / w).min(dh / h),
        _ => 1.0,
    };
    (s, (dw - w * s) / 2.0, (dh - h * s) / 2.0)
}

/// Matrice qui place une page source dans une page cible.
///
/// `media` = boîte de la page source (x0, y0, largeur, hauteur) ; `rotation` = rotation
/// vue totale (celle du fichier + celle de l'utilisateur) ; `target` = taille de la page
/// produite. Le contenu est d'abord ramené à l'origine, tourné, puis mis à l'échelle et centré.
pub fn place_page(media: (f32, f32, f32, f32), rotation: Rotation, target: (f32, f32), fit: Fit) -> Matrix {
    let (x0, y0, w, h) = media;
    let (rw, rh) = rotation.apply_size(w, h);
    let (s, dx, dy) = fit_into(rw, rh, target.0, target.1, fit);
    Matrix::translate(-x0, -y0).then(Matrix::rotate_box(rotation, w, h)).then(Matrix::scale(s)).then(Matrix::translate(dx, dy))
}

/// Rectangle de l'espace affiché (haut-gauche).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    /// Rectangle de deux coins quelconques (glisser dans n'importe quel sens).
    pub fn from_corners(a: (f32, f32), b: (f32, f32)) -> Rect {
        Rect { x: a.0.min(b.0), y: a.1.min(b.1), w: (a.0 - b.0).abs(), h: (a.1 - b.1).abs() }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }

    pub fn translated(&self, dx: f32, dy: f32) -> Rect {
        Rect { x: self.x + dx, y: self.y + dy, ..*self }
    }
}

/// Poignée de redimensionnement : quatre coins et quatre milieux de côté.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

pub const HANDLES: [Handle; 8] = [Handle::TopLeft, Handle::Top, Handle::TopRight, Handle::Right, Handle::BottomRight, Handle::Bottom, Handle::BottomLeft, Handle::Left];

impl Handle {
    /// Position relative dans le rectangle (0 = gauche / haut, 1 = droite / bas).
    pub fn anchor(self) -> (f32, f32) {
        match self {
            Handle::TopLeft => (0.0, 0.0),
            Handle::Top => (0.5, 0.0),
            Handle::TopRight => (1.0, 0.0),
            Handle::Right => (1.0, 0.5),
            Handle::BottomRight => (1.0, 1.0),
            Handle::Bottom => (0.5, 1.0),
            Handle::BottomLeft => (0.0, 1.0),
            Handle::Left => (0.0, 0.5),
        }
    }

    /// Bouge-t-elle le bord gauche / droit / haut / bas ?
    fn moves(self) -> (bool, bool, bool, bool) {
        let (ax, ay) = self.anchor();
        (ax == 0.0, ax == 1.0, ay == 0.0, ay == 1.0)
    }
}

/// Nouveau rectangle quand on tire la poignée `handle` jusqu'au point `p`.
///
/// Le bord opposé reste fixe. `keep_ratio` garde les proportions de départ : pour un coin,
/// le côté le plus agrandi l'emporte ; pour un milieu de côté, l'autre dimension suit et
/// reste centrée. Taille minimale `min` (points).
pub fn resize_rect(orig: Rect, handle: Handle, p: (f32, f32), keep_ratio: bool, min: f32) -> Rect {
    let (ml, mr, mt, mb) = handle.moves();
    let (mut x0, mut y0, mut x1, mut y1) = (orig.x, orig.y, orig.right(), orig.bottom());
    if ml {
        x0 = p.0.min(x1 - min);
    }
    if mr {
        x1 = p.0.max(x0 + min);
    }
    if mt {
        y0 = p.1.min(y1 - min);
    }
    if mb {
        y1 = p.1.max(y0 + min);
    }
    let mut r = Rect::from_corners((x0, y0), (x1, y1));
    if !keep_ratio || orig.w <= 0.0 || orig.h <= 0.0 {
        return r;
    }
    let horizontal = ml || mr;
    let vertical = mt || mb;
    let scale = match (horizontal, vertical) {
        (true, true) => (r.w / orig.w).max(r.h / orig.h),
        (true, false) => r.w / orig.w,
        _ => r.h / orig.h,
    }
    .max(min / orig.w.min(orig.h));
    let (w, h) = (orig.w * scale, orig.h * scale);
    // Position : le bord fixe reste en place ; une dimension non tirée reste centrée.
    r.x = if ml {
        orig.right() - w
    } else if mr {
        orig.x
    } else {
        orig.x + (orig.w - w) / 2.0
    };
    r.y = if mt {
        orig.bottom() - h
    } else if mb {
        orig.y
    } else {
        orig.y + (orig.h - h) / 2.0
    };
    r.w = w;
    r.h = h;
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_free_and_with_ratio() {
        let o = Rect::new(10.0, 10.0, 100.0, 50.0);
        // Coin bas-droite, libre : suit le pointeur.
        assert_eq!(resize_rect(o, Handle::BottomRight, (210.0, 70.0), false, 4.0), Rect::new(10.0, 10.0, 200.0, 60.0));
        // Même geste, proportions gardées : le plus grand agrandissement l'emporte (× 2).
        assert_eq!(resize_rect(o, Handle::BottomRight, (210.0, 70.0), true, 4.0), Rect::new(10.0, 10.0, 200.0, 100.0));
        // Coin haut-gauche : le coin bas-droite reste fixe.
        let r = resize_rect(o, Handle::TopLeft, (60.0, 0.0), true, 4.0);
        assert_eq!((r.right(), r.bottom()), (110.0, 60.0));
        assert!((r.w / r.h - 2.0).abs() < 0.001);
        // Côté droit, libre : seule la largeur change.
        assert_eq!(resize_rect(o, Handle::Right, (60.0, 999.0), false, 4.0), Rect::new(10.0, 10.0, 50.0, 50.0));
        // Côté droit, proportions gardées : la hauteur suit, centrée.
        let r = resize_rect(o, Handle::Right, (210.0, 0.0), true, 4.0);
        assert_eq!((r.w, r.h, r.y), (200.0, 100.0, -15.0));
        // Jamais plus petit que la taille minimale, même en tirant au-delà du bord opposé.
        let r = resize_rect(o, Handle::Left, (500.0, 0.0), false, 4.0);
        assert_eq!((r.w, r.right()), (4.0, 110.0));
    }

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01
    }

    #[test]
    fn rotations_compose() {
        assert_eq!(Rotation::R90.add(Rotation::R270), Rotation::R0);
        assert_eq!(Rotation::R270.clockwise(), Rotation::R0);
        assert_eq!(Rotation::R0.counter_clockwise(), Rotation::R270);
        assert_eq!(Rotation::from_degrees(-90), Rotation::R270);
    }

    /// Le coin haut-gauche d'une page tournée d'un quart de tour horaire passe en haut à droite.
    #[test]
    fn rotate_box_maps_corners() {
        let (w, h) = (100.0, 200.0);
        let m = Matrix::rotate_box(Rotation::R90, w, h);
        assert!(close(m.apply(0.0, h), (h, w)));
        assert!(close(m.apply(0.0, 0.0), (0.0, w)));
        let m = Matrix::rotate_box(Rotation::R270, w, h);
        assert!(close(m.apply(0.0, h), (0.0, 0.0)));
        let m = Matrix::rotate_box(Rotation::R180, w, h);
        assert!(close(m.apply(0.0, 0.0), (w, h)));
    }

    #[test]
    fn place_page_contains_and_centres() {
        // Page A4 paysage (842 × 595) dans un A4 portrait : réduite et centrée verticalement.
        let m = place_page((0.0, 0.0, 842.0, 595.0), Rotation::R0, (595.0, 842.0), Fit::Contain);
        let s = 595.0 / 842.0;
        assert!(close(m.apply(0.0, 0.0), (0.0, (842.0 - 595.0 * s) / 2.0)));
        assert!(close(m.apply(842.0, 595.0), (595.0, (842.0 + 595.0 * s) / 2.0)));
        // Même page tournée d'un quart de tour : elle remplit exactement le portrait.
        let m = place_page((0.0, 0.0, 842.0, 595.0), Rotation::R90, (595.0, 842.0), Fit::Contain);
        assert!(close(m.apply(0.0, 595.0), (595.0, 842.0)));
    }

    #[test]
    fn place_page_removes_media_origin() {
        let m = place_page((10.0, 20.0, 100.0, 100.0), Rotation::R0, (100.0, 100.0), Fit::Actual);
        assert!(close(m.apply(10.0, 20.0), (0.0, 0.0)));
    }

    #[test]
    fn rect_conversions() {
        let r = Rect::from_corners((50.0, 40.0), (10.0, 20.0));
        assert_eq!(r, Rect::new(10.0, 20.0, 40.0, 20.0));
        assert!(r.contains(20.0, 30.0) && !r.contains(5.0, 30.0));
    }
}
