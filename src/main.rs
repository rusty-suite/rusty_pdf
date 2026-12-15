#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// =============================================================================
// Rusty PDF : point d'entrée
//
// Lire, modifier, organiser, fusionner, convertir et imprimer des PDF, et annoter tout
// un dossier d'un coup (annotation récursive). Avant l'interface : dossier de données
// portable, journal, réglages, contrôle de la dernière mise à jour (retour arrière
// automatique) et instance unique (un second lancement transmet ses fichiers).
// =============================================================================

mod app;
mod convert;
mod engine;
mod erase;
mod explorer;
mod fonts;
mod injection;
mod geometry;
mod keys;
mod lang;
mod model;
mod ocr;
mod ocr_edit;
mod paper;
mod print;
mod recovery;
mod reflow;
mod richtext;
mod split;
mod stamp;
mod textsel;
mod translate;
mod ui;

use rusty_core::{instance, journal, settings, update};

fn main() -> eframe::Result<()> {
    let work_dir = rusty_core::paths::data_dir(app::APP_ID);
    journal::init(app::APP_ID, app::VERSION, &work_dir);
    rusty_core::lang::install_local(lang::PACKS, &work_dir, app::VERSION);

    let settings: app::Settings = settings::load(&work_dir);
    let rolled_back = match update::startup(&work_dir, app::VERSION) {
        update::Startup::Relaunched => return Ok(()),
        update::Startup::RolledBack(v) => Some(v),
        update::Startup::Normal => None,
    };
    // Fichiers passés en argument (« Ouvrir avec », clic droit, glisser sur l'exécutable).
    let args: Vec<String> = std::env::args().skip(1).collect();
    let request = explorer::parse_args(&args);
    let forwarded = explorer::forward_args(&request);
    // Fenêtre supplémentaire : indépendante de l'instance unique (qui reste la fenêtre
    // principale et reçoit les fichiers ouverts depuis l'explorateur).
    let args_rx = if args.iter().any(|a| a == explorer::NEW_WINDOW_ARG) {
        std::sync::mpsc::channel().1
    } else {
        match instance::start(app::APP_ID, &forwarded) {
            instance::Instance::Primary(rx) => rx,
            instance::Instance::Secondary => return Ok(()),
        }
    };
    update::mark_healthy_later(work_dir.clone());

    let lang = lang::load(&work_dir, &settings.common.language);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            // Linux (Wayland) : identifiant = nom du lanceur du paquet (.desktop), pour que le dock et la barre des tâches affichent le logo du programme.
            .with_app_id("rusty_pdf")
            .with_inner_size([1180.0, 640.0])
            // Agrandie : la lecture de pages entières a besoin de place.
            .with_maximized(true)
            .with_min_inner_size([900.0, 560.0])
            .with_title(app::APP_NAME)
            .with_drag_and_drop(true)
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/img/logo-app-256.png")).unwrap_or_default()),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(app::APP_NAME, options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, lang, work_dir, settings, args_rx, rolled_back, request)))))
}
