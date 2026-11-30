//! Fenêtre « Séparer le PDF » : mode de découpe, aperçu des fichiers produits, dossier
//! et nom de base, puis enregistrement des parties une par une.

use super::pages_label;
use crate::app::App;
use crate::model::Project;
use crate::split::{self, Mode};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};
use std::path::PathBuf;

/// Parties affichées au plus dans l'aperçu (la suite est résumée).
const PREVIEW_MAX: usize = 12;

pub struct SplitDialog {
    pub open: bool,
    /// 0 = toutes les N pages, 1 = une page par fichier, 2 = plages, 3 = avant les pages sélectionnées.
    mode: usize,
    every: usize,
    ranges: String,
    folder: String,
    base: String,
}

impl Default for SplitDialog {
    fn default() -> Self {
        SplitDialog { open: false, mode: 0, every: 1, ranges: String::new(), folder: String::new(), base: String::new() }
    }
}

impl SplitDialog {
    /// Ouvre la fenêtre pour le document en cours (dossier et nom tirés du fichier).
    pub fn open_for(&mut self, path: Option<&std::path::Path>, title: &str, has_selection: bool) {
        self.open = true;
        self.folder = path.and_then(|p| p.parent()).map(|d| d.display().to_string()).unwrap_or_default();
        self.base = title.trim_end_matches(".pdf").trim_end_matches(".PDF").to_string();
        if has_selection {
            self.mode = 3;
        }
    }

    fn mode(&self, selected: &[usize]) -> Mode {
        match self.mode {
            0 => Mode::EveryN(self.every.max(1)),
            1 => Mode::Each,
            2 => Mode::Ranges(self.ranges.clone()),
            _ => Mode::AtSelection(selected.to_vec()),
        }
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.split.open {
        return;
    }
    let Some(doc) = app.doc.as_ref() else {
        app.split.open = false;
        return;
    };
    let lang = app.lang.clone();
    let count = doc.project.pages.len();
    let selected = app.pages.indices(&doc.project);
    let parts = split::parts(count, &app.split.mode(&selected));
    let mut open = true;
    let (mut go, mut cancel, mut browse) = (false, false, false);
    // État de l'image précédente (le pied de fenêtre ne peut pas lire les champs en cours d'édition).
    let ready = parts.is_ok() && !app.split.folder.trim().is_empty() && !app.split.base.trim().is_empty();
    let s = &mut app.split;
    ui_kit::dialog(
        ctx,
        "split",
        super::icons::SPLIT,
        &lang.t("split.title"),
        &mut open,
        |ui| {
            ui.label(Text::Body.rich(lang.t("split.intro")).color(tk::TEXT_SECONDARY));
            let modes = [lang.t("split.every"), lang.t("split.each"), lang.t("split.ranges"), lang.t("split.at_selection")];
            ui_kit::setting_row(ui, &lang.t("split.mode"), None, |ui| {
                ui_kit::select(ui, "split_mode", &mut s.mode, &modes);
            });
            match s.mode {
                0 => ui_kit::setting_row(ui, &lang.t("split.every_n"), None, |ui| {
                    ui.add(egui::DragValue::new(&mut s.every).range(1..=count.max(1)).suffix(format!(" {}", lang.t("split.pages_unit"))));
                }),
                2 => {
                    ui.add(egui::TextEdit::singleline(&mut s.ranges).hint_text("1-3, 4-10, 11-").desired_width(f32::INFINITY));
                    ui.label(Text::Label.rich(lang.t("split.ranges_help")).color(tk::TEXT_MUTED));
                }
                3 if selected.is_empty() => ui_kit::banner(ui, Tone::Info, &lang.t("split.select_hint"), None),
                _ => {}
            }
            // Aperçu des fichiers produits.
            match &parts {
                Ok(p) => {
                    ui.label(Text::Heading.rich(lang.tf("split.result", &[("count", &p.len().to_string())])).color(tk::TEXT_PRIMARY));
                    for (i, part) in p.iter().enumerate().take(PREVIEW_MAX) {
                        ui.label(
                            Text::Label.rich(format!("{}_{:02}.pdf : {} ({})", s.base, i + 1, split::describe(part), pages_label(&lang, part.len()))).color(tk::TEXT_SECONDARY),
                        );
                    }
                    if p.len() > PREVIEW_MAX {
                        ui.label(Text::Label.rich(format!("… (+{})", p.len() - PREVIEW_MAX)).color(tk::TEXT_MUTED));
                    }
                }
                Err(split::Error::BadRange(r)) => ui_kit::banner(ui, Tone::Warning, &lang.tf("split.bad_range", &[("range", r)]), None),
                Err(split::Error::Nothing) => ui_kit::banner(ui, Tone::Info, &lang.t("split.nothing"), None),
            }
            ui.separator();
            ui.label(Text::Label.rich(lang.t("split.folder")).color(tk::TEXT_SECONDARY));
            if ui_kit::path_field(ui, "split_folder", &mut s.folder, true) == ui_kit::PathAction::Browse {
                browse = true;
            }
            ui_kit::setting_row(ui, &lang.t("split.base"), None, |ui| {
                ui.add(egui::TextEdit::singleline(&mut s.base).desired_width(200.0));
            });
        },
        |ui| {
            if ui_kit::button_enabled(ui, ready, &lang.t("split.run"), ButtonKind::Primary).clicked() {
                go = true;
            }
            if ui_kit::button(ui, &lang.t("dialog.cancel"), ButtonKind::Secondary).clicked() {
                cancel = true;
            }
        },
    );
    if browse {
        if let Some(dir) = app.file_dialog().pick_folder() {
            app.split.folder = dir.display().to_string();
        }
    }
    if go {
        if let (Ok(parts), Some(doc)) = (parts, app.doc.as_ref()) {
            let dir = PathBuf::from(&app.split.folder);
            let names = split::file_names(&dir, app.split.base.trim(), parts.len());
            let jobs: Vec<(Project, PathBuf)> =
                parts.iter().zip(names).map(|(pages, path)| (Project { pages: pages.iter().map(|i| doc.project.pages[*i].clone()).collect(), path: None }, path)).collect();
            app.queue_saves(jobs);
        }
        open = false;
    }
    app.split.open = open && !cancel;
}
