//! Annotation récursive : un texte (avec date, nom de fichier, numéro de page…) apposé sur
//! plusieurs PDF (fichiers choisis, un dossier, ou un dossier et ses sous-dossiers), avec
//! aperçu sur un vrai fichier.
//!
//! Mise en page (charte 01, page « une tâche ») : colonne de réglages en cartes (sources,
//! texte, position, sortie), action principale alignée à droite, aperçu à côté.

use super::page_view::{self, PageGeom};
use super::{color_button, family_select, icons, toggle_icon, workspace};
use crate::app::App;
use crate::engine::{self, Reply, StampEvent, StampReport};
use crate::geometry::Rect;
use crate::model::{Color, Overlay, PageRef, ShapeKind, SourceId, SourceInfo, Stroke};
use crate::stamp::{self, Anchor, Output, Scope, SourceMode, ANCHORS};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

struct Run {
    rx: Reply<StampReport>,
    events: Receiver<StampEvent>,
    done: usize,
    total: usize,
    current: PathBuf,
    errors: Vec<String>,
}

#[derive(Default)]
pub struct Stamp {
    pub options: stamp::StampOptions,
    pub folder: String,
    /// Fichiers choisis un par un (source « Fichiers »).
    chosen: Vec<PathBuf>,
    files: Vec<PathBuf>,
    excluded: HashSet<PathBuf>,
    /// Dernière liste établie : (source, dossier, fichiers choisis).
    scanned: Option<(SourceMode, String, usize)>,
    /// Fichier montré dans l'aperçu.
    preview_file: Option<PathBuf>,
    preview_open: Option<(PathBuf, Reply<SourceInfo>)>,
    preview: Option<SourceInfo>,
    output_folder: String,
    run: Option<Run>,
}

impl Stamp {
    /// Dépôt : un dossier devient la source (sous-dossiers selon le choix en cours) ;
    /// des fichiers PDF sont ajoutés aux fichiers choisis.
    pub fn drop_paths(&mut self, paths: Vec<PathBuf>) {
        if let Some(dir) = paths.iter().find(|p| p.is_dir()) {
            self.folder = dir.display().to_string();
            if self.options.source == SourceMode::Files {
                self.options.source = SourceMode::Tree;
            }
            return;
        }
        self.add_files(paths);
    }

    /// Ajoute des PDF aux fichiers choisis et passe sur la source « Fichiers ».
    pub fn add_files(&mut self, paths: Vec<PathBuf>) {
        let new = stamp::pdf_files(paths);
        if new.is_empty() {
            return;
        }
        self.preview_file = new.first().cloned();
        self.chosen.extend(new);
        self.chosen = stamp::pdf_files(std::mem::take(&mut self.chosen));
        self.options.source = SourceMode::Files;
    }

    /// Dossier de référence : sous-dossiers reproduits dans un dossier de sortie.
    fn root(&self) -> PathBuf {
        match self.options.source {
            SourceMode::Files => stamp::common_root(&self.chosen),
            _ => PathBuf::from(&self.folder),
        }
    }

    pub fn owned(&self) -> Vec<SourceId> {
        self.preview.iter().map(|p| p.id).collect()
    }

    fn included(&self) -> Vec<PathBuf> {
        self.files.iter().filter(|f| !self.excluded.contains(*f)).cloned().collect()
    }
}

