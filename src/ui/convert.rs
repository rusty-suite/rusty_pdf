//! Conversion en PDF : Markdown, texte, images, documents bureautiques.
//!
//! Aperçu fidèle : le fichier choisi est réellement converti avec les réglages en cours
//! (après une courte pause dans la saisie), puis affiché page par page.

use super::page_view::{self, PageGeom};
use super::{family_select, icons, orientation_select, pages_label, paper_select, workspace};
use crate::app::{App, SaveKind};
use crate::convert::{self, ConvertOptions, InputKind};
use crate::engine::{EngineError, Reply};
use crate::geometry::Fit;
use crate::model::{PageRef, Project, SourceId, SourceInfo};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};
use std::path::{Path, PathBuf};

/// Délai entre la dernière modification d'un réglage et la mise à jour de l'aperçu.
const PREVIEW_DELAY: f64 = 0.4;

/// Destination d'une conversion lancée.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Editor,
    Single(PathBuf),
    /// Un PDF à côté de chaque fichier d'origine.
    PerFile,
}

struct Run {
    target: Target,
    queue: Vec<PathBuf>,
    current: Option<(PathBuf, Reply<Vec<u8>>)>,
    /// PDF produits, ouverts comme sources (éditeur, PDF unique).
    opening: Vec<Reply<SourceInfo>>,
    sources: Vec<SourceInfo>,
    written: usize,
    errors: Vec<String>,
    total: usize,
}

#[derive(Default)]
pub struct Convert {
    pub files: Vec<PathBuf>,
    pub options: ConvertOptions,
    /// Fichier montré dans l'aperçu.
    pub selected: usize,
    changed_at: Option<f64>,
    preview_key: Option<(PathBuf, ConvertOptions)>,
    preview_rx: Option<Reply<Vec<u8>>>,
    preview_open: Option<Reply<SourceInfo>>,
    preview: Option<SourceInfo>,
    preview_error: Option<String>,
    run: Option<Run>,
    office: Option<Option<PathBuf>>,
}

impl Convert {
    pub fn add_files(&mut self, files: Vec<PathBuf>) {
        for f in files {
            if convert::kind_of(&f) != InputKind::Unsupported && !self.files.contains(&f) {
                self.files.push(f);
            }
        }
        self.selected = self.selected.min(self.files.len().saturating_sub(1));
        self.changed_at = Some(0.0);
    }

    /// Source d'aperçu (gardée tant qu'elle est affichée).
    pub fn owned(&self) -> Vec<SourceId> {
        self.preview.iter().map(|p| p.id).chain(self.run.iter().flat_map(|r| r.sources.iter().map(|s| s.id))).collect()
    }

    fn running(&self) -> bool {
        self.run.is_some()
    }
}

pub fn poll(app: &mut App, now: f64) {
    // Aperçu : relancé après une pause dans les réglages.
    let c = &mut app.convert;
    let wanted = c.files.get(c.selected).cloned().map(|f| (f, c.options));
    if wanted.is_some() && wanted != c.preview_key && c.preview_rx.is_none() && c.preview_open.is_none() {
        let due = c.changed_at.map(|t| now - t >= PREVIEW_DELAY || t == 0.0).unwrap_or(true);
        if due {
            let (file, options) = wanted.clone().unwrap();
            c.preview_rx = Some(app.engine.convert(file, options));
            c.preview_key = wanted;
            c.changed_at = None;
        }
    }
    if let Some(r) = app.convert.preview_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        app.convert.preview_rx = None;
        match r {
            Ok(bytes) => {
                app.convert.preview_open = Some(app.open_bytes("preview.pdf".into(), bytes));
                app.convert.preview_error = None;
            }
            Err(e) => app.convert.preview_error = Some(error_text(app, e)),
        }
    }
    if let Some(r) = app.convert.preview_open.as_ref().and_then(|rx| rx.try_recv().ok()) {
        app.convert.preview_open = None;
        if let Ok(info) = r {
            app.sources.push(info.clone());
            if let Some(old) = app.convert.preview.replace(info) {
                app.release(vec![old.id]);
            }
        }
    }
    poll_run(app, now);
}

fn error_text(app: &App, e: EngineError) -> String {
    match e {
        EngineError::Failed(m) if m == "office_missing" => app.lang.t("convert.office_missing"),
        EngineError::Failed(m) if m == "unsupported" => app.lang.t("open.unsupported"),
        EngineError::Failed(m) => m,
        EngineError::Password => app.lang.t("password.title"),
    }
}

