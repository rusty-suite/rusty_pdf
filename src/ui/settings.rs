//! Fenêtre des paramètres (rouage de l'en-tête) : réglages généraux et « À propos ».

use crate::app::{App, AUTHORS, LICENSE, REPOSITORY};
use rusty_ui::{self as ui_kit, tokens as tk, Text};

fn info_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(Text::Label.rich(label).color(tk::TEXT_SECONDARY));
    ui.label(Text::Body.rich(value).color(tk::TEXT_PRIMARY));
    ui.end_row();
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.show_settings {
        return;
    }
    let title = app.lang.t("settings.title");
    let info = app.app_info();
    let mut open = true;
    let mut check_updates = app.settings.common.check_updates;
    let (mut autosave, mut interval) = (app.settings.autosave, app.settings.autosave_interval);
    let mut ocr_auto = app.settings.ocr_auto;
    let ocr_help = lang_help_ocr(&app.lang, crate::ocr::available());
    let lang = app.lang.clone();
    let (checking, mut check_now) = (app.checking_update(), false);
    let office = crate::convert::office::find_soffice();
    let imported = crate::fonts::imported();
    let (mut import, mut remove) = (false, None);
    let is_default = *app.explorer_default.get_or_insert_with(|| crate::explorer::pdf_type(&app.lang).is_default());
    let (mut ex_open, mut ex_convert, mut make_default) = (app.settings.explorer_open, app.settings.explorer_convert, false);
    let mut compression = app.settings.image_compression;
    let signature = app.signature.clone();
    let mut export_log = false;
    let translate_view = crate::ui::translate::settings_view(app);
    let mut translate_action = None;
    ui_kit::dialog(
        ctx,
        "settings",
        ui_kit::icons::GEAR,
        &title,
        &mut open,
        |ui| {
            // Contenu défilant : la fenêtre tient sur un écran 1080p à 150 %.
            let max_h = ui.ctx().screen_rect().height() * 0.7;
            egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = tk::SPACE_3;
                ui_kit::setting_row(ui, &lang.t("settings.check_updates"), Some(&lang.t("settings.check_updates_help")), |ui| {
                    let text = lang.t(if check_updates { "settings.on" } else { "settings.off" });
                    ui_kit::slider2(ui, &mut check_updates, &text);
                });
                ui_kit::setting_row(ui, &lang.t("settings.autosave"), Some(&lang.t("settings.autosave_help")), |ui| {
                    let text = lang.t(if autosave { "settings.on" } else { "settings.off" });
                    ui_kit::slider2(ui, &mut autosave, &text);
                });
                if autosave {
                    ui_kit::setting_row(ui, &lang.t("settings.autosave_interval"), None, |ui| {
                        ui.add(egui::DragValue::new(&mut interval).range(crate::recovery::INTERVAL_RANGE).suffix(" s"));
                    });
                }
                ui_kit::setting_row(ui, &lang.t("settings.ocr_auto"), Some(&ocr_help), |ui| {
                    let text = lang.t(if ocr_auto { "settings.on" } else { "settings.off" });
                    ui_kit::slider2(ui, &mut ocr_auto, &text);
                });
                ui.separator();
                // Intégration à l'explorateur de fichiers.
                ui.label(Text::Heading.rich(lang.t("explorer.title")).color(tk::TEXT_PRIMARY));
                let status = lang.t(if is_default { "explorer.default_yes" } else { "explorer.default_no" });
                ui_kit::setting_row(ui, &lang.t("explorer.default_label"), Some(&status), |ui| {
                    if !is_default && ui_kit::button(ui, &lang.t("explorer.default_btn"), ui_kit::ButtonKind::Secondary).clicked() {
                        make_default = true;
                    }
                });
                ui_kit::setting_row(ui, &lang.t("explorer.open_label"), Some(&lang.t("explorer.open_help")), |ui| {
                    let text = lang.t(if ex_open { "settings.on" } else { "settings.off" });
                    ui_kit::slider2(ui, &mut ex_open, &text);
                });
                ui_kit::setting_row(ui, &lang.t("explorer.convert_label"), Some(&lang.t("explorer.convert_help")), |ui| {
                    let text = lang.t(if ex_convert { "settings.on" } else { "settings.off" });
                    ui_kit::slider2(ui, &mut ex_convert, &text);
                });
                if cfg!(windows) {
                    ui.label(Text::Label.rich(lang.t("explorer.win11_note")).color(tk::TEXT_MUTED));
                }
                ui.separator();
                // Compression des images ajoutées (chaque image reste modifiable ensuite).
                ui.label(Text::Heading.rich(lang.t("settings.images_title")).color(tk::TEXT_PRIMARY));
                let options = [lang.t("props.image_original"), lang.t("props.image_compressed")];
                let mut q = usize::from(compression.is_some());
                ui_kit::setting_row(ui, &lang.t("settings.images_default"), Some(&lang.t("settings.images_default_help")), |ui| {
                    if ui_kit::select(ui, "default_image_quality", &mut q, &options) {
                        compression = (q == 1).then(crate::model::Compression::default);
                    }
                });
                if let Some(c) = compression.as_mut() {
                    ui_kit::setting_row(ui, &lang.t("props.image_dpi"), Some(&lang.t("props.image_dpi_help")), |ui| {
                        ui.add(egui::DragValue::new(&mut c.dpi).range(crate::model::Compression::DPI_RANGE).suffix(" ppp"));
                    });
                    ui_kit::setting_row(ui, &lang.t("props.image_jpeg_quality"), Some(&lang.t("props.image_jpeg_quality_help")), |ui| {
                        ui.add(egui::Slider::new(&mut c.quality, crate::model::Compression::QUALITY_RANGE).suffix(" %"));
                    });
                }
                ui.separator();
                translate_action = crate::ui::translate::settings_section(ui, &lang, &translate_view);
                ui.separator();
                ui.label(Text::Heading.rich(lang.t("fonts.title")).color(tk::TEXT_PRIMARY));
                ui.label(Text::Body.rich(lang.t("fonts.help")).color(tk::TEXT_SECONDARY));
                if imported.is_empty() {
                    ui.label(Text::Label.rich(lang.t("fonts.none")).color(tk::TEXT_MUTED));
                }
                for (id, name, files) in &imported {
                    ui.horizontal(|ui| {
                        ui.label(Text::BodyStrong.rich(name).color(tk::TEXT_PRIMARY));
                        ui.label(Text::Label.rich(lang.tf("fonts.files", &[("count", &files.to_string())])).color(tk::TEXT_SECONDARY));
                        if ui_kit::icon_button(ui, ui_kit::icons::TRASH, &lang.t("fonts.remove")).clicked() {
                            remove = Some(*id);
                        }
                    });
                }
                if ui_kit::button_icon(ui, crate::ui::icons::ADD, &lang.t("fonts.import"), ui_kit::ButtonKind::Secondary).clicked() {
                    import = true;
                }
                ui.separator();
                ui.add_enabled_ui(!checking, |ui| {
                    if ui_kit::button_icon(ui, ui_kit::icons::UPDATE, &lang.t("kit.update_check_now"), ui_kit::ButtonKind::Secondary).clicked() {
                        check_now = true;
                    }
                });
                ui.separator();
                ui.label(Text::Heading.rich(lang.t("settings.about")).color(tk::TEXT_PRIMARY));
                ui.label(Text::BodyStrong.rich(&info.name).color(tk::TEXT_PRIMARY));
                ui.label(Text::Body.rich(&info.description).color(tk::TEXT_SECONDARY));
                egui::Grid::new("about_grid").num_columns(2).spacing([tk::SPACE_4, tk::SPACE_1]).show(ui, |ui| {
                    info_row(ui, &lang.t("settings.version"), &info.version);
                    info_row(ui, &lang.t("settings.license"), LICENSE);
                    info_row(ui, &lang.t("settings.repository"), REPOSITORY);
                    info_row(ui, &lang.t("settings.authors"), AUTHORS);
                    info_row(ui, &lang.t("settings.engine"), &format!("PDFium {} (BSD-3 / Apache-2.0)", crate::engine::PDFIUM_BUILD));
                    info_row(ui, &lang.t("settings.fonts"), "Liberation 2.1.5 (SIL OFL 1.1)");
                    let office_text = match &office {
                        Some(_) => lang.t("settings.office_found"),
                        None => lang.t("settings.office_missing"),
                    };
                    info_row(ui, &lang.t("settings.office"), &office_text);
                });
                ui.add_space(tk::SPACE_2);
                // Signature du programme (sceau officiel) et export du journal (kit).
                if ui_kit::signature_section(ui, &|k| lang.t(k), &signature) {
                    export_log = true;
                }
            });
        },
        |_| {},
    );
    if export_log {
        app.export_log();
    }
    if check_updates != app.settings.common.check_updates {
        app.settings.common.check_updates = check_updates;
        app.save_settings();
    }
    if (autosave, interval) != (app.settings.autosave, app.settings.autosave_interval) {
        app.settings.autosave = autosave;
        app.settings.autosave_interval = interval;
        app.save_settings();
    }
    if ocr_auto != app.settings.ocr_auto {
        app.settings.ocr_auto = ocr_auto;
        app.save_settings();
    }
    if let Some(a) = translate_action {
        crate::ui::translate::apply(app, a);
    }
    if compression != app.settings.image_compression {
        app.settings.image_compression = compression;
        app.save_settings();
    }
    if ex_open != app.settings.explorer_open {
        match crate::explorer::set_verb(&crate::explorer::open_verb(&app.lang), ex_open) {
            Ok(()) => app.settings.explorer_open = ex_open,
            Err(e) => {
                app.toasts.push(rusty_ui::Tone::Error, app.lang.t("explorer.error"), e);
            }
        }
        app.save_settings();
    }
    if ex_convert != app.settings.explorer_convert {
        match crate::explorer::set_verb(&crate::explorer::convert_verb(&app.lang), ex_convert) {
            Ok(()) => app.settings.explorer_convert = ex_convert,
            Err(e) => {
                app.toasts.push(rusty_ui::Tone::Error, app.lang.t("explorer.error"), e);
            }
        }
        app.save_settings();
    }
    if make_default {
        ask_default(app);
    }
    if let Some(id) = remove {
        crate::fonts::remove(id);
    }
    if import {
        import_fonts(app, ctx);
    }
    if check_now {
        app.start_update_check(true);
    }
    app.show_settings = open;
    if !open {
        // Relu à la prochaine ouverture (l'utilisateur a pu changer le choix dans Windows).
        app.explorer_default = None;
    }
}

