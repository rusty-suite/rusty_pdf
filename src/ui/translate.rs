//! Interface de la traduction et de la correction intégrées (voir `crate::translate`) :
//! boutons de la barre de texte, choix et téléchargement du modèle, travail en
//! arrière-plan, paramètres.
//!
//! Le résultat remplace le texte visé (sélection en saisie, sinon toute la zone), en une
//! étape d'annulation. Si la zone a changé pendant le calcul, rien n'est écrasé : le
//! résultat part dans le presse-papiers.

use super::text_edit::{self, TextTarget};
use crate::app::App;
use crate::lang::Lang;
use crate::translate::catalog::{self, ModelInfo, MODELS};
use crate::translate::download::{self, Progress};
use crate::translate::engine::Engine;
use crate::translate::system::{self, Fit, Resources};
use crate::translate::{self, Error, Msg, Task, LANGUAGES};
use rusty_ui::icons::phosphor as ph;
use rusty_ui::{self as ui_kit, tokens as tk, Text, Tone};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

/// Traduction et téléchargement en cours, fenêtre de choix du modèle.
#[derive(Default)]
pub struct TranslateState {
    job: Option<Job>,
    /// Langue saisie à la main dans le menu (gardée d'une ouverture à l'autre).
    custom: String,
    /// Moteur chargé (gardé entre deux traductions : le chargement prend du temps).
    engine: Option<Arc<Engine>>,
    dialog: Option<Dialog>,
    download: Option<DownloadJob>,
}

struct Job {
    task: Task,
    target: TextTarget,
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    progress: (usize, usize),
}

/// Fenêtre « Choisir un modèle » : ressources lues à l'ouverture, modèle conseillé coché.
struct Dialog {
    choice: usize,
    resources: Resources,
    /// Travail à lancer dès la fin du téléchargement (ouverte depuis « Traduire » ou
    /// « Corriger »).
    then: Option<Task>,
}

struct DownloadJob {
    model: &'static ModelInfo,
    progress: Arc<Progress>,
    rx: Receiver<Result<PathBuf, Error>>,
}

impl TranslateState {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

fn models_dir(app: &App) -> PathBuf {
    translate::models_dir(&app.work_dir)
}

/// Modèle choisi et présent sur le disque.
fn ready_model(app: &App) -> Option<&'static ModelInfo> {
    catalog::by_id(&app.settings.translate.model).filter(|m| download::installed(m, &models_dir(app)))
}

/// Taille lisible (Go avec une décimale, Mo en dessous).
fn size_text(lang: &Lang, bytes: u64) -> String {
    let gib = bytes as f64 / (1u64 << 30) as f64;
    if gib >= 1.0 {
        lang.tf("translate.gb", &[("n", &format!("{gib:.1}"))])
    } else {
        lang.tf("translate.mb", &[("n", &format!("{}", bytes >> 20))])
    }
}

// ── Menu de la barre de texte ───────────────────────────────────────────────

/// État du menu « Traduire » le temps d'une image (la barre de style ne garde pas `app`
/// emprunté pendant son dessin).
pub struct Menu {
    enabled: bool,
    progress: Option<(usize, usize)>,
    /// Clé du texte « en cours » (traduction ou correction).
    working: &'static str,
    current: String,
    custom: String,
    /// « Arrêter » cliqué.
    pub stop: bool,
}

impl Menu {
    pub fn load(app: &App) -> Self {
        Self {
            enabled: text_edit::text_target(app).is_some(),
            progress: app.translate.job.as_ref().map(|j| j.progress),
            working: match app.translate.job.as_ref().map(|j| &j.task) {
                Some(Task::Correct) => "translate.correcting",
                _ => "translate.working",
            },
            current: app.settings.translate.target().to_string(),
            custom: app.translate.custom.clone(),
            stop: false,
        }
    }

    pub fn store(self, app: &mut App) {
        app.translate.custom = self.custom;
        if self.stop {
            if let Some(j) = &app.translate.job {
                j.cancel.store(true, Ordering::Relaxed);
            }
        }
    }
}

