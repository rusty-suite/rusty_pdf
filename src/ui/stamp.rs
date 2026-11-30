//! Annotation récursive : un texte (avec date, nom de fichier, numéro de page…) apposé sur
//! tous les PDF d'un dossier et de ses sous-dossiers, avec aperçu sur un vrai fichier.

use super::page_view::{self, PageGeom};
use super::{color_button, family_select, icons, toggle_icon, workspace};
use crate::app::App;
use crate::engine::{self, Reply, StampEvent, StampReport};
use crate::geometry::Rect;
use crate::model::{Color, Overlay, PageRef, ShapeKind, SourceId, SourceInfo, Stroke};
use crate::stamp::{self, Anchor, Output, Scope, ANCHORS};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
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
    files: Vec<PathBuf>,
    excluded: HashSet<PathBuf>,
    scanned: Option<(String, bool)>,
    /// Fichier montré dans l'aperçu.
    preview_file: Option<PathBuf>,
    preview_open: Option<(PathBuf, Reply<SourceInfo>)>,
    preview: Option<SourceInfo>,
    output_folder: String,
    run: Option<Run>,
}

impl Stamp {
    pub fn drop_paths(&mut self, paths: Vec<PathBuf>) {
        let Some(first) = paths.into_iter().next() else {
            return;
        };
        if first.is_dir() {
            self.folder = first.display().to_string();
        } else if let Some(parent) = first.parent() {
            self.folder = parent.display().to_string();
            self.preview_file = Some(first);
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
    // Dossier modifié : nouvelle liste (les sorties d'une passe précédente sont écartées).
    let key = (s.folder.clone(), s.options.recursive);
    if s.scanned.as_ref() != Some(&key) {
        let root = PathBuf::from(&s.folder);
        s.files = if root.is_dir() { stamp::scan(&root, s.options.recursive).into_iter().filter(|f| !stamp::is_previous_output(f, &s.options.output)).collect() } else { vec![] };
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
    let root = PathBuf::from(&s.folder);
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
        egui::SidePanel::left("stamp_options").resizable(false).exact_width(360.0).show_inside(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| options(app, ui, now));
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(tk::BG_PANEL)).show_inside(ui, |ui| preview(app, ui));
    });
    if app.stamp.run.is_some() || app.stamp.preview_open.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

fn options(app: &mut App, ui: &mut egui::Ui, now: f64) {
    let lang = app.lang.clone();
    ui.label(Text::Heading.rich(lang.t("stamp.title")).color(tk::TEXT_PRIMARY));
    ui.label(Text::Body.rich(lang.t("stamp.intro")).color(tk::TEXT_SECONDARY));
    // Dossier.
    ui.label(Text::Label.rich(lang.t("stamp.folder")).color(tk::TEXT_SECONDARY));
    if ui_kit::path_field(ui, "stamp_folder", &mut app.stamp.folder, true) == ui_kit::PathAction::Browse {
        let d = app.file_dialog();
        if let Some(dir) = d.pick_folder() {
            app.remember_dir(&dir);
            app.stamp.folder = dir.display().to_string();
        }
    }
    let o = &mut app.stamp.options;
    ui.checkbox(&mut o.recursive, Text::Label.rich(lang.t("stamp.recursive")));
    let s = &mut app.stamp;
    let n = s.included().len();
    ui.label(Text::Label.rich(lang.tf("stamp.found", &[("count", &n.to_string()), ("total", &s.files.len().to_string())])).color(tk::TEXT_SECONDARY));
    if !s.files.is_empty() {
        egui::CollapsingHeader::new(Text::Label.rich(lang.t("stamp.choose_files"))).show(ui, |ui| {
            let root = PathBuf::from(&s.folder);
            egui::ScrollArea::vertical().max_height(180.0).id_salt("stamp_files").show(ui, |ui| {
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
                        if ui.selectable_label(s.preview_file.as_ref() == Some(&f), Text::Label.rich(name)).clicked() {
                            s.preview_file = Some(f.clone());
                        }
                    });
                }
            });
        });
    }
    ui.separator();
    // Texte et variables.
    let o = &mut app.stamp.options;
    ui.label(Text::Label.rich(lang.t("stamp.text")).color(tk::TEXT_SECONDARY));
    ui.add(egui::TextEdit::multiline(&mut o.template).desired_rows(2).desired_width(f32::INFINITY));
    ui.horizontal_wrapped(|ui| {
        for var in ["{date}", "{date_court}", "{heure}", "{fichier}", "{page}", "{pages}"] {
            if ui.small_button(var).on_hover_text(lang.t(&format!("stamp.var_{}", var.trim_matches(|c| c == '{' || c == '}')))).clicked() {
                o.template.push_str(var);
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        family_select(ui, "stamp_family", &lang, &mut o.style.font.family);
        ui.add(egui::DragValue::new(&mut o.style.size).range(4.0..=96.0).speed(0.2).suffix(" pt"));
        if toggle_icon(ui, o.style.font.bold, icons::BOLD, &lang.t("props.bold")).clicked() {
            o.style.font.bold = !o.style.font.bold;
        }
        if toggle_icon(ui, o.style.font.italic, icons::ITALIC, &lang.t("props.italic")).clicked() {
            o.style.font.italic = !o.style.font.italic;
        }
        color_button(ui, &mut o.style.color, false);
    });
    ui.checkbox(&mut o.frame, Text::Label.rich(lang.t("stamp.frame")));
    ui.horizontal(|ui| {
        let mut bg = o.background.is_some();
        if ui.checkbox(&mut bg, Text::Label.rich(lang.t("stamp.background"))).changed() {
            o.background = bg.then_some(Color::WHITE);
        }
        if let Some(c) = o.background.as_mut() {
            color_button(ui, c, true);
        }
    });
    ui.separator();
    // Position : grille 3 × 3 + décalage.
    ui.label(Text::Label.rich(lang.t("stamp.position")).color(tk::TEXT_SECONDARY));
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
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(Text::Label.rich(lang.t("stamp.offset_x")));
                ui.add(egui::DragValue::new(&mut o.offset_mm.0).range(0.0..=500.0).speed(0.5).suffix(" mm"));
            });
            ui.horizontal(|ui| {
                ui.label(Text::Label.rich(lang.t("stamp.offset_y")));
                ui.add(egui::DragValue::new(&mut o.offset_mm.1).range(0.0..=500.0).speed(0.5).suffix(" mm"));
            });
        });
    });
    ui.label(Text::Label.rich(lang.t("stamp.adapts")).color(tk::TEXT_MUTED));
    // Pages.
    let scopes = [Scope::First, Scope::All, Scope::Last];
    let labels: Vec<String> = scopes.iter().map(|s| lang.t(s.key())).collect();
    let mut si = scopes.iter().position(|s| *s == o.scope).unwrap_or(0);
    ui_kit::setting_row(ui, &lang.t("stamp.pages"), None, |ui| {
        if ui_kit::select(ui, "stamp_scope", &mut si, &labels) {
            o.scope = scopes[si];
        }
    });
    ui.separator();
    // Sortie.
    ui.label(Text::Label.rich(lang.t("stamp.output")).color(tk::TEXT_SECONDARY));
    let kinds = [lang.t("stamp.out_suffix"), lang.t("stamp.out_folder"), lang.t("stamp.out_overwrite")];
    let mut k = match o.output {
        Output::Suffix(_) => 0,
        Output::Folder(_) => 1,
        Output::Overwrite { .. } => 2,
    };
    if ui_kit::select(ui, "stamp_output", &mut k, &kinds) {
        o.output = match k {
            0 => Output::Suffix("_annote".into()),
            1 => Output::Folder(PathBuf::new()),
            _ => Output::Overwrite { backup: true },
        };
        app.stamp.scanned = None;
    }
    // Boîte préparée avant d'emprunter l'état de l'écran (rattachée à la fenêtre).
    let folder_dialog = app.file_dialog();
    let s = &mut app.stamp;
    match &mut s.options.output {
        Output::Suffix(suffix) => {
            ui.horizontal(|ui| {
                ui.label(Text::Label.rich(lang.t("stamp.suffix")));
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
            ui.checkbox(backup, Text::Label.rich(lang.t("stamp.backup")));
            if !*backup {
                ui_kit::banner(ui, Tone::Warning, &lang.t("stamp.no_backup"), None);
            }
        }
    }
    ui.add_space(tk::SPACE_2);
    let ready = !s.included().is_empty() && !matches!(&s.options.output, Output::Folder(_) if s.output_folder.trim().is_empty()) && s.run.is_none();
    let run_label = lang.tf("stamp.run", &[("count", &s.included().len().to_string())]);
    let mut run = false;
    ui.add_enabled_ui(ready, |ui| {
        run = ui_kit::button_icon(ui, crate::ui::icons::STAMP, &run_label, ButtonKind::Primary).clicked();
    });
    if run {
        start(app, now);
    }
    if let Some(run) = &app.stamp.run {
        let f = run.done as f32 / run.total.max(1) as f32;
        let name = run.current.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        ui_kit::progress_bar(ui, "stamp_progress", f, &name, &format!("{}/{}", run.done, run.total), &[]);
    }
    let folder_ok = !app.stamp.folder.is_empty() && Path::new(&app.stamp.folder).is_dir();
    if folder_ok && ui_kit::button_icon(ui, ui_kit::icons::FOLDER, &lang.t("stamp.open_folder"), ButtonKind::Quiet).clicked() {
        ui_kit::open_path(&app.stamp.folder);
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
        ui.label(Text::Body.rich(lang.t("stamp.preview_empty")).color(tk::TEXT_SECONDARY));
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
