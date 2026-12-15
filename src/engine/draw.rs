//! Dessin dans une page PDF, en coordonnées « affichées » (points, origine en haut à
//! gauche, page telle qu'on la voit).
//!
//! `Canvas` convertit chaque élément vers l'espace PDF de la page : retournement de
//! l'axe vertical, puis rotation propre de la page (/Rotate) et origine de sa boîte. Les
//! éléments ajoutés (texte, formes, images) et les pages de conversion passent tous ici.

use crate::convert::layout::Item;
use crate::fonts::{self, FontKey};
use crate::geometry::{Matrix, Rect, Rotation};
use crate::model::{self, Color, ImageData, Overlay, ShapeKind, Stroke, TextStyle};
use pdfium_render::prelude::*;
use std::collections::HashMap;

/// Polices déjà chargées dans un document de sortie (une seule copie intégrée par police).
#[derive(Default)]
pub struct Fonts {
    tokens: HashMap<(FontKey, bool), PdfFontToken>,
}

impl Fonts {
    /// Police standard si le texte est en WinAnsi, sinon police intégrée au PDF (Liberation,
    /// ou police importée : celle-ci est toujours intégrée).
    fn token(&mut self, doc: &mut PdfDocument<'static>, key: FontKey, text: &str) -> Result<PdfFontToken, PdfiumError> {
        let key = key.resolved();
        let builtin = key.builtin().filter(|_| fonts::is_winansi(text));
        let embedded = builtin.is_none();
        if let Some(t) = self.tokens.get(&(key, embedded)) {
            return Ok(*t);
        }
        let token = if let Some(b) = builtin {
            use fonts::Builtin as B;
            let b = match b {
                B::Helvetica => PdfFontBuiltin::Helvetica,
                B::HelveticaBold => PdfFontBuiltin::HelveticaBold,
                B::HelveticaOblique => PdfFontBuiltin::HelveticaOblique,
                B::HelveticaBoldOblique => PdfFontBuiltin::HelveticaBoldOblique,
                B::Times => PdfFontBuiltin::TimesRoman,
                B::TimesBold => PdfFontBuiltin::TimesBold,
                B::TimesItalic => PdfFontBuiltin::TimesItalic,
                B::TimesBoldItalic => PdfFontBuiltin::TimesBoldItalic,
                B::Courier => PdfFontBuiltin::Courier,
                B::CourierBold => PdfFontBuiltin::CourierBold,
                B::CourierOblique => PdfFontBuiltin::CourierOblique,
                B::CourierBoldOblique => PdfFontBuiltin::CourierBoldOblique,
            };
            doc.fonts_mut().new_built_in(b)
        } else {
            doc.fonts_mut().load_true_type_from_bytes(key.data(), true)?
        };
        self.tokens.insert((key, embedded), token);
        Ok(token)
    }
}

fn pdf_color(c: Color) -> PdfColor {
    let [r, g, b, a] = c.0;
    PdfColor::new(r, g, b, a)
}

/// Page en cours de dessin.
pub struct Canvas<'a> {
    pub doc: &'a mut PdfDocument<'static>,
    pub page: PdfPage<'static>,
    pub fonts: &'a mut Fonts,
    /// Hauteur affichée de la page.
    height: f32,
    /// Espace PDF « droit » (y vers le haut, page vue) → espace utilisateur de la page.
    to_user: Matrix,
}