/// Fichier PDF à côté de l'original, sans écraser un fichier existant.
fn sibling_pdf(input: &Path) -> PathBuf {
    let stem = input.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "document".into());
    let dir = input.parent().unwrap_or(Path::new("."));
    let mut p = dir.join(format!("{stem}.pdf"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem} ({n}).pdf"));
        n += 1;
    }
    p
}

/// Clic droit « Convertir en PDF » : un PDF à côté de chaque fichier, sans autre question.
/// Pendant une conversion de ce type, les nouveaux fichiers rejoignent la file.
pub fn convert_beside(app: &mut App, files: Vec<PathBuf>) {
    let files: Vec<PathBuf> = files.into_iter().filter(|f| !matches!(convert::kind_of(f), InputKind::Unsupported | InputKind::Pdf)).collect();
    if files.is_empty() {
        return;
    }
    app.section = crate::app::Section::Convert;
    if let Some(run) = app.convert.run.as_mut().filter(|r| r.target == Target::PerFile) {
        run.total += files.len();
        run.queue.extend(files.iter().cloned());
        app.convert.add_files(files);
        return;
    }
    if app.convert.run.is_none() {
        app.convert.files.clear();
        app.convert.selected = 0;
        app.convert.add_files(files);
        start_run(app, Target::PerFile);
    } else {
        // Autre conversion en cours : les fichiers attendent dans la liste.
        app.convert.add_files(files);
    }
}

fn start_run(app: &mut App, target: Target) {
    let files = app.convert.files.clone();
    let mut run = Run { total: files.len(), target, queue: files, current: None, opening: vec![], sources: vec![], written: 0, errors: vec![] };
    // Uniquement des images, vers un seul document : une seule passe du moteur (une page
    // par image), plus rapide qu'un PDF intermédiaire par image.
    if run.target != Target::PerFile && run.queue.len() > 1 && run.queue.iter().all(|f| convert::kind_of(f) == InputKind::Image) {
        let images = std::mem::take(&mut run.queue);
        let first = images[0].clone();
        run.current = Some((first, app.engine.convert_images(images, app.convert.options)));
    }
    app.convert.run = Some(run);
}

fn poll_run(app: &mut App, now: f64) {
    let Some(mut run) = app.convert.run.take() else {
        return;
    };
    let options = app.convert.options;
    if run.current.is_none() && !run.queue.is_empty() {
        let f = run.queue.remove(0);
        let rx = app.engine.convert(f.clone(), options);
        run.current = Some((f, rx));
        app.logo.start(now);
    }
    if let Some(r) = run.current.as_ref().and_then(|(_, rx)| rx.try_recv().ok()) {
        let (file, _) = run.current.take().unwrap();
        let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        match r {
            Ok(bytes) => match run.target {
                Target::PerFile => match crate::engine::write_atomic(&sibling_pdf(&file), &bytes) {
                    Ok(()) => run.written += 1,
                    Err(e) => run.errors.push(format!("{name} : {e}")),
                },
                _ => run.opening.push(app.open_bytes(format!("{name}.pdf"), bytes)),
            },
            Err(e) => run.errors.push(format!("{name} : {}", error_text(app, e))),
        }
    }
    let mut i = 0;
    while i < run.opening.len() {
        match run.opening[i].try_recv() {
            Ok(Ok(info)) => {
                app.sources.push(info.clone());
                run.sources.push(info);
                run.opening.remove(i);
            }
            Ok(Err(e)) => {
                run.errors.push(error_text(app, e));
                run.opening.remove(i);
            }
            Err(_) => i += 1,
        }
    }
    let finished = run.queue.is_empty() && run.current.is_none() && run.opening.is_empty();
    if !finished {
        app.convert.run = Some(run);
        return;
    }
    app.logo.finish(run.errors.is_empty(), now);
    if !run.errors.is_empty() {
        app.toasts.push(Tone::Error, app.lang.t("convert.some_failed"), run.errors.join("\n"));
    }
    // Les sources gardent l'ordre de la liste des fichiers.
    let mut project = Project::default();
    let owned: Vec<SourceId> = run.sources.iter().map(|s| s.id).collect();
    for s in &run.sources {
        project.insert_source(s, None);
    }
    match run.target {
        Target::PerFile => {
            app.toasts.push(Tone::Success, app.lang.t("convert.done"), app.lang.tf("convert.written", &[("count", &run.written.to_string())]));
        }
        Target::Editor if !project.pages.is_empty() => app.adopt_project(project, owned),
        Target::Single(path) if !project.pages.is_empty() => {
            app.start_save(project, path, SaveKind::Copy);
            // Sources libérées une fois l'enregistrement lancé (le moteur traite dans l'ordre).
            app.release(owned);
        }
        _ => {}
    }
}