/// Boutons « Corriger » et « Traduire » (menu de langues) ; renvoie le travail demandé.
pub fn menu(ui: &mut egui::Ui, lang: &Lang, m: &mut Menu) -> Option<Task> {
    if let Some((done, total)) = m.progress {
        ui.spinner().on_hover_text(lang.t(m.working));
        if total > 1 {
            ui.label(Text::Label.rich(format!("{done}/{total}")).color(tk::TEXT_SECONDARY));
        }
        if super::toggle_icon(ui, false, ph::STOP, &lang.t("translate.stop")).clicked() {
            m.stop = true;
        }
        return None;
    }
    let mut chosen = None;
    ui.add_enabled_ui(m.enabled, |ui| {
        let r = super::toggle_icon(ui, false, ph::TEXT_AA, &lang.t("translate.correct_tooltip"));
        if r.on_disabled_hover_text(lang.t("translate.need_selection")).clicked() {
            chosen = Some(Task::Correct);
        }
        let r = ui.menu_button(ui_kit::icons::rich(ph::TRANSLATE, 16.0), |ui| {
            ui.set_max_width(260.0);
            ui.label(Text::BodyStrong.rich(lang.t("translate.to")).color(tk::TEXT_PRIMARY));
            // Dernière langue en tête : un clic suffit pour la traduction habituelle.
            let mut list: Vec<&str> = vec![m.current.as_str()];
            list.extend(LANGUAGES.iter().copied().filter(|l| *l != m.current));
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for l in list {
                    if ui.selectable_label(l == m.current, l).clicked() {
                        chosen = Some(Task::Translate(l.to_string()));
                        ui.close_menu();
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                let field = ui.add(egui::TextEdit::singleline(&mut m.custom).hint_text(lang.t("translate.other")).desired_width(150.0));
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.button(lang.t("translate.go")).clicked() || enter) && !m.custom.trim().is_empty() {
                    chosen = Some(Task::Translate(m.custom.trim().to_string()));
                    ui.close_menu();
                }
            });
            // Polices Liberation : latin, grec et cyrillique seulement.
            ui.add(egui::Label::new(Text::Label.rich(lang.t("translate.font_note")).color(tk::TEXT_MUTED)).wrap());
        });
        r.response.on_hover_text(lang.t("translate.tooltip")).on_disabled_hover_text(lang.t("translate.need_selection"));
    });
    chosen
}

// ── Traduction ──────────────────────────────────────────────────────────────

/// Moteur du modèle `m` (réutilisé s'il est déjà chargé).
fn engine_for(app: &mut App, m: &'static ModelInfo) -> Arc<Engine> {
    match &app.translate.engine {
        Some(e) if e.model().id == m.id => e.clone(),
        _ => {
            if let Some(old) = app.translate.engine.take() {
                old.unload();
            }
            let e = Arc::new(Engine::new(m, &models_dir(app)));
            app.translate.engine = Some(e.clone());
            e
        }
    }
}

/// Lance le travail sur le texte visé (traduction ou correction) ; sans modèle, propose
/// d'abord d'en télécharger un.
pub fn start(app: &mut App, ctx: &egui::Context, task: Task) {
    if app.translate.busy() || text_edit::text_target(app).is_none() {
        return;
    }
    if let Task::Translate(target) = &task {
        if app.settings.translate.target != *target {
            app.settings.translate.target = target.clone();
            app.save_settings();
        }
    }
    let Some(model) = ready_model(app) else {
        open_dialog(app, Some(task));
        return;
    };
    let Some(t) = text_edit::text_target(app) else { return };
    let engine = engine_for(app, model);
    let cancel = Arc::new(AtomicBool::new(false));
    let rx = translate::spawn(engine, t.text.clone(), task.clone(), cancel.clone(), ctx.clone());
    app.translate.job = Some(Job { task, target: t, rx, cancel, progress: (0, 0) });
}

/// Message d'erreur clair.
pub fn error_text(lang: &Lang, e: &Error) -> String {
    match e {
        Error::NotInstalled => lang.t("translate.not_installed"),
        Error::Corrupt => lang.t("translate.corrupt"),
        Error::Cancelled => lang.t("translate.cancelled"),
        Error::TooLong => lang.t("translate.too_long"),
        Error::Empty => lang.t("translate.empty"),
        Error::Download(t) => lang.tf("translate.download_failed", &[("error", t.as_str())]),
        Error::Other(t) => t.clone(),
    }
}

