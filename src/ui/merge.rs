//! Fusion : plusieurs PDF réunis en un seul, ordre des fichiers puis ordre des pages
//! réglables (glisser-déposer entre fichiers), enregistrement ou ouverture dans l'éditeur.

use super::pages::{self, PageAction, PagesState};
use super::{icons, pages_label, workspace};
use crate::app::{App, SaveKind};
use crate::engine::{Engine, EngineError, Reply};
use crate::model::{History, PageSource, Project, SourceId, SourceInfo};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};
use std::path::PathBuf;

#[derive(Default)]
pub struct Merge {
    pub project: Project,
    pub history: History,
    /// Fichiers ajoutés, dans l'ordre d'ajout.
    pub owned: Vec<SourceId>,
    pub grid: PagesState,
    opening: Vec<(PathBuf, Reply<SourceInfo>)>,
    /// Fichiers ignorés (pas des PDF, protégés…) à signaler.
    notices: Vec<(String, String)>,
}

impl Merge {
    pub fn drop_files(&mut self, files: Vec<PathBuf>, engine: &Engine) {
        for f in files {
            if crate::convert::kind_of(&f) == crate::convert::InputKind::Pdf {
                let rx = engine.open_file(&f, None);
                self.opening.push((f, rx));
            } else {
                self.notices.push(("merge.not_pdf".into(), f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
            }
        }
    }

    pub fn add_source(&mut self, info: &SourceInfo) {
        self.history.record(&self.project);
        self.project.insert_source(info, None);
        self.owned.push(info.id);
    }

    fn reset(&mut self) {
        // La taille des miniatures choisie est gardée.
        let thumb = self.grid.thumb;
        *self = Merge::default();
        self.grid.thumb = thumb;
    }
}

pub fn poll(app: &mut App) {
    let mut i = 0;
    while i < app.merge.opening.len() {
        match app.merge.opening[i].1.try_recv() {
            Ok(r) => {
                let (path, _) = app.merge.opening.remove(i);
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                match r {
                    Ok(info) => {
                        app.sources.push(info.clone());
                        app.merge.add_source(&info);
                    }
                    Err(EngineError::Password) => app.merge.notices.push(("merge.protected".into(), name)),
                    Err(EngineError::Failed(e)) => app.merge.notices.push(("merge.failed".into(), format!("{name} : {e}"))),
                }
            }
            Err(_) => i += 1,
        }
    }
    for (key, text) in std::mem::take(&mut app.merge.notices) {
        app.toasts.push(Tone::Warning, app.lang.t(&key), text);
    }
}

fn browse(app: &mut App) {
    let mut dialog = rfd::FileDialog::new().add_filter("PDF", &["pdf"]);
    if let Some(d) = app.dialog_dir() {
        dialog = dialog.set_directory(d);
    }
    if let Some(files) = dialog.pick_files() {
        if let Some(f) = files.first() {
            app.remember_dir(f);
        }
        app.merge.drop_files(files, &app.engine);
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let lang = app.lang.clone();
    workspace(ctx, |ui| {
        if app.merge.owned.is_empty() && app.merge.opening.is_empty() {
            egui::ScrollArea::vertical().show(ui, |ui| {
                if let ui_kit::DropResult::Browse = super::empty_state(ui, &lang.t("merge.title"), &lang.t("merge.intro")) {
                    browse(app);
                }
            });
            return;
        }
        // Fichiers : ordre, retrait.
        let mut file_action: Option<(usize, i32)> = None;
        egui::SidePanel::left("merge_files").resizable(true).default_width(260.0).show_inside(ui, |ui| {
            ui.label(Text::Heading.rich(lang.t("merge.files")).color(tk::TEXT_PRIMARY));
            ui.label(Text::Body.rich(lang.t("merge.files_help")).color(tk::TEXT_SECONDARY));
            let order = file_order(&app.merge.project, &app.merge.owned);
            egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(ui.available_height() - 140.0).show(ui, |ui| {
                for (pos, id) in order.iter().enumerate() {
                    let Some(info) = app.sources.iter().find(|s| s.id == *id) else { continue };
                    let pages_in = app.merge.project.pages.iter().filter(|p| matches!(p.source, PageSource::Pdf { src, .. } if src == *id)).count();
                    ui_kit::card(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(Text::BodyStrong.rich(&info.name).color(tk::TEXT_PRIMARY));
                                ui.label(Text::Label.rich(pages_label(&lang, pages_in)).color(tk::TEXT_SECONDARY));
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui_kit::icon_button(ui, ui_kit::icons::TRASH, &lang.t("merge.remove")).clicked() {
                                    file_action = Some((pos, 0));
                                }
                                ui.add_enabled_ui(pos + 1 < order.len(), |ui| {
                                    if ui_kit::icon_button(ui, icons::DOWN, &lang.t("merge.later")).clicked() {
                                        file_action = Some((pos, 1));
                                    }
                                });
                                ui.add_enabled_ui(pos > 0, |ui| {
                                    if ui_kit::icon_button(ui, icons::UP, &lang.t("merge.earlier")).clicked() {
                                        file_action = Some((pos, -1));
                                    }
                                });
                            });
                        });
                    });
                }
                if !app.merge.opening.is_empty() {
                    ui.label(Text::Label.rich(lang.t("merge.loading")).color(tk::TEXT_SECONDARY));
                }
            });
            ui.add_space(tk::SPACE_2);
            if ui_kit::button_icon(ui, icons::ADD, &lang.t("merge.add"), ButtonKind::Secondary).clicked() {
                browse(app);
            }
            let total = app.merge.project.pages.len();
            ui.label(Text::Label.rich(lang.tf("merge.total", &[("pages", &pages_label(&lang, total))])).color(tk::TEXT_SECONDARY));
            ui.add_enabled_ui(total > 0 && !app.is_saving(), |ui| {
                if ui_kit::button_icon(ui, icons::SAVE, &lang.t("merge.save"), ButtonKind::Primary).clicked() {
                    if let Some(path) = app.ask_save_path(&format!("{}.pdf", lang.t("merge.default_name"))) {
                        app.start_save(app.merge.project.clone(), path, SaveKind::Copy);
                    }
                }
                if ui_kit::button_icon(ui, crate::ui::icons::DOCUMENT, &lang.t("merge.open_editor"), ButtonKind::Secondary).clicked() {
                    let project = Project { path: None, ..app.merge.project.clone() };
                    let owned = std::mem::take(&mut app.merge.owned);
                    app.merge.reset();
                    app.adopt_project(project, owned);
                }
            });
            if ui_kit::button(ui, &lang.t("merge.clear"), ButtonKind::Quiet).clicked() {
                let owned = std::mem::take(&mut app.merge.owned);
                app.merge.reset();
                app.release(owned);
            }
        });
        if let Some((pos, dir)) = file_action {
            move_file(app, pos, dir);
        }
        // Pages : ordre fin, rotation, suppression…
        let n_sel = app.merge.grid.indices(&app.merge.project).len();
        if let Some(a) = pages::actions_bar(ui, &lang, &mut app.merge.grid, n_sel > 0, false) {
            match a {
                PageAction::Extract => {
                    let project = pages::extract(&app.merge.project, &app.merge.grid);
                    if let Some(path) = app.ask_save_path(&format!("{}.pdf", lang.t("pages.extract_suffix"))) {
                        app.start_save(project, path, SaveKind::Copy);
                    }
                }
                other => {
                    pages::apply(&other, &mut app.merge.project, &mut app.merge.history, &mut app.merge.grid);
                }
            }
        }
        let m = &mut app.merge;
        // Double-clic sans effet ici : l'éditeur s'ouvre par le bouton dédié.
        let _ = pages::grid(ui, "merge_grid", &mut m.project, &mut m.history, &mut m.grid, &app.sources, &mut app.thumbs, &app.engine, true);
    });
    if !ctx.wants_keyboard_input() && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z)) {
        let m = &mut app.merge;
        m.history.undo(&mut m.project);
    }
}

