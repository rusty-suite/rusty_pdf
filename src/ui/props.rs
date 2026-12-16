//! Panneau des propriétés de l'éditeur : élément sélectionné, réglages des prochains
//! éléments (outil actif), ou page courante.

use super::viewer::Tool;
use super::{color_button, family_select, icons, orientation_select, pages_label, paper_select, toggle_icon};
use crate::geometry::Fit;
use crate::app::App;
use crate::lang::Lang;
use crate::model::{Align, Color, Compression, ImageData, Overlay, PageRef, ShapeKind, Stroke, TextStyle};
use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use crate::paper::{mm_to_pt, pt_to_mm, Paper};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    if let Some(sel) = app.viewer.selected {
        if selected(app, ui, sel) {
            return;
        }
        app.viewer.select(None);
    }
    if app.viewer.tool != Tool::Select {
        return defaults(app, ui);
    }
    page_panel(app, ui);
}

/// Taille d'une image compressée dans le PDF, calculée dans un fil séparé (réduire puis
/// encoder une photo prend jusqu'à une seconde) et gardée en cache.
#[derive(Default)]
pub struct SizeEstimates {
    cache: HashMap<EstimateKey, Option<usize>>,
    pending: Option<(EstimateKey, Receiver<Option<usize>>)>,
}

/// Image, taille imprimée (dixièmes de point) et réglage.
type EstimateKey = (u64, i32, i32, Compression);

impl SizeEstimates {
    /// Taille connue (Some(None) = image transparente gardée sans perte), sinon lance le
    /// calcul et renvoie None.
    fn get(&mut self, image: &Arc<ImageData>, w: f32, h: f32, c: Compression) -> Option<Option<usize>> {
        let key = (image.uid, (w * 10.0) as i32, (h * 10.0) as i32, c);
        if let Some((k, rx)) = &self.pending {
            if let Ok(size) = rx.try_recv() {
                self.cache.insert(*k, size);
                self.pending = None;
            }
        }
        if let Some(v) = self.cache.get(&key) {
            return Some(*v);
        }
        if self.pending.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let img = image.clone();
            std::thread::spawn(move || {
                let _ = tx.send(img.compressed_jpeg(w, h, c).map(|b| b.len()));
            });
            self.pending = Some((key, rx));
        }
        None
    }
}

/// Taille lisible (« 1,4 Mo »).
fn size_text(lang: &Lang, bytes: usize) -> String {
    let b = bytes as f64;
    if b >= 1024.0 * 1024.0 {
        lang.tf("props.size_mb", &[("value", &format!("{:.1}", b / 1024.0 / 1024.0))])
    } else {
        lang.tf("props.size_kb", &[("value", &format!("{:.0}", (b / 1024.0).max(1.0)))])
    }
}

