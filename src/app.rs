//! État de Rusty PDF et châssis de la charte (menu latéral, barre d'outils, barre d'état,
//! fenêtres communes), ouverture et enregistrement des documents.
//!
//! Les écrans (éditeur, pages, fusion, conversion, annotation récursive) sont dans `ui` ;
//! ils lisent et modifient l'état défini ici.

use crate::convert::{self, ConvertOptions, InputKind};
use crate::engine::{Engine, EngineError, Reply};
use crate::lang::{self, Lang};
use crate::model::{History, Project, SourceId, SourceInfo};
use crate::print::PrintOptions;
use crate::stamp::StampOptions;
use crate::ui;
use rusty_core::settings::CommonSettings;
use rusty_core::update::{self, Release, UpdateStatus};
use rusty_ui::rusty_logo::{Logo, LogoAnim};
use rusty_ui::{self as ui_kit, Tone};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Identifiant (dossier portable, journal, dépôt, mises à jour).
pub const APP_ID: &str = "rusty_pdf";
pub const APP_NAME: &str = "Rusty PDF";
pub const LICENSE: &str = env!("CARGO_PKG_LICENSE");
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
pub const AUTHORS: &str = env!("CARGO_PKG_AUTHORS");

/// Fichiers récents gardés.
const RECENT_MAX: usize = 10;

pub fn user_agent() -> String {
    format!("{APP_ID}/{VERSION}")
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub common: CommonSettings,
    #[serde(default)]
    pub convert: ConvertOptions,
    #[serde(default)]
    pub stamp: StampOptions,
    #[serde(default)]
    pub print: PrintOptions,
    #[serde(default)]
    pub recent: Vec<PathBuf>,
    /// Dernier dossier utilisé dans les boîtes de dialogue.
    #[serde(default)]
    pub last_dir: Option<PathBuf>,
    /// Copie de récupération automatique du document en cours.
    #[serde(default = "default_true")]
    pub autosave: bool,
    /// Intervalle entre deux copies, en secondes.
    #[serde(default = "default_autosave_interval")]
    pub autosave_interval: u32,
    /// Clic droit « Ouvrir avec Rusty PDF » sur les PDF.
    #[serde(default)]
    pub explorer_open: bool,
    /// Clic droit « Convertir en PDF » sur les fichiers pris en charge.
    #[serde(default)]
    pub explorer_convert: bool,
    /// Proposer au démarrage de devenir le lecteur PDF par défaut (« Oui » et « Ne plus
    /// demander » l'éteignent).
    #[serde(default = "default_true")]
    pub ask_default: bool,
    /// Dernière fois que la question a été posée (secondes Unix) : « Plus tard » la
    /// repousse de `ASK_DEFAULT_AGAIN_SECS`.
    #[serde(default)]
    pub default_asked_at: u64,
    /// Compression donnée aux images ajoutées (None = originale).
    #[serde(default)]
    pub image_compression: Option<crate::model::Compression>,
    /// Traduction par un modèle de langue local (adresse, modèle, dernière langue).
    #[serde(default)]
    pub translate: crate::translate::TranslateSettings,
    /// Reconnaître automatiquement le texte des pages numérisées à l'ouverture (`ui::ocr`).
    #[serde(default = "default_true")]
    pub ocr_auto: bool,
}

/// Délai avant de reposer la question du lecteur par défaut après « Plus tard » (30 jours).
pub const ASK_DEFAULT_AGAIN_SECS: u64 = 30 * 24 * 3600;

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Faut-il poser la question au démarrage ? (pure, testée)
pub fn should_ask_default(ask: bool, is_default: bool, asked_at: u64, now: u64) -> bool {
    ask && !is_default && now.saturating_sub(asked_at) >= ASK_DEFAULT_AGAIN_SECS
}

fn default_true() -> bool {
    true
}

fn default_autosave_interval() -> u32 {
    crate::recovery::DEFAULT_INTERVAL
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            common: CommonSettings::default(),
            convert: ConvertOptions::default(),
            stamp: StampOptions::default(),
            print: PrintOptions::default(),
            recent: vec![],
            last_dir: None,
            autosave: true,
            autosave_interval: crate::recovery::DEFAULT_INTERVAL,
            explorer_open: false,
            explorer_convert: false,
            ask_default: true,
            default_asked_at: 0,
            image_compression: None,
            translate: Default::default(),
            ocr_auto: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Document,
    Pages,
    Merge,
    Convert,
    Stamp,
}

/// Sections du menu : (section, clé de langue, icône).
pub const SECTIONS: [(Section, &str, &str); 5] = [
    (Section::Document, "nav.document", ui::icons::DOCUMENT),
    (Section::Pages, "nav.pages", ui::icons::PAGES),
    (Section::Merge, "nav.merge", ui::icons::MERGE),
    (Section::Convert, "nav.convert", ui::icons::CONVERT),
    (Section::Stamp, "nav.stamp", ui::icons::STAMP),
];

/// Document ouvert dans l'éditeur.
pub struct Doc {
    pub project: Project,
    pub history: History,
    pub dirty: bool,
    /// Sources ajoutées à ce document (gardées tant qu'il est ouvert : l'annulation peut y revenir).
    pub owned: Vec<SourceId>,
    /// Copie de récupération de cette session de travail (voir `recovery`).
    pub recovery_id: String,
    /// Empreinte du contenu au moment de la dernière copie ou du dernier enregistrement.
    pub saved_fingerprint: u64,
    /// Heure (interface) de la dernière copie.
    pub last_autosave: f64,
}

impl Doc {
    pub fn new(project: Project, owned: Vec<SourceId>) -> Doc {
        let saved_fingerprint = project.fingerprint();
        Doc { project, history: History::default(), dirty: false, owned, recovery_id: crate::recovery::new_id(), saved_fingerprint, last_autosave: 0.0 }
    }

    /// Nom affiché : fichier, ou « Nouveau document ».
    pub fn title(&self, lang: &Lang) -> String {
        self.project.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| lang.t("doc.untitled"))
    }

    /// À appeler avant chaque modification.
    pub fn edit(&mut self) -> &mut Project {
        self.history.record(&self.project);
        self.dirty = true;
        &mut self.project
    }
}

/// Pourquoi un PDF est ouvert.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OpenPurpose {
    /// Devient le document de l'éditeur.
    Document,
    /// Pages insérées dans le document, à la position donnée.
    Insert { at: usize },
    /// Copie de récupération rouverte (voir `App::restoring`).
    Restore,
    /// Page `uid` remise en page (texte réadapté) : remplacée par les pages de ce PDF.
    Replace { uid: u64 },
}

/// Page en cours de remise en page par le moteur (texte réadapté).
pub struct Reflowing {
    uid: u64,
    name: String,
    rx: Reply<Vec<u8>>,
}

pub struct Opening {
    pub path: PathBuf,
    pub purpose: OpenPurpose,
    rx: Reply<SourceInfo>,
}

/// Saisie du mot de passe d'un PDF protégé.
pub struct PasswordPrompt {
    pub path: PathBuf,
    pub purpose: OpenPurpose,
    pub text: String,
    pub wrong: bool,
}