/// Fichiers dans l'ordre de leur première page dans la fusion.
fn file_order(project: &Project, owned: &[SourceId]) -> Vec<SourceId> {
    let mut order: Vec<SourceId> = vec![];
    for p in &project.pages {
        if let PageSource::Pdf { src, .. } = p.source {
            if owned.contains(&src) && !order.contains(&src) {
                order.push(src);
            }
        }
    }
    order
}

/// Déplace toutes les pages d'un fichier avant / après le fichier voisin, ou le retire.
fn move_file(app: &mut App, pos: usize, dir: i32) {
    let m = &mut app.merge;
    let order = file_order(&m.project, &m.owned);
    let id = order[pos];
    let uids_of = |project: &Project, src: SourceId| -> Vec<u64> { project.pages.iter().filter(|p| matches!(p.source, PageSource::Pdf { src: s, .. } if s == src)).map(|p| p.uid).collect() };
    m.history.record(&m.project);
    match dir {
        0 => {
            let uids = uids_of(&m.project, id);
            m.project.remove_pages(&uids);
            m.owned.retain(|s| *s != id);
            app.release(vec![id]);
        }
        -1 => {
            let prev = order[pos - 1];
            let at = m.project.pages.iter().position(|p| matches!(p.source, PageSource::Pdf { src, .. } if src == prev)).unwrap_or(0);
            let uids = uids_of(&m.project, id);
            m.project.move_pages(&uids, at);
        }
        _ => {
            let next = order[pos + 1];
            let at = m.project.pages.iter().rposition(|p| matches!(p.source, PageSource::Pdf { src, .. } if src == next)).map(|i| i + 1).unwrap_or(m.project.pages.len());
            let uids = uids_of(&m.project, id);
            m.project.move_pages(&uids, at);
        }
    }
}