pub fn poll(app: &mut App, now: f64) {
    let s = &mut app.stamp;
    // Source modifiée : nouvelle liste (les sorties d'une passe précédente sont écartées).
    let key = (s.options.source, s.folder.clone(), s.chosen.len());
    if s.scanned.as_ref() != Some(&key) {
        let root = PathBuf::from(&s.folder);
        let found = match s.options.source {
            SourceMode::Files => s.chosen.clone(),
            SourceMode::Folder if root.is_dir() => stamp::scan(&root, false),
            SourceMode::Tree if root.is_dir() => stamp::scan(&root, true),
            _ => vec![],
        };
        s.files = found.into_iter().filter(|f| !stamp::is_previous_output(f, &s.options.output)).collect();
        // Ancien réglage gardé à jour (réglages relus par une version précédente).
        s.options.recursive = s.options.source == SourceMode::Tree;
        s.excluded.retain(|f| s.files.contains(f));
        s.scanned = Some(key);
        if s.preview_file.as_ref().map(|p| !s.files.contains(p)).unwrap_or(true) {
            s.preview_file = s.files.first().cloned();
        }
    }
    // Aperçu : le fichier choisi est ouvert (sa vraie première / dernière page).
    let shown = s.preview.as_ref().and_then(|p| p.path.clone());
    if s.preview_file.is_some() && s.preview_file != shown && s.preview_open.is_none() {
        let f = s.preview_file.clone().unwrap();
        let rx = app.engine.open_file(&f, None);
        app.stamp.preview_open = Some((f, rx));
    }
    if let Some(r) = app.stamp.preview_open.as_ref().and_then(|(_, rx)| rx.try_recv().ok()) {
        let (path, _) = app.stamp.preview_open.take().unwrap();
        match r {
            Ok(info) => {
                app.sources.push(info.clone());
                if let Some(old) = app.stamp.preview.replace(info) {
                    app.release(vec![old.id]);
                }
            }
            // Fichier illisible : l'aperçu reste vide, l'erreur sera dans le bilan.
            Err(_) => {
                if let Some(old) = app.stamp.preview.take() {
                    app.release(vec![old.id]);
                }
                app.stamp.preview = Some(SourceInfo { id: 0, name: String::new(), path: Some(path), pages: vec![] });
            }
        }
    }
    let Some(run) = app.stamp.run.as_mut() else {
        return;
    };
    for ev in run.events.try_iter() {
        match ev {
            StampEvent::Progress { done, total, file } => {
                run.done = done;
                run.total = total;
                run.current = file;
            }
            StampEvent::Failed { file, error } => run.errors.push(format!("{} : {error}", file.display())),
        }
    }
    if let Ok(r) = run.rx.try_recv() {
        let run = app.stamp.run.take().unwrap();
        let ok = run.errors.is_empty();
        app.logo.finish(ok, now);
        if let Ok(report) = r {
            let text = app.lang.tf("stamp.report", &[("files", &report.files.to_string()), ("pages", &report.pages.to_string())]);
            app.toasts.push(if ok { Tone::Success } else { Tone::Warning }, app.lang.t("stamp.done"), text);
        }
        if !ok {
            app.toasts.push(Tone::Error, app.lang.tf("stamp.failed", &[("count", &run.errors.len().to_string())]), run.errors.join("\n"));
        }
        // La liste est relue : les nouveaux fichiers produits n'y apparaissent pas.
        app.stamp.scanned = None;
    }
}

fn start(app: &mut App, now: f64) {
    let s = &app.stamp;
    let root = s.root();
    let output = match &s.options.output {
        Output::Folder(_) => Output::Folder(PathBuf::from(&s.output_folder)),
        other => other.clone(),
    };
    let files: Vec<(PathBuf, PathBuf, Option<PathBuf>)> = s
        .included()
        .into_iter()
        .map(|f| {
            let out = stamp::output_path(&f, &root, &output);
            let backup = matches!(output, Output::Overwrite { backup: true }).then(|| stamp::backup_path(&f));
            (f, out, backup)
        })
        .collect();
    if files.is_empty() {
        return;
    }
    let (tx, events) = mpsc::channel();
    let total = files.len();
    let rx = app.engine.stamp(files, app.stamp.options.clone(), tx);
    app.stamp.run = Some(Run { rx, events, done: 0, total, current: PathBuf::new(), errors: vec![] });
    app.logo.start(now);
    app.save_settings();
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    workspace(ctx, |ui| {
        super::options_column(ui, "stamp_options", 440.0, |ui| options(app, ui, now));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(tk::BG_PANEL)).show_inside(ui, |ui| preview(app, ui));
    });
    if app.stamp.run.is_some() || app.stamp.preview_open.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

