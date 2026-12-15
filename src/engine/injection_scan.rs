//! Collecte des textes d'un document pour l'analyse des injections de prompt
//! (`crate::injection`) : texte des pages avec la raison pour laquelle il serait caché,
//! propriétés du document, annotations, signets, et liste des images à lire par OCR.
//!
//! Lecture seule : rien n'est modifié dans le document.

use super::content::{scale_of, to_page_rect, walk};
use super::ocr_layer::is_invisible;
use super::text::ViewMap;
use crate::injection::{Hidden, Origin, Snippet};
use pdfium_render::prelude::*;

/// Corps en dessous duquel un texte est illisible à l'œil (points).
const TINY: f32 = 2.0;
/// Luminance (0-255) au-dessus de laquelle un texte est « blanc ».
const BLANK_LUMA: u32 = 240;
/// Part minimale de la page couverte par une image pour qu'elle soit lue par OCR.
const MIN_IMAGE_COVER: f32 = 0.01;

/// Image d'une page à lire par OCR : page, numéro d'objet, rectangle (fractions vue).
#[derive(Clone, Debug, PartialEq)]
pub struct ImageRef {
    pub page: u16,
    pub object: u32,
    pub rect: [f32; 4],
}

/// Résultat de la collecte.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Collected {
    pub snippets: Vec<Snippet>,
    pub images: Vec<ImageRef>,
}

/// Rectangles (espace de la page) qui se chevauchent ?
fn overlaps(a: &PdfRect, b: &PdfRect) -> bool {
    a.left().value < b.right().value && b.left().value < a.right().value && a.bottom().value < b.top().value && b.bottom().value < a.top().value
}

fn union(a: Option<[f32; 4]>, r: [f32; 4]) -> [f32; 4] {
    crate::ocr::bounds(a.into_iter().chain(std::iter::once(r)))
}

/// Origine d'un objet de texte : visible, ou caché et pourquoi.
fn classify(t: &PdfPageTextObject, object: &PdfPageObject, rect: &PdfRect, size: f32, page_box: &PdfRect, images: &[PdfRect]) -> Origin {
    if is_invisible(t) {
        // Texte invisible posé sur une image : couche de texte d'une numérisation.
        return if images.iter().any(|i| overlaps(i, rect)) { Origin::ScanLayer } else { Origin::HiddenText(Hidden::Invisible) };
    }
    if !overlaps(rect, page_box) {
        return Origin::HiddenText(Hidden::OffPage);
    }
    if size < TINY {
        return Origin::HiddenText(Hidden::Tiny);
    }
    let c = object.fill_color().unwrap_or(PdfColor::BLACK);
    let luma = (u32::from(c.red()) * 299 + u32::from(c.green()) * 587 + u32::from(c.blue()) * 114) / 1000;
    if c.alpha() == 0 || luma >= BLANK_LUMA {
        return Origin::HiddenText(Hidden::Blank);
    }
    Origin::Text
}

/// Textes de toutes les pages, propriétés, annotations et signets ; images à lire.
pub fn collect(doc: &PdfDocument) -> Collected {
    let mut out = Collected::default();
    for tag in doc.metadata().iter() {
        let value = tag.value().trim();
        if !value.is_empty() {
            out.snippets.push(Snippet { page: None, origin: Origin::Metadata(format!("{:?}", tag.tag_type())), text: value.to_string(), rect: None });
        }
    }
    for b in doc.bookmarks().iter() {
        if let Some(title) = b.title().filter(|t| !t.trim().is_empty()) {
            out.snippets.push(Snippet { page: None, origin: Origin::Bookmark, text: title, rect: None });
        }
    }
    for (index, page) in doc.pages().iter().enumerate() {
        let index = index as u16;
        let map = ViewMap::of(&page);
        let b = super::draw::visible_box(&page);
        let page_box = PdfRect::new_from_values(b.1, b.0, b.1 + b.3, b.0 + b.2);
        let area = (b.2 * b.3).max(1.0);
        // 1. Images (rectangles, pour reconnaître une couche de texte de numérisation).
        let mut images = Vec::new();
        walk(&page, &mut |id, object, to_page| {
            if object.as_image_object().is_none() {
                return;
            }
            let Ok(bounds) = object.bounds().map(|q| q.to_rect()) else { return };
            let r = to_page_rect(&bounds, to_page);
            if r.width().value * r.height().value / area >= MIN_IMAGE_COVER {
                out.images.push(ImageRef { page: index, object: id, rect: map.rect(&r) });
            }
            images.push(r);
        });
        // 2. Textes regroupés par origine (une formule coupée en plusieurs objets reste
        //    entière), dans l'ordre de la page.
        let mut groups: Vec<(Origin, String, Option<[f32; 4]>)> = Vec::new();
        walk(&page, &mut |_, object, to_page| {
            let Some(t) = object.as_text_object() else { return };
            let text = t.text();
            if text.trim().is_empty() {
                return;
            }
            let Ok(bounds) = object.bounds().map(|q| q.to_rect()) else { return };
            let r = to_page_rect(&bounds, to_page);
            let size = t.scaled_font_size().value * scale_of(to_page);
            let origin = classify(t, object, &r, size, &page_box, &images);
            let view = map.rect(&r);
            match groups.iter_mut().find(|g| g.0 == origin) {
                Some(g) => {
                    g.1.push(' ');
                    g.1.push_str(&text);
                    g.2 = Some(union(g.2, view));
                }
                None => groups.push((origin, text, Some(view))),
            }
        });
        for (origin, text, rect) in groups {
            out.snippets.push(Snippet { page: Some(index), origin, text, rect });
        }
        // 3. Notes et champs des annotations.
        for a in page.annotations().iter() {
            if let Some(text) = a.contents().filter(|t| !t.trim().is_empty()) {
                let rect = a.bounds().ok().map(|r| map.rect(&r));
                out.snippets.push(Snippet { page: Some(index), origin: Origin::Annotation, text, rect });
            }
        }
    }
    out
}
