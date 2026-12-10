//! Organisation des pages : grille de miniatures avec sélection multiple, glisser-déposer
//! pour réordonner, rotation, duplication, suppression, insertion (page vierge ou pages
//! d'un autre PDF), extraction et changement de format.
//!
//! La grille (`grid`) sert aussi à l'écran de fusion.

use super::page_view::{self, PageGeom};
use super::thumbs::Thumbs;
use super::{icons, orientation_select, pages_label, paper_select, workspace};
use crate::app::{App, SaveKind};
use crate::engine::Engine;
use crate::geometry::Fit;
use crate::lang::Lang;
use crate::model::{History, PageRef, PageSource, Project, SourceInfo};
use crate::paper::{Orientation, Paper};
use egui::{Color32, Sense, Vec2};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text};

pub struct PagesState {
    /// Pages sélectionnées (identifiants stables).
    pub selected: Vec<u64>,
    /// Point de départ d'une sélection avec Maj.
    anchor: Option<usize>,
    /// Taille des miniatures (points écran).
    pub thumb: f32,
    /// Glisser en cours : position d'insertion visée.
    drop_at: Option<usize>,
    dragging: bool,
    pub paper: Paper,
    pub orientation: Orientation,
    pub fit: Fit,
    /// « Réadapter le texte » : le texte des pages est remis en page au nouveau format
    /// (`crate::reflow`) au lieu d'être réduit ou agrandi.
    pub reflow: bool,
}

impl Default for PagesState {
    fn default() -> Self {
        PagesState { selected: vec![], anchor: None, thumb: 150.0, drop_at: None, dragging: false, paper: Paper::A4, orientation: Orientation::Portrait, fit: Fit::Contain, reflow: false }
    }
}

impl PagesState {
    pub fn clear(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.drop_at = None;
        self.dragging = false;
    }

    /// Index des pages sélectionnées, dans l'ordre du document.
    pub fn indices(&self, project: &Project) -> Vec<usize> {
        project.pages.iter().enumerate().filter(|(_, p)| self.selected.contains(&p.uid)).map(|(i, _)| i).collect()
    }
}

/// Ce que l'utilisateur a demandé dans la grille.
pub enum GridEvent {
    None,
    /// Modification faite (le projet a été enregistré dans l'historique avant).
    Changed,
    /// Double-clic : ouvrir la page dans l'éditeur.
    Open(usize),
}

/// Couleur discrète par document source (repère visuel dans la fusion).
fn source_color(page: &PageRef) -> Option<Color32> {
    const PALETTE: [Color32; 6] = [
        Color32::from_rgb(56, 189, 248),
        Color32::from_rgb(251, 146, 60),
        Color32::from_rgb(74, 222, 128),
        Color32::from_rgb(167, 139, 250),
        Color32::from_rgb(244, 114, 182),
        Color32::from_rgb(250, 204, 21),
    ];
    match page.source {
        PageSource::Pdf { src, .. } => Some(PALETTE[src as usize % PALETTE.len()]),
        PageSource::Blank => None,
    }
}

