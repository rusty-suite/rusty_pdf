//! Interface de la traduction locale (voir `crate::translate`) : bouton de la barre de
//! texte, traduction en arrière-plan, section des paramètres.
//!
//! La traduction remplace le texte visé (sélection en saisie, sinon toute la zone), en une
//! étape d'annulation. Si la zone a changé pendant le calcul, rien n'est écrasé : la
//! traduction part dans le presse-papiers.

use super::text_edit::{self, TextTarget};
use crate::app::App;
use crate::lang::Lang;
use crate::translate::{self, Error, TranslateSettings, LANGUAGES};
use rusty_ui::icons::phosphor as ph;
use rusty_ui::{self as ui_kit, tokens as tk, Text, Tone};
use std::sync::mpsc::{Receiver, TryRecvError};

/// Traduction en cours et vérification du serveur (paramètres).
#[derive(Default)]
pub struct TranslateState {
    job: Option<Job>,
    /// Langue saisie à la main dans le menu (gardée d'une ouverture à l'autre).
    custom: String,
    probe: Option<Receiver<Result<Vec<String>, Error>>>,
    /// Dernier résultat de « Vérifier » (modèles installés, ou erreur).
    pub probed: Option<Result<Vec<String>, Error>>,
}

struct Job {
    target: TextTarget,
    rx: Receiver<Result<String, Error>>,
}

impl TranslateState {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn probing(&self) -> bool {
        self.probe.is_some()
    }
}

/// État du menu « Traduire » le temps d'une image (la barre de style ne garde pas `app`
/// emprunté pendant son dessin).
pub struct Menu {
    enabled: bool,
    busy: bool,
    current: String,
    custom: String,
}

impl Menu {
    pub fn load(app: &App) -> Self {
        Self {
            enabled: text_edit::text_target(app).is_some(),
            busy: app.translate.busy(),
            current: app.settings.translate.target.clone(),
            custom: app.translate.custom.clone(),
        }
    }

    pub fn store(self, app: &mut App) {
        app.translate.custom = self.custom;
    }
}

/// Bouton « Traduire » et son menu de langues ; renvoie la langue choisie.
pub fn menu(ui: &mut egui::Ui, lang: &Lang, m: &mut Menu) -> Option<String> {
    if m.busy {
        ui.spinner().on_hover_text(lang.t("translate.working"));
        return None;
    }
    let mut chosen = None;
    ui.add_enabled_ui(m.enabled, |ui| {
        let r = ui.menu_button(ui_kit::icons::rich(ph::TRANSLATE, 16.0), |ui| {
            ui.set_max_width(260.0);
            ui.label(Text::BodyStrong.rich(lang.t("translate.to")).color(tk::TEXT_PRIMARY));
            // Dernière langue en tête : un clic suffit pour la traduction habituelle.
            let mut list: Vec<&str> = vec![m.current.as_str()];
            list.extend(LANGUAGES.iter().copied().filter(|l| *l != m.current));
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for l in list {
                    if ui.selectable_label(l == m.current, l).clicked() {
                        chosen = Some(l.to_string());
                        ui.close_menu();
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                let field = ui.add(egui::TextEdit::singleline(&mut m.custom).hint_text(lang.t("translate.other")).desired_width(150.0));
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.button(lang.t("translate.go")).clicked() || enter) && !m.custom.trim().is_empty() {
                    chosen = Some(m.custom.trim().to_string());
                    ui.close_menu();
                }
            });
            // Polices Liberation : latin, grec et cyrillique seulement.
            ui.add(egui::Label::new(Text::Label.rich(lang.t("translate.font_note")).color(tk::TEXT_MUTED)).wrap());
        });
        let tip = if m.enabled { lang.t("translate.tooltip") } else { lang.t("translate.need_selection") };
        r.response.on_hover_text(tip).on_disabled_hover_text(lang.t("translate.need_selection"));
    });
    chosen
}

/// Lance la traduction du texte visé vers `target` (dernière langue retenue).
pub fn start(app: &mut App, ctx: &egui::Context, target: String) {
    let Some(t) = text_edit::text_target(app) else { return };
    if app.translate.busy() {
        return;
    }
    if app.settings.translate.target != target {
        app.settings.translate.target = target.clone();
        app.save_settings();
    }
    let backend = translate::backend(&app.settings.translate);
    let rx = translate::spawn(backend, t.text.clone(), target, ctx.clone());
    app.translate.job = Some(Job { target: t, rx });
}

