//! Écrans de Rusty PDF et éléments partagés.

pub mod content_edit;
pub mod convert;
pub mod dialogs;
pub mod injection;
pub mod merge;
pub mod ocr;
pub mod page_view;
pub mod pages;
pub mod print;
pub mod props;
pub mod settings;
pub mod split;
pub mod stamp;
pub mod text_edit;
pub mod text_select;
pub mod thumbs;
pub mod translate;
pub mod viewer;

use crate::app::{App, Confirm, Section};
use crate::fonts::Family;
use crate::lang::Lang;
use crate::model::Color;
use crate::paper::{self, Orientation, Paper};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text};
use std::path::PathBuf;

/// Symboles propres à Rusty PDF, pris dans le jeu Phosphor de la charte (catalogue du
/// kit : `icons::phosphor`). À proposer au catalogue commun s'ils servent ailleurs.
/// Colonne d'options à gauche d'une page (annotation, conversion) : largeur réglable à la
/// souris, et barre de défilement à côté du contenu (une barre flottante recouvrait les
/// champs du bord droit).
pub fn options_column(ui: &mut egui::Ui, id: &str, default_width: f32, add: impl FnOnce(&mut egui::Ui)) {
    egui::SidePanel::left(id.to_string()).resizable(true).default_width(default_width).width_range(340.0..=720.0).show_inside(ui, |ui| {
        ui.style_mut().spacing.scroll.floating = false;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // Marge à droite : les champs ne touchent pas la barre de défilement.
            ui.set_max_width(ui.available_width() - 8.0);
            add(ui)
        });
    });
}

pub mod icons {
    use rusty_ui::icons::phosphor as ph;
    pub const DOCUMENT: &str = ph::FILE_PDF;
    pub const PAGES: &str = ph::SQUARES_FOUR;
    pub const MERGE: &str = ph::STACK;
    pub const CONVERT: &str = ph::SWAP;
    pub const STAMP: &str = ph::STAMP;
    pub const PRINT: &str = ph::PRINTER;
    pub const SAVE: &str = ph::FLOPPY_DISK;
    pub const OPEN: &str = ph::FOLDER_OPEN;
    pub const NEW: &str = ph::FILE_PLUS;
    pub const UNDO: &str = ph::ARROW_U_UP_LEFT;
    pub const REDO: &str = ph::ARROW_U_UP_RIGHT;
    pub const ZOOM_IN: &str = ph::MAGNIFYING_GLASS_PLUS;
    pub const ZOOM_OUT: &str = ph::MAGNIFYING_GLASS_MINUS;
    pub const FIT_WIDTH: &str = ph::ARROWS_OUT_LINE_HORIZONTAL;
    pub const ROTATE_LEFT: &str = ph::ARROW_COUNTER_CLOCKWISE;
    pub const ROTATE_RIGHT: &str = ph::ARROW_CLOCKWISE;
    pub const SELECT: &str = ph::CURSOR;
    pub const CONTENT_EDIT: &str = ph::PENCIL;
    pub const TEXT: &str = ph::TEXT_T;
    pub const IMAGE: &str = ph::IMAGE;
    pub const RECTANGLE: &str = ph::RECTANGLE;
    pub const ELLIPSE: &str = ph::CIRCLE;
    pub const LINE: &str = ph::LINE_SEGMENT;
    pub const HIGHLIGHT: &str = ph::HIGHLIGHTER_CIRCLE;
    pub const WHITEOUT: &str = ph::PAINT_ROLLER;
    pub const ERASER: &str = ph::ERASER;
    /// Fermer le document (différente de la croix de la fenêtre).
    pub const CLOSE_DOCUMENT: &str = ph::FILE_X;
    /// Analyse des injections de prompt.
    pub const INJECTION: &str = ph::SHIELD_WARNING;
    pub const INK: &str = ph::SIGNATURE;
    pub const DUPLICATE: &str = ph::COPY;
    pub const INSERT: &str = ph::FILE_ARROW_UP;
    pub const BLANK: &str = ph::FILE_PLUS;
    pub const EXTRACT: &str = ph::EXPORT;
    pub const RESIZE: &str = ph::FRAME_CORNERS;
    pub const SPLIT: &str = ph::SCISSORS;
    pub const PAGE_ADD: &str = ph::FILE_PLUS;
    pub const PAGE_REMOVE: &str = ph::FILE_MINUS;
    pub const UP: &str = ph::CARET_UP;
    pub const DOWN: &str = ph::CARET_DOWN;
    pub const SELECT_ALL: &str = ph::CHECKS;
    pub const BOLD: &str = ph::TEXT_B;
    pub const ITALIC: &str = ph::TEXT_ITALIC;
    pub const UNDERLINE: &str = ph::TEXT_UNDERLINE;
    pub const LIST_BULLETS: &str = ph::LIST_BULLETS;
    pub const LIST_NUMBERS: &str = ph::LIST_NUMBERS;
    pub const ALIGN_LEFT: &str = ph::TEXT_ALIGN_LEFT;
    pub const ALIGN_CENTER: &str = ph::TEXT_ALIGN_CENTER;
    pub const ALIGN_RIGHT: &str = ph::TEXT_ALIGN_RIGHT;
    pub const ADD: &str = ph::PLUS;
}