/// Demande à devenir le lecteur PDF par défaut et indique la suite à l'utilisateur.
fn ask_default(app: &mut App) {
    match crate::explorer::request_default(&app.lang) {
        Ok(rusty_core::shell::DefaultRequest::SettingsOpened) => {
            app.toasts.push(rusty_ui::Tone::Info, app.lang.t("explorer.default_label"), app.lang.t("explorer.default_settings_opened"));
        }
        Ok(rusty_core::shell::DefaultRequest::Done) => {
            app.toasts.push(rusty_ui::Tone::Success, app.lang.t("explorer.default_label"), app.lang.t("explorer.default_done"));
        }
        Err(e) => {
                app.toasts.push(rusty_ui::Tone::Error, app.lang.t("explorer.error"), e);
            }
    }
    app.explorer_default = None;
}

/// Question du démarrage : « Rusty PDF doit-il ouvrir vos PDF ? ».
pub fn default_prompt(app: &mut App, ctx: &egui::Context) {
    if !app.show_default_prompt {
        return;
    }
    let lang = app.lang.clone();
    let mut open = true;
    let (mut yes, mut later, mut never) = (false, false, false);
    ui_kit::dialog(
        ctx,
        "default_prompt",
        ui_kit::icons::FILE,
        &lang.t("explorer.prompt_title"),
        &mut open,
        |ui| {
            ui.label(Text::Body.rich(lang.t("explorer.prompt_text")).color(tk::TEXT_PRIMARY));
        },
        |ui| {
            if ui_kit::button(ui, &lang.t("explorer.prompt_yes"), ui_kit::ButtonKind::Primary).clicked() {
                yes = true;
            }
            if ui_kit::button(ui, &lang.t("explorer.prompt_later"), ui_kit::ButtonKind::Secondary).clicked() {
                later = true;
            }
            if ui_kit::button(ui, &lang.t("explorer.prompt_never"), ui_kit::ButtonKind::Quiet).clicked() {
                never = true;
            }
        },
    );
    if yes {
        ask_default(app);
    }
    // Réponse mémorisée : « Oui » / « Ne plus demander » éteignent la question, « Plus
    // tard » ou la fermeture la repoussent de 30 jours.
    if yes || never {
        app.settings.ask_default = false;
    }
    if yes || later || never || !open {
        app.settings.default_asked_at = crate::app::now_secs();
        app.save_settings();
        app.show_default_prompt = false;
    }
}

