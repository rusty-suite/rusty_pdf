//! Questions : mot de passe d'un PDF protégé, modifications non enregistrées, fichiers
//! déposés alors qu'un document est ouvert.

use crate::app::{App, Confirm, OpenPurpose};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};

pub fn show(app: &mut App, ctx: &egui::Context) {
    recovery(app, ctx);
    password(app, ctx);
    confirm(app, ctx);
}

/// Copies de récupération laissées par une session interrompue.
fn recovery(app: &mut App, ctx: &egui::Context) {
    if app.recovery.is_empty() {
        return;
    }
    let lang = app.lang.clone();
    let entries = app.recovery.clone();
    // Un document modifié est ouvert : le rouvrir d'abord le ferait perdre.
    let busy = app.doc.as_ref().map(|d| d.dirty).unwrap_or(false);
    let mut open = true;
    let (mut restore, mut discard, mut later) = (None, None, false);
    ui_kit::dialog(
        ctx,
        "recovery",
        ui_kit::icons::ROLLBACK,
        &lang.t("recovery.title"),
        &mut open,
        |ui| {
            ui.label(Text::Body.rich(lang.t("recovery.text")).color(tk::TEXT_SECONDARY));
            for e in &entries {
                ui_kit::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(Text::BodyStrong.rich(&e.title).color(tk::TEXT_PRIMARY));
                            ui.label(Text::Label.rich(lang.tf("recovery.saved_at", &[("time", &e.saved_at)])).color(tk::TEXT_SECONDARY));
                            if let Some(p) = &e.original {
                                ui.label(Text::Label.rich(p.display().to_string()).color(tk::TEXT_MUTED));
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui_kit::icon_button(ui, ui_kit::icons::TRASH, &lang.t("recovery.discard")).clicked() {
                                discard = Some(e.clone());
                            }
                            ui.add_enabled_ui(!busy, |ui| {
                                if ui_kit::button(ui, &lang.t("recovery.restore"), ButtonKind::Primary).clicked() {
                                    restore = Some(e.clone());
                                }
                            });
                        });
                    });
                });
            }
            if busy {
                ui_kit::banner(ui, Tone::Warning, &lang.t("recovery.busy"), None);
            }
        },
        |ui| {
            if ui_kit::button(ui, &lang.t("recovery.later"), ButtonKind::Secondary).clicked() {
                later = true;
            }
        },
    );
    if let Some(e) = discard {
        crate::recovery::remove(&app.work_dir, &e.id);
        app.recovery.retain(|x| x.id != e.id);
    }
    if let Some(e) = restore {
        app.restore(e);
    }
    // « Plus tard » : les copies restent sur le disque et seront reproposées au prochain lancement.
    if later || !open {
        app.recovery.clear();
    }
}

fn password(app: &mut App, ctx: &egui::Context) {
    let Some(prompt) = app.password.as_mut() else {
        return;
    };
    let lang = app.lang.clone();
    let name = prompt.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut open = true;
    let (mut ok, mut enter, mut cancel) = (false, false, false);
    ui_kit::dialog(
        ctx,
        "password",
        ui_kit::icons::VPN,
        &lang.t("password.title"),
        &mut open,
        |ui| {
            ui.label(Text::Body.rich(lang.tf("password.text", &[("name", &name)])).color(tk::TEXT_SECONDARY));
            if prompt.wrong {
                ui_kit::banner(ui, Tone::Error, &lang.t("password.wrong"), None);
            }
            let r = ui.add(egui::TextEdit::singleline(&mut prompt.text).password(true).desired_width(f32::INFINITY));
            r.request_focus();
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                enter = true;
            }
        },
        |ui| {
            if ui_kit::button(ui, &lang.t("password.open"), ButtonKind::Primary).clicked() {
                ok = true;
            }
            if ui_kit::button(ui, &lang.t("dialog.cancel"), ButtonKind::Secondary).clicked() {
                cancel = true;
            }
        },
    );
    if ok || enter {
        let p = app.password.as_ref().unwrap();
        let (path, purpose, text) = (p.path.clone(), p.purpose, p.text.clone());
        // Le mot de passe n'est gardé que le temps de l'ouverture (jamais enregistré).
        app.open_pdf(path, purpose, Some(text));
        if let Some(p) = app.password.as_mut() {
            p.text.clear();
        }
    } else if cancel || !open {
        app.password = None;
    }
}