/// Zone de travail sans défilement imposé : l'éditeur et les grilles de pages gèrent leur
/// propre défilement (le `content` du kit en ajoute un, qui gênerait le zoom et les panneaux).
pub fn workspace(ctx: &egui::Context, add: impl FnOnce(&mut egui::Ui)) {
    let panel = egui::CentralPanel::default().frame(egui::Frame::new().fill(tk::BG_WINDOW).inner_margin(ui_kit::theme::margin(tk::SPACE_4))).show(ctx, |ui| {
        ui.spacing_mut().item_spacing.y = tk::SPACE_3;
        add(ui)
    });
    ui_kit::keyboard::register_rect(ctx, ui_kit::Zone::Content, panel.response.rect);
}

/// Écran vide : explication + zone de dépôt + actions.
pub fn empty_state(ui: &mut egui::Ui, title: &str, text: &str) -> ui_kit::DropResult {
    ui.add_space(tk::SPACE_6);
    ui.label(Text::Title.rich(title).color(tk::TEXT_PRIMARY));
    ui.label(Text::Body.rich(text).color(tk::TEXT_SECONDARY));
    ui.add_space(tk::SPACE_3);
    ui_kit::drop_zone(ui, 160.0)
}

/// Actions de la barre d'outils (à droite du titre).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ToolbarAction {
    None,
    Open,
    New,
    NewWindow,
    Save,
    SaveAs,
    Print,
    Close,
}

pub fn toolbar(app: &App, ui: &mut egui::Ui) -> ToolbarAction {
    let mut a = ToolbarAction::None;
    let l = &app.lang;
    let has_doc = app.doc.is_some();
    let doc_section = matches!(app.section, Section::Document | Section::Pages);
    // Ordre de droite à gauche (mise en page de la barre du kit).
    if has_doc && doc_section {
        if ui_kit::shortcut_hint(ui_kit::icon_button(ui, icons::PRINT, &l.t("toolbar.print")), crate::keys::PRINT).clicked() {
            a = ToolbarAction::Print;
        }
        ui.add_enabled_ui(!app.is_saving(), |ui| {
            if ui_kit::shortcut_hint(ui_kit::icon_button(ui, icons::SAVE, &l.t("toolbar.save_as")), crate::keys::SAVE_AS).clicked() {
                a = ToolbarAction::SaveAs;
            }
            let dirty = app.doc.as_ref().map(|d| d.dirty).unwrap_or(false);
            if ui_kit::shortcut_hint(ui_kit::button_icon(ui, icons::SAVE, &l.t("toolbar.save"), if dirty { ButtonKind::Primary } else { ButtonKind::Secondary }), crate::keys::SAVE).clicked() {
                a = ToolbarAction::Save;
            }
        });
        // Fermer le document : icône propre (document barré) et placée loin du coin droit,
        // pour ne jamais être confondue avec la croix de la fenêtre qui quitte le programme.
        ui.separator();
        if ui_kit::icon_button(ui, icons::CLOSE_DOCUMENT, &l.t("toolbar.close")).clicked() {
            a = ToolbarAction::Close;
        }
        ui.separator();
    }
    if ui_kit::shortcut_hint(ui_kit::icon_button(ui, icons::NEW, &l.t("toolbar.new")), crate::keys::NEW).clicked() {
        a = ToolbarAction::New;
    }
    if ui_kit::shortcut_hint(ui_kit::icon_button(ui, icons::OPEN, &l.t("toolbar.open")), crate::keys::OPEN).clicked() {
        a = ToolbarAction::Open;
    }
    if ui_kit::shortcut_hint(ui_kit::icon_button(ui, ui_kit::icons::phosphor::APP_WINDOW, &l.t("toolbar.new_window")), crate::keys::NEW_WINDOW).clicked() {
        a = ToolbarAction::NewWindow;
    }
    a
}

pub fn run_toolbar(app: &mut App, a: ToolbarAction) {
    match a {
        ToolbarAction::None => {}
        ToolbarAction::Open => app.browse_open(),
        ToolbarAction::New => app.new_document(),
        ToolbarAction::NewWindow => app.new_window(),
        ToolbarAction::Save => app.save_document(false, None),
        ToolbarAction::SaveAs => app.save_document(true, None),
        ToolbarAction::Print => app.print.open_for_document(app.doc.is_some()),
        ToolbarAction::Close => app.request_close_document(),
    }
}