fn options(app: &mut App, ui: &mut egui::Ui, now: f64) {
    let lang = app.lang.clone();
    ui.label(Text::Heading.rich(lang.t("stamp.title")).color(tk::TEXT_PRIMARY));
    sources_card(app, ui, &lang);
    text_card(app, ui, &lang);
    position_card(app, ui, &lang);
    output_card(app, ui, &lang);
    actions(app, ui, &lang, now);
}

/// Titre court au-dessus d'une carte (charte : surtitre).
fn overline(ui: &mut egui::Ui, text: &str) {
    ui.add_space(tk::SPACE_2);
    ui.label(Text::Overline.rich(text).color(tk::TEXT_SECONDARY));
}

/// Sources : vignettes (fichiers choisis, dossier, dossier et sous-dossiers), puis le
/// dossier ou les fichiers, et la liste des PDF trouvés (décochables, cliquables pour
/// l'aperçu).
fn sources_card(app: &mut App, ui: &mut egui::Ui, lang: &crate::lang::Lang) {
    overline(ui, &lang.t("stamp.sources"));
    let labels = [lang.t("stamp.source_files"), lang.t("stamp.source_folder"), lang.t("stamp.source_tree")];
    let captions = [lang.t("stamp.source_files_caption"), lang.t("stamp.source_folder_caption"), lang.t("stamp.source_tree_caption")];
    let icons_list = [ui_kit::icons::phosphor::FILES, ui_kit::icons::phosphor::FOLDER_SIMPLE, ui_kit::icons::phosphor::TREE_STRUCTURE];
    let tiles: Vec<ui_kit::Tile> = (0..3).map(|i| ui_kit::Tile { icon: icons_list[i], label: &labels[i], caption: Some(&captions[i]) }).collect();
    let dialog = app.file_dialog();
    let s = &mut app.stamp;
    let mut mode = SourceMode::ALL.iter().position(|m| *m == s.options.source).unwrap_or(2);
    if ui_kit::choice_tiles(ui, &mut mode, &tiles) {
        s.options.source = SourceMode::ALL[mode];
    }
    ui.add_space(tk::SPACE_2);
    ui_kit::card(ui, |ui| {
        let mut browse_files = false;
        if s.options.source == SourceMode::Files {
            ui.horizontal(|ui| {
                browse_files = ui_kit::button_icon(ui, ui_kit::icons::phosphor::FILE_PLUS, &lang.t("stamp.add_files"), ButtonKind::Secondary).clicked();
                if !s.chosen.is_empty() && ui_kit::button(ui, &lang.t("stamp.clear"), ButtonKind::Quiet).clicked() {
                    s.chosen.clear();
                }
            });
        } else if ui_kit::path_field(ui, "stamp_folder", &mut s.folder, true) == ui_kit::PathAction::Browse {
            if let Some(dir) = dialog.clone().pick_folder() {
                s.folder = dir.display().to_string();
            }
        }
        if browse_files {
            if let Some(files) = dialog.add_filter("PDF", &["pdf"]).pick_files() {
                s.add_files(files);
            }
        }
        if s.files.is_empty() {
            return;
        }
        ui.add_space(tk::SPACE_2);
        ui.label(Text::Label.rich(lang.tf("stamp.found", &[("count", &s.included().len().to_string()), ("total", &s.files.len().to_string())])).color(tk::TEXT_SECONDARY));
        let root = s.root();
        egui::ScrollArea::vertical().max_height(200.0).id_salt("stamp_files").show(ui, |ui| {
            for f in s.files.clone() {
                let mut on = !s.excluded.contains(&f);
                let name = f.strip_prefix(&root).unwrap_or(&f).display().to_string();
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut on, "").changed() {
                        if on {
                            s.excluded.remove(&f);
                        } else {
                            s.excluded.insert(f.clone());
                        }
                    }
                    if ui.selectable_label(s.preview_file.as_ref() == Some(&f), Text::Label.rich(name)).on_hover_text(lang.t("stamp.click_preview")).clicked() {
                        s.preview_file = Some(f.clone());
                    }
                });
            }
        });
    });
}