/// Grille de pages. `color_sources` : liseré de couleur par fichier (fusion).
#[allow(clippy::too_many_arguments)]
pub fn grid(
    ui: &mut egui::Ui,
    id: &str,
    project: &mut Project,
    history: &mut History,
    state: &mut PagesState,
    sources: &[SourceInfo],
    thumbs: &mut Thumbs,
    engine: &Engine,
    color_sources: bool,
) -> GridEvent {
    let mut event = GridEvent::None;
    let cell = Vec2::new(state.thumb + 16.0, state.thumb + 34.0);
    let avail = ui.available_width();
    let cols = ((avail - 12.0) / cell.x).floor().max(1.0) as usize;
    let count = project.pages.len();
    let rows = count.div_ceil(cols);
    let modifiers = ui.input(|i| i.modifiers);
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let released = ui.input(|i| i.pointer.any_released());
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(id).show(ui, |ui| {
        let (area, _) = ui.allocate_exact_size(Vec2::new(cols as f32 * cell.x, rows as f32 * cell.y + 8.0), Sense::hover());
        let mut cells = Vec::with_capacity(count);
        for i in 0..count {
            let (r, c) = (i / cols, i % cols);
            let rect = egui::Rect::from_min_size(area.min + Vec2::new(c as f32 * cell.x, r as f32 * cell.y), cell);
            cells.push(rect);
            let page = &project.pages[i];
            let resp = ui.interact(rect, egui::Id::new((id, page.uid)), Sense::click_and_drag());
            let selected = state.selected.contains(&page.uid);
            if ui.is_rect_visible(rect) {
                let painter = ui.painter();
                if selected {
                    painter.rect_filled(rect.shrink(2.0), 6.0, tk::ACCENT_RUST.gamma_multiply(0.18));
                } else if resp.hovered() {
                    painter.rect_filled(rect.shrink(2.0), 6.0, tk::BG_RAISED);
                }
                let (w, h) = page.display_size(sources);
                let scale = (state.thumb / w.max(1.0)).min(state.thumb / h.max(1.0));
                let size = Vec2::new(w * scale, h * scale);
                let origin = rect.min + Vec2::new((cell.x - size.x) / 2.0, 8.0 + (state.thumb - size.y) / 2.0);
                let geom = PageGeom::new(origin, (w, h), scale);
                let page_clone = page.clone();
                page_view::paint_page(ui, ui.painter(), geom, &page_clone, sources, thumbs, engine);
                let painter = ui.painter();
                if color_sources {
                    if let Some(c) = source_color(&page_clone) {
                        painter.rect_filled(egui::Rect::from_min_size(geom.rect.left_bottom() + Vec2::new(0.0, 2.0), Vec2::new(geom.rect.width(), 3.0)), 0.0, c);
                    }
                }
                let text_color = if selected { tk::TEXT_PRIMARY } else { tk::TEXT_SECONDARY };
                painter.text(egui::pos2(rect.center().x, rect.bottom() - 12.0), egui::Align2::CENTER_CENTER, (i + 1).to_string(), Text::Label.font(), text_color);
                // Repères à droite du numéro : autre format, éléments ajoutés.
                let mut marks = String::new();
                if page_clone.size.is_some() {
                    marks.push_str(ui_kit::icons::phosphor::FRAME_CORNERS);
                }
                if !page_clone.overlays.is_empty() {
                    marks.push_str(ui_kit::icons::phosphor::PENCIL_SIMPLE);
                }
                if !marks.is_empty() {
                    painter.text(egui::pos2(rect.center().x + 14.0, rect.bottom() - 12.0), egui::Align2::LEFT_CENTER, marks, ui_kit::icons::font(12.0), text_color);
                }
            }
            if resp.double_clicked() {
                event = GridEvent::Open(i);
            } else if resp.clicked() {
                click(state, project, i, modifiers);
            }
            if resp.drag_started() {
                if !selected {
                    state.selected = vec![page.uid];
                    state.anchor = Some(i);
                }
                state.dragging = true;
            }
        }
        // Glisser : position d'insertion la plus proche du pointeur.
        if state.dragging {
            if let Some(p) = pointer {
                let mut best = count;
                let mut best_d = f32::MAX;
                for (i, r) in cells.iter().enumerate() {
                    for (at, x) in [(i, r.left()), (i + 1, r.right())] {
                        let d = (x - p.x).abs() + (r.center().y - p.y).abs() * 2.0;
                        if d < best_d {
                            best_d = d;
                            best = at;
                        }
                    }
                }
                state.drop_at = Some(best);
                // Barre d'insertion.
                let r = if best < count { cells[best] } else { cells.last().copied().unwrap_or(area) };
                let x = if best < count { r.left() } else { r.right() };
                ui.painter().line_segment([egui::pos2(x, r.top() + 6.0), egui::pos2(x, r.bottom() - 6.0)], egui::Stroke::new(3.0, tk::ACCENT_RUST));
                // Défilement automatique près des bords.
                let clip = ui.clip_rect();
                if p.y < clip.top() + 40.0 {
                    ui.scroll_with_delta(Vec2::new(0.0, 12.0));
                } else if p.y > clip.bottom() - 40.0 {
                    ui.scroll_with_delta(Vec2::new(0.0, -12.0));
                }
                ui.ctx().request_repaint();
            }
            if released {
                if let Some(at) = state.drop_at.take() {
                    let uids = state.selected.clone();
                    let before: Vec<u64> = project.pages.iter().map(|p| p.uid).collect();
                    let mut moved = project.clone();
                    moved.move_pages(&uids, at);
                    if moved.pages.iter().map(|p| p.uid).collect::<Vec<_>>() != before {
                        history.record(project);
                        *project = moved;
                        event = GridEvent::Changed;
                    }
                }
                state.dragging = false;
            }
        }
    });
    event
}