fn confirm(app: &mut App, ctx: &egui::Context) {
    let Some(c) = app.confirm.as_ref() else {
        return;
    };
    let lang = app.lang.clone();
    let mut open = true;
    let mut choice = 0;
    match c {
        Confirm::Unsaved(_) => {
            let title = app.doc.as_ref().map(|d| d.title(&lang)).unwrap_or_default();
            ui_kit::dialog(
                ctx,
                "unsaved",
                ui_kit::icons::WARNING,
                &lang.t("unsaved.title"),
                &mut open,
                |ui| {
                    ui.label(Text::Body.rich(lang.tf("unsaved.text", &[("name", &title)])).color(tk::TEXT_SECONDARY));
                },
                |ui| {
                    if ui_kit::button(ui, &lang.t("unsaved.save"), ButtonKind::Primary).clicked() {
                        choice = 1;
                    }
                    if ui_kit::button(ui, &lang.t("unsaved.discard"), ButtonKind::Secondary).clicked() {
                        choice = 2;
                    }
                    if ui_kit::button(ui, &lang.t("dialog.cancel"), ButtonKind::Quiet).clicked() {
                        choice = 3;
                    }
                },
            );
        }
        Confirm::ScannedEdit => {
            ui_kit::dialog(
                ctx,
                "scanned_edit",
                ui_kit::icons::WARNING,
                &lang.t("ocr.edit_title"),
                &mut open,
                |ui| {
                    ui.label(Text::Body.rich(lang.t("ocr.edit_text")).color(tk::TEXT_SECONDARY));
                },
                |ui| {
                    if ui_kit::button(ui, &lang.t("ocr.edit_accept"), ButtonKind::Primary).clicked() {
                        choice = 1;
                    }
                    if ui_kit::button(ui, &lang.t("dialog.cancel"), ButtonKind::Quiet).clicked() {
                        choice = 3;
                    }
                },
            );
        }
        Confirm::Dropped(files) => {
            let n = files.len();
            ui_kit::dialog(
                ctx,
                "dropped",
                ui_kit::icons::FILE,
                &lang.t("dropped.title"),
                &mut open,
                |ui| {
                    ui.label(Text::Body.rich(lang.tf("dropped.text", &[("count", &n.to_string())])).color(tk::TEXT_SECONDARY));
                },
                |ui| {
                    if ui_kit::button(ui, &lang.t("dropped.insert"), ButtonKind::Primary).clicked() {
                        choice = 1;
                    }
                    if ui_kit::button(ui, &lang.t("dropped.open"), ButtonKind::Secondary).clicked() {
                        choice = 2;
                    }
                    if ui_kit::button(ui, &lang.t("dialog.cancel"), ButtonKind::Quiet).clicked() {
                        choice = 3;
                    }
                },
            );
        }
    }
    if !open {
        choice = 3;
    }
    if choice == 0 {
        return;
    }
    let c = app.confirm.take().unwrap();
    match (c, choice) {
        (Confirm::Unsaved(after), 1) => app.save_document(false, Some(after)),
        (Confirm::Unsaved(after), 2) => {
            if let Some(d) = app.doc.as_mut() {
                d.dirty = false;
            }
            app.continue_after(after);
        }
        (Confirm::Dropped(files), 1) => {
            let at = app.viewer.current + 1;
            for (i, f) in files.into_iter().filter(|f| crate::convert::kind_of(f) == crate::convert::InputKind::Pdf).enumerate() {
                app.open_pdf(f, OpenPurpose::Insert { at: if i == 0 { at } else { usize::MAX } }, None);
            }
        }
        (Confirm::Dropped(files), 2) => app.request_open(files),
        (Confirm::ScannedEdit, 1) => crate::ui::ocr::accept_conversion(app),
        _ => {}
    }
}