impl<'a> Canvas<'a> {
    /// `rotation` = rotation propre de la page (/Rotate) ; `origin` = coin bas-gauche de sa boîte.
    pub fn new(doc: &'a mut PdfDocument<'static>, page: PdfPage<'static>, fonts: &'a mut Fonts, rotation: Rotation, origin: (f32, f32)) -> Canvas<'a> {
        let (w, h) = (page.width().value, page.height().value);
        // Inverse de la rotation de la page : rotation opposée sur la boîte vue (w × h).
        let inverse = Rotation::from_degrees(-(rotation.degrees() as i32));
        let to_user = Matrix::rotate_box(inverse, w, h).then(Matrix::translate(origin.0, origin.1));
        Canvas { doc, page, fonts, height: h, to_user }
    }

    /// Matrice : point (x, y) affiché → espace utilisateur, l'objet étant dessiné à l'origine.
    fn at(&self, x: f32, y_from_top: f32) -> Matrix {
        Matrix::translate(x, self.height - y_from_top).then(self.to_user)
    }

    fn place<T>(&self, obj: &mut T, m: Matrix) -> Result<(), PdfiumError>
    where
        T: Transformable,
    {
        obj.apply(m)
    }

    pub fn text(&mut self, x: f32, baseline: f32, text: &str, font: FontKey, size: f32, color: Color) -> Result<(), PdfiumError> {
        if text.trim().is_empty() {
            return Ok(());
        }
        let token = self.fonts.token(self.doc, font, text)?;
        let mut obj = PdfPageTextObject::new(self.doc, text, token, PdfPoints::new(size))?;
        obj.set_fill_color(pdf_color(color))?;
        let m = self.at(x, baseline);
        self.place(&mut obj, m)?;
        self.page.objects_mut().add_text_object(obj)?;
        Ok(())
    }

    /// Texte invisible ajusté au rectangle `rect` (couche de texte d'une page numérisée) :
    /// rien n'est dessiné, mais le texte se sélectionne, se copie et se cherche à l'endroit
    /// exact du mot de l'image. Hauteur de police tirée de la boîte du mot, largeur ajustée
    /// par un étirement horizontal pour que la sélection couvre le mot entier.
    pub fn invisible_text(&mut self, rect: Rect, text: &str) -> Result<(), PdfiumError> {
        if text.trim().is_empty() || rect.w <= 0.0 || rect.h <= 0.0 {
            return Ok(());
        }
        // Boîte d'un mot reconnu ≈ hampes + jambages : corps ≈ 85 % de sa hauteur,
        // ligne de base à 78 % depuis le haut.
        let size = (rect.h * 0.85).max(1.0);
        let token = self.fonts.token(self.doc, FontKey::REGULAR, text)?;
        let mut obj = PdfPageTextObject::new(self.doc, text, token, PdfPoints::new(size))?;
        obj.set_render_mode(PdfPageTextRenderMode::Invisible)?;
        let natural = obj.width().map(|w| w.value).unwrap_or(0.0);
        let sx = if natural > 0.01 { rect.w / natural } else { 1.0 };
        let stretch = Matrix { a: sx, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };
        let m = stretch.then(self.at(rect.x, rect.y + rect.h * 0.78));
        self.place(&mut obj, m)?;
        self.page.objects_mut().add_text_object(obj)?;
        Ok(())
    }

    /// Nombre d'objets de premier niveau de la page (numéros des objets ajoutés ensuite).
    pub fn object_count(&self) -> usize {
        self.page.objects().len()
    }

    /// Rectangle (ou ellipse) en coordonnées affichées.
    pub fn shape(&mut self, rect: Rect, kind: ShapeKind, stroke: Option<Stroke>, fill: Option<Color>, multiply: bool) -> Result<(), PdfiumError> {
        // Dessiné à l'origine (bas-gauche du rectangle), puis placé.
        let r = PdfRect::new_from_values(0.0, 0.0, rect.h, rect.w);
        let (sc, sw) = (stroke.map(|s| pdf_color(s.color)), stroke.map(|s| PdfPoints::new(s.width)));
        let mut obj = match kind {
            ShapeKind::Rectangle => PdfPagePathObject::new_rect(self.doc, r, sc, sw, fill.map(pdf_color))?,
            ShapeKind::Ellipse => PdfPagePathObject::new_ellipse(self.doc, r, sc, sw, fill.map(pdf_color))?,
        };
        if multiply {
            obj.set_blend_mode(PdfPageObjectBlendMode::Multiply)?;
        }
        let m = self.at(rect.x, rect.bottom());
        self.place(&mut obj, m)?;
        self.page.objects_mut().add_path_object(obj)?;
        Ok(())
    }

    /// Ligne brisée (segment ou tracé à main levée).
    pub fn polyline(&mut self, points: &[(f32, f32)], stroke: Stroke) -> Result<(), PdfiumError> {
        let Some(&(x0, y0)) = points.first() else {
            return Ok(());
        };
        let h = self.height;
        let flip = |p: (f32, f32)| (PdfPoints::new(p.0), PdfPoints::new(h - p.1));
        let (sx, sy) = flip((x0, y0));
        let mut obj = PdfPagePathObject::new(self.doc, sx, sy, Some(pdf_color(stroke.color)), Some(PdfPoints::new(stroke.width)), None)?;
        if points.len() == 1 {
            // Un simple clic : petit point visible.
            obj.line_to(PdfPoints::new(x0 + 0.01), sy)?;
        }
        for &p in &points[1..] {
            let (x, y) = flip(p);
            obj.line_to(x, y)?;
        }
        obj.set_line_cap(PdfPageObjectLineCap::Round)?;
        obj.set_line_join(PdfPageObjectLineJoin::Round)?;
        let m = self.to_user;
        self.place(&mut obj, m)?;
        self.page.objects_mut().add_path_object(obj)?;
        Ok(())
    }

    pub fn image(&mut self, rect: Rect, image: &ImageData, compression: Option<model::Compression>) -> Result<(), PdfiumError> {
        // Compressée sur demande : réduite et réencodée en JPEG (voir `ImageData::compressed_jpeg`).
        // Sinon l'original : un JPEG est gardé tel quel, le reste est écrit sans perte.
        let jpeg = compression.and_then(|c| image.compressed_jpeg(rect.w, rect.h, c));
        let mut obj = if let Some(bytes) = jpeg {
            PdfPageImageObject::new_from_jpeg_reader(self.doc, std::io::Cursor::new(bytes))?
        } else if image.is_jpeg {
            PdfPageImageObject::new_from_jpeg_reader(self.doc, std::io::Cursor::new(image.encoded.clone()))?
        } else {
            // Pleine résolution, décodée maintenant puis libérée ; sans transparence, RVB
            // (une couche de moins en mémoire et dans le fichier).
            let full = image.decode_full().map_err(|e| {
                log::warn!("Image illisible à l'enregistrement : {e}");
                PdfiumError::ImageError
            })?;
            let full = if image.has_alpha { full } else { image::DynamicImage::ImageRgb8(full.to_rgb8()) };
            PdfPageImageObject::new(self.doc, &full)?
        };
        // Un objet image occupe le carré unité : mis à l'échelle puis placé.
        let m = Matrix { a: rect.w, b: 0.0, c: 0.0, d: rect.h, e: 0.0, f: 0.0 }.then(self.at(rect.x, rect.bottom()));
        self.place(&mut obj, m)?;
        self.page.objects_mut().add_image_object(obj)?;
        Ok(())
    }

    /// Bloc de texte mis en page dans son rectangle.
    pub fn text_box(&mut self, rect: Rect, text: &str, style: &TextStyle) -> Result<(), PdfiumError> {
        for line in model::layout_text_box(text, style, rect.w) {
            self.text(rect.x + line.x, rect.y + line.baseline, &line.text, style.font, style.size, style.color)?;
        }
        Ok(())
    }

    /// Zone de texte riche : même mise en page que l'éditeur (`richtext::layout`).
    pub fn rich_text(&mut self, rect: Rect, text: &crate::richtext::RichText) -> Result<(), PdfiumError> {
        let layout = crate::richtext::layout(text, rect.w);
        for line in &layout.lines {
            let baseline = rect.y + line.baseline;
            for piece in line.marker.iter().chain(&line.pieces) {
                let s = piece.style;
                self.text(rect.x + piece.x, baseline, &piece.text, s.font, s.size, s.color)?;
                if s.underline && !piece.text.trim().is_empty() {
                    let w = fonts::text_width(s.font, s.size, piece.text.trim_end());
                    let y = baseline + s.size * 0.12;
                    let x = rect.x + piece.x;
                    self.polyline(&[(x, y), (x + w, y)], Stroke { color: s.color, width: (s.size / 16.0).max(0.5) })?;
                }
            }
        }
        Ok(())
    }

    pub fn overlay(&mut self, o: &Overlay) -> Result<(), PdfiumError> {
        match o {
            Overlay::Text { rect, text } => self.rich_text(*rect, text),
            Overlay::Image { rect, image, compression, .. } => self.image(*rect, image, *compression),
            Overlay::Shape { rect, kind, stroke, fill } => self.shape(*rect, *kind, *stroke, *fill, false),
            Overlay::Line { a, b, stroke } => self.polyline(&[*a, *b], *stroke),
            Overlay::Highlight { rect, color } => self.shape(*rect, ShapeKind::Rectangle, None, Some(*color), true),
            Overlay::Whiteout { rect } => self.shape(*rect, ShapeKind::Rectangle, None, Some(Color::WHITE), false),
            Overlay::Ink { points, stroke } => self.polyline(points, *stroke),
        }
    }

    pub fn item(&mut self, item: &Item) -> Result<(), PdfiumError> {
        match item {
            Item::Text { x, baseline, text, font, size, color } => self.text(*x, *baseline, text, *font, *size, *color),
            Item::Line { from, to, width, color } => self.polyline(&[*from, *to], Stroke { color: *color, width: *width }),
            Item::Fill { rect, color } => self.shape(*rect, ShapeKind::Rectangle, None, Some(*color), false),
            Item::Image { rect, image } => self.image(*rect, image, None),
        }
    }

    /// Termine la page : le contenu est régénéré une seule fois.
    pub fn finish(mut self) -> Result<(), PdfiumError> {
        self.page.regenerate_content()
    }
}