/// Question en attente.
pub enum Confirm {
    /// Modifications non enregistrées : que faire avant l'action ?
    Unsaved(AfterSave),
    /// Fichiers déposés alors qu'un document est ouvert : ouvrir ou insérer ?
    Dropped(Vec<PathBuf>),
    /// Document numérisé : le rendre modifiable (la mise en forme peut changer) ?
    ScannedEdit,
}

/// Onglet mis de côté : son document et l'état de l'éditeur (vue, sélection de pages).
pub struct ParkedTab {
    pub doc: Doc,
    pub viewer: ui::viewer::ViewerState,
    pub pages: ui::pages::PagesState,
}

/// Onglet de la barre des documents. `parked` vide : c'est l'onglet actif, dont le
/// document est `App::doc` (le reste du programme ne travaille que sur celui-là).
pub struct TabSlot {
    pub parked: Option<ParkedTab>,
}

/// Action reprise une fois la question des modifications réglée.
#[derive(Clone, Debug)]
pub enum AfterSave {
    /// Fermer l'onglet actif (la fenêtre ne ferme plus que le document affiché).
    Close,
}

/// Enregistrement en cours.
pub struct Saving {
    rx: Reply<()>,
    path: PathBuf,
    kind: SaveKind,
    /// Empreinte du projet enregistré.
    fingerprint: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SaveKind {
    Document,
    /// Copie (extraction de pages, fusion) : le document en cours n'est pas concerné.
    Copy,
    /// Partie d'une séparation : bilan unique à la fin de la file.
    Part,
    /// Enregistrer puis poursuivre une action (fermer, quitter…).
    ThenContinue(AfterSaveBox),
}

/// `AfterSave` n'implémente pas `PartialEq` : enveloppe comparée par nature seulement.
#[derive(Clone, Debug)]
pub struct AfterSaveBox(pub AfterSave);

impl PartialEq for AfterSaveBox {
    fn eq(&self, other: &Self) -> bool {
        std::mem::discriminant(&self.0) == std::mem::discriminant(&other.0)
    }
}

/// Fenêtre principale, parente des boîtes de dialogue : elles s'ouvrent au premier plan,
/// devant la fenêtre (même agrandie), au lieu de risquer d'apparaître derrière et de
/// donner l'impression que le programme est bloqué.
#[derive(Clone, Copy)]
pub struct ParentWindow {
    window: raw_window_handle::RawWindowHandle,
    display: raw_window_handle::RawDisplayHandle,
}

impl raw_window_handle::HasWindowHandle for ParentWindow {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        // La fenêtre vit aussi longtemps que le programme ; la poignée est relue à chaque image.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(self.window) })
    }
}

impl raw_window_handle::HasDisplayHandle for ParentWindow {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(self.display) })
    }
}

pub struct App {
    /// Touche F1 : fenêtre d'aide, étiquettes de raccourcis (kit).
    pub key_help: ui_kit::KeyHelp,
    /// Signature du programme (vérifiée au démarrage, affichée dans À propos).
    pub signature: ui_kit::SignatureBadge,
    signature_rx: Option<mpsc::Receiver<ui_kit::SignatureBadge>>,
    pub lang: Lang,
    pub work_dir: PathBuf,
    pub settings: Settings,
    pub logo: Logo,
    pub toasts: ui_kit::Toasts,
    pub zones: ui_kit::Zones,
    pub show_language: bool,
    pub show_settings: bool,
    /// Question « lecteur PDF par défaut ? » affichée au démarrage.
    pub show_default_prompt: bool,
    /// Rusty PDF est-il le lecteur PDF par défaut ? Lu à l'ouverture des paramètres
    /// (None = à relire), pas à chaque image.
    pub explorer_default: Option<bool>,
    /// Onglets des documents ouverts (voir `TabSlot`) et index de l'onglet actif.
    pub tabs: Vec<TabSlot>,
    pub active_tab: usize,
    /// Position du pointeur au dépôt de fichiers (page et point d'insertion des images).
    pub pointer_at_drop: Option<egui::Pos2>,
    pub show_update: bool,
    pub online: Option<bool>,
    net_rx: Option<Receiver<bool>>,
    lang_rx: Option<Receiver<Result<usize, String>>>,
    pub update: Option<Release>,
    update_rx: Option<Receiver<UpdateStatus>>,
    update_manual: bool,
    pub install_rx: Option<Receiver<Result<(), String>>>,
    args_rx: Receiver<Vec<String>>,