fn click(state: &mut PagesState, project: &Project, i: usize, m: egui::Modifiers) {
    let uid = project.pages[i].uid;
    if m.shift {
        let a = state.anchor.unwrap_or(i);
        let (lo, hi) = (a.min(i), a.max(i));
        state.selected = project.pages[lo..=hi].iter().map(|p| p.uid).collect();
    } else if m.command {
        if let Some(pos) = state.selected.iter().position(|u| *u == uid) {
            state.selected.remove(pos);
        } else {
            state.selected.push(uid);
        }
        state.anchor = Some(i);
    } else {
        state.selected = vec![uid];
        state.anchor = Some(i);
    }
}

/// Actions sur la sélection, communes à l'organisation et à la fusion.
pub enum PageAction {
    SelectAll,
    RotateLeft,
    RotateRight,
    Duplicate,
    Delete,
    Blank,
    InsertPdf,
    Extract,
    Resize,
    Original,
    Split,
}

/// Barre d'actions sur les pages sélectionnées.
pub fn actions_bar(ui: &mut egui::Ui, lang: &Lang, state: &mut PagesState, has_selection: bool, allow_insert: bool) -> Option<PageAction> {
    let mut a = None;
    ui.horizontal_wrapped(|ui| {
        if ui_kit::icon_button(ui, icons::SELECT_ALL, &lang.t("pages.select_all")).clicked() {
            a = Some(PageAction::SelectAll);
        }
        ui.separator();
        ui.add_enabled_ui(has_selection, |ui| {
            if ui_kit::icon_button(ui, icons::ROTATE_LEFT, &lang.t("viewer.rotate_left")).clicked() {
                a = Some(PageAction::RotateLeft);
            }
            if ui_kit::icon_button(ui, icons::ROTATE_RIGHT, &lang.t("viewer.rotate_right")).clicked() {
                a = Some(PageAction::RotateRight);
            }
            if ui_kit::icon_button(ui, icons::DUPLICATE, &lang.t("pages.duplicate")).clicked() {
                a = Some(PageAction::Duplicate);
            }
            if ui_kit::icon_button(ui, ui_kit::icons::TRASH, &lang.t("pages.delete")).clicked() {
                a = Some(PageAction::Delete);
            }
            if ui_kit::icon_button(ui, icons::EXTRACT, &lang.t("pages.extract")).clicked() {
                a = Some(PageAction::Extract);
            }
        });
        if allow_insert && ui_kit::icon_button(ui, icons::SPLIT, &lang.t("split.title")).clicked() {
            a = Some(PageAction::Split);
        }
        ui.separator();
        if ui_kit::icon_button(ui, icons::BLANK, &lang.t("pages.insert_blank")).clicked() {
            a = Some(PageAction::Blank);
        }
        if allow_insert && ui_kit::icon_button(ui, icons::INSERT, &lang.t("pages.insert_pdf")).clicked() {
            a = Some(PageAction::InsertPdf);
        }
        ui.separator();
        ui.add(egui::Slider::new(&mut state.thumb, 90.0..=320.0).show_value(false)).on_hover_text(lang.t("pages.thumb_size"));
    });
    // Deuxième ligne : changement de format des pages sélectionnées.
    ui.horizontal_wrapped(|ui| {
        ui.label(Text::Label.rich(lang.t("pages.format")).color(tk::TEXT_SECONDARY));
        paper_select(ui, "pages_paper", lang, &mut state.paper);
        orientation_select(ui, "pages_orientation", lang, &mut state.orientation);
        let fits = [lang.t("pages.fit_contain"), lang.t("pages.fit_actual"), lang.t("pages.fit_reflow")];
        let mut f = if state.reflow {
            2
        } else if state.fit == Fit::Contain {
            0
        } else {
            1
        };
        if ui_kit::select(ui, "pages_fit", &mut f, &fits) {
            state.reflow = f == 2;
            if f < 2 {
                state.fit = if f == 0 { Fit::Contain } else { Fit::Actual };
            }
        }
        ui.add_enabled_ui(has_selection, |ui| {
            let help = lang.t(if state.reflow { "pages.reflow_help" } else { "pages.apply_format_help" });
            if ui_kit::button_icon(ui, icons::RESIZE, &lang.t("pages.apply_format"), ButtonKind::Secondary).on_hover_text(help).clicked() {
                a = Some(PageAction::Resize);
            }
            if ui_kit::button(ui, &lang.t("pages.original_size"), ButtonKind::Quiet).clicked() {
                a = Some(PageAction::Original);
            }
        });
    });
    a
}