/// Texte : modèle avec variables (pastilles à insérer), police, cadre, fond.
fn text_card(app: &mut App, ui: &mut egui::Ui, lang: &crate::lang::Lang) {
    overline(ui, &lang.t("stamp.text"));
    let o = &mut app.stamp.options;
    ui_kit::card(ui, |ui| {
        ui.add(egui::TextEdit::multiline(&mut o.template).desired_rows(2).desired_width(f32::INFINITY));
        // Variables : pastilles au libellé clair ; la valeur exacte s'affiche au survol.
        ui.horizontal_wrapped(|ui| {
            for var in ["date", "date_court", "heure", "fichier", "page", "pages"] {
                let chip = ui_kit::button(ui, &lang.t(&format!("stamp.chip_{var}")), ButtonKind::Quiet);
                if chip.on_hover_text(lang.t(&format!("stamp.var_{var}"))).clicked() {
                    o.template.push_str(&format!("{{{var}}}"));
                }
            }
        });
        ui.add_space(tk::SPACE_2);
        ui.horizontal_wrapped(|ui| {
            family_select(ui, "stamp_family", lang, &mut o.style.font.family);
            ui.add(egui::DragValue::new(&mut o.style.size).range(4.0..=96.0).speed(0.2).suffix(" pt"));
            if toggle_icon(ui, o.style.font.bold, icons::BOLD, &lang.t("props.bold")).clicked() {
                o.style.font.bold = !o.style.font.bold;
            }
            if toggle_icon(ui, o.style.font.italic, icons::ITALIC, &lang.t("props.italic")).clicked() {
                o.style.font.italic = !o.style.font.italic;
            }
            color_button(ui, &mut o.style.color, false);
        });
        ui_kit::setting_row(ui, &lang.t("stamp.frame"), None, |ui| {
            ui.checkbox(&mut o.frame, "");
        });
        ui_kit::setting_row(ui, &lang.t("stamp.background"), None, |ui| {
            let mut bg = o.background.is_some();
            if let Some(c) = o.background.as_mut() {
                color_button(ui, c, true);
            }
            if ui.checkbox(&mut bg, "").changed() {
                o.background = bg.then_some(Color::WHITE);
            }
        });
    });
}

/// Position : grille 3 × 3, distances au bord le plus proche, pages concernées.
fn position_card(app: &mut App, ui: &mut egui::Ui, lang: &crate::lang::Lang) {
    overline(ui, &lang.t("stamp.position"));
    let o = &mut app.stamp.options;
    ui_kit::card(ui, |ui| {
        ui.horizontal(|ui| {
            egui::Grid::new("stamp_anchor").spacing([2.0, 2.0]).show(ui, |ui| {
                for (i, a) in ANCHORS.iter().enumerate() {
                    let r = ui.add(egui::Button::new("").selected(o.anchor == *a).min_size(egui::vec2(22.0, 18.0)));
                    if r.on_hover_text(lang.t(anchor_key(*a))).clicked() {
                        o.anchor = *a;
                    }
                    if i % 3 == 2 {
                        ui.end_row();
                    }
                }
            });
            ui.add_space(tk::SPACE_4);
            // Distances à côté de la grille, en colonne : la carte reste étroite.
            egui::Grid::new("stamp_offsets").num_columns(2).spacing([tk::SPACE_2, tk::SPACE_2]).show(ui, |ui| {
                ui.label(ui_kit::icons::rich(ui_kit::icons::phosphor::ARROWS_LEFT_RIGHT, 16.0).color(tk::TEXT_SECONDARY)).on_hover_text(lang.t("stamp.offset_x"));
                ui.add(egui::DragValue::new(&mut o.offset_mm.0).range(0.0..=500.0).speed(0.5).suffix(" mm"));
                ui.end_row();
                ui.label(ui_kit::icons::rich(ui_kit::icons::phosphor::ARROWS_DOWN_UP, 16.0).color(tk::TEXT_SECONDARY)).on_hover_text(lang.t("stamp.offset_y"));
                ui.add(egui::DragValue::new(&mut o.offset_mm.1).range(0.0..=500.0).speed(0.5).suffix(" mm"));
                ui.end_row();
            });
        })
        .response
        .on_hover_text(lang.t("stamp.adapts"));
        let scopes = [Scope::First, Scope::All, Scope::Last];
        let labels: Vec<String> = scopes.iter().map(|s| lang.t(s.key())).collect();
        let mut si = scopes.iter().position(|s| *s == o.scope).unwrap_or(0);
        ui_kit::setting_row(ui, &lang.t("stamp.pages"), None, |ui| {
            if ui_kit::select(ui, "stamp_scope", &mut si, &labels) {
                o.scope = scopes[si];
            }
        });
    });
}