fn browse(app: &mut App) {
    let dialog = app.file_dialog().add_filter(app.lang.t("dialog.convertible"), &convertible_exts());
    if let Some(files) = dialog.pick_files() {
        if let Some(f) = files.first() {
            app.remember_dir(f);
        }
        app.convert.add_files(files);
    }
}

fn convertible_exts() -> Vec<&'static str> {
    convert::all_extensions().into_iter().filter(|e| *e != "pdf").collect()
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let lang = app.lang.clone();
    let now = ctx.input(|i| i.time);
    workspace(ctx, |ui| {
        if app.convert.files.is_empty() {
            egui::ScrollArea::vertical().show(ui, |ui| {
                if let ui_kit::DropResult::Browse = super::empty_state(ui, &lang.t("convert.title"), &lang.t("convert.intro")) {
                    browse(app);
                }
                ui.label(Text::Label.rich(lang.t("convert.formats")).color(tk::TEXT_MUTED));
            });
            return;
        }
        let before = app.convert.options;
        egui::SidePanel::left("convert_options").resizable(false).exact_width(400.0).show_inside(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| options_panel(app, ui));
        });
        if app.convert.options != before {
            app.convert.changed_at = Some(now);
            app.save_settings();
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(tk::BG_PANEL)).show_inside(ui, |ui| preview(app, ui));
    });
    if app.convert.changed_at.is_some() || app.convert.preview_rx.is_some() || app.convert.running() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

