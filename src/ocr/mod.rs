//! Reconnaissance de texte (OCR) dans une image de page : mots et lignes, positions en
//! fractions de l'image (origine en haut à gauche, comme le reste de l'interface).
//!
//! Sert à deux choses :
//! - rendre le texte d'un PDF « image » (numérisation) sélectionnable : une couche de
//!   texte invisible est posée exactement sur les mots (`engine::add_text_layer`) ;
//! - lire le texte contenu dans les images pour l'analyse des injections de prompt.
//!
//! Le moteur dépend du système : sous Windows, l'OCR intégré (Windows.Media.Ocr, aucune
//! installation, aucun programme lancé) ; ailleurs, `recognize` répond `UNAVAILABLE`
//! tant qu'aucun moteur n'y est branché (point d'extension : un module par système).

#[cfg(windows)]
mod winrt;

/// Clé de langue renvoyée quand aucun moteur n'est disponible sur ce système.
pub const UNAVAILABLE: &str = "ocr_unavailable";

/// Mot reconnu ; `rect` = [x, y, largeur, hauteur] en fractions de l'image.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub rect: [f32; 4],
}

/// Ligne reconnue : ses mots, dans l'ordre de lecture.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub words: Vec<Word>,
}

impl Line {
    /// Texte de la ligne, mots séparés par une espace.
    pub fn text(&self) -> String {
        self.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    /// Rectangle englobant (fractions de l'image).
    pub fn rect(&self) -> [f32; 4] {
        bounds(self.words.iter().map(|w| w.rect))
    }
}

/// Rectangle englobant d'une suite de rectangles [x, y, l, h] (vide : tout à zéro).
pub fn bounds(rects: impl Iterator<Item = [f32; 4]>) -> [f32; 4] {
    let mut b: Option<[f32; 4]> = None;
    for r in rects {
        b = Some(match b {
            None => r,
            Some(a) => {
                let (x0, y0) = (a[0].min(r[0]), a[1].min(r[1]));
                let (x1, y1) = ((a[0] + a[2]).max(r[0] + r[2]), (a[1] + a[3]).max(r[1] + r[3]));
                [x0, y0, x1 - x0, y1 - y0]
            }
        });
    }
    b.unwrap_or_default()
}

/// Un moteur d'OCR est-il disponible sur ce système ?
pub fn available() -> bool {
    #[cfg(windows)]
    {
        winrt::available()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Plus grand côté d'image accepté par le moteur (au-delà, l'image est réduite avant).
pub fn max_dimension() -> u32 {
    #[cfg(windows)]
    {
        winrt::max_dimension()
    }
    #[cfg(not(windows))]
    {
        4096
    }
}

/// Reconnaît le texte d'une image RVBA. Appel bloquant : à faire hors du fil d'affichage.
pub fn recognize(image: &image::RgbaImage) -> Result<Vec<Line>, String> {
    if image.width() == 0 || image.height() == 0 {
        return Ok(vec![]);
    }
    #[cfg(windows)]
    {
        winrt::recognize(image)
    }
    #[cfg(not(windows))]
    {
        Err(UNAVAILABLE.into())
    }
}

/// Page rendue par le moteur (egui) → image à reconnaître.
pub fn from_color_image(c: &egui::ColorImage) -> image::RgbaImage {
    let raw: Vec<u8> = c.pixels.iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
    image::RgbaImage::from_raw(c.size[0] as u32, c.size[1] as u32, raw).unwrap_or_default()
}

/// Image aux contrastes étirés (niveaux de gris, du plus sombre au plus clair) : révèle un
/// texte très pâle, écrit presque de la couleur du fond, pour l'analyse des injections.
pub fn stretch_contrast(image: &image::RgbaImage) -> image::RgbaImage {
    let luma = |p: &image::Rgba<u8>| (u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000;
    // Histogramme : bornes à 1 % et 99 % pour ignorer quelques pixels extrêmes isolés.
    let mut hist = [0u32; 256];
    for p in image.pixels() {
        hist[luma(p) as usize] += 1;
    }
    let total: u32 = hist.iter().sum();
    let cut = total / 100;
    let (mut lo, mut acc) = (0usize, 0u32);
    while lo < 255 && acc + hist[lo] <= cut {
        acc += hist[lo];
        lo += 1;
    }
    let (mut hi, mut acc) = (255usize, 0u32);
    while hi > lo && acc + hist[hi] <= cut {
        acc += hist[hi];
        hi -= 1;
    }
    let span = (hi - lo).max(1) as u32;
    let mut out = image::RgbaImage::new(image.width(), image.height());
    for (o, p) in out.pixels_mut().zip(image.pixels()) {
        let v = ((luma(p).saturating_sub(lo as u32)) * 255 / span).min(255) as u8;
        *o = image::Rgba([v, v, v, 255]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_text_and_bounds() {
        let l = Line { words: vec![Word { text: "Hello".into(), rect: [0.1, 0.2, 0.1, 0.05] }, Word { text: "world".into(), rect: [0.25, 0.19, 0.1, 0.06] }] };
        assert_eq!(l.text(), "Hello world");
        let r = l.rect();
        assert!((r[0] - 0.1).abs() < 1e-6 && (r[1] - 0.19).abs() < 1e-6);
        assert!((r[0] + r[2] - 0.35).abs() < 1e-6 && (r[1] + r[3] - 0.25).abs() < 1e-6);
        assert_eq!(bounds(std::iter::empty()), [0.0; 4]);
    }

    #[test]
    fn contrast_stretch_reveals_faint_text() {
        // Fond 250, « texte » 240 : presque invisible ; après étirement, l'écart est maximal.
        let mut img = image::RgbaImage::from_pixel(20, 20, image::Rgba([250, 250, 250, 255]));
        for x in 5..15 {
            img.put_pixel(x, 10, image::Rgba([240, 240, 240, 255]));
        }
        let out = stretch_contrast(&img);
        assert_eq!(out.get_pixel(0, 0)[0], 255);
        assert_eq!(out.get_pixel(7, 10)[0], 0);
    }

    #[test]
    fn empty_image_gives_nothing() {
        assert_eq!(recognize(&image::RgbaImage::new(0, 0)).unwrap(), vec![]);
    }
}
