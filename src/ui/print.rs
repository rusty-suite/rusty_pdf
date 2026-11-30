//! Aperçu avant impression et lancement de l'impression.

use super::page_view::{self, PageGeom};
use crate::app::App;
use crate::engine::Reply;
use crate::geometry::Fit;
use crate::print::{self, Outcome, PrintOptions};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};
use std::sync::mpsc::Receiver;

#[derive(Default)]
pub struct PrintState {
    pub open: bool,
    pub options: PrintOptions,
    /// Page montrée dans l'aperçu.
    page: usize,
    compose_rx: Option<Reply<Vec<u8>>>,
    printing: Option<Receiver<Outcome>>,
    printers: Option<Vec<String>>,
}

impl PrintState {
    pub fn open_for_document(&mut self, has_doc: bool) {
        if has_doc && self.compose_rx.is_none() && self.printing.is_none() {
            self.open = true;
        }
    }
}

pub fn poll(app: &mut App, now: f64) {
    if let Some(r) = app.print.compose_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        app.print.compose_rx = None;
        match r {
            Ok(bytes) => {
                let title = app.doc.as_ref().map(|d| d.title(&app.lang)).unwrap_or_default();
                app.print.printing = Some(print::print(app.engine.clone(), bytes, title, app.print.options.clone()));
            }
            Err(e) => {
                app.toasts.push(Tone::Error, app.lang.t("print.failed"), format!("{e:?}"));
                app.logo.finish(false, now);
            }
        }
    }
    if let Some(outcome) = app.print.printing.as_ref().and_then(|rx| rx.try_recv().ok()) {
        app.print.printing = None;
        match outcome {
            Outcome::Done { .. } => {
                app.toasts.push(Tone::Success, app.lang.t("print.sent"), String::new());
                app.logo.finish(true, now);
            }
            Outcome::Cancelled => app.logo.finish(true, now),
            Outcome::Failed(e) => {
                app.toasts.push(Tone::Error, app.lang.t("print.failed"), e);
                app.logo.finish(false, now);
            }
        }
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.print.open {
        return;
    }
    let Some(doc) = app.doc.as_ref() else {
        app.print.open = false;
        return;
    };
    let lang = app.lang.clone();
    let count = doc.project.pages.len();
    if app.print.page >= count {
        app.print.page = app.viewer.current.min(count.saturating_sub(1));
    }
    if cfg!(not(windows)) && app.print.printers.is_none() {
        app.print.printers = Some(print::printers());
    }
    let mut open = true;
    let mut go = false;
    let mut cancel = false;
    let page = doc.project.pages[app.print.page].clone();
    ui_kit::dialog(
        ctx,
        "print",
        super::icons::PRINT,
        &lang.t("print.title"),
        &mut open,
        |ui| {
            ui.horizontal(|ui| {
                // Aperçu de la page (avec les éléments ajoutés).
                let (w, h) = page.display_size(&app.sources);
                let box_size = egui::vec2(220.0, 300.0);
                let scale = (box_size.x / w).min(box_size.y / h);
                let (rect, _) = ui.allocate_exact_size(box_size, egui::Sense::hover());
                ui.painter().rect_filled(rect, 4.0, tk::BG_PANEL);
                let geom = PageGeom::new(rect.center() - egui::vec2(w * scale, h * scale) / 2.0, (w, h), scale);
                page_view::paint_page(ui, ui.painter(), geom, &page, &app.sources, &mut app.thumbs, &app.engine);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        if ui_kit::icon_button(ui, ui_kit::icons::CARET_LEFT, &lang.t("print.previous")).clicked() && app.print.page > 0 {
                            app.print.page -= 1;
                        }
                        ui.label(Text::Label.rich(format!("{}/{count}", app.print.page + 1)));
                        if ui_kit::icon_button(ui, ui_kit::icons::CARET_RIGHT, &lang.t("print.next")).clicked() && app.print.page + 1 < count {
                            app.print.page += 1;
                        }
                    });
                    let o = &mut app.print.options;
                    let fits = [lang.t("print.fit"), lang.t("print.actual")];
                    let mut f = if o.fit == Fit::Contain { 0 } else { 1 };
                    ui_kit::setting_row(ui, &lang.t("print.scale"), None, |ui| {
                        if ui_kit::select(ui, "print_fit", &mut f, &fits) {
                            o.fit = if f == 0 { Fit::Contain } else { Fit::Actual };
                        }
                    });
                    ui_kit::setting_row(ui, &lang.t("print.auto_rotate"), Some(&lang.t("print.auto_rotate_help")), |ui| {
                        let t = lang.t(if o.auto_rotate { "settings.on" } else { "settings.off" });
                        ui_kit::slider2(ui, &mut o.auto_rotate, &t);
                    });
                    if cfg!(windows) {
                        ui.label(Text::Body.rich(lang.t("print.native_help")).color(tk::TEXT_SECONDARY));
                    } else {
                        let printers = app.print.printers.clone().unwrap_or_default();
                        let mut labels = vec![lang.t("print.default_printer")];
                        labels.extend(printers.iter().cloned());
                        let mut i = o.printer.as_ref().and_then(|p| printers.iter().position(|x| x == p)).map(|i| i + 1).unwrap_or(0);
                        ui_kit::setting_row(ui, &lang.t("print.printer"), None, |ui| {
                            if ui_kit::select(ui, "print_printer", &mut i, &labels) {
                                o.printer = if i == 0 { None } else { printers.get(i - 1).cloned() };
                            }
                        });
                        ui_kit::setting_row(ui, &lang.t("print.copies"), None, |ui| {
                            ui.add(egui::DragValue::new(&mut o.copies).range(1..=999));
                        });
                        ui_kit::setting_row(ui, &lang.t("print.range"), Some(&lang.t("print.range_help")), |ui| {
                            ui.add(egui::TextEdit::singleline(&mut o.range).desired_width(120.0));
                        });
                        if print::parse_range(&o.range, count).is_none() {
                            ui_kit::banner(ui, Tone::Warning, &lang.t("print.range_invalid"), None);
                        }
                    }
                });
            });
        },
        |ui| {
            if ui_kit::button(ui, &lang.t("print.print"), ButtonKind::Primary).clicked() {
                go = true;
            }
            if ui_kit::button(ui, &lang.t("dialog.cancel"), ButtonKind::Secondary).clicked() {
                cancel = true;
            }
        },
    );
    if go {
        let project = app.doc.as_ref().map(|d| d.project.clone()).unwrap_or_default();
        app.print.compose_rx = Some(app.engine.compose(project));
        let now = ctx.input(|i| i.time);
        app.logo.start(now);
        app.save_settings();
        open = false;
    }
    app.print.open = open && !cancel;
}