    pub section: Section,
    pub engine: Engine,
    pub sources: Vec<SourceInfo>,
    pub thumbs: ui::thumbs::Thumbs,
    pub doc: Option<Doc>,
    pub viewer: ui::viewer::ViewerState,
    pub pages: ui::pages::PagesState,
    pub merge: ui::merge::Merge,
    pub convert: ui::convert::Convert,
    pub stamp: ui::stamp::Stamp,
    pub print: ui::print::PrintState,
    pub split: ui::split::SplitDialog,
    /// Traduction locale du texte sélectionné (voir `translate`).
    pub translate: ui::translate::TranslateState,
    /// Reconnaissance du texte des pages numérisées (voir `ui::ocr`).
    pub ocr: ui::ocr::OcrState,
    /// Analyse des injections de prompt, lancée à la demande (voir `ui::injection`).
    pub injection: ui::injection::InjectionState,
    /// Enregistrements en attente (parties d'une séparation), traités un par un.
    save_queue: Vec<(Project, PathBuf)>,
    /// Bilan de la file : (enregistrés, échecs, total, dossier).
    queue_report: (usize, usize, usize, Option<PathBuf>),
    pub opening: Vec<Opening>,
    /// Pages en cours de remise en page (format changé, texte réadapté).
    pub reflowing: Vec<Reflowing>,
    pub password: Option<PasswordPrompt>,
    pub confirm: Option<Confirm>,
    saving: Option<Saving>,
    /// Le logo tourne pour une opération longue (ouverture, enregistrement).
    working: bool,
    allow_close: bool,
    /// Dernière fermeture d'un document : une demande de fermeture du programme qui la
    /// suit de près vient du même geste (double clic, Alt+F4 répété) et est ignorée.
    doc_closed_at: Option<std::time::Instant>,
    last_title: String,
    parent: Option<ParentWindow>,
    /// Copies de récupération trouvées au lancement, proposées à l'utilisateur.
    pub recovery: Vec<crate::recovery::Entry>,
    /// Copie en cours de réouverture.
    pub restoring: Option<crate::recovery::Entry>,
    /// Copie en cours d'assemblage : (session, empreinte, description, PDF).
    autosave_rx: Option<(String, u64, crate::recovery::Entry, Reply<Vec<u8>>)>,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        lang: Lang,
        work_dir: PathBuf,
        settings: Settings,
        args_rx: Receiver<Vec<String>>,
        rolled_back: Option<String>,
        request: crate::explorer::Request,
    ) -> Self {
        ui_kit::install(&cc.egui_ctx);
        // Polices importées par l'utilisateur, avant leur ajout à l'aperçu.
        crate::fonts::load_imported(&work_dir);
        crate::fonts::install_egui(&cc.egui_ctx);
        let tr = lang.clone();
        ui_kit::set_texts(&cc.egui_ctx, ui_kit::KitTexts::from_lookup(|k| tr.t(k)));
        let mut logo = Logo::new(LogoAnim::Scan);
        logo.play_launch(0.0);
        let engine = Engine::start(&work_dir);
        let mut app = Self {
            lang,
            settings,
            logo,
            toasts: ui_kit::Toasts::default(),
            zones: ui_kit::Zones::default(),
            show_language: false,
            key_help: ui_kit::KeyHelp::default(),
            signature: ui_kit::SignatureBadge::Checking,
            signature_rx: Some(spawn_signature_check()),
            show_settings: false,
            show_default_prompt: false,
            explorer_default: None,
            tabs: vec![],
            active_tab: 0,
            pointer_at_drop: None,
            show_update: false,
            online: None,
            net_rx: Some(rusty_core::net::check_in_background(user_agent())),
            lang_rx: None,
            update: None,
            update_rx: None,
            update_manual: false,
            install_rx: None,
            args_rx,
            section: Section::Document,
            engine,
            sources: vec![],
            thumbs: Default::default(),
            doc: None,
            viewer: Default::default(),
            pages: Default::default(),
            merge: Default::default(),
            convert: Default::default(),
            stamp: Default::default(),
            print: Default::default(),
            split: Default::default(),
            translate: Default::default(),
            ocr: Default::default(),
            injection: Default::default(),
            save_queue: vec![],
            queue_report: (0, 0, 0, None),
            opening: vec![],
            reflowing: vec![],
            password: None,
            confirm: None,
            saving: None,
            working: false,
            allow_close: false,
            doc_closed_at: None,
            last_title: String::new(),
            parent: None,
            recovery: vec![],
            restoring: None,
            autosave_rx: None,
            work_dir,
        };
        // Copies laissées par une fenêtre fermée ou plantée ; celles d'une autre fenêtre
        // encore ouverte ne sont pas proposées.
        app.recovery = crate::recovery::list_orphans(&app.work_dir);
        app.stamp.options = app.settings.stamp.clone();
        app.convert.options = app.settings.convert;
        app.print.options = app.settings.print.clone();
        if let Some(v) = rolled_back {
            let text = app.lang.tf("kit.update_restored_text", &[("version", &v)]);
            app.toasts.push(Tone::Warning, app.lang.t("kit.update_restored"), text);
        }
        // Entrées de l'explorateur réécrites avec l'emplacement actuel du programme, et
        // proposition (une fois par lancement) de devenir le lecteur PDF par défaut.
        let (tr, open, conv) = (app.lang.clone(), app.settings.explorer_open, app.settings.explorer_convert);
        std::thread::spawn(move || crate::explorer::refresh(&tr, open, conv));
        // Déjà lecteur par défaut, refusé ou repoussé : pas de question (voir `should_ask_default`).
        app.show_default_prompt = should_ask_default(app.settings.ask_default, crate::explorer::pdf_type(&app.lang).is_default(), app.settings.default_asked_at, now_secs());
        app.handle_request(request);
        app
    }

    /// Fichiers reçus (démarrage ou second lancement) : PDF ouverts, `--convert` converti
    /// à côté de chaque fichier.
    pub fn handle_request(&mut self, request: crate::explorer::Request) {
        if !request.open.is_empty() {
            // Chaque PDF reçu s'ouvre dans un nouvel onglet de cette fenêtre.
            self.request_open(request.open);
        }
        if !request.convert.is_empty() {
            ui::convert::convert_beside(self, request.convert);
        }
    }

    pub fn save_settings(&mut self) {
        self.settings.stamp = self.stamp.options.clone();
        self.settings.convert = self.convert.options;
        self.settings.print = self.print.options.clone();
        if let Err(e) = rusty_core::settings::save(&self.work_dir, &self.settings) {
            log::warn!("Réglages non enregistrés : {e}");
        }
    }

    pub fn reload_language(&mut self, ctx: &egui::Context) {
        self.lang = lang::load(&self.work_dir, &self.settings.common.language);
        let tr = self.lang.clone();
        ui_kit::set_texts(ctx, ui_kit::KitTexts::from_lookup(|k| tr.t(k)));
    }

    /// Boîte de dialogue de fichiers : rattachée à la fenêtre, dans le dernier dossier utilisé.
    pub fn file_dialog(&self) -> rfd::FileDialog {
        let mut d = rfd::FileDialog::new();
        if let Some(dir) = self.dialog_dir() {
            d = d.set_directory(dir);
        }
        if let Some(p) = &self.parent {
            d = d.set_parent(p);
        }
        d
    }

    /// Dossier de départ des boîtes de dialogue.
    pub fn dialog_dir(&self) -> Option<PathBuf> {
        self.settings.last_dir.clone().filter(|d| d.is_dir())
    }

    pub fn remember_dir(&mut self, path: &Path) {
        let dir = if path.is_dir() { Some(path.to_path_buf()) } else { path.parent().map(Path::to_path_buf) };
        if dir.is_some() && dir != self.settings.last_dir {
            self.settings.last_dir = dir;
            self.save_settings();
        }
    }

    fn add_recent(&mut self, path: &Path) {
        self.settings.recent.retain(|p| p != path);
        self.settings.recent.insert(0, path.to_path_buf());
        self.settings.recent.truncate(RECENT_MAX);
        self.save_settings();
    }

    // ── Ouverture ───────────────────────────────────────────────────────────────

    /// Boîte « Ouvrir » : PDF et tout ce qui peut être converti.
    /// Nouvelle fenêtre vide (un autre document à côté de celui-ci).
    pub fn new_window(&mut self) {
        if let Err(e) = crate::explorer::spawn_window(None) {
            self.toasts.push(Tone::Error, self.lang.t("window.failed"), e.to_string());
        }
    }

    pub fn browse_open(&mut self) {
        let exts = convert::all_extensions();
        let dialog = self.file_dialog().add_filter(self.lang.t("dialog.supported"), &exts).add_filter("PDF", &["pdf"]);
        if let Some(files) = dialog.pick_files() {
            if let Some(f) = files.first() {
                self.remember_dir(f);
            }
            self.request_open(files);
        }
    }

    /// Ouvrir des fichiers, en demandant d'abord quoi faire des modifications en cours.
    /// Chaque PDF s'ouvre dans son onglet : le document en cours n'est jamais remplacé,
    /// aucune question n'est donc nécessaire.
    pub fn request_open(&mut self, paths: Vec<PathBuf>) {
        self.open_paths(paths);
    }

    /// Ouvre sans question : chaque PDF dans un nouvel onglet, les autres fichiers vont
    /// dans la conversion.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>) {
        let (pdfs, others): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| convert::kind_of(p) == InputKind::Pdf);
        let unsupported: Vec<&PathBuf> = others.iter().filter(|p| convert::kind_of(p) == InputKind::Unsupported).collect();
        if !unsupported.is_empty() {
            let names = unsupported.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).collect::<Vec<_>>().join(", ");
            self.toasts.push(Tone::Warning, self.lang.t("open.unsupported"), names);
        }
        let convertible: Vec<PathBuf> = others.into_iter().filter(|p| convert::kind_of(p) != InputKind::Unsupported).collect();
        if !convertible.is_empty() {
            self.convert.add_files(convertible);
            self.section = Section::Convert;
        }
        for p in pdfs {
            self.open_pdf(p, OpenPurpose::Document, None);
        }
    }

    pub fn open_pdf(&mut self, path: PathBuf, purpose: OpenPurpose, password: Option<String>) {
        let rx = self.engine.open_file(&path, password);
        self.opening.push(Opening { path, purpose, rx });
        if purpose == OpenPurpose::Document {
            self.section = Section::Document;
        }
    }

    /// Choisir un PDF dont les pages seront insérées après `at`.
    pub fn browse_insert(&mut self, at: usize) {
        let dialog = self.file_dialog().add_filter("PDF", &["pdf"]);
        if let Some(files) = dialog.pick_files() {
            if let Some(f) = files.first() {
                self.remember_dir(f);
            }
            // Insérés dans l'ordre choisi, chacun après le précédent.
            for (i, f) in files.into_iter().enumerate() {
                self.open_pdf(f, OpenPurpose::Insert { at: if i == 0 { at } else { usize::MAX } }, None);
            }
        }
    }

    fn opened(&mut self, path: PathBuf, purpose: OpenPurpose, info: SourceInfo) {
        let id = info.id;
        self.sources.push(info.clone());
        // Pages qui rejoignent le document : examinées (texte des pages numérisées).
        if !matches!(purpose, OpenPurpose::Replace { .. }) {
            ui::ocr::enqueue_source(self, &info);
        }
        match purpose {
            OpenPurpose::Document => {
                self.new_tab();
                let mut project = Project { path: Some(path.clone()), ..Project::default() };
                project.insert_source(&info, None);
                self.doc = Some(Doc::new(project, vec![id]));
                self.viewer.reset();
                self.translate.forget();
                self.pages.clear();
                self.add_recent(&path);
            }
            OpenPurpose::Restore => {
                let Some(entry) = self.restoring.take() else {
                    return;
                };
                self.new_tab();
                let mut project = Project { path: entry.original.clone(), ..Project::default() };
                project.insert_source(&info, None);
                let mut doc = Doc::new(project, vec![id]);
                // Mêmes fichiers de récupération : la prochaine copie remplace celle-ci.
                doc.recovery_id = entry.id.clone();
                doc.dirty = true;
                self.doc = Some(doc);
                self.viewer.reset();
                self.translate.forget();
                self.pages.clear();
                self.section = Section::Document;
                self.toasts.push(Tone::Success, self.lang.t("recovery.restored"), self.lang.t("recovery.restored_text"));
            }
            OpenPurpose::Insert { at } => match self.doc.as_mut() {
                Some(doc) => {
                    let at = if at == usize::MAX { doc.project.pages.len() } else { at };
                    doc.edit().insert_source(&info, Some(at));
                    doc.owned.push(id);
                    let text = self.lang.tf("open.inserted_text", &[("count", &info.pages.len().to_string()), ("name", &info.name)]);
                    self.toasts.push(Tone::Success, self.lang.t("open.inserted"), text);
                }
                // Pas encore de document : ce PDF le devient.
                None => self.opened(path, OpenPurpose::Document, info),
            },
            OpenPurpose::Replace { uid } => {
                let Some(doc) = self.doc.as_mut() else { return };
                // Page supprimée entre-temps : rien à remplacer.
                let Some(at) = doc.project.pages.iter().position(|p| p.uid == uid) else { return };
                let project = doc.edit();
                project.remove_pages(&[uid]);
                project.insert_source(&info, Some(at));
                doc.owned.push(id);
                let text = self.lang.tf("pages.reflow_done_text", &[("count", &info.pages.len().to_string())]);
                self.toasts.push(Tone::Success, self.lang.t("pages.reflow_done"), text);
            }
        }
    }

    /// Format des pages sélectionnées changé **avec texte réadapté** : chaque page est
    /// remise en page par le moteur, puis remplacée par le résultat (une ou plusieurs pages).
    /// Une page déjà modifiée ici (éléments ajoutés, texte d'origine changé) est laissée
    /// telle quelle : ses changements ne seraient pas repris.
    pub fn start_reflow(&mut self) {
        let Some(doc) = self.doc.as_ref() else { return };
        let size = self.pages.paper.size_pt(self.pages.orientation);
        let mut skipped = 0;
        for i in self.pages.indices(&doc.project) {
            let p = &doc.project.pages[i];
            match p.source {
                crate::model::PageSource::Pdf { src, index } if p.overlays.is_empty() && p.hidden.is_empty() => {
                    let name = format!("{}-{}.pdf", self.lang.t("pages.reflow_name"), i + 1);
                    self.reflowing.push(Reflowing { uid: p.uid, name, rx: self.engine.reflow(src, index, size) });
                }
                _ => skipped += 1,
            }
        }
        if skipped > 0 {
            self.toasts.push(Tone::Warning, self.lang.t("pages.reflow_skipped"), self.lang.tf("pages.reflow_skipped_text", &[("count", &skipped.to_string())]));
        }
    }

    /// Un document est-il ouvert (onglet actif ou onglet mis de côté) ?
    pub fn has_open_document(&self) -> bool {
        self.doc.is_some() || self.tabs.iter().any(|t| t.parked.is_some())
    }

    /// Ferme le document de l'onglet actif (sans question), libère ses sources et affiche
    /// l'onglet voisin.
    pub fn close_document(&mut self) {
        self.doc_closed_at = Some(std::time::Instant::now());
        if let Some(doc) = self.doc.take() {
            // Fermer est un choix explicite (enregistré, ou « Ne pas enregistrer ») : plus
            // rien à récupérer.
            crate::recovery::remove(&self.work_dir, &doc.recovery_id);
            self.release(doc.owned);
        }
        self.viewer.reset();
        self.translate.forget();
        self.pages.clear();
        if self.tabs.get(self.active_tab).is_some_and(|t| t.parked.is_none()) {
            self.tabs.remove(self.active_tab);
        }
        if self.tabs.is_empty() {
            self.active_tab = 0;
            return;
        }
        let i = self.active_tab.min(self.tabs.len() - 1);
        if let Some(t) = self.tabs[i].parked.take() {
            self.doc = Some(t.doc);
            self.viewer = t.viewer;
            self.pages = t.pages;
        }
        self.active_tab = i;
    }

    /// Met le document actif de côté et prépare un nouvel onglet actif, vide, qui va
    /// recevoir un document.
    pub fn new_tab(&mut self) {
        if let Some(doc) = self.doc.take() {
            let parked = ParkedTab { doc, viewer: std::mem::take(&mut self.viewer), pages: std::mem::take(&mut self.pages) };
            match self.tabs.get_mut(self.active_tab) {
                Some(slot) if slot.parked.is_none() => slot.parked = Some(parked),
                _ => self.tabs.push(TabSlot { parked: Some(parked) }),
            }
        } else if self.tabs.get(self.active_tab).is_some_and(|t| t.parked.is_none()) {
            // Onglet actif déjà vide : réutilisé.
            self.viewer.reset();
            self.translate.forget();
            self.pages.clear();
            return;
        }
        self.tabs.push(TabSlot { parked: None });
        self.active_tab = self.tabs.len() - 1;
        self.viewer.reset();
        self.translate.forget();
        self.pages.clear();
    }

    /// Affiche l'onglet `i` (le document actif est mis de côté avec son état).
    pub fn switch_tab(&mut self, i: usize) {
        if i == self.active_tab || i >= self.tabs.len() {
            return;
        }
        let Some(target) = self.tabs[i].parked.take() else { return };
        if let Some(doc) = self.doc.take() {
            let parked = ParkedTab { doc, viewer: std::mem::take(&mut self.viewer), pages: std::mem::take(&mut self.pages) };
            if let Some(slot) = self.tabs.get_mut(self.active_tab) {
                slot.parked = Some(parked);
            }
        }
        self.doc = Some(target.doc);
        self.viewer = target.viewer;
        self.pages = target.pages;
        self.active_tab = i;
        self.section = Section::Document;
    }

    /// Titre et état « modifié » de chaque onglet, dans l'ordre de la barre.
    pub fn tab_titles(&self) -> Vec<(String, Option<PathBuf>, bool)> {
        self.tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let doc = if i == self.active_tab && t.parked.is_none() { self.doc.as_ref() } else { t.parked.as_ref().map(|p| &p.doc) }?;
                Some((doc.title(&self.lang), doc.project.path.clone(), doc.dirty))
            })
            .collect()
    }


    /// Fermer l'onglet `i` : affiché d'abord, puis question si des modifications ne sont
    /// pas enregistrées.
    pub fn request_close_tab(&mut self, i: usize) {
        self.switch_tab(i);
        self.request_close_document();
    }

    /// Libère les sources qui ne servent plus à aucun écran.
    pub fn release(&mut self, ids: Vec<SourceId>) {
        // Sources encore utilisées : document actif, onglets mis de côté, autres écrans.
        let parked = self.tabs.iter().filter_map(|t| t.parked.as_ref()).flat_map(|p| p.doc.owned.clone());
        let keep: Vec<SourceId> = self
            .doc
            .iter()
            .flat_map(|d| d.owned.clone())
            .chain(parked)
            .chain(self.merge.owned.iter().copied())
            .chain(self.convert.owned())
            .chain(self.stamp.owned())
            .collect();
        for id in ids {
            if !keep.contains(&id) {
                self.engine.close(id);
                self.thumbs.forget(id);
                crate::ui::content_edit::forget(self, id);
                crate::ui::ocr::forget(self, id);
                self.sources.retain(|s| s.id != id);
            }
        }
    }

    /// Nouveau document vierge (une page au format de conversion par défaut).
    pub fn new_document(&mut self) {
        // Nouvel onglet : le document en cours reste ouvert à côté.
        self.new_tab();
        let o = self.convert.options;
        let project = Project { pages: vec![crate::model::PageRef::blank(o.paper.size_pt(o.orientation))], path: None };
        let mut doc = Doc::new(project, vec![]);
        doc.dirty = true;
        self.doc = Some(doc);
        self.section = Section::Document;
    }

    /// Projet produit ailleurs (fusion, conversion) qui devient le document de l'éditeur.
    pub fn adopt_project(&mut self, project: Project, owned: Vec<SourceId>) {
        self.new_tab();
        let mut doc = Doc::new(project, owned);
        doc.dirty = true;
        self.doc = Some(doc);
        self.section = Section::Document;
    }

    /// Ajoute des octets PDF comme source (conversion) ; la réponse arrive sur le canal.
    pub fn open_bytes(&self, name: String, bytes: Vec<u8>) -> Reply<SourceInfo> {
        self.engine.open_bytes(name, None, bytes)
    }

    // ── Enregistrement ──────────────────────────────────────────────────────────

    /// Boîte « Enregistrer sous » (PDF), avec un nom proposé.
    pub fn ask_save_path(&mut self, suggested: &str) -> Option<PathBuf> {
        let dialog = self.file_dialog().add_filter("PDF", &["pdf"]).set_file_name(suggested);
        let path = dialog.save_file()?;
        let path = if path.extension().map(|e| e.eq_ignore_ascii_case("pdf")).unwrap_or(false) { path } else { path.with_extension("pdf") };
        self.remember_dir(&path);
        Some(path)
    }

    pub fn save_document(&mut self, save_as: bool, then: Option<AfterSave>) {
        let Some(doc) = self.doc.as_ref() else { return };
        let path = match (&doc.project.path, save_as) {
            (Some(p), false) => Some(p.clone()),
            _ => {
                let name = doc.title(&self.lang);
                let name = if name.to_ascii_lowercase().ends_with(".pdf") { name } else { format!("{name}.pdf") };
                self.ask_save_path(&name)
            }
        };
        let Some(path) = path else { return };
        let project = self.doc.as_ref().map(|d| d.project.clone()).unwrap_or_default();
        let kind = match then {
            Some(a) => SaveKind::ThenContinue(AfterSaveBox(a)),
            None => SaveKind::Document,
        };
        self.start_save(project, path, kind);
    }

    /// Enregistre un projet (document, extraction, fusion).
    pub fn start_save(&mut self, project: Project, path: PathBuf, kind: SaveKind) {
        if self.saving.is_some() {
            return;
        }
        let fingerprint = project.fingerprint();
        let rx = self.engine.save(project, path.clone());
        self.saving = Some(Saving { rx, path, kind, fingerprint });
    }

    pub fn is_saving(&self) -> bool {
        self.saving.is_some() || !self.save_queue.is_empty()
    }

    /// Met des enregistrements en file (séparation) : ils partent l'un après l'autre.
    pub fn queue_saves(&mut self, jobs: Vec<(Project, PathBuf)>) {
        self.queue_report.2 += jobs.len();
        if self.queue_report.3.is_none() {
            self.queue_report.3 = jobs.first().and_then(|(_, p)| p.parent().map(Path::to_path_buf));
        }
        self.save_queue.extend(jobs);
    }

    /// Reprend l'action suspendue par la question des modifications.
    pub fn continue_after(&mut self, after: AfterSave) {
        match after {
            AfterSave::Close => self.close_document(),
        }
    }

    /// Fermer le document : question si des modifications ne sont pas enregistrées.
    /// Bouton de fermeture de la fenêtre (ou Alt+F4) : avec un document ouvert (ou en
    /// cours d'ouverture, ou une question en attente), il ne ferme que ce document
    /// (question s'il a des modifications) et le programme reste ouvert, même pour le
    /// dernier document. Sans document, il ferme le programme, sauf juste après la
    /// fermeture d'un document (même geste répété). Chaque décision est notée au journal.
    fn window_close_requested(&mut self, ctx: &egui::Context) {
        let recent = self.doc_closed_at.is_some_and(|t| t.elapsed() < CLOSE_GRACE);
        let busy = self.has_open_document() || !self.opening.is_empty() || self.confirm.is_some() || self.is_saving();
        if !busy && !recent {
            log::info!("Fenêtre fermée sans document ouvert : fin du programme");
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        if self.confirm.is_some() || !self.has_open_document() {
            log::info!("Fermeture de la fenêtre ignorée (question en attente, ouverture, enregistrement ou document tout juste fermé)");
            return;
        }
        log::info!("Fermeture de la fenêtre : le document affiché est fermé, le programme reste ouvert");
        self.request_close_document();
    }

    pub fn request_close_document(&mut self) {
        if self.doc.as_ref().map(|d| d.dirty).unwrap_or(false) {
            self.confirm = Some(Confirm::Unsaved(AfterSave::Close));
        } else {
            self.close_document();
        }
    }

    pub fn undo(&mut self) {
        if let Some(doc) = self.doc.as_mut() {
            if doc.history.undo(&mut doc.project) {
                doc.dirty = true;
                self.viewer.selected = None;
            }
        }
    }

    pub fn redo(&mut self) {
        if let Some(doc) = self.doc.as_mut() {
            if doc.history.redo(&mut doc.project) {
                doc.dirty = true;
                self.viewer.selected = None;
            }
        }
    }

    // ── Tâches de fond ──────────────────────────────────────────────────────────

    fn poll_work(&mut self, ctx: &egui::Context, now: f64) {
        self.thumbs.poll(ctx);
        // Ouvertures terminées.
        let mut done = vec![];
        for (i, o) in self.opening.iter().enumerate() {
            if let Ok(r) = o.rx.try_recv() {
                done.push((i, r));
            }
        }
        for (i, r) in done.into_iter().rev() {
            let o = self.opening.remove(i);
            match r {
                Ok(info) => self.opened(o.path, o.purpose, info),
                Err(EngineError::Password) => {
                    let wrong = self.password.as_ref().map(|p| p.path == o.path).unwrap_or(false);
                    self.password = Some(PasswordPrompt { path: o.path, purpose: o.purpose, text: String::new(), wrong });
                }
                Err(EngineError::Failed(e)) => {
                    let name = o.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    self.toasts.push(Tone::Error, self.lang.tf("open.failed", &[("name", &name)]), e);
                }
            }
        }
        // Pages remises en page : le PDF obtenu est ouvert, puis remplace la page.
        let mut finished = vec![];
        for (i, r) in self.reflowing.iter().enumerate() {
            if let Ok(res) = r.rx.try_recv() {
                finished.push((i, res));
            }
        }
        for (i, res) in finished.into_iter().rev() {
            let r = self.reflowing.remove(i);
            match res {
                Ok(bytes) => {
                    let rx = self.engine.open_bytes(r.name.clone(), None, bytes);
                    self.opening.push(Opening { path: PathBuf::from(&r.name), purpose: OpenPurpose::Replace { uid: r.uid }, rx });
                }
                Err(EngineError::Failed(m)) if m == "no_text" => {
                    self.toasts.push(Tone::Warning, self.lang.t("pages.reflow_failed"), self.lang.t("pages.reflow_no_text"));
                }
                Err(e) => {
                    let text = match e {
                        EngineError::Failed(m) => m,
                        EngineError::Password => String::new(),
                    };
                    self.toasts.push(Tone::Error, self.lang.t("pages.reflow_failed"), text);
                }
            }
        }
        if let Some(result) = self.saving.as_ref().and_then(|s| s.rx.try_recv().ok()) {
            let s = self.saving.take().unwrap();
            let name = s.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            match result {
                Ok(()) if s.kind == SaveKind::Part => self.queue_report.0 += 1,
                Ok(()) => {
                    if matches!(s.kind, SaveKind::Document | SaveKind::ThenContinue(_)) {
                        if let Some(doc) = self.doc.as_mut() {
                            doc.project.path = Some(s.path.clone());
                            doc.dirty = false;
                            doc.saved_fingerprint = s.fingerprint;
                            crate::recovery::remove(&self.work_dir, &doc.recovery_id);
                        }
                        self.add_recent(&s.path);
                    }
                    self.toasts.push(Tone::Success, self.lang.t("save.done"), name);
                    self.logo.finish(true, now);
                    if let SaveKind::ThenContinue(AfterSaveBox(after)) = s.kind {
                        self.continue_after(after);
                    }
                }
                Err(e) => {
                    if s.kind == SaveKind::Part {
                        self.queue_report.1 += 1;
                    }
                    let text = match e {
                        EngineError::Failed(m) => m,
                        EngineError::Password => String::new(),
                    };
                    self.toasts.push(Tone::Error, self.lang.tf("save.failed", &[("name", &name)]), text);
                    self.logo.finish(false, now);
                }
            }
        }
        // File d'enregistrements (séparation) : la suivante dès que la précédente est finie.
        if self.saving.is_none() {
            if self.save_queue.is_empty() {
                let (done, failed, total, dir) = std::mem::take(&mut self.queue_report);
                if total > 0 {
                    let text = self.lang.tf("split.done_text", &[("count", &done.to_string()), ("folder", &dir.map(|d| d.display().to_string()).unwrap_or_default())]);
                    self.toasts.push(if failed == 0 { Tone::Success } else { Tone::Warning }, self.lang.t("split.done"), text);
                    self.logo.finish(failed == 0, now);
                }
            } else {
                let (project, path) = self.save_queue.remove(0);
                self.start_save(project, path, SaveKind::Part);
            }
        }
        self.poll_autosave(now);
        ui::merge::poll(self);
        ui::convert::poll(self, now);
        ui::stamp::poll(self, now);
        ui::print::poll(self, now);
        ui::viewer::poll(self);
        ui::translate::poll(self, ctx);
        ui::ocr::poll(self, ctx);
        ui::injection::poll(self, ctx);
        // Logo : tourne pendant une ouverture ou un enregistrement.
        let busy = !self.opening.is_empty() || !self.reflowing.is_empty() || self.saving.is_some();
        if busy && !self.working {
            self.working = true;
            self.logo.start(now);
        } else if !busy && self.working {
            self.working = false;
            if self.saving.is_none() {
                self.logo.finish(true, now);
            }
        }
    }

    /// Copie de récupération : assemblée par le moteur quand le document a changé depuis
    /// la dernière copie et que l'intervalle est écoulé, puis écrite sur un fil à part.
    fn poll_autosave(&mut self, now: f64) {
        if let Some((id, fp, entry, rx)) = self.autosave_rx.take() {
            match rx.try_recv() {
                Ok(Ok(bytes)) => {
                    let dir = self.work_dir.clone();
                    let write_id = id.clone();
                    std::thread::spawn(move || {
                        if let Err(e) = crate::recovery::write(&dir, &write_id, &entry, &bytes) {
                            log::warn!("Copie de récupération non écrite : {e}");
                        }
                    });
                    if let Some(doc) = self.doc.as_mut().filter(|d| d.recovery_id == id) {
                        doc.saved_fingerprint = fp;
                    }
                }
                Ok(Err(e)) => log::warn!("Copie de récupération impossible : {e:?}"),
                Err(_) => self.autosave_rx = Some((id, fp, entry, rx)),
            }
            return;
        }
        if !self.settings.autosave || self.saving.is_some() {
            return;
        }
        let interval = self.settings.autosave_interval.clamp(*crate::recovery::INTERVAL_RANGE.start(), *crate::recovery::INTERVAL_RANGE.end()) as f64;
        let lang = self.lang.clone();
        let Some(doc) = self.doc.as_mut() else { return };
        if !doc.dirty || now - doc.last_autosave < interval {
            return;
        }
        doc.last_autosave = now;
        let fp = doc.project.fingerprint();
        if fp == doc.saved_fingerprint {
            return;
        }
        let entry = crate::recovery::Entry {
            id: String::new(),
            pid: std::process::id(),
            original: doc.project.path.clone(),
            title: doc.title(&lang),
            saved_at: chrono::Local::now().format("%d.%m.%Y %H:%M").to_string(),
        };
        let rx = self.engine.compose(doc.project.clone());
        self.autosave_rx = Some((doc.recovery_id.clone(), fp, entry, rx));
    }

    /// Rouvre une copie de récupération comme document (avec ses modifications à enregistrer).
    pub fn restore(&mut self, entry: crate::recovery::Entry) {
        let pdf = crate::recovery::pdf_path(&self.work_dir, &entry.id);
        self.recovery.retain(|e| e.id != entry.id);
        self.restoring = Some(entry);
        self.open_pdf(pdf, OpenPurpose::Restore, None);
    }

    /// Réseau, langues distantes, mise à jour, second lancement.
    fn poll_kit(&mut self, ctx: &egui::Context) {
        if let Some(online) = self.net_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.net_rx = None;
            self.online = Some(online);
            if online {
                let (dir, ua) = (self.work_dir.clone(), user_agent());
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(rusty_core::lang::refresh_remote(APP_ID, lang::PACKS, &dir, &ua));
                });
                self.lang_rx = Some(rx);
                if self.settings.common.check_updates {
                    self.start_update_check(false);
                }
            }
        }
        if let Some(Ok(n)) = self.lang_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.lang_rx = None;
            if n > 0 {
                self.reload_language(ctx);
            }
        }
        if let Some(status) = self.update_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.update_rx = None;
            let manual = std::mem::take(&mut self.update_manual);
            match status {
                UpdateStatus::Available(release) => {
                    self.update = Some(release);
                    if manual {
                        self.show_update = true;
                    }
                }
                UpdateStatus::UpToDate => {
                    if manual {
                        self.toasts.push(Tone::Success, self.lang.t("kit.update_up_to_date"), String::new());
                    }
                }
                UpdateStatus::RateLimited => {
                    self.toasts.push(Tone::Warning, self.lang.t("kit.update_rate_limited"), String::new());
                }
                UpdateStatus::Failed(e) => {
                    log::warn!("Vérification des mises à jour impossible : {e}");
                    if manual {
                        self.toasts.push(Tone::Error, self.lang.t("kit.update_failed"), e);
                    }
                }
            }
        }
        if let Some(result) = self.install_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.install_rx = None;
            match result {
                Ok(()) => {
                    if let Ok(exe) = std::env::current_exe() {
                        let _ = std::process::Command::new(exe).spawn();
                    }
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(e) => {
                    self.show_update = false;
                    self.toasts.push(Tone::Error, self.lang.t("kit.update_failed"), e);
                }
            }
        }
        // Second lancement : fichiers transmis ouverts ici, fenêtre ramenée au premier plan.
        let received: Vec<Vec<String>> = self.args_rx.try_iter().collect();
        if !received.is_empty() {
            let args: Vec<String> = received.into_iter().flatten().collect();
            self.handle_request(crate::explorer::parse_args(&args));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    pub fn start_update_check(&mut self, manual: bool) {
        if self.update_rx.is_some() {
            return;
        }
        let (dir, ua) = (self.work_dir.clone(), user_agent());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let f = if manual { update::check_now } else { update::check_throttled };
            let _ = tx.send(f(&dir, APP_ID, APP_ID, VERSION, &ua));
        });
        self.update_rx = Some(rx);
        self.update_manual = manual;
    }

    pub fn checking_update(&self) -> bool {
        self.update_rx.is_some()
    }

    fn start_install(&mut self) {
        let Some(release) = self.update.clone() else {
            return;
        };
        let (dir, ua) = (self.work_dir.clone(), user_agent());
        let checksum_text = self.lang.t("kit.update_checksum");
        let unsigned_text = self.lang.t("kit.update_unsigned");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let r = update::install(&release, VERSION, &dir, &ua).map_err(|e| match e {
                update::UpdateError::Checksum => checksum_text,
                update::UpdateError::Unsigned => unsigned_text,
                other => other.to_string(),
            });
            let _ = tx.send(r);
        });
        self.install_rx = Some(rx);
    }

    /// « Exporter le journal » (À propos) : dossier personnel et nom du compte masqués.
    pub fn export_log(&mut self) {
        let name = format!("{APP_ID}-journal.log");
        let Some(dest) = self.file_dialog().set_file_name(&name).add_filter("Log", &["log", "txt"]).save_file() else {
            return;
        };
        let log = self.work_dir.join(format!("{APP_ID}.log"));
        match rusty_core::journal::export(&log, &dest) {
            Ok(()) => {
                self.toasts.push(Tone::Success, self.lang.t("kit.log_exported"), dest.display().to_string());
            }
            Err(e) => {
                self.toasts.push(Tone::Error, self.lang.t("kit.log_exported"), e.to_string());
            }
        }
    }

    pub fn app_info(&self) -> ui_kit::AppInfo {
        ui_kit::AppInfo { name: APP_NAME.into(), description: self.lang.t("app.description"), version: VERSION.into() }
    }

    fn kit_windows(&mut self, ctx: &egui::Context) {
        let lang = self.lang.clone();
        let tr = |k: &str| lang.t(k);
        let langs: Vec<(String, String)> = rusty_core::lang::STEMS.iter().map(|s| (s.to_string(), rusty_core::lang::language_name(lang::PACKS, s))).collect();
        let folder = self.work_dir.join("lang").display().to_string();
        if let Some(stem) = ui_kit::language_window(ctx, &mut self.show_language, &tr, &lang.stem, &langs, &folder) {
            self.settings.common.language = stem;
            self.save_settings();
            self.reload_language(ctx);
        }
        ui::settings::show(self, ctx);
        ui::settings::default_prompt(self, ctx);
        let rows = crate::keys::help_rows(&lang);
        ui_kit::help_window(ctx, &mut self.key_help, &tr, &rows);
        if let Some(v) = self.update.as_ref().map(|r| r.version.clone()) {
            let installing = self.install_rx.is_some();
            if ui_kit::update_window(ctx, &mut self.show_update, &tr, &v, installing) == ui_kit::UpdateChoice::Install && !installing {
                self.start_install();
            }
        }
    }

    /// Raccourcis valables partout (hors saisie de texte pour annuler / supprimer).
    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        if pressed(Modifiers::COMMAND, Key::O) {
            self.browse_open();
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::N) {
            self.new_window();
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::S) {
            self.save_document(true, None);
        }
        if pressed(Modifiers::COMMAND, Key::S) {
            self.save_document(false, None);
        }
        if pressed(Modifiers::COMMAND, Key::P) {
            self.print.open_for_document(self.doc.is_some());
        }
        if pressed(Modifiers::COMMAND, Key::N) {
            self.new_document();
        }
        if !ctx.wants_keyboard_input() {
            if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || pressed(Modifiers::COMMAND, Key::Y) {
                self.redo();
            }
            if pressed(Modifiers::COMMAND, Key::Z) {
                self.undo();
            }
        }
    }

    /// Titre de la fenêtre : nom du document, « • » s'il a des modifications.
    fn update_title(&mut self, ctx: &egui::Context) {
        let title = match &self.doc {
            Some(d) => format!("{}{} - {APP_NAME}", d.title(&self.lang), if d.dirty { " •" } else { "" }),
            None => APP_NAME.to_string(),
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }
}