/// Sortie : à côté (suffixe), dans un autre dossier, ou à la place de l'original.
fn output_card(app: &mut App, ui: &mut egui::Ui, lang: &crate::lang::Lang) {
    overline(ui, &lang.t("stamp.output"));
    // Boîte préparée avant d'emprunter l'état de l'écran (rattachée à la fenêtre).
    let folder_dialog = app.file_dialog();
    let s = &mut app.stamp;
    let mut rescan = false;
    ui_kit::card(ui, |ui| {
        let kinds = [lang.t("stamp.out_suffix"), lang.t("stamp.out_folder"), lang.t("stamp.out_overwrite")];
        let mut k = match s.options.output {
            Output::Suffix(_) => 0,
            Output::Folder(_) => 1,
            Output::Overwrite { .. } => 2,
        };
        if ui_kit::select(ui, "stamp_output", &mut k, &kinds) {
            s.options.output = match k {
                0 => Output::Suffix("_annote".into()),
                1 => Output::Folder(PathBuf::new()),
                _ => Output::Overwrite { backup: true },
            };
            rescan = true;
        }
        match &mut s.options.output {
            Output::Suffix(suffix) => {
                ui_kit::setting_row(ui, &lang.t("stamp.suffix"), None, |ui| {
                    ui.add(egui::TextEdit::singleline(suffix).desired_width(120.0));
                });
            }
            Output::Folder(_) => {
                if ui_kit::path_field(ui, "stamp_out_folder", &mut s.output_folder, true) == ui_kit::PathAction::Browse {
                    if let Some(dir) = folder_dialog.pick_folder() {
                        s.output_folder = dir.display().to_string();
                    }
                }
            }
            Output::Overwrite { backup } => {
                ui_kit::setting_row(ui, &lang.t("stamp.backup"), None, |ui| {
                    ui.checkbox(backup, "");
                });
                if !*backup {
                    ui_kit::banner(ui, Tone::Warning, &lang.t("stamp.no_backup"), None);
                }
            }
        }
    });
    if rescan {
        s.scanned = None;
    }
}