/// Applique une action ; renvoie `true` si le projet a changé. Les actions qui ont besoin
/// de l'application (insertion d'un PDF, extraction) sont traitées par l'appelant.
pub fn apply(action: &PageAction, project: &mut Project, history: &mut History, state: &mut PagesState) -> bool {
    let sel = state.indices(project);
    let selected = state.selected.clone();
    match action {
        PageAction::SelectAll => {
            state.selected = project.pages.iter().map(|p| p.uid).collect();
            false
        }
        PageAction::RotateLeft | PageAction::RotateRight => {
            history.record(project);
            for p in project.pages.iter_mut().filter(|p| selected.contains(&p.uid)) {
                p.rotation = if matches!(action, PageAction::RotateRight) { p.rotation.clockwise() } else { p.rotation.counter_clockwise() };
            }
            true
        }
        PageAction::Duplicate => {
            history.record(project);
            let at = sel.last().map(|i| i + 1).unwrap_or(project.pages.len());
            let copies: Vec<PageRef> = sel.iter().map(|i| project.pages[*i].duplicate()).collect();
            state.selected = copies.iter().map(|p| p.uid).collect();
            project.pages.splice(at..at, copies);
            true
        }
        PageAction::Delete => {
            // Un PDF garde au moins une page.
            if sel.len() >= project.pages.len() {
                return false;
            }
            history.record(project);
            project.remove_pages(&selected);
            state.selected.clear();
            true
        }
        PageAction::Blank => {
            history.record(project);
            let at = sel.last().map(|i| i + 1).unwrap_or(project.pages.len());
            let page = PageRef::blank(state.paper.size_pt(state.orientation));
            state.selected = vec![page.uid];
            project.pages.insert(at, page);
            true
        }
        // Texte réadapté : travail du moteur, mené par l'application (`App::start_reflow`).
        PageAction::Resize if state.reflow => false,
        PageAction::Resize => {
            history.record(project);
            let size = state.paper.size_pt(state.orientation);
            for p in project.pages.iter_mut().filter(|p| selected.contains(&p.uid)) {
                p.size = Some(size);
                p.fit = state.fit;
            }
            true
        }
        PageAction::Original => {
            history.record(project);
            for p in project.pages.iter_mut().filter(|p| selected.contains(&p.uid)) {
                // Une page vierge n'a pas de « taille d'origine » : elle garde la sienne.
                if matches!(p.source, PageSource::Pdf { .. }) {
                    p.size = None;
                }
            }
            true
        }
        PageAction::InsertPdf | PageAction::Extract | PageAction::Split => false,
    }
}