/// Réglages d'image : originale ou compressée (résolution, qualité), tailles, et
/// application à toutes les images. Renvoie (modifié, appliquer à toutes).
fn image_quality(app: &mut App, ui: &mut egui::Ui, image: &Arc<ImageData>, rect: crate::geometry::Rect, compression: &mut Option<Compression>) -> (bool, bool) {
    let lang = app.lang.clone();
    let (mut changed, mut apply_all) = (false, false);
    let options = [lang.t("props.image_original"), lang.t("props.image_compressed")];
    let mut q = usize::from(compression.is_some());
    ui_kit::setting_row(ui, &lang.t("props.image_quality"), Some(&lang.t("props.image_quality_help")), |ui| {
        if ui_kit::select(ui, "image_quality", &mut q, &options) {
            *compression = (q == 1).then(Compression::default);
            changed = true;
        }
    });
    label(ui, &lang.tf("props.image_size_original", &[("size", &size_text(&lang, image.encoded.len()))]));
    if let Some(c) = compression.as_mut() {
        // Résolution : choix courants ou valeur libre.
        let mut labels: Vec<String> = Compression::DPI_CHOICES.iter().map(|d| lang.tf("props.image_dpi_value", &[("dpi", &d.to_string())])).collect();
        labels.push(lang.t("props.image_dpi_custom"));
        let mut i = Compression::DPI_CHOICES.iter().position(|d| *d == c.dpi).unwrap_or(Compression::DPI_CHOICES.len());
        ui_kit::setting_row(ui, &lang.t("props.image_dpi"), Some(&lang.t("props.image_dpi_help")), |ui| {
            if ui_kit::select(ui, "image_dpi", &mut i, &labels) {
                if let Some(d) = Compression::DPI_CHOICES.get(i) {
                    c.dpi = *d;
                }
                changed = true;
            }
        });
        if !Compression::DPI_CHOICES.contains(&c.dpi) || i == Compression::DPI_CHOICES.len() {
            changed |= ui.add(egui::DragValue::new(&mut c.dpi).range(Compression::DPI_RANGE).suffix(" ppp")).changed();
        }
        ui_kit::setting_row(ui, &lang.t("props.image_jpeg_quality"), Some(&lang.t("props.image_jpeg_quality_help")), |ui| {
            changed |= ui.add(egui::Slider::new(&mut c.quality, Compression::QUALITY_RANGE).suffix(" %")).changed();
        });
        // Taille obtenue, calculée en arrière-plan.
        match app.viewer.size_estimates.get(image, rect.w, rect.h, *c) {
            Some(Some(bytes)) => label(ui, &lang.tf("props.image_size_estimate", &[("size", &size_text(&lang, bytes))])),
            Some(None) => label(ui, &lang.t("props.image_alpha_lossless")),
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    label(ui, &lang.t("props.image_size_computing"));
                });
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
    }
    if ui_kit::button(ui, &lang.t("props.image_apply_all"), ButtonKind::Secondary).on_hover_text(lang.t("props.image_apply_all_help")).clicked() {
        apply_all = true;
    }
    (changed, apply_all)
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.label(Text::Heading.rich(text).color(tk::TEXT_PRIMARY));
}

fn label(ui: &mut egui::Ui, text: &str) {
    ui.label(Text::Label.rich(text).color(tk::TEXT_SECONDARY));
}

/// Réglages d'un style de texte. Renvoie `true` si modifié.
fn text_style(ui: &mut egui::Ui, lang: &Lang, id: &str, style: &mut TextStyle) -> bool {
    let mut changed = false;
    label(ui, &lang.t("props.font"));
    changed |= family_select(ui, &format!("{id}_family"), lang, &mut style.font.family);
    ui.horizontal(|ui| {
        changed |= ui.add(egui::DragValue::new(&mut style.size).range(4.0..=144.0).speed(0.2).suffix(" pt")).changed();
        if toggle_icon(ui, style.font.bold, icons::BOLD, &lang.t("props.bold")).clicked() {
            style.font.bold = !style.font.bold;
            changed = true;
        }
        if toggle_icon(ui, style.font.italic, icons::ITALIC, &lang.t("props.italic")).clicked() {
            style.font.italic = !style.font.italic;
            changed = true;
        }
        changed |= color_button(ui, &mut style.color, false);
    });
    ui.horizontal(|ui| {
        for (a, icon, key) in [
            (Align::Left, icons::ALIGN_LEFT, "props.align_left"),
            (Align::Center, icons::ALIGN_CENTER, "props.align_center"),
            (Align::Right, icons::ALIGN_RIGHT, "props.align_right"),
        ] {
            if toggle_icon(ui, style.align == a, icon, &lang.t(key)).clicked() {
                style.align = a;
                changed = true;
            }
        }
    });
    changed
}

fn stroke_row(ui: &mut egui::Ui, lang: &Lang, stroke: &mut Stroke) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        label(ui, &lang.t("props.stroke"));
        changed |= color_button(ui, &mut stroke.color, false);
        changed |= ui.add(egui::DragValue::new(&mut stroke.width).range(0.25..=40.0).speed(0.1).suffix(" pt")).changed();
    });
    changed
}

/// Couleur facultative (case + pastille).
fn optional_color(ui: &mut egui::Ui, text: &str, value: &mut Option<Color>, default: Color) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let mut on = value.is_some();
        if ui.checkbox(&mut on, Text::Label.rich(text)).changed() {
            *value = if on { Some(default) } else { None };
            changed = true;
        }
        if let Some(c) = value.as_mut() {
            changed |= color_button(ui, c, true);
        }
    });
    changed
}