/// Avancement et arrivée d'une traduction ou d'un téléchargement.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    poll_job(app, ctx);
    poll_download(app, ctx);
}

fn poll_job(app: &mut App, ctx: &egui::Context) {
    let Some(job) = app.translate.job.as_mut() else { return };
    let mut result = None;
    loop {
        match job.rx.try_recv() {
            Ok(Msg::Progress(d, t)) => job.progress = (d, t),
            Ok(Msg::Done(r)) => {
                result = Some(r);
                break;
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                result = Some(Err(Error::Other("translation stopped".into())));
                break;
            }
        }
    }
    let Some(result) = result else { return };
    let job = app.translate.job.take().expect("traduction en cours");
    let lang = app.lang.clone();
    match result {
        // Correction sans changement : rien à remplacer (pas d'étape d'annulation vide).
        Ok(text) if job.task == Task::Correct && text == job.target.text => {
            app.toasts.push(Tone::Info, lang.t("translate.no_mistake"), String::new());
        }
        Ok(text) => {
            if text_edit::replace_target(app, &job.target, &text) {
                let (title, detail) = match &job.task {
                    Task::Translate(target) => ("translate.done", target.clone()),
                    Task::Correct => ("translate.corrected", String::new()),
                };
                app.toasts.push(Tone::Success, lang.t(title), detail);
            } else {
                ctx.copy_text(text);
                app.toasts.push(Tone::Info, lang.t("translate.copied"), lang.t("translate.copied_text"));
            }
        }
        Err(Error::Cancelled) => {}
        Err(e) => {
            // Fichier du modèle refusé : il ne resservira pas tel quel.
            if e == Error::Corrupt || e == Error::NotInstalled {
                app.translate.engine = None;
            }
            let title = if job.task == Task::Correct { "translate.correct_failed" } else { "translate.failed" };
            app.toasts.push(Tone::Error, lang.t(title), error_text(&lang, &e));
        }
    }
}

// ── Choix et téléchargement du modèle ───────────────────────────────────────

/// Ouvre la fenêtre de choix, modèle conseillé pour cette machine coché.
pub fn open_dialog(app: &mut App, then: Option<Task>) {
    let resources = system::probe(&models_dir(app));
    let preferred = catalog::by_id(&app.settings.translate.model).filter(|m| system::fit(m, &resources) != Fit::NoSpace);
    let pick = preferred.or_else(|| system::recommended(&resources)).unwrap_or(&MODELS[0]);
    let choice = MODELS.iter().position(|m| m.id == pick.id).unwrap_or(0);
    app.translate.dialog = Some(Dialog { choice, resources, then });
}

fn start_download(app: &mut App, ctx: &egui::Context, m: &'static ModelInfo) {
    let dir = models_dir(app);
    let progress = Arc::new(Progress::default());
    let (tx, rx) = mpsc::channel();
    let (p, ctx2) = (progress.clone(), ctx.clone());
    std::thread::spawn(move || {
        // Redessin régulier pour la barre d'avancement.
        let done = Arc::new(AtomicBool::new(false));
        let (d2, c3) = (done.clone(), ctx2.clone());
        std::thread::spawn(move || {
            while !d2.load(Ordering::Relaxed) {
                c3.request_repaint();
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        });
        let r = download::download(m, &dir, &p);
        done.store(true, Ordering::Relaxed);
        let _ = tx.send(r);
        ctx2.request_repaint();
    });
    app.translate.download = Some(DownloadJob { model: m, progress, rx });
}

fn poll_download(app: &mut App, ctx: &egui::Context) {
    let Some(d) = app.translate.download.as_ref() else { return };
    let r = match d.rx.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err(Error::Other("download stopped".into())),
    };
    let model = d.model;
    app.translate.download = None;
    let lang = app.lang.clone();
    match r {
        Ok(_) => {
            app.settings.translate.model = model.id.to_string();
            app.save_settings();
            app.toasts.push(Tone::Success, lang.t("translate.installed"), model.name.to_string());
            let then = app.translate.dialog.take().and_then(|d| d.then);
            if let Some(task) = then {
                start(app, ctx, task);
            }
        }
        Err(Error::Cancelled) => {}
        Err(e) => {
            app.toasts.push(Tone::Error, lang.t("translate.download_title"), error_text(&lang, &e));
        }
    }
}

