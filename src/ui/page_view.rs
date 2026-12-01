//! Dessin d'une page du modèle à l'écran : rendu PDFium + éléments ajoutés.
//!
//! L'aperçu suit exactement les règles du PDF produit : même placement d'une page dans
//! un autre format (`geometry::fit_into`), même découpage du texte
//! (`model::layout_text_box`), mêmes polices (Liberation).

use super::thumbs::Thumbs;
use crate::engine::Engine;
use crate::fonts;
use crate::geometry::{self, Rect};
use crate::model::{Overlay, PageRef, PageSource, ShapeKind, SourceInfo};
use egui::{Color32, Painter, Pos2, Stroke, Vec2};

/// Page placée à l'écran : rectangle et échelle (pixels écran par point PDF).
#[derive(Clone, Copy, Debug)]
pub struct PageGeom {
    pub rect: egui::Rect,
    pub scale: f32,
}

impl PageGeom {
    pub fn new(origin: Pos2, size_pt: (f32, f32), scale: f32) -> PageGeom {
        PageGeom { rect: egui::Rect::from_min_size(origin, Vec2::new(size_pt.0 * scale, size_pt.1 * scale)), scale }
    }

    pub fn to_screen(self, p: (f32, f32)) -> Pos2 {
        self.rect.min + Vec2::new(p.0, p.1) * self.scale
    }

    pub fn to_page(self, p: Pos2) -> (f32, f32) {
        let v = (p - self.rect.min) / self.scale;
        (v.x, v.y)
    }

    pub fn rect(self, r: Rect) -> egui::Rect {
        egui::Rect::from_min_size(self.to_screen((r.x, r.y)), Vec2::new(r.w, r.h) * self.scale)
    }
}

/// Fond, ombre et contenu d'une page.
pub fn paint_page(ui: &egui::Ui, painter: &Painter, geom: PageGeom, page: &PageRef, sources: &[SourceInfo], thumbs: &mut Thumbs, engine: &Engine) {
    let ctx = ui.ctx();
    painter.rect_filled(geom.rect.translate(Vec2::new(0.0, 2.0)), 2.0, Color32::from_black_alpha(60));
    painter.rect_filled(geom.rect, 0.0, Color32::WHITE);
    if let PageSource::Pdf { src, index } = page.source {
        let (nw, nh) = page.natural_size(sources);
        let (w, h) = page.display_size(sources);
        // Page dans un autre format : même placement que dans le PDF produit.
        let content = if page.size.is_some() {
            let (s, dx, dy) = geometry::fit_into(nw, nh, w, h, page.fit);
            geom.rect(Rect::new(dx, dy, nw * s, nh * s))
        } else {
            geom.rect
        };
        let ppp = ctx.pixels_per_point();
        if let Some(tex) = thumbs.page(ctx, engine, src, index, page.rotation, content.width() * ppp, &page.hidden) {
            painter.with_clip_rect(geom.rect.intersect(painter.clip_rect())).image(tex.id(), content, egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        } else {
            painter.text(geom.rect.center(), egui::Align2::CENTER_CENTER, "…", egui::FontId::proportional(18.0), Color32::GRAY);
        }
    }
    let clip = painter.with_clip_rect(geom.rect.intersect(painter.clip_rect()));
    for o in &page.overlays {
        paint_overlay(ctx, &clip, geom, o, thumbs);
    }
}

/// Un élément ajouté.
pub fn paint_overlay(ctx: &egui::Context, painter: &Painter, geom: PageGeom, o: &Overlay, thumbs: &mut Thumbs) {
    let s = geom.scale;
    match o {
        Overlay::Text { rect, text } => {
            // Même mise en page que le PDF (richtext::layout) : lignes, morceaux, puces.
            for line in crate::richtext::layout(text, rect.w).lines {
                for piece in line.marker.iter().chain(&line.pieces) {
                    let st = piece.style;
                    let font = egui::FontId::new(st.size * s, st.font.egui_family());
                    // Ligne de base alignée sur celle du PDF.
                    let top = rect.y + line.baseline - fonts::ascent(st.font, st.size);
                    let pos = geom.to_screen((rect.x + piece.x, top));
                    painter.text(pos, egui::Align2::LEFT_TOP, &piece.text, font, st.color.to_egui());
                    if st.underline && !piece.text.trim().is_empty() {
                        let w = fonts::text_width(st.font, st.size, piece.text.trim_end());
                        let y = rect.y + line.baseline + st.size * 0.12;
                        let a = geom.to_screen((rect.x + piece.x, y));
                        let b = geom.to_screen((rect.x + piece.x + w, y));
                        painter.line_segment([a, b], Stroke::new((st.size / 16.0).max(0.5) * s, st.color.to_egui()));
                    }
                }
            }
        }
        Overlay::Image { rect, image, .. } => {
            let tex = thumbs.image(ctx, image);
            painter.image(tex.id(), geom.rect(*rect), egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        Overlay::Shape { rect, kind, stroke, fill } => {
            let r = geom.rect(*rect);
            let stroke = stroke.map(|st| Stroke::new(st.width * s, st.color.to_egui())).unwrap_or(Stroke::NONE);
            let fill = fill.map(|c| c.to_egui()).unwrap_or(Color32::TRANSPARENT);
            match kind {
                ShapeKind::Rectangle => {
                    painter.rect(r, 0.0, fill, stroke, egui::StrokeKind::Middle);
                }
                ShapeKind::Ellipse => {
                    painter.add(egui::Shape::Ellipse(egui::epaint::EllipseShape { center: r.center(), radius: r.size() / 2.0, fill, stroke }));
                }
            }
        }
        Overlay::Line { a, b, stroke } => {
            painter.line_segment([geom.to_screen(*a), geom.to_screen(*b)], Stroke::new(stroke.width * s, stroke.color.to_egui()));
        }
        Overlay::Highlight { rect, color } => {
            painter.rect_filled(geom.rect(*rect), 0.0, color.to_egui());
        }
        Overlay::Whiteout { rect } => {
            painter.rect_filled(geom.rect(*rect), 0.0, Color32::WHITE);
        }
        Overlay::Ink { points, stroke } => {
            let pts: Vec<Pos2> = points.iter().map(|p| geom.to_screen(*p)).collect();
            painter.add(egui::Shape::line(pts, Stroke::new(stroke.width * s, stroke.color.to_egui())));
        }
    }
}