/// Élément sélectionné. Renvoie `false` si la sélection n'existe plus.
fn selected(app: &mut App, ui: &mut egui::Ui, (pg, oi): (usize, usize)) -> bool {
    let lang = app.lang.clone();
    let Some(mut o) = app.doc.as_ref().and_then(|d| d.project.pages.get(pg)).and_then(|p| p.overlays.get(oi)).cloned() else {
        return false;
    };
    let mut changed = false;
    let mut action = None;
    // « Appliquer à toutes les images » : réglage à recopier (après la mise à jour de l'élément).
    let mut apply_all_images: Option<Option<Compression>> = None;
    heading(ui, &lang.t(o.key()));
    match &mut o {
        Overlay::Text { .. } => {
            ui.label(Text::Body.rich(lang.t("props.text_help")).color(tk::TEXT_SECONDARY));
            // Les styles s'appliquent à la sélection en saisie, sinon à toute la zone.
            super::text_edit::style_bar(app, ui);
            // La barre a pu modifier le texte : la copie locale est relue.
            match app.doc.as_ref().and_then(|d| d.project.pages.get(pg)).and_then(|p| p.overlays.get(oi)).cloned() {
                Some(fresh) => o = fresh,
                None => return false,
            }
        }
        Overlay::Shape { stroke, fill, kind, .. } => {
            // Forme modifiable après coup : rectangle ou ellipse, même cadre.
            let kinds = [ShapeKind::Rectangle, ShapeKind::Ellipse];
            let labels = [lang.t("tool.rectangle"), lang.t("tool.ellipse")];
            let mut idx = kinds.iter().position(|k| k == kind).unwrap_or(0);
            ui.horizontal(|ui| {
                label(ui, &lang.t("props.shape"));
                if ui_kit::select(ui, "shape_kind", &mut idx, &labels) {
                    *kind = kinds[idx];
                    changed = true;
                }
            });
            let mut has_stroke = stroke.is_some();
            if ui.checkbox(&mut has_stroke, Text::Label.rich(lang.t("props.outline"))).changed() {
                *stroke = has_stroke.then(Stroke::default);
                changed = true;
            }
            if let Some(s) = stroke.as_mut() {
                changed |= stroke_row(ui, &lang, s);
            }
            changed |= optional_color(ui, &lang.t("props.fill"), fill, Color([219, 234, 254, 255]));
        }
        Overlay::Line { stroke, .. } | Overlay::Ink { stroke, .. } => changed |= stroke_row(ui, &lang, stroke),
        Overlay::Highlight { color, .. } => {
            ui.horizontal(|ui| {
                label(ui, &lang.t("props.color"));
                changed |= color_button(ui, color, true);
            });
        }
        Overlay::Image { image, keep_ratio, compression, rect } => {
            // Résolution réelle à la taille posée : la qualité se juge ici.
            let dpi = image.dpi_at(rect.w).round();
            label(ui, &format!("{} × {} px · {dpi} ppp", image.width, image.height));
            if dpi < 150.0 {
                label(ui, &lang.t("props.image_low_dpi"));
            }
            let (c, all) = image_quality(app, ui, image, *rect, compression);
            changed |= c;
            if all {
                apply_all_images = Some(*compression);
            }
            if ui.checkbox(keep_ratio, Text::Label.rich(lang.t("props.keep_ratio"))).on_hover_text(lang.t("props.keep_ratio_help")).changed() {
                changed = true;
            }
        }
        Overlay::Whiteout { .. } => label(ui, &lang.t("props.whiteout_help")),
    }
    // Position et taille, en millimètres.
    ui.add_space(tk::SPACE_2);
    label(ui, &lang.t("props.position"));
    let mut b = o.bounds();
    let mut geo_changed = false;
    // Deux lignes compactes (X / Y, L / H) : tiennent dans la largeur du panneau.
    let mut field = |ui: &mut egui::Ui, name: &str, v: &mut f32, min: f32| {
        ui.label(Text::Label.rich(name).color(tk::TEXT_SECONDARY));
        let mut mm = pt_to_mm(*v);
        let r = ui.add_sized([86.0, 24.0], egui::DragValue::new(&mut mm).speed(0.5).range(min..=2000.0).suffix(" mm").max_decimals(1));
        if r.changed() {
            *v = mm_to_pt(mm);
            geo_changed = true;
        }
    };
    ui.horizontal(|ui| {
        field(ui, "X", &mut b.x, -2000.0);
        field(ui, "Y", &mut b.y, -2000.0);
    });
    ui.horizontal(|ui| {
        field(ui, "L", &mut b.w, 1.0);
        field(ui, "H", &mut b.h, 1.0);
    });
    if geo_changed {
        o.set_bounds(b);
        changed = true;
    }
    ui.add_space(tk::SPACE_2);
    ui.horizontal_wrapped(|ui| {
        if ui_kit::icon_button(ui, icons::UP, &lang.t("props.forward")).clicked() {
            action = Some(Layer::Forward);
        }
        if ui_kit::icon_button(ui, icons::DOWN, &lang.t("props.backward")).clicked() {
            action = Some(Layer::Backward);
        }
        if ui_kit::icon_button(ui, icons::DUPLICATE, &lang.t("props.duplicate")).clicked() {
            action = Some(Layer::Duplicate);
        }
        if ui_kit::icon_button(ui, ui_kit::icons::TRASH, &lang.t("props.delete")).clicked() {
            action = Some(Layer::Delete);
        }
    });
    let Some(doc) = app.doc.as_mut() else {
        return true;
    };
    if changed {
        // Une seule étape d'annulation par session de modification d'un élément.
        if app.viewer.props_session != Some((pg, oi)) {
            doc.history.record(&doc.project);
            app.viewer.props_session = Some((pg, oi));
        }
        doc.dirty = true;
        doc.project.pages[pg].overlays[oi] = o;
    }
    if let Some(a) = action {
        let overlays = &mut doc.edit().pages[pg].overlays;
        let sel = match a {
            Layer::Forward if oi + 1 < overlays.len() => {
                overlays.swap(oi, oi + 1);
                Some((pg, oi + 1))
            }
            Layer::Backward if oi > 0 => {
                overlays.swap(oi, oi - 1);
                Some((pg, oi - 1))
            }
            Layer::Duplicate => {
                let mut copy = overlays[oi].clone();
                copy.translate(10.0, 10.0);
                overlays.push(copy);
                Some((pg, overlays.len() - 1))
            }
            Layer::Delete => {
                overlays.remove(oi);
                None
            }
            _ => Some((pg, oi)),
        };
        app.viewer.select(sel);
    }
    if let Some(setting) = apply_all_images {
        if let Some(doc) = app.doc.as_mut() {
            let mut n = 0;
            for page in &mut doc.edit().pages {
                for o in &mut page.overlays {
                    if let Overlay::Image { compression, .. } = o {
                        *compression = setting;
                        n += 1;
                    }
                }
            }
            app.toasts.push(rusty_ui::Tone::Success, app.lang.tf("props.image_applied_all", &[("n", &n.to_string())]), String::new());
        }
    }
    true
}