/// Ligne d'un modèle : nom, taille, description, convenance pour cette machine.
fn model_label(ui: &mut egui::Ui, lang: &Lang, m: &ModelInfo, fit: Fit, recommended: bool) {
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.label(Text::BodyStrong.rich(m.name).color(tk::TEXT_PRIMARY));
            ui.label(Text::Label.rich(size_text(lang, m.size)).color(tk::TEXT_SECONDARY));
            let (color, key) = match fit {
                Fit::NoSpace => (tk::DANGER, Some("translate.fit_no_space")),
                Fit::Slow => (tk::WARNING, Some("translate.fit_slow")),
                Fit::Good if recommended => (tk::SUCCESS, Some("translate.fit_recommended")),
                Fit::Good => (tk::SUCCESS, None),
            };
            if let Some(k) = key {
                ui.label(Text::Label.rich(lang.t(k)).color(color));
            }
        });
        ui.label(Text::Label.rich(lang.t(m.about_key)).color(tk::TEXT_SECONDARY));
        ui.label(Text::Label.rich(lang.tf("translate.needs", &[("ram", &size_text(lang, m.ram)), ("cores", &m.cores.to_string()), ("license", m.license)])).color(tk::TEXT_MUTED));
    });
}

/// Fenêtre de choix et de téléchargement du modèle.
pub fn dialog(app: &mut App, ctx: &egui::Context) {
    let Some(d) = app.translate.dialog.as_mut() else { return };
    let lang = app.lang.clone();
    let r = d.resources;
    let recommended = system::recommended(&r).map(|m| m.id);
    let downloading = app.translate.download.as_ref().map(|j| (j.model, j.progress.done.load(Ordering::Relaxed)));
    let mut choice = d.choice;
    // Bouton du bas : selon le choix de l'image précédente (le corps peut le changer).
    let ok = system::fit(&MODELS[d.choice], &r) != Fit::NoSpace;
    let (mut open, mut go, mut cancel, mut close) = (true, false, false, false);
    ui_kit::dialog(
        ctx,
        "translate_model",
        ph::TRANSLATE,
        &lang.t("translate.download_title"),
        &mut open,
        |ui| {
            ui.set_max_width(520.0);
            ui.add(egui::Label::new(Text::Body.rich(lang.t("translate.download_text")).color(tk::TEXT_PRIMARY)).wrap());
            let unknown = lang.t("translate.unknown");
            let disk = r.free_disk.map(|b| size_text(&lang, b)).unwrap_or_else(|| unknown.clone());
            let ram = r.ram.map(|b| size_text(&lang, b)).unwrap_or(unknown);
            ui.label(Text::Label.rich(lang.tf("translate.this_pc", &[("disk", &disk), ("ram", &ram), ("cores", &r.cores.to_string())])).color(tk::TEXT_SECONDARY));
            ui.add_space(tk::SPACE_2);
            ui.add_enabled_ui(downloading.is_none(), |ui| {
                for (i, m) in MODELS.iter().enumerate() {
                    let fit = system::fit(m, &r);
                    ui.add_enabled_ui(fit != Fit::NoSpace, |ui| {
                        ui.horizontal(|ui| {
                            if ui.radio(choice == i, "").clicked() {
                                choice = i;
                            }
                            model_label(ui, &lang, m, fit, recommended == Some(m.id));
                        });
                    });
                    ui.add_space(tk::SPACE_1);
                }
            });
            if recommended.is_none() {
                ui.label(Text::Label.rich(lang.t("translate.no_space")).color(tk::DANGER));
            }
            if let Some((m, done)) = downloading {
                let f = done as f32 / m.size.max(1) as f32;
                ui_kit::progress_bar(ui, "translate_download", f, &lang.tf("translate.downloading", &[("name", m.name)]), &format!("{} / {}", size_text(&lang, done), size_text(&lang, m.size)), &[]);
            }
            ui.label(Text::Label.rich(lang.t("translate.privacy")).color(tk::TEXT_MUTED));
        },
        |ui| {
            if downloading.is_some() {
                if ui_kit::button(ui, &lang.t("translate.cancel_download"), ui_kit::ButtonKind::Secondary).clicked() {
                    cancel = true;
                }
                return;
            }
            ui.add_enabled_ui(ok, |ui| {
                if ui_kit::button(ui, &lang.t("translate.download_btn"), ui_kit::ButtonKind::Primary).clicked() {
                    go = true;
                }
            });
            if ui_kit::button(ui, &lang.t("translate.later"), ui_kit::ButtonKind::Quiet).clicked() {
                close = true;
            }
        },
    );
    if let Some(d) = app.translate.dialog.as_mut() {
        d.choice = choice;
    }
    if cancel || (!open && downloading.is_some()) {
        if let Some(j) = &app.translate.download {
            j.progress.cancel.store(true, Ordering::Relaxed);
        }
    }
    if go {
        let m = &MODELS[choice];
        if download::installed(m, &models_dir(app)) {
            // Déjà présent : il devient simplement le modèle utilisé.
            app.settings.translate.model = m.id.to_string();
            app.save_settings();
            let then = app.translate.dialog.take().and_then(|d| d.then);
            if let Some(task) = then {
                start(app, ctx, task);
            }
        } else {
            start_download(app, ctx, m);
        }
    }
    if close || (!open && downloading.is_none()) || (!open && cancel) {
        app.translate.dialog = None;
    }
}