/// Projet fait des seules pages sélectionnées (extraction).
pub fn extract(project: &Project, state: &PagesState) -> Project {
    Project { pages: project.pages.iter().filter(|p| state.selected.contains(&p.uid)).cloned().collect(), path: None }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    if app.doc.is_none() {
        return super::viewer::show(app, ctx);
    }
    let lang = app.lang.clone();
    workspace(ctx, |ui| {
        let doc = app.doc.as_ref().unwrap();
        let n_sel = app.pages.indices(&doc.project).len();
        let total = doc.project.pages.len();
        ui.label(Text::Body.rich(lang.t("pages.intro")).color(tk::TEXT_SECONDARY));
        let action = actions_bar(ui, &lang, &mut app.pages, n_sel > 0, true);
        ui.label(
            Text::Label
                .rich(if n_sel > 0 { lang.tf("pages.selected", &[("count", &n_sel.to_string()), ("total", &total.to_string())]) } else { pages_label(&lang, total) })
                .color(tk::TEXT_SECONDARY),
        );
        if let Some(a) = action {
            match a {
                PageAction::InsertPdf => {
                    let doc = app.doc.as_ref().unwrap();
                    let at = app.pages.indices(&doc.project).last().map(|i| i + 1).unwrap_or(doc.project.pages.len());
                    app.browse_insert(at);
                }
                PageAction::Split => {
                    let doc = app.doc.as_ref().unwrap();
                    let title = doc.title(&lang);
                    let path = doc.project.path.clone();
                    app.split.open_for(path.as_deref(), &title, n_sel > 0);
                }
                PageAction::Resize if app.pages.reflow => app.start_reflow(),
                PageAction::Extract => {
                    let project = extract(&app.doc.as_ref().unwrap().project, &app.pages);
                    let name = format!("{}_{}.pdf", app.doc.as_ref().unwrap().title(&lang).trim_end_matches(".pdf"), lang.t("pages.extract_suffix"));
                    if let Some(path) = app.ask_save_path(&name) {
                        app.start_save(project, path, SaveKind::Copy);
                    }
                }
                other => {
                    let doc = app.doc.as_mut().unwrap();
                    if apply(&other, &mut doc.project, &mut doc.history, &mut app.pages) {
                        doc.dirty = true;
                    }
                }
            }
        }
        let doc = app.doc.as_mut().unwrap();
        match grid(ui, "organize_grid", &mut doc.project, &mut doc.history, &mut app.pages, &app.sources, &mut app.thumbs, &app.engine, false) {
            GridEvent::Changed => doc.dirty = true,
            GridEvent::Open(i) => {
                app.viewer.scroll_to = Some(i);
                app.viewer.current = i;
                app.section = crate::app::Section::Document;
            }
            GridEvent::None => {}
        }
    });
    // Suppr / Ctrl+A dans la grille.
    if !ctx.wants_keyboard_input() {
        let (del, all) = ctx.input(|i| (i.key_pressed(egui::Key::Delete), i.modifiers.command && i.key_pressed(egui::Key::A)));
        if let Some(doc) = app.doc.as_mut() {
            let a = if del {
                Some(PageAction::Delete)
            } else if all {
                Some(PageAction::SelectAll)
            } else {
                None
            };
            if let Some(a) = a {
                if apply(&a, &mut doc.project, &mut doc.history, &mut app.pages) {
                    doc.dirty = true;
                }
            }
        }
    }
}