/// Arrivée d'une traduction ou d'une vérification du serveur.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    if let Some(job) = app.translate.job.as_ref() {
        match job.rx.try_recv() {
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => app.translate.job = None,
            Ok(result) => {
                let job = app.translate.job.take().expect("job");
                let lang = app.lang.clone();
                match result {
                    Ok(text) => {
                        if text_edit::replace_target(app, &job.target, &text) {
                            app.toasts.push(Tone::Success, lang.t("translate.done"), app.settings.translate.target.clone());
                        } else {
                            ctx.copy_text(text);
                            app.toasts.push(Tone::Info, lang.t("translate.copied"), lang.t("translate.copied_text"));
                        }
                    }
                    Err(e) => {
                        let text = error_text(&lang, &app.settings.translate, &e);
                        app.toasts.push(Tone::Error, lang.t("translate.failed"), text);
                    }
                }
            }
        }
    }
    if let Some(rx) = app.translate.probe.as_ref() {
        match rx.try_recv() {
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => app.translate.probe = None,
            Ok(r) => {
                app.translate.probe = None;
                app.translate.probed = Some(r);
            }
        }
    }
}

/// Message d'erreur clair (ce qu'il faut installer ou lancer).
pub fn error_text(lang: &Lang, s: &TranslateSettings, e: &Error) -> String {
    match e {
        Error::Unreachable => lang.tf("translate.unreachable", &[("endpoint", s.endpoint.as_str())]),
        Error::NoModel(m) => lang.tf("translate.no_model", &[("model", m.as_str())]),
        Error::Empty => lang.t("translate.empty"),
        Error::Other(t) => t.clone(),
    }
}

/// Adresse hors de cette machine : le texte y serait envoyé (avertissement).
fn is_remote(endpoint: &str) -> bool {
    let host = endpoint.split("://").nth(1).unwrap_or(endpoint);
    let host = host.split('/').next().unwrap_or("");
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host),
    };
    !matches!(host, "localhost" | "127.0.0.1" | "::1") && !host.starts_with("127.")
}

/// Section « Traduction » des paramètres ; renvoie `true` pour « Vérifier ».
pub fn settings_section(ui: &mut egui::Ui, lang: &Lang, s: &mut TranslateSettings, probed: Option<&Result<Vec<String>, Error>>, probing: bool) -> bool {
    let mut check = false;
    ui.label(Text::Heading.rich(lang.t("translate.settings_title")).color(tk::TEXT_PRIMARY));
    ui.label(Text::Body.rich(lang.t("translate.settings_help")).color(tk::TEXT_SECONDARY));
    ui_kit::setting_row(ui, &lang.t("translate.endpoint"), None, |ui| {
        ui.add(egui::TextEdit::singleline(&mut s.endpoint).desired_width(220.0));
    });
    if is_remote(&s.endpoint) {
        ui.label(Text::Label.rich(lang.t("translate.remote_warning")).color(tk::WARNING));
    }
    ui_kit::setting_row(ui, &lang.t("translate.model"), Some(&lang.t("translate.model_help")), |ui| {
        // Modèles installés (après « Vérifier ») : choix direct ; sinon saisie libre.
        match probed {
            Some(Ok(models)) if !models.is_empty() => {
                let mut i = models.iter().position(|m| *m == s.model).unwrap_or(usize::MAX);
                let options: Vec<String> = models.clone();
                if i == usize::MAX {
                    ui.add(egui::TextEdit::singleline(&mut s.model).desired_width(160.0));
                    i = 0;
                    if ui_kit::select(ui, "translate_model", &mut i, &options) {
                        s.model = options[i].clone();
                    }
                } else if ui_kit::select(ui, "translate_model", &mut i, &options) {
                    s.model = options[i].clone();
                }
            }
            _ => {
                ui.add(egui::TextEdit::singleline(&mut s.model).desired_width(160.0));
            }
        }
    });
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!probing, |ui| {
            if ui_kit::button(ui, &lang.t(if probing { "translate.checking" } else { "translate.check" }), ui_kit::ButtonKind::Secondary).clicked() {
                check = true;
            }
        });
        if let Some(r) = probed {
            let (color, text) = match r {
                Ok(m) if m.is_empty() => (tk::WARNING, lang.t("translate.none")),
                Ok(m) => (tk::SUCCESS, lang.tf("translate.found", &[("count", &m.len().to_string())])),
                Err(e) => (tk::DANGER, error_text(lang, s, e)),
            };
            ui.label(Text::Label.rich(text).color(color));
        }
    });
    check
}

/// « Vérifier » : liste des modèles du serveur, en arrière-plan.
pub fn start_probe(app: &mut App, ctx: &egui::Context) {
    let backend = translate::backend(&app.settings.translate);
    app.translate.probed = None;
    app.translate.probe = Some(translate::spawn_models(backend, ctx.clone()));
}

#[cfg(test)]
mod tests {
    use super::is_remote;

    #[test]
    fn only_this_computer_counts_as_local() {
        assert!(!is_remote("http://127.0.0.1:11434"));
        assert!(!is_remote("http://localhost:11434/"));
        assert!(!is_remote("http://[::1]:11434"));
        assert!(is_remote("http://192.168.1.20:11434"));
        assert!(is_remote("https://example.com"));
    }
}