/// Fichiers déposés sur la fenêtre : chaque écran a son usage.
pub fn handle_drop(app: &mut App, files: Vec<PathBuf>) {
    match app.section {
        Section::Merge => app.merge.drop_files(files, &app.engine),
        Section::Convert => app.convert.add_files(files),
        Section::Stamp => app.stamp.drop_paths(files),
        Section::Document | Section::Pages => {
            // Images déposées sur un document ouvert : posées sur la page visée.
            let (images, files): (Vec<PathBuf>, Vec<PathBuf>) = if app.doc.is_some() && app.section == Section::Document {
                files.into_iter().partition(|p| viewer::is_image(p))
            } else {
                (vec![], files)
            };
            if !images.is_empty() {
                let pointer = app.pointer_at_drop;
                viewer::load_batch(app, images, pointer);
            }
            if files.is_empty() {
                return;
            }
            if app.doc.is_some() && files.iter().any(|p| crate::convert::kind_of(p) == crate::convert::InputKind::Pdf) {
                app.confirm = Some(Confirm::Dropped(files));
            } else {
                app.request_open(files);
            }
        }
    }
}

// ── Contrôles partagés ──────────────────────────────────────────────────────────

/// Liste des formats (standard + personnalisé). Renvoie `true` si modifié.
pub fn paper_select(ui: &mut egui::Ui, id: &str, lang: &Lang, paper: &mut Paper) -> bool {
    let mut labels: Vec<String> = paper::STANDARD.iter().map(|p| p.label()).collect();
    labels.push(lang.t("paper.custom"));
    let mut i = paper::STANDARD.iter().position(|p| p == paper).unwrap_or(paper::STANDARD.len());
    let mut changed = false;
    if ui_kit::select(ui, id, &mut i, &labels) {
        *paper = paper::STANDARD.get(i).copied().unwrap_or(Paper::Custom { w_mm: 150.0, h_mm: 150.0 });
        changed = true;
    }
    if let Paper::Custom { w_mm, h_mm } = paper {
        ui.horizontal(|ui| {
            changed |= ui.add(egui::DragValue::new(w_mm).range(20.0..=2000.0).suffix(" mm").speed(1.0)).changed();
            ui.label("×");
            changed |= ui.add(egui::DragValue::new(h_mm).range(20.0..=2000.0).suffix(" mm").speed(1.0)).changed();
        });
    }
    changed
}

pub fn orientation_select(ui: &mut egui::Ui, id: &str, lang: &Lang, o: &mut Orientation) -> bool {
    let labels = [lang.t("paper.portrait"), lang.t("paper.landscape")];
    let mut i = if *o == Orientation::Portrait { 0 } else { 1 };
    if ui_kit::select(ui, id, &mut i, &labels) {
        *o = if i == 0 { Orientation::Portrait } else { Orientation::Landscape };
        return true;
    }
    false
}

/// Nom affiché d'une famille (intégrée : traduit ; importée : son nom).
pub fn family_label(f: Family, lang: &Lang) -> String {
    match (f.key(), f) {
        (Some(k), _) => lang.t(k),
        (None, Family::Custom(id)) => crate::fonts::custom_name(id).unwrap_or_else(|| lang.t("font.sans")),
        _ => String::new(),
    }
}

/// Liste des polices : intégrées puis importées.
pub fn family_select(ui: &mut egui::Ui, id: &str, lang: &Lang, f: &mut Family) -> bool {
    let all = crate::fonts::families();
    let labels: Vec<String> = all.iter().map(|x| family_label(*x, lang)).collect();
    let mut i = all.iter().position(|x| x == f).unwrap_or(0);
    if ui_kit::select(ui, id, &mut i, &labels) {
        *f = all[i];
        return true;
    }
    false
}

/// Pastille de couleur avec sélecteur (transparence comprise si `alpha`).
pub fn color_button(ui: &mut egui::Ui, color: &mut Color, alpha: bool) -> bool {
    let mut c = color.to_egui();
    let alpha = if alpha { egui::color_picker::Alpha::OnlyBlend } else { egui::color_picker::Alpha::Opaque };
    let changed = egui::color_picker::color_edit_button_srgba(ui, &mut c, alpha).changed();
    if changed {
        *color = Color::from_egui(c);
    }
    changed
}

/// Bouton bascule à icône (outil actif, gras, alignement…).
pub fn toggle_icon(ui: &mut egui::Ui, on: bool, icon: &str, tip: &str) -> egui::Response {
    let r = ui.add(egui::Button::new(ui_kit::icons::rich(icon, 16.0)).selected(on).min_size(egui::vec2(30.0, 28.0)));
    r.on_hover_text(tip)
}

/// Libellé « n pages ».
pub fn pages_label(lang: &Lang, n: usize) -> String {
    lang.tf(if n == 1 { "unit.page" } else { "unit.pages" }, &[("count", &n.to_string())])
}