enum Layer {
    Forward,
    Backward,
    Duplicate,
    Delete,
}

/// Réglages des prochains éléments créés avec l'outil actif.
fn defaults(app: &mut App, ui: &mut egui::Ui) {
    let lang = app.lang.clone();
    let tool = app.viewer.tool;
    let key = super::viewer::TOOLS.iter().find(|(t, _, _)| *t == tool).map(|(_, _, k)| *k).unwrap_or("tool.select");
    heading(ui, &lang.t(key));
    ui.label(Text::Body.rich(lang.t(&format!("{key}_help"))).color(tk::TEXT_SECONDARY));
    ui.add_space(tk::SPACE_2);
    let v = &mut app.viewer;
    match tool {
        Tool::Text => {
            text_style(ui, &lang, "def_text", &mut v.style);
        }
        Tool::Rectangle | Tool::Ellipse => {
            stroke_row(ui, &lang, &mut v.stroke);
            optional_color(ui, &lang.t("props.fill"), &mut v.fill, Color([219, 234, 254, 255]));
        }
        Tool::Line | Tool::Ink => {
            stroke_row(ui, &lang, &mut v.stroke);
        }
        Tool::Highlight => {
            ui.horizontal(|ui| {
                label(ui, &lang.t("props.color"));
                color_button(ui, &mut v.highlight, true);
            });
        }
        Tool::Image => {
            if let Some(img) = &v.pending_image {
                label(ui, &format!("{} × {} px", img.width, img.height));
            }
        }
        Tool::Whiteout => {
            // Forme : rectangle, rond, stylo effaceur, ou effacement d'un texte / d'une image.
            let modes = super::viewer::WhiteoutMode::ALL;
            let labels: Vec<String> = modes.iter().map(|m| lang.t(m.key())).collect();
            let mut idx = modes.iter().position(|m| *m == v.whiteout).unwrap_or(0);
            ui.horizontal(|ui| {
                label(ui, &lang.t("tool.whiteout_mode"));
                ui_kit::select(ui, "whiteout_mode", &mut idx, &labels);
            });
            v.whiteout = modes[idx];
            ui.label(Text::Caption.rich(lang.t(&format!("{}_help", v.whiteout.key()))).color(tk::TEXT_MUTED));
            if v.whiteout == super::viewer::WhiteoutMode::Brush {
                ui.horizontal(|ui| {
                    label(ui, &lang.t("tool.whiteout_width"));
                    ui.add(egui::Slider::new(&mut v.eraser_width, 2.0..=60.0).suffix(" pt"));
                });
            }
        }
        Tool::Eraser => {
            // Taille du pinceau (même réglage que le stylo effaceur) et familles effacées.
            ui.horizontal(|ui| {
                label(ui, &lang.t("tool.whiteout_width"));
                ui.add(egui::Slider::new(&mut v.eraser_width, 2.0..=60.0).suffix(" pt"));
            });
            // Ce que la gomme retire d'un élément touché : tout, la partie, ou le dessous du cercle.
            let modes = crate::erase::Mode::ALL;
            let labels: Vec<String> = modes.iter().map(|m| lang.t(m.key())).collect();
            let mut idx = modes.iter().position(|m| *m == v.erase_mode).unwrap_or(1);
            ui.horizontal(|ui| {
                label(ui, &lang.t("tool.eraser_mode"));
                ui_kit::select(ui, "eraser_mode", &mut idx, &labels);
            });
            v.erase_mode = modes[idx];
            ui.label(Text::Caption.rich(lang.t(&format!("{}_help", v.erase_mode.key()))).color(tk::TEXT_MUTED));
            label(ui, &lang.t("tool.eraser_targets"));
            let t = &mut v.erase;
            ui.checkbox(&mut t.drawings, Text::Label.rich(lang.t("tool.eraser_drawings")));
            ui.checkbox(&mut t.highlights, Text::Label.rich(lang.t("tool.eraser_highlights")));
            ui.checkbox(&mut t.added, Text::Label.rich(lang.t("tool.eraser_added")));
            ui.checkbox(&mut t.pdf_text, Text::Label.rich(lang.t("tool.eraser_pdf_text")));
            if t.pdf_text {
                ui.label(Text::Caption.rich(lang.t("tool.eraser_pdf_text_help")).color(tk::TEXT_MUTED));
            }
        }
        Tool::Select | Tool::EditContent => {}
    }
}