/// Importe des polices TrueType choisies par l'utilisateur.
fn import_fonts(app: &mut App, ctx: &egui::Context) {
    let Some(files) = app.file_dialog().add_filter(app.lang.t("fonts.dialog"), &["ttf", "otf"]).pick_files() else {
        return;
    };
    let (mut ok, mut failed) = (vec![], vec![]);
    for f in &files {
        let file = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        match crate::fonts::import(&app.work_dir, f) {
            Ok(name) => ok.push(name),
            Err(e) => failed.push(format!("{file} : {}", app.lang.t(e.key()))),
        }
    }
    if !ok.is_empty() {
        // Nouvelles familles egui pour l'aperçu (prises en compte à l'image suivante).
        crate::fonts::install_egui(ctx);
        ok.dedup();
        app.toasts.push(rusty_ui::Tone::Success, app.lang.t("fonts.imported"), ok.join(", "));
    }
    if !failed.is_empty() {
        app.toasts.push(
            rusty_ui::Tone::Error,
            app.lang.t("fonts.import_failed"),
            failed.join(
                "
",
            ),
        );
    }
}

/// Aide du réglage de reconnaissance : signale quand l'OCR n'est pas disponible ici.
fn lang_help_ocr(lang: &crate::lang::Lang, available: bool) -> String {
    if available {
        lang.t("settings.ocr_auto_help")
    } else {
        format!("{} {}", lang.t("settings.ocr_auto_help"), lang.t("ocr.unavailable_text"))
    }
}