/// Signature de l'exécutable, lue en arrière-plan au démarrage.
fn spawn_signature_check() -> mpsc::Receiver<ui_kit::SignatureBadge> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        use rusty_core::signature::{check_self, Signature};
        let badge = match check_self() {
            Signature::Trusted { signer, timestamped } => ui_kit::SignatureBadge::Signed { signer, timestamped },
            Signature::Unknown(_) if !cfg!(windows) => ui_kit::SignatureBadge::Unsupported,
            _ => ui_kit::SignatureBadge::NotSigned,
        };
        let _ = tx.send(badge);
    });
    rx
}

/// Délai pendant lequel une nouvelle demande de fermeture de la fenêtre, après la
/// fermeture d'un document, est considérée comme le même geste.
const CLOSE_GRACE: std::time::Duration = std::time::Duration::from_millis(1500);

impl eframe::App for App {
    /// Fermeture normale : un document sans modification en attente n'a plus de copie
    /// à garder. Avec des modifications (fermeture forcée, mise à jour), la copie reste et
    /// sera proposée au prochain lancement.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(doc) = self.doc.as_ref().filter(|d| !d.dirty) {
            crate::recovery::remove(&self.work_dir, &doc.recovery_id);
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
        if let (Ok(w), Ok(d)) = (frame.window_handle(), frame.display_handle()) {
            self.parent = Some(ParentWindow { window: w.as_raw(), display: d.as_raw() });
        }
        let now = ctx.input(|i| i.time);
        // Fermeture de la fenêtre, décidée avant tout autre traitement de l'image (un
        // enregistrement ou une ouverture qui se termine ne doit pas changer la réponse).
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            self.window_close_requested(ctx);
        }
        self.zones.begin_frame(ctx);
        self.key_help.begin_frame(ctx);
        if let Some(sig) = self.signature_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.signature = sig;
            self.signature_rx = None;
        }
        self.poll_kit(ctx);
        self.poll_work(ctx, now);
        self.shortcuts(ctx);


        // Fichiers déposés sur la fenêtre (hors zones de dépôt propres aux écrans).
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() {
            self.pointer_at_drop = ctx.input(|i| i.pointer.hover_pos().or(i.pointer.latest_pos()));
            ui::handle_drop(self, dropped);
        }

        // ── Châssis ────────────────────────────────────────────────────────────
        let languages = self.lang.tf("kit.languages_count", &[("count", &rusty_core::lang::STEMS.len().to_string())]);
        let update_version = self.update.as_ref().map(|r| r.version.clone());
        let mut action = ui_kit::status_bar(ctx, &ui_kit::StatusInfo { online: self.online, languages: &languages, update: update_version.as_deref(), version: VERSION });
        let info = self.app_info();
        let labels: Vec<String> = SECTIONS.iter().map(|(_, key, _)| self.lang.t(key)).collect();
        let items: Vec<ui_kit::SidebarItem> = SECTIONS.iter().zip(&labels).map(|((_, _, icon), label)| ui_kit::SidebarItem { icon, label }).collect();
        let mut selected = SECTIONS.iter().position(|(s, _, _)| *s == self.section).unwrap_or(0);
        let collapsed_before = self.settings.common.sidebar_collapsed;
        let a = ui_kit::sidebar(ctx, &mut self.logo, &info, &items, &mut selected, &mut self.settings.common.sidebar_collapsed);
        if a != ui_kit::ChromeAction::None {
            action = a;
        }
        self.section = SECTIONS[selected.min(SECTIONS.len() - 1)].0;
        if self.settings.common.sidebar_collapsed != collapsed_before {
            self.save_settings();
        }
        let title = match (&self.doc, self.section) {
            (Some(d), Section::Document | Section::Pages) => {
                format!("{} · {}", labels[selected], d.title(&self.lang))
            }
            _ => labels[selected.min(labels.len() - 1)].clone(),
        };
        let mut toolbar = ui::ToolbarAction::None;
        let a = ui_kit::toolbar(ctx, &title, |ui| toolbar = ui::toolbar(self, ui));
        if a != ui_kit::ChromeAction::None {
            action = a;
        }
        ui::run_toolbar(self, toolbar);
        match action {
            ui_kit::ChromeAction::Settings | ui_kit::ChromeAction::About => self.show_settings = true,
            ui_kit::ChromeAction::Language => self.show_language = true,
            ui_kit::ChromeAction::Update => self.show_update = true,
            ui_kit::ChromeAction::None => {}
        }

        match self.section {
            Section::Document => ui::viewer::show(self, ctx),
            Section::Pages => ui::pages::show(self, ctx),
            Section::Merge => ui::merge::show(self, ctx),
            Section::Convert => ui::convert::show(self, ctx),
            Section::Stamp => ui::stamp::show(self, ctx),
        }

        ui::dialogs::show(self, ctx);
        ui::injection::window(self, ctx);
        ui::print::show(self, ctx);
        ui::split::show(self, ctx);
        ui::translate::dialog(self, ctx);
        self.kit_windows(ctx);
        self.toasts.show(ctx);
        self.zones.end_frame(ctx);
        self.update_title(ctx);
        if !self.opening.is_empty() || self.saving.is_some() || self.thumbs.busy() || self.logo.showing(now) {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        // egui ne redessine que sur un événement : sans ce réveil, une fenêtre laissée
        // inactive ne ferait jamais sa copie de récupération.
        if self.settings.autosave && self.doc.as_ref().map(|d| d.dirty).unwrap_or(false) {
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
        }
    }
}

#[cfg(test)]
mod default_prompt_tests {
    use super::*;

    #[test]
    fn the_question_is_not_asked_every_time() {
        let now = 10_000_000;
        assert!(should_ask_default(true, false, 0, now), "première fois");
        assert!(!should_ask_default(true, true, 0, now), "déjà lecteur par défaut");
        assert!(!should_ask_default(false, false, 0, now), "Oui / Ne plus demander");
        assert!(!should_ask_default(true, false, now - 3600, now), "« Plus tard » il y a une heure");
        assert!(should_ask_default(true, false, now - ASK_DEFAULT_AGAIN_SECS, now), "30 jours plus tard");
    }
}
