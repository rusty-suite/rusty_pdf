//! Formats de papier : tailles normalisées (ISO 216, formats nord-américains), format
//! personnalisé, orientation et reconnaissance du format d'une page existante.
//!
//! Toutes les tailles internes sont en points PDF (1/72 de pouce), l'unité native des PDF.

use serde::{Deserialize, Serialize};

/// Points PDF par millimètre.
pub const PT_PER_MM: f32 = 72.0 / 25.4;

pub fn mm_to_pt(mm: f32) -> f32 {
    mm * PT_PER_MM
}

pub fn pt_to_mm(pt: f32) -> f32 {
    pt / PT_PER_MM
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Orientation {
    #[default]
    Portrait,
    Landscape,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub enum Paper {
    A3,
    #[default]
    A4,
    A5,
    A6,
    Letter,
    Legal,
    Tabloid,
    /// Largeur et hauteur en millimètres (portrait : largeur ≤ hauteur conseillé).
    Custom {
        w_mm: f32,
        h_mm: f32,
    },
}

/// Formats proposés dans les listes (le format personnalisé est ajouté par l'interface).
pub const STANDARD: [Paper; 7] = [Paper::A4, Paper::A3, Paper::A5, Paper::A6, Paper::Letter, Paper::Legal, Paper::Tabloid];

/// Écart toléré pour reconnaître un format (les PDF arrondissent souvent au point près).
const DETECT_TOLERANCE_MM: f32 = 3.0;

impl Paper {
    /// Taille en millimètres, en portrait.
    pub fn size_mm(self) -> (f32, f32) {
        match self {
            Paper::A3 => (297.0, 420.0),
            Paper::A4 => (210.0, 297.0),
            Paper::A5 => (148.0, 210.0),
            Paper::A6 => (105.0, 148.0),
            Paper::Letter => (215.9, 279.4),
            Paper::Legal => (215.9, 355.6),
            Paper::Tabloid => (279.4, 431.8),
            Paper::Custom { w_mm, h_mm } => (w_mm, h_mm),
        }
    }

    /// Taille en points dans l'orientation demandée.
    pub fn size_pt(self, orientation: Orientation) -> (f32, f32) {
        let (w, h) = self.size_mm();
        let (w, h) = (mm_to_pt(w), mm_to_pt(h));
        let (short, long) = (w.min(h), w.max(h));
        match orientation {
            Orientation::Portrait => (short, long),
            Orientation::Landscape => (long, short),
        }
    }

    /// Nom court affiché (« A4 », « Letter »…) ; le format personnalisé affiche ses cotes.
    pub fn label(self) -> String {
        match self {
            Paper::A3 => "A3".into(),
            Paper::A4 => "A4".into(),
            Paper::A5 => "A5".into(),
            Paper::A6 => "A6".into(),
            Paper::Letter => "Letter".into(),
            Paper::Legal => "Legal".into(),
            Paper::Tabloid => "Tabloid".into(),
            Paper::Custom { w_mm, h_mm } => format!("{w_mm:.0} × {h_mm:.0} mm"),
        }
    }

    /// Format normalisé d'une page de `w` × `h` points, avec son orientation.
    pub fn detect(w: f32, h: f32) -> Option<(Paper, Orientation)> {
        let (wm, hm) = (pt_to_mm(w), pt_to_mm(h));
        let orientation = if wm > hm { Orientation::Landscape } else { Orientation::Portrait };
        let (short, long) = (wm.min(hm), wm.max(hm));
        STANDARD
            .iter()
            .copied()
            .find(|p| {
                let (a, b) = p.size_mm();
                (a - short).abs() <= DETECT_TOLERANCE_MM && (b - long).abs() <= DETECT_TOLERANCE_MM
            })
            .map(|p| (p, orientation))
    }

    /// Description d'une taille de page : « A4 portrait » ou « 120 × 80 mm ».
    pub fn describe(w: f32, h: f32, portrait: &str, landscape: &str) -> String {
        match Paper::detect(w, h) {
            Some((p, o)) => format!("{} {}", p.label(), if o == Orientation::Portrait { portrait } else { landscape }),
            None => format!("{:.0} × {:.0} mm", pt_to_mm(w), pt_to_mm(h)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a4_in_points() {
        let (w, h) = Paper::A4.size_pt(Orientation::Portrait);
        assert!((w - 595.28).abs() < 0.05 && (h - 841.89).abs() < 0.05);
        let (w, h) = Paper::A4.size_pt(Orientation::Landscape);
        assert!(w > h);
    }

    #[test]
    fn detects_formats_and_orientation() {
        assert_eq!(Paper::detect(595.0, 842.0), Some((Paper::A4, Orientation::Portrait)));
        assert_eq!(Paper::detect(842.0, 595.0), Some((Paper::A4, Orientation::Landscape)));
        assert_eq!(Paper::detect(612.0, 792.0), Some((Paper::Letter, Orientation::Portrait)));
        assert_eq!(Paper::detect(300.0, 300.0), None);
    }

    #[test]
    fn custom_orientation_is_normalised() {
        let p = Paper::Custom { w_mm: 200.0, h_mm: 100.0 };
        let (w, h) = p.size_pt(Orientation::Portrait);
        assert!(w < h);
    }
}