/// Page courante : informations et actions rapides.
fn page_panel(app: &mut App, ui: &mut egui::Ui) {
    let lang = app.lang.clone();
    let mut original = false;
    let Some(doc) = app.doc.as_ref() else { return };
    let i = app.viewer.current.min(doc.project.pages.len().saturating_sub(1));
    let count = doc.project.pages.len();
    heading(ui, &lang.tf("props.page", &[("number", &(i + 1).to_string()), ("count", &count.to_string())]));
    let Some(page) = doc.project.pages.get(i) else {
        ui.label(Text::Body.rich(lang.t("props.no_page")).color(tk::TEXT_SECONDARY));
        return;
    };
    let (w, h) = page.display_size(&app.sources);
    label(ui, &Paper::describe(w, h, &lang.t("paper.portrait"), &lang.t("paper.landscape")));
    if page.rotation.degrees() != 0 {
        label(ui, &lang.tf("props.rotated", &[("degrees", &page.rotation.degrees().to_string())]));
    }
    if !page.overlays.is_empty() {
        label(ui, &lang.tf("props.elements", &[("count", &page.overlays.len().to_string())]));
    }
    ui.label(Text::Body.rich(lang.t("props.page_help")).color(tk::TEXT_SECONDARY));
    let size = (w, h);
    // Format de la page affichée : mêmes réglages que la section Pages (partagés).
    ui.add_space(tk::SPACE_2);
    label(ui, &lang.t("pages.format"));
    let (mut paper, mut orientation, mut fit) = (app.pages.paper, app.pages.orientation, app.pages.fit);
    paper_select(ui, "props_page_paper", &lang, &mut paper);
    orientation_select(ui, "props_page_orientation", &lang, &mut orientation);
    let fits = [lang.t("pages.fit_contain"), lang.t("pages.fit_actual")];
    let mut f = usize::from(fit != Fit::Contain);
    if ui_kit::select(ui, "props_page_fit", &mut f, &fits) {
        fit = if f == 0 { Fit::Contain } else { Fit::Actual };
    }
    let mut format_act = None;
    ui.horizontal_wrapped(|ui| {
        if ui_kit::button_icon(ui, icons::RESIZE, &lang.t("pages.apply_format"), ButtonKind::Secondary).on_hover_text(lang.t("props.apply_format_help")).clicked() {
            format_act = Some(false);
        }
        if ui_kit::button(ui, &lang.t("props.apply_format_all"), ButtonKind::Quiet).clicked() {
            format_act = Some(true);
        }
        if ui_kit::button(ui, &lang.t("pages.original_size"), ButtonKind::Quiet).clicked() {
            format_act = None;
            original = true;
        }
    });
    (app.pages.paper, app.pages.orientation, app.pages.fit) = (paper, orientation, fit);
    ui.add_space(tk::SPACE_2);
    let mut act = None;
    ui.vertical(|ui| {
        if ui_kit::button_icon(ui, icons::BLANK, &lang.t("pages.insert_blank"), ButtonKind::Secondary).clicked() {
            act = Some(0);
        }
        if ui_kit::button_icon(ui, icons::INSERT, &lang.t("pages.insert_pdf"), ButtonKind::Secondary).clicked() {
            act = Some(1);
        }
        if ui_kit::button_icon(ui, icons::DUPLICATE, &lang.t("pages.duplicate"), ButtonKind::Secondary).clicked() {
            act = Some(2);
        }
        if ui_kit::button_icon(ui, ui_kit::icons::TRASH, &lang.t("pages.delete"), ButtonKind::Secondary).clicked() {
            act = Some(3);
        }
    });
    ui.add_space(tk::SPACE_4);
    label(ui, &pages_label(&lang, count));
    match act {
        Some(0) => {
            if let Some(doc) = app.doc.as_mut() {
                doc.edit().pages.insert(i + 1, PageRef::blank(size));
                app.viewer.scroll_to = Some(i + 1);
            }
        }
        Some(1) => app.browse_insert(i + 1),
        Some(2) => {
            if let Some(doc) = app.doc.as_mut() {
                let copy = doc.project.pages[i].duplicate();
                doc.edit().pages.insert(i + 1, copy);
            }
        }
        Some(3) => {
            if let Some(doc) = app.doc.as_mut() {
                // Un PDF garde au moins une page.
                if doc.project.pages.len() > 1 {
                    doc.edit().pages.remove(i);
                }
            }
        }
        _ => {}
    }
    // Format : page affichée, toutes les pages, ou retour à la taille d'origine.
    if format_act.is_some() || original {
        let new_size = paper.size_pt(orientation);
        if let Some(doc) = app.doc.as_mut() {
            let all = format_act == Some(true);
            for (_, p) in doc.edit().pages.iter_mut().enumerate().filter(|(n, _)| all || *n == i) {
                if original {
                    // Une page vierge n'a pas de « taille d'origine » : elle garde la sienne.
                    if matches!(p.source, crate::model::PageSource::Pdf { .. }) {
                        p.size = None;
                    }
                } else {
                    p.size = Some(new_size);
                    p.fit = fit;
                }
            }
        }
    }
}