/// Actions alignées à droite (secondaire puis principale), progression en dessous.
fn actions(app: &mut App, ui: &mut egui::Ui, lang: &crate::lang::Lang, now: f64) {
    ui.add_space(tk::SPACE_3);
    let s = &app.stamp;
    let ready = !s.included().is_empty() && !matches!(&s.options.output, Output::Folder(_) if s.output_folder.trim().is_empty()) && s.run.is_none();
    let run_label = lang.tf("stamp.run", &[("count", &s.included().len().to_string())]);
    let root = s.root();
    let (mut run, mut open) = (false, false);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add_enabled_ui(ready, |ui| {
            run = ui_kit::button_icon(ui, crate::ui::icons::STAMP, &run_label, ButtonKind::Primary).clicked();
        });
        if root.is_dir() {
            open = ui_kit::button_icon(ui, ui_kit::icons::FOLDER, &lang.t("stamp.open_folder"), ButtonKind::Secondary).clicked();
        }
    });
    if run {
        start(app, now);
    }
    if open {
        ui_kit::open_path(&root.display().to_string());
    }
    if let Some(run) = &app.stamp.run {
        let f = run.done as f32 / run.total.max(1) as f32;
        let name = run.current.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        ui_kit::progress_bar(ui, "stamp_progress", f, &name, &format!("{}/{}", run.done, run.total), &[]);
    }
}

fn anchor_key(a: Anchor) -> &'static str {
    match a {
        Anchor::TopLeft => "stamp.anchor_tl",
        Anchor::TopCenter => "stamp.anchor_tc",
        Anchor::TopRight => "stamp.anchor_tr",
        Anchor::MiddleLeft => "stamp.anchor_ml",
        Anchor::Center => "stamp.anchor_c",
        Anchor::MiddleRight => "stamp.anchor_mr",
        Anchor::BottomLeft => "stamp.anchor_bl",
        Anchor::BottomCenter => "stamp.anchor_bc",
        Anchor::BottomRight => "stamp.anchor_br",
    }
}

fn preview(app: &mut App, ui: &mut egui::Ui) {
    let lang = app.lang.clone();
    ui.add_space(tk::SPACE_2);
    ui.horizontal(|ui| {
        ui.add_space(tk::SPACE_3);
        ui.label(Text::Heading.rich(lang.t("stamp.preview")).color(tk::TEXT_PRIMARY));
        if let Some(p) = app.stamp.preview.as_ref().and_then(|p| p.path.as_ref()) {
            ui.label(Text::Label.rich(p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).color(tk::TEXT_SECONDARY));
        }
    });
    let Some(info) = app.stamp.preview.clone() else {
        ui_kit::banner(ui, Tone::Info, &lang.t("stamp.preview_empty"), None);
        return;
    };
    if info.pages.is_empty() {
        ui_kit::banner(ui, Tone::Warning, &lang.t("stamp.preview_failed"), None);
        return;
    }
    let o = &app.stamp.options;
    let index = if o.scope == Scope::Last { info.pages.len() - 1 } else { 0 };
    let size = info.pages[index];
    let avail = ui.available_size() - egui::vec2(32.0, 32.0);
    let scale = (avail.x / size.0).min(avail.y / size.1).max(0.1);
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
    let origin = rect.center() - egui::vec2(size.0 * scale, size.1 * scale) / 2.0;
    let geom = PageGeom::new(origin, size, scale);
    let mut page = PageRef::from_source(info.id, index as u16);
    // Tampon tel qu'il sera écrit : fond, cadre, texte (même calcul que le moteur).
    let (r, text) = engine::stamp_preview(o, size);
    if let Some(bg) = o.background {
        page.overlays.push(Overlay::Shape { rect: r, kind: ShapeKind::Rectangle, stroke: None, fill: Some(bg) });
    }
    if o.frame {
        page.overlays.push(Overlay::Shape {
            rect: r,
            kind: ShapeKind::Rectangle,
            stroke: Some(Stroke { color: o.style.color, width: (o.style.size / 12.0).max(0.8) }),
            fill: None,
        });
    }
    let content = stamp::text_box(&text, &o.style);
    let inner = Rect::new(r.x + stamp::PADDING, r.y + stamp::PADDING, content.0 + 1.0, content.1);
    page.overlays.push(Overlay::Text { rect: inner, text: crate::richtext::RichText::plain(&text, o.style.into(), o.style.align) });
    page_view::paint_page(ui, ui.painter(), geom, &page, &app.sources, &mut app.thumbs, &app.engine);
}