fn options_panel(app: &mut App, ui: &mut egui::Ui) {
    let lang = app.lang.clone();
    ui.label(Text::Heading.rich(lang.t("convert.files")).color(tk::TEXT_PRIMARY));
    let mut remove = None;
    for (i, f) in app.convert.files.iter().enumerate() {
        let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        ui.horizontal(|ui| {
            if ui.selectable_label(i == app.convert.selected, Text::Body.rich(&name)).on_hover_text(f.display().to_string()).clicked() {
                app.convert.selected = i;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui_kit::icon_button(ui, ui_kit::icons::CLOSE, &lang.t("convert.remove")).clicked() {
                    remove = Some(i);
                }
            });
        });
    }
    if let Some(i) = remove {
        app.convert.files.remove(i);
        app.convert.selected = app.convert.selected.min(app.convert.files.len().saturating_sub(1));
        if app.convert.files.is_empty() {
            app.convert.preview_key = None;
            if let Some(p) = app.convert.preview.take() {
                app.release(vec![p.id]);
            }
        }
    }
    if ui_kit::button_icon(ui, icons::ADD, &lang.t("convert.add"), ButtonKind::Quiet).clicked() {
        browse(app);
    }
    // LibreOffice requis pour les documents bureautiques.
    if app.convert.files.iter().any(|f| convert::kind_of(f) == InputKind::Office) {
        let found = app.convert.office.get_or_insert_with(convert::office::find_soffice).clone();
        if found.is_none() {
            ui_kit::banner(ui, Tone::Warning, &lang.t("convert.office_missing"), Some(&lang.t("convert.office_help")));
        }
    }
    ui.separator();
    let o = &mut app.convert.options;
    ui.label(Text::Heading.rich(lang.t("convert.layout")).color(tk::TEXT_PRIMARY));
    ui_kit::setting_row(ui, &lang.t("convert.paper"), None, |ui| {
        paper_select(ui, "conv_paper", &lang, &mut o.paper);
    });
    ui_kit::setting_row(ui, &lang.t("convert.orientation"), None, |ui| {
        orientation_select(ui, "conv_orientation", &lang, &mut o.orientation);
    });
    ui_kit::setting_row(ui, &lang.t("convert.margin"), None, |ui| {
        ui.add(egui::DragValue::new(&mut o.margin_mm).range(0.0..=80.0).speed(0.5).suffix(" mm"));
    });
    ui_kit::setting_row(ui, &lang.t("convert.font"), None, |ui| {
        family_select(ui, "conv_family", &lang, &mut o.family);
    });
    ui.label(Text::Label.rich(lang.t("convert.font_help")).color(tk::TEXT_MUTED));
    ui_kit::setting_row(ui, &lang.t("convert.size"), None, |ui| {
        ui.add(egui::DragValue::new(&mut o.base_size).range(6.0..=36.0).speed(0.2).suffix(" pt"));
    });
    ui_kit::setting_row(ui, &lang.t("convert.page_numbers"), None, |ui| {
        let t = lang.t(if o.page_numbers { "settings.on" } else { "settings.off" });
        ui_kit::slider2(ui, &mut o.page_numbers, &t);
    });
    ui.label(Text::Heading.rich(lang.t("convert.images")).color(tk::TEXT_PRIMARY));
    ui_kit::setting_row(ui, &lang.t("convert.image_on_paper"), None, |ui| {
        let t = lang.t(if o.image_on_paper { "settings.on" } else { "settings.off" });
        ui_kit::slider2(ui, &mut o.image_on_paper, &t);
    });
    ui.label(Text::Label.rich(lang.t("convert.image_on_paper_help")).color(tk::TEXT_MUTED));
    if o.image_on_paper {
        ui_kit::setting_row(ui, &lang.t("convert.image_fit"), None, |ui| {
            let fits = [lang.t("pages.fit_contain"), lang.t("pages.fit_actual")];
            let mut f = if o.image_fit == Fit::Contain { 0 } else { 1 };
            if ui_kit::select(ui, "conv_fit", &mut f, &fits) {
                o.image_fit = if f == 0 { Fit::Contain } else { Fit::Actual };
            }
        });
    }
    ui.separator();
    let busy = app.convert.running();
    ui.add_enabled_ui(!busy, |ui| {
        if ui_kit::button_icon(ui, crate::ui::icons::DOCUMENT, &lang.t("convert.open_editor"), ButtonKind::Primary).on_hover_text(lang.t("convert.open_editor_help")).clicked() {
            start_run(app, Target::Editor);
        }
        if ui_kit::button_icon(ui, icons::SAVE, &lang.t("convert.save_single"), ButtonKind::Secondary).clicked() {
            let name = app.convert.files.first().and_then(|f| f.file_stem()).map(|s| format!("{}.pdf", s.to_string_lossy())).unwrap_or_else(|| "document.pdf".into());
            if let Some(path) = app.ask_save_path(&name) {
                start_run(app, Target::Single(path));
            }
        }
        if ui_kit::button_icon(ui, icons::CONVERT, &lang.t("convert.save_each"), ButtonKind::Secondary).on_hover_text(lang.t("convert.save_each_help")).clicked() {
            start_run(app, Target::PerFile);
        }
    });
    if let Some(run) = &app.convert.run {
        let done = run.total - run.queue.len() - run.current.is_some() as usize;
        let f = done as f32 / run.total.max(1) as f32;
        ui_kit::progress_bar(ui, "conv_progress", f, &lang.t("convert.running"), &format!("{done}/{}", run.total), &[]);
    }
}

fn preview(app: &mut App, ui: &mut egui::Ui) {
    let lang = app.lang.clone();
    ui.add_space(tk::SPACE_2);
    let waiting = app.convert.preview_rx.is_some() || app.convert.preview_open.is_some() || app.convert.changed_at.is_some();
    ui.horizontal(|ui| {
        ui.add_space(tk::SPACE_3);
        ui.label(Text::Heading.rich(lang.t("convert.preview")).color(tk::TEXT_PRIMARY));
        if let Some(p) = &app.convert.preview {
            ui.label(Text::Label.rich(pages_label(&lang, p.pages.len())).color(tk::TEXT_SECONDARY));
        }
        if waiting {
            ui.spinner();
        }
    });
    if let Some(e) = &app.convert.preview_error {
        ui_kit::banner(ui, Tone::Error, &lang.t("convert.preview_failed"), Some(e));
        return;
    }
    let Some(info) = app.convert.preview.clone() else {
        return;
    };
    let width = (ui.available_width() - 48.0).clamp(120.0, 700.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("conv_preview").show(ui, |ui| {
        for (i, (w, h)) in info.pages.iter().enumerate() {
            let scale = width / w.max(1.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h * scale + 16.0), egui::Sense::hover());
            if ui.is_rect_visible(rect) {
                let origin = egui::pos2(rect.center().x - width / 2.0, rect.top() + 8.0);
                let geom = PageGeom::new(origin, (*w, *h), scale);
                let page = PageRef::from_source(info.id, i as u16);
                page_view::paint_page(ui, ui.painter(), geom, &page, &app.sources, &mut app.thumbs, &app.engine);
            }
        }
    });
}