// ── Paramètres ──────────────────────────────────────────────────────────────

/// Action demandée depuis les paramètres.
pub enum SettingsAction {
    Use(&'static str),
    Remove(&'static str),
    Choose,
}

/// État lu avant le dessin des paramètres (la fenêtre n'emprunte pas `app`).
pub struct SettingsView {
    current: String,
    installed: Vec<bool>,
}

pub fn settings_view(app: &App) -> SettingsView {
    let dir = models_dir(app);
    SettingsView { current: app.settings.translate.model.clone(), installed: MODELS.iter().map(|m| download::installed(m, &dir)).collect() }
}

/// Section « Traduction » des paramètres.
pub fn settings_section(ui: &mut egui::Ui, lang: &Lang, v: &SettingsView) -> Option<SettingsAction> {
    let mut action = None;
    ui.label(Text::Heading.rich(lang.t("translate.settings_title")).color(tk::TEXT_PRIMARY));
    ui.add(egui::Label::new(Text::Body.rich(lang.t("translate.settings_help")).color(tk::TEXT_SECONDARY)).wrap());
    for (m, installed) in MODELS.iter().zip(&v.installed) {
        ui.horizontal(|ui| {
            ui.label(Text::BodyStrong.rich(m.name).color(tk::TEXT_PRIMARY));
            ui.label(Text::Label.rich(size_text(lang, m.size)).color(tk::TEXT_SECONDARY));
            if !installed {
                ui.label(Text::Label.rich(lang.t("translate.not_downloaded")).color(tk::TEXT_MUTED));
                return;
            }
            if v.current == m.id {
                ui.label(Text::Label.rich(lang.t("translate.in_use")).color(tk::SUCCESS));
            } else if ui_kit::button(ui, &lang.t("translate.use"), ui_kit::ButtonKind::Secondary).clicked() {
                action = Some(SettingsAction::Use(m.id));
            }
            if ui_kit::icon_button(ui, ui_kit::icons::TRASH, &lang.t("translate.remove")).clicked() {
                action = Some(SettingsAction::Remove(m.id));
            }
        });
    }
    if ui_kit::button_icon(ui, ph::DOWNLOAD_SIMPLE, &lang.t("translate.choose"), ui_kit::ButtonKind::Secondary).clicked() {
        action = Some(SettingsAction::Choose);
    }
    action
}

/// Applique l'action des paramètres.
pub fn apply(app: &mut App, action: SettingsAction) {
    match action {
        SettingsAction::Use(id) => {
            app.settings.translate.model = id.to_string();
            app.save_settings();
        }
        SettingsAction::Remove(id) => {
            let Some(m) = catalog::by_id(id) else { return };
            if app.translate.busy() {
                return;
            }
            if app.translate.engine.as_ref().is_some_and(|e| e.model().id == id) {
                app.translate.engine = None;
            }
            if let Err(e) = download::remove(m, &models_dir(app)) {
                app.toasts.push(Tone::Error, app.lang.t("translate.remove"), e.to_string());
            }
        }
        SettingsAction::Choose => open_dialog(app, None),
    }
}
