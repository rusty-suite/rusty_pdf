//! Production des PDF : projet (pages + éléments ajoutés), conversions, annotation récursive.
//!
//! Tout se passe sur le fil du moteur, qui possède PDFium et les documents ouverts.

use super::draw::{self, Canvas, Fonts};
use crate::convert::layout::{self, PageItems};
use crate::convert::{self, ConvertOptions, InputKind};
use crate::geometry::{self, Rect, Rotation};
use crate::model::{ImageData, PageSource, Project, ShapeKind, SourceId, Stroke};
use crate::paper::{mm_to_pt, Orientation};
use crate::stamp::{self, StampOptions};
use pdfium_render::prelude::*;
use std::collections::HashMap;
use std::path::Path;

pub type Docs = HashMap<SourceId, PdfDocument<'static>>;

fn err(e: PdfiumError) -> String {
    e.to_string()
}

/// Taille de page pdfium.
fn paper(w: f32, h: f32) -> PdfPagePaperSize {
    PdfPagePaperSize::Custom(PdfPoints::new(w), PdfPoints::new(h))
}

/// Assemble le projet dans un nouveau document.
pub fn compose(pdfium: &'static Pdfium, docs: &Docs, project: &Project) -> Result<PdfDocument<'static>, String> {
    let mut out = pdfium.create_new_pdf().map_err(err)?;
    let mut fonts = Fonts::default();
    for page_ref in &project.pages {
        let at = out.pages().len();
        let (page, rotation, origin) = match page_ref.source {
            PageSource::Blank => {
                let (w, h) = page_ref.size.unwrap_or((595.0, 842.0));
                (out.pages_mut().create_page_at_end(paper(w, h)).map_err(err)?, Rotation::R0, (0.0, 0.0))
            }
            PageSource::Pdf { src, index } => {
                let doc = docs.get(&src).ok_or("document source fermé")?;
                let file_rot = doc.pages().get(index as i32).map_err(err)?.rotation().map(draw::rotation_of).unwrap_or_default();
                let total = file_rot.add(page_ref.rotation);
                out.pages_mut().copy_page_from_document(doc, index as i32, at).map_err(err)?;
                if !page_ref.hidden.is_empty() {
                    // Objets d'origine modifiés : retirés de la copie (remplacés par les
                    // éléments ajoutés). Page rouverte ensuite, comme après toute transformation.
                    let mut copy = out.pages().get(at).map_err(err)?;
                    super::content::remove_hidden(&mut copy, &page_ref.hidden).map_err(err)?;
                }
                let mut page = out.pages().get(at).map_err(err)?;
                match page_ref.size {
                    // Format imposé : tout le contenu est tourné, réduit et centré dans le
                    // nouveau format (la rotation est « cuite » dans le contenu), puis les
                    // boîtes de la page prennent la taille du format.
                    Some((w, h)) => {
                        let media = draw::visible_box(&page);
                        let m = geometry::place_page(media, total, (w, h), page_ref.fit);
                        page.set_rotation(PdfPageRenderRotation::None);
                        let target = PdfRect::new_from_values(0.0, 0.0, h, w);
                        page.transform_with_clip(m.a, m.b, m.c, m.d, m.e, m.f, target).map_err(err)?;
                        // pdfium-render 0.9.6 recharge la page après cette transformation
                        // (nouveau handle) mais ses sous-objets (boîtes, objets) gardent
                        // l'ancien : la page est donc rouverte avant d'y toucher encore.
                        drop(page);
                        let mut page = out.pages().get(at).map_err(err)?;
                        page.boundaries_mut().set_media(target).map_err(err)?;
                        page.boundaries_mut().set_crop(target).map_err(err)?;
                        (page, Rotation::R0, (0.0, 0.0))
                    }
                    // Taille d'origine : la page est gardée telle quelle (liens, formulaires,
                    // annotations), seule sa rotation change.
                    None => {
                        if page_ref.rotation != Rotation::R0 {
                            page.set_rotation(draw::pdfium_rotation(total));
                        }
                        let b = draw::visible_box(&page);
                        (page, total, (b.0, b.1))
                    }
                }
            }
        };
        let mut canvas = Canvas::new(&mut out, page, &mut fonts, rotation, origin);
        for o in &page_ref.overlays {
            canvas.overlay(o).map_err(err)?;
        }
        canvas.finish().map_err(err)?;
    }
    Ok(out)
}

/// Pages mises en page (Markdown / texte) → document.
pub fn write_layout(pdfium: &'static Pdfium, pages: &[PageItems], size: (f32, f32)) -> Result<PdfDocument<'static>, String> {
    let mut out = pdfium.create_new_pdf().map_err(err)?;
    let mut fonts = Fonts::default();
    for items in pages {
        let page = out.pages_mut().create_page_at_end(paper(size.0, size.1)).map_err(err)?;
        let mut canvas = Canvas::new(&mut out, page, &mut fonts, Rotation::R0, (0.0, 0.0));
        for item in items {
            canvas.item(item).map_err(err)?;
        }
        canvas.finish().map_err(err)?;
    }
    Ok(out)
}

/// Images → une page par image.
pub fn write_images(pdfium: &'static Pdfium, paths: &[std::path::PathBuf], o: &ConvertOptions) -> Result<PdfDocument<'static>, String> {
    let mut out = pdfium.create_new_pdf().map_err(err)?;
    let mut fonts = Fonts::default();
    for path in paths {
        let bytes = std::fs::read(path).map_err(|e| format!("{} : {e}", path.display()))?;
        let img = ImageData::from_bytes(bytes).map_err(|e| format!("{} : {e}", path.display()))?;
        // Taille naturelle à 96 ppp.
        let (iw, ih) = (img.width as f32 * 0.75, img.height as f32 * 0.75);
        let (page_size, rect) = if o.image_on_paper {
            // Orientation suivie automatiquement : une image en largeur va sur une page en largeur.
            let orientation = if iw > ih { Orientation::Landscape } else { o.orientation };
            let (pw, ph) = o.paper.size_pt(orientation);
            let m = mm_to_pt(o.margin_mm.clamp(0.0, 80.0));
            let (s, dx, dy) = geometry::fit_into(iw, ih, pw - 2.0 * m, ph - 2.0 * m, o.image_fit);
            ((pw, ph), Rect::new(m + dx, m + dy, iw * s, ih * s))
        } else {
            ((iw, ih), Rect::new(0.0, 0.0, iw, ih))
        };
        let page = out.pages_mut().create_page_at_end(paper(page_size.0, page_size.1)).map_err(err)?;
        let mut canvas = Canvas::new(&mut out, page, &mut fonts, Rotation::R0, (0.0, 0.0));
        canvas.image(rect, &img, None).map_err(err)?;
        canvas.finish().map_err(err)?;
    }
    Ok(out)
}

/// Page `index` de `doc` remise en page au format `size` (points), texte réadapté (voir
/// `crate::reflow`) : octets d'un PDF d'une ou plusieurs pages. `no_text` si la page n'a
/// aucun texte lisible (page scannée).
pub fn reflow_page(pdfium: &'static Pdfium, doc: &PdfDocument, index: u16, size: (f32, f32)) -> Result<Vec<u8>, String> {
    use super::content::{self, ContentKind};
    use crate::reflow::{self, Piece};
    let page = doc.pages().get(index as i32).map_err(err)?;
    // Taille de la page vue : les rectangles du contenu en sont des fractions.
    let (pw, ph) = (page.width().value, page.height().value);
    drop(page);
    let items = content::page_content(doc, index).map_err(err)?;
    // Images de la page écrites à part le temps de la mise en page (la conversion les lit
    // depuis un fichier), effacées ensuite.
    let dir = std::env::temp_dir().join(format!("rusty_pdf_reflow_{}_{index}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let mut pieces = Vec::new();
    for (n, it) in items.iter().enumerate() {
        let [l, t, w, h] = it.rect;
        match &it.kind {
            ContentKind::Text { text, size, serif, mono, bold, italic, .. } => pieces.push(Piece::Text {
                x: l * pw,
                top: t * ph,
                right: (l + w) * pw,
                bottom: (t + h) * ph,
                text: text.clone(),
                size: *size,
                bold: *bold,
                italic: *italic,
                serif: *serif,
                mono: *mono,
            }),
            ContentKind::Image => {
                let Some(&object) = it.objects.first() else { continue };
                if let Ok(png) = content::object_image(doc, index, object) {
                    let path = dir.join(format!("image_{n}.png"));
                    if std::fs::write(&path, png).is_ok() {
                        pieces.push(Piece::Image { top: t * ph, path });
                    }
                }
            }
        }
    }
    let result = (|| {
        if !pieces.iter().any(|p| matches!(p, Piece::Text { text, .. } if !text.trim().is_empty())) {
            return Err("no_text".to_string());
        }
        let margin = pieces.iter().filter_map(|p| if let Piece::Text { x, .. } = p { Some(*x) } else { None }).fold(f32::MAX, f32::min);
        let options = reflow::options(&pieces, size, margin);
        let blocks = reflow::blocks(pieces, pw);
        let pages = layout::layout(&blocks, options);
        write_layout(pdfium, &pages, size)?.save_to_bytes().map_err(err)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Convertit un fichier (Markdown, texte, image, bureautique) en octets PDF.
pub fn convert_file(pdfium: &'static Pdfium, path: &Path, o: &ConvertOptions) -> Result<Vec<u8>, String> {
    match convert::kind_of(path) {
        InputKind::Pdf => std::fs::read(path).map_err(|e| e.to_string()),
        InputKind::Markdown | InputKind::Text => {
            let blocks = convert::blocks_for(path).map_err(|e| e.to_string())?;
            let lo = o.layout();
            let pages = layout::layout(&blocks, lo);
            write_layout(pdfium, &pages, lo.page)?.save_to_bytes().map_err(err)
        }
        InputKind::Image => write_images(pdfium, &[path.to_path_buf()], o)?.save_to_bytes().map_err(err),
        InputKind::Office => {
            let soffice = convert::office::find_soffice().ok_or("office_missing")?;
            convert::office::convert(&soffice, path)
        }
        InputKind::Unsupported => Err("unsupported".into()),
    }
}

/// Résultat de l'annotation d'un fichier.
pub fn stamp_file(pdfium: &'static Pdfium, input: &Path, output: &Path, o: &StampOptions, now: chrono::DateTime<chrono::Local>) -> Result<usize, String> {
    let bytes = std::fs::read(input).map_err(|e| e.to_string())?;
    let mut doc = pdfium.load_pdf_from_byte_vec(bytes, None).map_err(err)?;
    let count = doc.pages().len() as usize;
    let file = input.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut fonts = Fonts::default();
    let mut stamped = 0;
    for i in 0..count {
        if !o.scope.includes(i, count) {
            continue;
        }
        let page = doc.pages().get(i as i32).map_err(err)?;
        let rotation = page.rotation().map(draw::rotation_of).unwrap_or_default();
        let b = draw::visible_box(&page);
        let size = (page.width().value, page.height().value);
        let text = stamp::expand(&o.template, &stamp::Vars { now, file: &file, page: i + 1, pages: count });
        let content = stamp::text_box(&text, &o.style);
        let rect = stamp::place(o.anchor, o.offset_mm, size, content);
        let mut canvas = Canvas::new(&mut doc, page, &mut fonts, rotation, (b.0, b.1));
        if let Some(bg) = o.background {
            canvas.shape(rect, ShapeKind::Rectangle, None, Some(bg), false).map_err(err)?;
        }
        if o.frame {
            let stroke = Stroke { color: o.style.color, width: (o.style.size / 12.0).max(0.8) };
            canvas.shape(rect, ShapeKind::Rectangle, Some(stroke), None, false).map_err(err)?;
        }
        let inner = Rect::new(rect.x + stamp::PADDING, rect.y + stamp::PADDING, content.0 + 1.0, content.1);
        canvas.text_box(inner, &text, &o.style).map_err(err)?;
        canvas.finish().map_err(err)?;
        stamped += 1;
    }
    let data = doc.save_to_bytes().map_err(err)?;
    drop(doc);
    write_atomic(output, &data)?;
    Ok(stamped)
}

/// Écrit un fichier sans jamais laisser de version tronquée (fichier temporaire + renommage).
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("pdf.part");
    std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Aperçu d'un tampon : page vierge du format donné avec le texte, pour l'interface.
pub fn stamp_preview(o: &StampOptions, page: (f32, f32)) -> (Rect, String) {
    let now = chrono::Local::now();
    let text = stamp::expand(&o.template, &stamp::Vars { now, file: "document", page: 1, pages: 1 });
    let content = stamp::text_box(&text, &o.style);
    (stamp::place(o.anchor, o.offset_mm, page, content), text)
}