/// Objets PDF qui acceptent une matrice (les types concrets de pdfium-render).
pub trait Transformable {
    fn apply(&mut self, m: Matrix) -> Result<(), PdfiumError>;
}

macro_rules! transformable {
    ($($t:ty),*) => {$(
        impl Transformable for $t {
            fn apply(&mut self, m: Matrix) -> Result<(), PdfiumError> {
                self.transform(m.a, m.b, m.c, m.d, m.e, m.f)
            }
        }
    )*};
}

transformable!(PdfPageTextObject<'static>, PdfPagePathObject<'static>, PdfPageImageObject<'static>, PdfPageObject<'static>);

/// Rotation pdfium → rotation du modèle.
pub fn rotation_of(r: PdfPageRenderRotation) -> Rotation {
    match r {
        PdfPageRenderRotation::None => Rotation::R0,
        PdfPageRenderRotation::Degrees90 => Rotation::R90,
        PdfPageRenderRotation::Degrees180 => Rotation::R180,
        PdfPageRenderRotation::Degrees270 => Rotation::R270,
    }
}

pub fn pdfium_rotation(r: Rotation) -> PdfPageRenderRotation {
    match r {
        Rotation::R0 => PdfPageRenderRotation::None,
        Rotation::R90 => PdfPageRenderRotation::Degrees90,
        Rotation::R180 => PdfPageRenderRotation::Degrees180,
        Rotation::R270 => PdfPageRenderRotation::Degrees270,
    }
}

/// Boîte visible d'une page (CropBox, sinon MediaBox) : (x0, y0, largeur, hauteur), non tournée.
pub fn visible_box(page: &PdfPage) -> (f32, f32, f32, f32) {
    let b = page.boundaries();
    let rect = b.crop().or_else(|_| b.media()).map(|bx| bx.bounds);
    match rect {
        Ok(r) => (r.left().value, r.bottom().value, r.width().value, r.height().value),
        Err(_) => {
            let rot = page.rotation().map(rotation_of).unwrap_or_default();
            let (w, h) = rot.apply_size(page.width().value, page.height().value);
            (0.0, 0.0, w, h)
        }
    }
}
