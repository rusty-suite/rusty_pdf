//! Éditeur : lecture en défilement continu, zoom, outils d'ajout (texte, image, formes,
//! surlignage, masquage, tracé à main levée), sélection, déplacement, redimensionnement
//! et recherche dans le texte.

use super::page_view::{self, PageGeom};
use super::text_edit;
use super::text_select;
use super::{icons, toggle_icon, workspace};
use crate::app::App;
use crate::engine::{Reply, SearchHit};
use crate::geometry::{self, Handle, Rect, Rotation, HANDLES};
use crate::model::{self, Color, ImageData, Overlay, PageSource, ShapeKind, SourceId, Stroke, TextStyle};
use crate::richtext::RichText;
use egui::{Color32, Pos2, Sense, Vec2};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tool {
    #[default]
    Select,
    /// Modifier les textes et images d'origine du PDF (voir `content_edit`).
    EditContent,
    Text,
    Image,
    Rectangle,
    Ellipse,
    Line,
    Highlight,
    Whiteout,
    Ink,
    /// Gomme : efface réellement les éléments touchés, selon les familles cochées (`erase`).
    Eraser,
}

/// Forme de l'outil « Masquer » (gomme).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WhiteoutMode {
    /// Rectangle tiré à la souris (blanc opaque).
    #[default]
    Rect,
    /// Rond ou ellipse tiré à la souris.
    Ellipse,
    /// Stylo effaceur : trait blanc à main levée, d'épaisseur réglable.
    Brush,
    /// Clic sur un texte (ligne) ou une image d'origine : il est retiré du PDF, pas seulement caché.
    Content,
}

impl WhiteoutMode {
    pub const ALL: [WhiteoutMode; 4] = [WhiteoutMode::Rect, WhiteoutMode::Ellipse, WhiteoutMode::Brush, WhiteoutMode::Content];

    /// Clé de langue du libellé (l'aide est la même clé suivie de `_help`).
    pub fn key(self) -> &'static str {
        match self {
            WhiteoutMode::Rect => "tool.whiteout_rect",
            WhiteoutMode::Ellipse => "tool.whiteout_ellipse",
            WhiteoutMode::Brush => "tool.whiteout_brush",
            WhiteoutMode::Content => "tool.whiteout_content",
        }
    }
}

/// Épaisseur par défaut du stylo effaceur (points).
pub const ERASER_WIDTH: f32 = 14.0;

/// Action demandée sur une miniature (glisser-déposer ou menu du clic droit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbAction {
    /// Déplacer la page `from` à la position d'insertion `to` (avant la page `to`).
    Move { from: usize, to: usize },
    Duplicate(usize),
    Delete(usize),
    BlankAbove(usize),
    BlankBelow(usize),
    RotateLeft(usize),
    RotateRight(usize),
}

/// Outils : (outil, icône, clé de langue).
pub const TOOLS: [(Tool, &str, &str); 11] = [
    (Tool::Select, icons::SELECT, "tool.select"),
    (Tool::EditContent, icons::CONTENT_EDIT, "tool.content"),
    (Tool::Text, icons::TEXT, "tool.text"),
    (Tool::Image, icons::IMAGE, "tool.image"),
    (Tool::Rectangle, icons::RECTANGLE, "tool.rectangle"),
    (Tool::Ellipse, icons::ELLIPSE, "tool.ellipse"),
    (Tool::Line, icons::LINE, "tool.line"),
    (Tool::Highlight, icons::HIGHLIGHT, "tool.highlight"),
    (Tool::Whiteout, icons::WHITEOUT, "tool.whiteout"),
    (Tool::Ink, icons::INK, "tool.ink"),
    (Tool::Eraser, icons::ERASER, "tool.eraser"),
];

/// Échelle « 100 % » : 1 point PDF = 1/72 de pouce, affiché à 96 points écran par pouce.
pub const ACTUAL: f32 = 96.0 / 72.0;
const ZOOM_MIN: f32 = 0.1;
const ZOOM_MAX: f32 = 8.0;
/// Espace entre deux pages, en points écran.
const GAP: f32 = 16.0;
/// Rayon de prise des poignées de redimensionnement, en points écran.
const HANDLE: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    FitWidth,
    Scale(f32),
}

enum Drag {
    /// Création d'un élément : coin de départ et position actuelle (points de page).
    Create {
        page: usize,
        start: (f32, f32),
        now: (f32, f32),
    },
    Ink {
        page: usize,
        points: Vec<(f32, f32)>,
    },
    Move {
        page: usize,
        last: (f32, f32),
    },
    Resize {
        page: usize,
        handle: Handle,
        orig: Rect,
    },
    /// Gomme : dernier point du pinceau ; `recorded` : étape d'annulation déjà créée (une
    /// seule par passage, et seulement si quelque chose a été effacé).
    Erase {
        page: usize,
        last: (f32, f32),
        recorded: bool,
        /// Segments du passage : retouches de pixels faites à la fin (`erase::erase_pixels`),
        /// et trace montrée pendant le passage.
        strokes: Vec<crate::erase::Segment>,
    },
}

/// Résultat de recherche rattaché à une page du document.
pub struct Hit {
    pub page: usize,
    pub rects: Vec<[f32; 4]>,
}

pub struct ViewerState {
    pub tool: Tool,
    pub zoom: Zoom,
    /// Page la plus visible (actions « page courante »).
    pub current: usize,
    /// Élément sélectionné : (page, index de l'élément).
    pub selected: Option<(usize, usize)>,
    drag: Option<Drag>,
    /// Réglages des prochains éléments créés.
    pub style: TextStyle,
    pub stroke: Stroke,
    pub fill: Option<Color>,
    pub highlight: Color,
    pub search: String,
    search_rx: Vec<(SourceId, Reply<Vec<SearchHit>>)>,
    pub hits: Vec<Hit>,
    pub hit: usize,
    pub scroll_to: Option<usize>,
    /// Image choisie, en attente d'être posée sur une page.
    pub pending_image: Option<Arc<ImageData>>,
    /// Image en cours de lecture (fil d'arrière-plan).
    image_rx: Option<std::sync::mpsc::Receiver<Result<ImageData, String>>>,
    /// Zone de texte en cours de saisie directe.
    pub editing: Option<text_edit::Editing>,
    /// Modification en cours dans le panneau des propriétés (une seule étape d'annulation).
    pub props_session: Option<(usize, usize)>,
    /// Échelle « pleine largeur », calculée au dessin (dépend de la largeur de la zone).
    pub fit: f32,
    /// Pages dessinées à l'image précédente et leur position à l'écran : cible d'un
    /// fichier déposé depuis l'explorateur.
    pub visible_pages: Vec<(usize, PageGeom)>,
    /// Lot d'images en cours de lecture (dépôt ou sélection multiple).
    pub batch: Option<ImageBatch>,
    /// Tailles estimées des images compressées (panneau des propriétés).
    pub size_estimates: super::props::SizeEstimates,
    /// Contenu d'origine des pages (outil « Modifier le contenu »).
    pub content: super::content_edit::ContentState,
    /// Forme du masquage et épaisseur du stylo effaceur (blanc) et de la gomme.
    pub whiteout: WhiteoutMode,
    pub eraser_width: f32,
    /// Ce que la gomme efface (dessins, surlignages, textes et images ajoutés, texte du PDF).
    pub erase: crate::erase::Targets,
    /// Ce que la gomme retire d'un élément touché (entier, partie, sous le cercle).
    pub erase_mode: crate::erase::Mode,
    /// Miniature en cours de glisser (réorganisation des pages).
    thumb_drag: Option<usize>,
    /// Texte d'origine sélectionné (copie, traduction ; le document n'est pas modifié).
    pub text: text_select::TextSelState,
}

impl Default for ViewerState {
    fn default() -> Self {
        ViewerState {
            tool: Tool::Select,
            zoom: Zoom::FitWidth,
            current: 0,
            selected: None,
            drag: None,
            style: TextStyle::default(),
            stroke: Stroke::default(),
            fill: None,
            highlight: Color::HIGHLIGHT,
            search: String::new(),
            search_rx: vec![],
            hits: vec![],
            hit: 0,
            scroll_to: None,
            pending_image: None,
            image_rx: None,
            editing: None,
            props_session: None,
            fit: 1.0,
            visible_pages: vec![],
            batch: None,
            size_estimates: Default::default(),
            content: Default::default(),
            whiteout: WhiteoutMode::default(),
            eraser_width: ERASER_WIDTH,
            erase: Default::default(),
            erase_mode: Default::default(),
            thumb_drag: None,
            text: Default::default(),
        }
    }
}

impl ViewerState {
    /// Nouveau document : position, sélection et recherche remises à zéro (les réglages restent).
    pub fn reset(&mut self) {
        self.current = 0;
        self.selected = None;
        self.drag = None;
        self.editing = None;
        self.hits.clear();
        self.search_rx.clear();
        self.scroll_to = Some(0);
        self.props_session = None;
        self.thumb_drag = None;
        self.text.reset();
    }

    pub fn select(&mut self, sel: Option<(usize, usize)>) {
        if self.selected != sel {
            self.props_session = None;
            // Une autre sélection termine la saisie en cours.
            if self.editing.as_ref().map(|e| Some((e.page, e.idx)) != sel).unwrap_or(false) {
                self.editing = None;
            }
        }
        self.selected = sel;
    }
}

/// Taille d'une image posée : sa taille naturelle à 96 ppp (comme à l'écran), réduite
/// seulement si elle dépasse `room` (proportions gardées). Aucune autre limite : la
/// qualité reste celle de l'original.
pub fn natural_size(image: &ImageData, room: (f32, f32)) -> (f32, f32) {
    let (w, h) = (image.width as f32 * 0.75, image.height as f32 * 0.75);
    let k = (room.0.max(10.0) / w).min(room.1.max(10.0) / h).min(1.0);
    ((w * k).max(1.0), (h * k).max(1.0))
}

/// Image chargée, résultats de recherche arrivés.
pub fn poll(app: &mut App) {
    super::content_edit::poll(app);
    text_select::poll(app);
    // Lot d'images lu : posé sur sa page.
    if let Some(loaded) = app.viewer.batch.as_ref().and_then(|b| b.rx.try_recv().ok()) {
        let batch = app.viewer.batch.take().unwrap();
        place_batch(app, &batch, loaded);
    }
    if let Some(r) = app.viewer.image_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        app.viewer.image_rx = None;
        match r {
            Ok(img) => {
                app.viewer.pending_image = Some(Arc::new(img));
                app.toasts.push(Tone::Info, app.lang.t("viewer.place_image"), String::new());
            }
            Err(e) => {
                app.toasts.push(Tone::Error, app.lang.t("viewer.image_failed"), e);
                if app.viewer.tool == Tool::Image {
                    app.viewer.tool = Tool::Select;
                }
            }
        }
    }
    let Some(doc) = app.doc.as_ref() else { return };
    let mut arrived = false;
    let mut i = 0;
    while i < app.viewer.search_rx.len() {
        let (src, rx) = &app.viewer.search_rx[i];
        match rx.try_recv() {
            Ok(Ok(hits)) => {
                for h in hits {
                    for (pi, p) in doc.project.pages.iter().enumerate() {
                        if p.source == (PageSource::Pdf { src: *src, index: h.index }) {
                            // Rectangles exacts seulement sans rotation ni changement de format.
                            let rects = if p.rotation == Rotation::R0 && p.size.is_none() { h.rects.clone() } else { vec![] };
                            app.viewer.hits.push(Hit { page: pi, rects });
                        }
                    }
                }
                app.viewer.search_rx.remove(i);
                arrived = true;
            }
            Ok(Err(_)) => {
                app.viewer.search_rx.remove(i);
            }
            Err(_) => i += 1,
        }
    }
    if arrived && app.viewer.search_rx.is_empty() {
        app.viewer.hits.sort_by_key(|h| h.page);
        app.viewer.hit = 0;
        match app.viewer.hits.first() {
            Some(h) => app.viewer.scroll_to = Some(h.page),
            None => {
                app.toasts.push(Tone::Info, app.lang.t("search.none"), app.viewer.search.clone());
            }
        }
    }
}

fn start_search(app: &mut App) {
    let Some(doc) = app.doc.as_ref() else { return };
    app.viewer.hits.clear();
    let q = app.viewer.search.trim().to_string();
    if q.is_empty() {
        return;
    }
    app.viewer.search_rx = doc.project.used_sources().into_iter().map(|src| (src, app.engine.search(src, q.clone()))).collect();
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    if app.doc.is_none() {
        return empty(app, ctx);
    }
    drop_abandoned_texts(app);
    text_edit::keyboard(app, ctx);
    let mut keys_free = !ctx.wants_keyboard_input() && app.viewer.editing.is_none();
    let mut tab_action = None;
    workspace(ctx, |ui| {
        tab_action = tabs_row(app, ui);
        tools_row(app, ui);
        egui::SidePanel::left("viewer_thumbs")
            .resizable(true)
            .default_width(150.0)
            .width_range(110.0..=260.0)
            .frame(egui::Frame::new().inner_margin(ui_kit::theme::margin(tk::SPACE_2)))
            .show_inside(ui, |ui| thumbnails(app, ui));
        egui::SidePanel::right("viewer_props").resizable(false).exact_width(270.0).frame(egui::Frame::new().inner_margin(ui_kit::theme::margin(tk::SPACE_3))).show_inside(
            ui,
            |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| super::props::show(app, ui));
            },
        );
        egui::CentralPanel::default().frame(egui::Frame::new().fill(tk::BG_PANEL)).show_inside(ui, |ui| pages_view(app, ui));
    });
    // Après le dessin seulement : fermer ou changer d'onglet ne touche jamais un écran à
    // moitié dessiné.
    if let Some(action) = tab_action {
        apply_tab_action(app, action);
        return;
    }
    keys_free &= !ctx.wants_keyboard_input();
    if keys_free {
        keyboard(app, ctx);
    }
}

/// Un bloc de texte créé puis laissé vide (on a cliqué ailleurs) est retiré : il
/// n'apparaîtrait pas dans le PDF et gênerait la sélection.
fn drop_abandoned_texts(app: &mut App) {
    let Some(doc) = app.doc.as_mut() else { return };
    let editing = app.viewer.editing.as_ref().map(|e| (e.page, e.idx));
    let selected = app.viewer.selected;
    let mut removed = false;
    for (pi, page) in doc.project.pages.iter_mut().enumerate() {
        let mut oi = 0;
        page.overlays.retain(|o| {
            let keep = !matches!(o, Overlay::Text { text, .. } if text.is_empty()) || editing == Some((pi, oi));
            removed |= !keep && selected == Some((pi, oi));
            oi += 1;
            keep
        });
    }
    if removed {
        app.viewer.selected = None;
    }
}

fn empty(app: &mut App, ctx: &egui::Context) {
    workspace(ctx, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let l = app.lang.clone();
            match super::empty_state(ui, &l.t("doc.empty_title"), &l.t("doc.empty_text")) {
                ui_kit::DropResult::Browse => app.browse_open(),
                // Le dépôt sur la fenêtre est traité par `ui::handle_drop`.
                ui_kit::DropResult::Dropped(_) | ui_kit::DropResult::None => {}
            }
            ui.horizontal(|ui| {
                if ui_kit::button_icon(ui, icons::OPEN, &l.t("toolbar.open"), ButtonKind::Primary).clicked() {
                    app.browse_open();
                }
                if ui_kit::button_icon(ui, icons::NEW, &l.t("toolbar.new"), ButtonKind::Secondary).clicked() {
                    app.new_document();
                }
            });
            let recent: Vec<_> = app.settings.recent.iter().filter(|p| p.is_file()).cloned().collect();
            if !recent.is_empty() {
                ui.add_space(tk::SPACE_4);
                ui.label(Text::Heading.rich(l.t("doc.recent")).color(tk::TEXT_PRIMARY));
                for p in recent {
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    // Icône dans sa propre police (la police du texte n'a pas ce glyphe).
                    let r = ui
                        .horizontal(|ui| {
                            ui.label(ui_kit::icons::rich(ui_kit::icons::FILE, 16.0).color(tk::TEXT_SECONDARY));
                            ui.add(egui::Button::new(Text::Body.rich(&name)).frame(false))
                        })
                        .inner
                        .on_hover_text(p.display().to_string());
                    if r.clicked() {
                        app.request_open(vec![p]);
                    }
                }
            }
        });
    });
}

/// Barre des documents ouverts, comme les onglets d'un navigateur : un clic affiche le
/// document, × (ou clic du milieu) le ferme, + ouvre un document vierge.
/// Action demandée dans la barre des onglets de documents.
///
/// Noms explicites : fermer un *onglet* ne ferme jamais le *programme*. La barre ne fait
/// que renvoyer l'action ; elle est appliquée par `apply_tab_action` une fois toute
/// l'image dessinée (voir `show`). Fermer le document au milieu du dessin laissait la
/// suite de l'écran (pages, miniatures) lire un document disparu : le programme
/// plantait, et la croix de l'onglet semblait fermer tout le programme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabAction {
    /// Afficher l'onglet `i`.
    ShowTab(usize),
    /// Fermer l'onglet `i` (question s'il a des modifications) ; le programme reste ouvert.
    CloseTab(usize),
    /// Ouvrir un nouvel onglet avec un document vierge.
    NewTab,
}

/// Applique l'action de la barre des onglets, après le dessin de l'image.
pub fn apply_tab_action(app: &mut App, action: TabAction) {
    match action {
        TabAction::ShowTab(i) => app.switch_tab(i),
        TabAction::CloseTab(i) => app.request_close_tab(i),
        TabAction::NewTab => app.new_document(),
    }
}

/// Barre des onglets de documents. Reçoit l'application en lecture seule (`&App`) : elle
/// ne peut rien changer pendant le dessin (garantie vérifiée par le compilateur) et
/// renvoie l'action demandée, appliquée ensuite par `show`.
fn tabs_row(app: &App, ui: &mut egui::Ui) -> Option<TabAction> {
    let titles = app.tab_titles();
    if titles.is_empty() {
        return None;
    }
    let (mut show, mut close, mut add) = (None, None, false);
    egui::ScrollArea::horizontal().id_salt("doc_tabs").max_height(34.0).show(ui, |ui| {
        ui.horizontal(|ui| {
            for (i, (title, path, dirty)) in titles.iter().enumerate() {
                let active = i == app.active_tab;
                let fill = if active { tk::BG_RAISED } else { tk::BG_WINDOW };
                let stroke = egui::Stroke::new(1.0, if active { tk::ACCENT_RUST } else { tk::BORDER });
                egui::Frame::new().fill(fill).stroke(stroke).corner_radius(ui_kit::theme::radius(tk::RADIUS_LG)).inner_margin(egui::Margin::symmetric(8, 3)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // Point : modifications non enregistrées.
                        let short: String = if title.chars().count() > 28 { format!("{}…", title.chars().take(27).collect::<String>()) } else { title.clone() };
                        let label = if *dirty { format!("● {short}") } else { short };
                        let color = if active { tk::TEXT_PRIMARY } else { tk::TEXT_SECONDARY };
                        let r = ui.add(egui::Label::new(Text::Label.rich(label).color(color)).sense(Sense::click()));
                        let hover = path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| title.clone());
                        let r = r.on_hover_text(hover);
                        if r.clicked() {
                            show = Some(i);
                        }
                        if r.middle_clicked() {
                            close = Some(i);
                        }
                        if ui.add(egui::Button::new(ui_kit::icons::rich(ui_kit::icons::phosphor::X, 12.0)).frame(false)).on_hover_text(app.lang.t("tabs.close_tab")).clicked() {
                            close = Some(i);
                        }
                    });
                });
            }
            if ui_kit::icon_button(ui, ui_kit::icons::phosphor::PLUS, &app.lang.t("tabs.new")).clicked() {
                add = true;
            }
            // Reconnaissance du texte des pages numérisées en cours.
            if let Some((done, total)) = app.ocr.progress() {
                ui.add_space(tk::SPACE_3);
                ui.spinner();
                let text = app.lang.tf("ocr.progress", &[("done", &done.to_string()), ("total", &total.to_string())]);
                ui.label(Text::Label.rich(text).color(tk::TEXT_SECONDARY));
            }
        });
    });
    // Une seule action par image ; fermer passe avant afficher (clic sur la croix d'un onglet).
    match (close, show, add) {
        (Some(i), ..) => Some(TabAction::CloseTab(i)),
        (None, Some(i), _) => Some(TabAction::ShowTab(i)),
        (None, None, true) => Some(TabAction::NewTab),
        _ => None,
    }
}

fn tools_row(app: &mut App, ui: &mut egui::Ui) {
    let l = app.lang.clone();
    ui.horizontal(|ui| {
        let (can_undo, can_redo) = app.doc.as_ref().map(|d| (d.history.can_undo(), d.history.can_redo())).unwrap_or((false, false));
        ui.add_enabled_ui(can_undo, |ui| {
            if ui_kit::icon_button(ui, icons::UNDO, &l.t("viewer.undo")).clicked() {
                app.undo();
            }
        });
        ui.add_enabled_ui(can_redo, |ui| {
            if ui_kit::icon_button(ui, icons::REDO, &l.t("viewer.redo")).clicked() {
                app.redo();
            }
        });
        ui.separator();
        for (tool, icon, key) in TOOLS {
            if toggle_icon(ui, app.viewer.tool == tool, icon, &l.t(key)).clicked() {
                // « Modifier le contenu » est un mode : un second clic sur son bouton le quitte.
                let next = if tool == Tool::EditContent && app.viewer.tool == Tool::EditContent { Tool::Select } else { tool };
                // Document numérisé : la conversion en texte modifiable est d'abord confirmée.
                if next == Tool::EditContent && super::ocr::ask_before_edit(app) {
                    continue;
                }
                set_tool(app, next);
            }
        }
        ui.separator();
        let scale = current_scale(app);
        if ui_kit::icon_button(ui, icons::ZOOM_OUT, &l.t("viewer.zoom_out")).clicked() {
            app.viewer.zoom = Zoom::Scale((scale / 1.25).max(ZOOM_MIN));
        }
        ui.label(Text::Label.rich(format!("{:.0} %", scale / ACTUAL * 100.0)).color(tk::TEXT_SECONDARY));
        if ui_kit::icon_button(ui, icons::ZOOM_IN, &l.t("viewer.zoom_in")).clicked() {
            app.viewer.zoom = Zoom::Scale((scale * 1.25).min(ZOOM_MAX));
        }
        if toggle_icon(ui, app.viewer.zoom == Zoom::FitWidth, icons::FIT_WIDTH, &l.t("viewer.fit_width")).clicked() {
            app.viewer.zoom = Zoom::FitWidth;
        }
        ui.separator();
        if ui_kit::icon_button(ui, icons::ROTATE_LEFT, &l.t("viewer.rotate_left")).clicked() {
            rotate_current(app, false);
        }
        if ui_kit::icon_button(ui, icons::ROTATE_RIGHT, &l.t("viewer.rotate_right")).clicked() {
            rotate_current(app, true);
        }
        ui.separator();
        // Pages : ajouter une page vierge après la page courante, ou la retirer.
        if ui_kit::icon_button(ui, icons::PAGE_ADD, &l.t("viewer.page_add")).clicked() {
            add_page_after_current(app);
        }
        let can_remove = app.doc.as_ref().map(|d| d.project.pages.len() > 1).unwrap_or(false);
        ui.add_enabled_ui(can_remove, |ui| {
            if ui_kit::icon_button(ui, icons::PAGE_REMOVE, &l.t("viewer.page_remove")).clicked() {
                remove_current_page(app);
            }
        });
        ui.separator();
        let field = ui.add(egui::TextEdit::singleline(&mut app.viewer.search).hint_text(l.t("search.hint")).desired_width(150.0));
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
            field.request_focus();
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            start_search(app);
        }
        if !app.viewer.hits.is_empty() {
            let n = app.viewer.hits.len();
            if ui_kit::icon_button(ui, icons::UP, &l.t("search.previous")).clicked() {
                app.viewer.hit = (app.viewer.hit + n - 1) % n;
                app.viewer.scroll_to = Some(app.viewer.hits[app.viewer.hit].page);
            }
            ui.label(Text::Label.rich(format!("{}/{n}", app.viewer.hit + 1)).color(tk::TEXT_SECONDARY));
            if ui_kit::icon_button(ui, icons::DOWN, &l.t("search.next")).clicked() {
                app.viewer.hit = (app.viewer.hit + 1) % n;
                app.viewer.scroll_to = Some(app.viewer.hits[app.viewer.hit].page);
            }
        }
        ui.separator();
        // Injections de prompt : analyse seulement sur ce clic, jamais d'elle-même.
        if ui_kit::icon_button(ui, icons::INJECTION, &l.t("injection.button")).clicked() {
            super::injection::start(app);
        }
    });
}

pub fn set_tool(app: &mut App, tool: Tool) {
    app.viewer.tool = tool;
    app.viewer.drag = None;
    if tool != Tool::Select {
        app.viewer.select(None);
        text_select::clear(app);
    }
    // Outil image : l'image est choisie tout de suite, puis posée d'un clic.
    if tool == Tool::Image && app.viewer.pending_image.is_none() {
        let dialog = app.file_dialog().add_filter(app.lang.t("dialog.images"), crate::convert::IMAGE_EXT);
        match dialog.pick_files().unwrap_or_default() {
            // Plusieurs images : posées d'un coup au centre de la page courante.
            paths if paths.len() > 1 => {
                app.remember_dir(&paths[0]);
                load_batch(app, paths, None);
            }
            paths if paths.len() == 1 => {
                let path = paths[0].clone();
                app.remember_dir(&path);
                // Lecture et décodage en arrière-plan : un fichier OneDrive « en ligne
                // seulement » est téléchargé à ce moment, une photo se décode en une seconde ;
                // la fenêtre reste réactive pendant ce temps.
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(std::fs::read(&path).map_err(|e| e.to_string()).and_then(ImageData::from_bytes));
                });
                app.viewer.image_rx = Some(rx);
                app.toasts.push(Tone::Info, app.lang.t("viewer.loading_image"), String::new());
            }
            _ => app.viewer.tool = Tool::Select,
        }
    }
}

/// Page vierge du même format que la page courante, insérée juste après elle.
fn add_page_after_current(app: &mut App) {
    let i = app.viewer.current;
    let Some(doc) = app.doc.as_mut() else { return };
    let size = doc.project.pages.get(i).map(|p| p.display_size(&app.sources)).unwrap_or((595.0, 842.0));
    let at = (i + 1).min(doc.project.pages.len());
    doc.edit().pages.insert(at, crate::model::PageRef::blank(size));
    app.viewer.select(None);
    app.viewer.scroll_to = Some(at);
}

/// Retire la page courante (un PDF garde toujours au moins une page). Ctrl+Z l'annule.
fn remove_current_page(app: &mut App) {
    let i = app.viewer.current;
    let Some(doc) = app.doc.as_mut() else { return };
    if doc.project.pages.len() <= 1 || i >= doc.project.pages.len() {
        return;
    }
    doc.edit().pages.remove(i);
    app.viewer.select(None);
    app.viewer.editing = None;
    app.viewer.hits.clear();
    app.viewer.current = i.min(doc.project.pages.len() - 1);
}

fn rotate_current(app: &mut App, clockwise: bool) {
    let i = app.viewer.current;
    if let Some(doc) = app.doc.as_mut() {
        if let Some(p) = doc.edit().pages.get_mut(i) {
            p.rotation = if clockwise { p.rotation.clockwise() } else { p.rotation.counter_clockwise() };
            // Les éléments ajoutés restent à leur place dans la page vue : ils sont gardés tels quels.
        }
    }
}

fn current_scale(app: &App) -> f32 {
    match app.viewer.zoom {
        Zoom::Scale(s) => s,
        Zoom::FitWidth => app.viewer.fit,
    }
}

/// Miniatures de gauche : clic pour aller à la page, glisser pour la déplacer, clic droit
/// pour dupliquer, supprimer, insérer une page vierge au-dessus ou en dessous, pivoter.
fn thumbnails(app: &mut App, ui: &mut egui::Ui) {
    let Some(doc) = app.doc.as_ref() else { return };
    let count = doc.project.pages.len();
    let width = ui.available_width() - tk::SPACE_2;
    let mut clicked = None;
    let mut action: Option<ThumbAction> = None;
    let lang = app.lang.clone();
    let can_delete = count > 1;
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("thumbs_scroll").show(ui, |ui| {
        let mut rects: Vec<egui::Rect> = Vec::with_capacity(count);
        for i in 0..count {
            let page = &app.doc.as_ref().unwrap().project.pages[i];
            let (w, h) = page.display_size(&app.sources);
            let scale = width / w.max(1.0);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, h * scale + 18.0), Sense::click_and_drag());
            rects.push(rect);
            if resp.drag_started() {
                app.viewer.thumb_drag = Some(i);
            }
            resp.context_menu(|ui| {
                let mut item = |ui: &mut egui::Ui, enabled: bool, key: &str, a: ThumbAction| {
                    if ui.add_enabled(enabled, egui::Button::new(lang.t(key))).clicked() {
                        action = Some(a);
                        ui.close_menu();
                    }
                };
                item(ui, true, "pages.duplicate", ThumbAction::Duplicate(i));
                item(ui, can_delete, "pages.delete", ThumbAction::Delete(i));
                ui.separator();
                item(ui, true, "pages.insert_blank_above", ThumbAction::BlankAbove(i));
                item(ui, true, "pages.insert_blank_below", ThumbAction::BlankBelow(i));
                ui.separator();
                item(ui, true, "viewer.rotate_left", ThumbAction::RotateLeft(i));
                item(ui, true, "viewer.rotate_right", ThumbAction::RotateRight(i));
            });
            if ui.is_rect_visible(rect) {
                let geom = PageGeom::new(rect.min, (w, h), scale);
                let page = page.clone();
                page_view::paint_page(ui, ui.painter(), geom, &page, &app.sources, &mut app.thumbs, &app.engine);
                let current = i == app.viewer.current;
                if current {
                    ui.painter().rect_stroke(geom.rect.expand(2.0), 2.0, egui::Stroke::new(2.0, tk::ACCENT_RUST), egui::StrokeKind::Outside);
                }
                ui.painter().text(
                    egui::pos2(rect.center().x, rect.bottom() - 8.0),
                    egui::Align2::CENTER_CENTER,
                    (i + 1).to_string(),
                    Text::Label.font(),
                    if current { tk::TEXT_PRIMARY } else { tk::TEXT_SECONDARY },
                );
            }
            if app.viewer.thumb_drag == Some(i) {
                // Page en cours de déplacement : estompée.
                ui.painter().rect_filled(rect, 2.0, Color32::from_black_alpha(70));
            }
            if resp.clicked() {
                clicked = Some(i);
            }
            ui.add_space(tk::SPACE_2);
        }
        // Glisser d'une miniature : trait d'insertion, défilement près des bords, dépôt.
        if let Some(from) = app.viewer.thumb_drag {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if let Some(pos) = ui.ctx().pointer_latest_pos() {
                let to = drop_index(&rects, pos.y);
                let y = match rects.get(to) {
                    Some(r) => r.top() - tk::SPACE_2 / 2.0,
                    None => rects.last().map(|r| r.bottom() + tk::SPACE_2 / 2.0).unwrap_or(pos.y),
                };
                let x = rects.first().map(|r| (r.left(), r.right())).unwrap_or((pos.x, pos.x));
                ui.painter().line_segment([egui::pos2(x.0, y), egui::pos2(x.1, y)], egui::Stroke::new(3.0, tk::ACCENT_RUST));
                let clip = ui.clip_rect();
                if pos.y < clip.top() + 30.0 {
                    ui.scroll_with_delta(Vec2::new(0.0, 12.0));
                } else if pos.y > clip.bottom() - 30.0 {
                    ui.scroll_with_delta(Vec2::new(0.0, -12.0));
                }
                ui.ctx().request_repaint();
                if ui.input(|i| i.pointer.any_released()) {
                    action = Some(ThumbAction::Move { from, to });
                }
            }
            if ui.input(|i| !i.pointer.any_down()) {
                app.viewer.thumb_drag = None;
            }
        }
    });
    if let Some(a) = action {
        app.viewer.thumb_drag = None;
        apply_thumb_action(app, a);
    }
    if let Some(i) = clicked {
        app.viewer.scroll_to = Some(i);
        app.viewer.current = i;
    }
}

/// Position d'insertion sous le pointeur : avant la première miniature dont le milieu est
/// plus bas que lui (après la dernière sinon).
fn drop_index(rects: &[egui::Rect], y: f32) -> usize {
    rects.iter().position(|r| y < r.center().y).unwrap_or(rects.len())
}

/// Nouvelle place d'une page déplacée de `from` vers la position d'insertion `to`
/// (`None` : elle ne bouge pas).
pub fn moved_index(from: usize, to: usize) -> Option<usize> {
    if to == from || to == from + 1 {
        None
    } else if to > from {
        Some(to - 1)
    } else {
        Some(to)
    }
}

/// Applique une action de miniature (une étape d'annulation). Les numéros de page changent :
/// sélection, saisie et résultats de recherche sont oubliés.
fn apply_thumb_action(app: &mut App, action: ThumbAction) {
    let Some(doc) = app.doc.as_mut() else { return };
    let n = doc.project.pages.len();
    let target = match action {
        ThumbAction::Move { from, to } => {
            let Some(dest) = moved_index(from, to).filter(|_| from < n) else { return };
            let pages = &mut doc.edit().pages;
            let page = pages.remove(from);
            pages.insert(dest.min(pages.len()), page);
            dest
        }
        ThumbAction::Duplicate(i) if i < n => {
            let copy = doc.project.pages[i].duplicate();
            doc.edit().pages.insert(i + 1, copy);
            i + 1
        }
        ThumbAction::Delete(i) if i < n && n > 1 => {
            doc.edit().pages.remove(i);
            i.min(n - 2)
        }
        ThumbAction::BlankAbove(i) | ThumbAction::BlankBelow(i) if i < n => {
            let size = doc.project.pages[i].display_size(&app.sources);
            let at = if matches!(action, ThumbAction::BlankAbove(_)) { i } else { i + 1 };
            doc.edit().pages.insert(at, crate::model::PageRef::blank(size));
            at
        }
        ThumbAction::RotateLeft(i) | ThumbAction::RotateRight(i) if i < n => {
            let p = &mut doc.edit().pages[i];
            p.rotation = if matches!(action, ThumbAction::RotateRight(_)) { p.rotation.clockwise() } else { p.rotation.counter_clockwise() };
            i
        }
        _ => return,
    };
    app.viewer.select(None);
    app.viewer.editing = None;
    app.viewer.hits.clear();
    app.viewer.current = target;
    app.viewer.scroll_to = Some(target);
}

fn pages_view(app: &mut App, ui: &mut egui::Ui) {
    let avail = ui.available_size();
    // Filet de sécurité : sans document (fermé ailleurs), rien à dessiner, pas de plantage.
    let Some(doc) = app.doc.as_ref() else { return };
    let sizes: Vec<(f32, f32)> = doc.project.pages.iter().map(|p| p.display_size(&app.sources)).collect();
    let max_w = sizes.iter().map(|s| s.0).fold(1.0, f32::max);
    let fit = ((avail.x - 2.0 * GAP - 14.0) / max_w).clamp(ZOOM_MIN, ZOOM_MAX);
    app.viewer.fit = fit;
    // Ctrl + molette : zoom.
    let zoom_delta = ui.input(|i| i.zoom_delta());
    if zoom_delta != 1.0 && ui.rect_contains_pointer(ui.max_rect()) {
        let s = current_scale(app);
        app.viewer.zoom = Zoom::Scale((s * zoom_delta).clamp(ZOOM_MIN, ZOOM_MAX));
    }
    let scale = current_scale(app);
    // Position verticale de chaque page.
    let mut tops = Vec::with_capacity(sizes.len());
    let mut y = GAP;
    for s in &sizes {
        tops.push(y);
        y += s.1 * scale + GAP;
    }
    let total = Vec2::new((max_w * scale + 2.0 * GAP).max(avail.x - 14.0), y);
    let mut area = egui::ScrollArea::both().auto_shrink([false, false]).id_salt("pages_scroll");
    if let Some(i) = app.viewer.scroll_to.take() {
        if let Some(t) = tops.get(i) {
            area = area.vertical_scroll_offset(t - GAP);
        }
    }
    area.show_viewport(ui, |ui, viewport| {
        let (full, _) = ui.allocate_exact_size(total, Sense::hover());
        let origin = full.min;
        let mut current = None;
        app.viewer.visible_pages.clear();
        for (i, size) in sizes.iter().enumerate() {
            let top = tops[i];
            let bottom = top + size.1 * scale;
            if current.is_none() && bottom > viewport.center().y {
                current = Some(i);
            }
            if bottom < viewport.min.y || top > viewport.max.y {
                continue;
            }
            let left = (total.x - size.0 * scale) / 2.0;
            let geom = PageGeom::new(origin + Vec2::new(left, top), *size, scale);
            // Document ou page disparus (fermeture, suppression) : rien à dessiner, pas de plantage.
            let Some(page) = app.doc.as_ref().and_then(|d| d.project.pages.get(i)).cloned() else { break };
            page_view::paint_page(ui, ui.painter(), geom, &page, &app.sources, &mut app.thumbs, &app.engine);
            paint_hits(app, ui, i, geom);
            interact(app, ui, i, geom);
            text_select::paint(app, ui, i, geom);
            paint_selection(app, ui, i, geom);
            super::translate::bubble(app, ui, i, geom);
            app.viewer.visible_pages.push((i, geom));
            if app.viewer.editing.as_ref().map(|e| e.page == i).unwrap_or(false) {
                let ctx = ui.ctx().clone();
                text_edit::floating_bar(app, &ctx, i, geom);
            }
        }
        if let Some(c) = current {
            app.viewer.current = c;
        }
        paint_drop_target(app, ui);
    });
}

// ── Images déposées depuis l'explorateur ─────────────────────────────────────

/// Fichier image (d'après l'extension) : posé sur la page plutôt que converti.
pub fn is_image(path: &std::path::Path) -> bool {
    crate::convert::kind_of(path) == crate::convert::InputKind::Image
}

/// Page visée : celle sous le pointeur, sinon la page courante (Windows ne transmet pas
/// toujours la position du pointeur pendant un glisser depuis l'explorateur).
fn drop_target(app: &App, pointer: Option<Pos2>) -> Option<(usize, PageGeom, Option<(f32, f32)>)> {
    if let Some(p) = pointer {
        if let Some((i, g)) = app.viewer.visible_pages.iter().find(|(_, g)| g.rect.contains(p)) {
            return Some((*i, *g, Some(g.to_page(p))));
        }
    }
    let current = app.viewer.current;
    app.viewer.visible_pages.iter().find(|(i, _)| *i == current).or(app.viewer.visible_pages.first()).map(|(i, g)| (*i, *g, None))
}

/// Pendant le survol d'images : la page qui les recevra est encadrée.
fn paint_drop_target(app: &App, ui: &egui::Ui) {
    let hovering = ui.ctx().input(|i| i.raw.hovered_files.iter().any(|f| f.path.as_deref().is_none_or(is_image)) && !i.raw.hovered_files.is_empty());
    if !hovering {
        return;
    }
    let pointer = ui.ctx().input(|i| i.pointer.hover_pos());
    let Some((_, geom, _)) = drop_target(app, pointer) else { return };
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("pdf_drop")));
    painter.rect_filled(geom.rect, 0.0, tk::ACCENT_RUST.gamma_multiply(0.10));
    painter.rect_stroke(geom.rect.expand(2.0), 4.0, egui::Stroke::new(3.0, tk::ACCENT_RUST), egui::StrokeKind::Outside);
    let text = app.lang.t("viewer.drop_image");
    let galley = painter.layout_no_wrap(text, egui::FontId::proportional(15.0), Color32::WHITE);
    let at = pointer.filter(|p| geom.rect.contains(*p)).unwrap_or(geom.rect.center());
    let rect = egui::Rect::from_center_size(at + Vec2::new(0.0, -28.0), galley.size() + Vec2::new(24.0, 14.0));
    painter.rect_filled(rect, 8.0, Color32::from_rgba_unmultiplied(30, 30, 40, 235));
    painter.galley(rect.min + Vec2::new(12.0, 7.0), galley, Color32::WHITE);
    ui.ctx().request_repaint();
}

/// Images en cours de lecture pour un lot (dépôt ou sélection multiple) : page visée,
/// point d'insertion (None = centre), taille de la page en points.
pub struct ImageBatch {
    page: usize,
    at: Option<(f32, f32)>,
    page_size: (f32, f32),
    rx: std::sync::mpsc::Receiver<Vec<(String, Result<ImageData, String>)>>,
}

/// Lit les images en arrière-plan (un fichier OneDrive « en ligne seulement » est
/// téléchargé à ce moment) puis les pose sur la page visée (voir `poll`).
pub fn load_batch(app: &mut App, files: Vec<std::path::PathBuf>, pointer: Option<Pos2>) {
    let Some((page, geom, at)) = drop_target(app, pointer) else { return };
    let page_size = (geom.rect.width() / geom.scale, geom.rect.height() / geom.scale);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let loaded = files
            .iter()
            .map(|f| {
                let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                (name, std::fs::read(f).map_err(|e| e.to_string()).and_then(ImageData::from_bytes))
            })
            .collect();
        let _ = tx.send(loaded);
    });
    app.viewer.batch = Some(ImageBatch { page, at, page_size, rx });
    app.toasts.push(Tone::Info, app.lang.t("viewer.loading_image"), String::new());
}

/// Pose un lot d'images lues : centrées sur le point de dépôt (ou au centre de la page),
/// proportions gardées, en cascade ; la dernière est sélectionnée. Une seule étape
/// d'annulation pour tout le lot.
fn place_batch(app: &mut App, batch: &ImageBatch, loaded: Vec<(String, Result<ImageData, String>)>) {
    let mut images = vec![];
    for (name, r) in loaded {
        match r {
            Ok(img) => images.push(Arc::new(img)),
            Err(e) => {
                app.toasts.push(Tone::Error, app.lang.t("viewer.image_failed"), format!("{name} : {e}"));
            }
        }
    }
    let Some(doc) = app.doc.as_mut() else { return };
    if images.is_empty() || batch.page >= doc.project.pages.len() {
        return;
    }
    let (pw, ph) = batch.page_size;
    let default_compression = app.settings.image_compression;
    let center = batch.at.unwrap_or((pw / 2.0, ph / 2.0));
    let n = images.len();
    let overlays = &mut doc.edit().pages[batch.page].overlays;
    for (k, image) in images.into_iter().enumerate() {
        // Taille naturelle (96 ppp), réduite seulement pour tenir dans la page.
        let (w, h) = natural_size(&image, (pw, ph));
        let shift = 24.0 * k as f32 - 12.0 * (n as f32 - 1.0);
        let x = (center.0 - w / 2.0 + shift).clamp(0.0, (pw - w).max(0.0));
        let y = (center.1 - h / 2.0 + shift).clamp(0.0, (ph - h).max(0.0));
        overlays.push(Overlay::Image { rect: Rect::new(x, y, w, h), image, keep_ratio: true, compression: default_compression });
    }
    let idx = overlays.len() - 1;
    app.viewer.tool = Tool::Select;
    app.viewer.pending_image = None;
    app.viewer.select(Some((batch.page, idx)));
}

fn paint_hits(app: &App, ui: &egui::Ui, page: usize, geom: PageGeom) {
    for (n, hit) in app.viewer.hits.iter().enumerate().filter(|(_, h)| h.page == page) {
        let color = if n == app.viewer.hit { Color32::from_rgba_unmultiplied(249, 115, 22, 110) } else { Color32::from_rgba_unmultiplied(250, 204, 21, 90) };
        for r in &hit.rects {
            let min = geom.rect.min + Vec2::new(r[0] * geom.rect.width(), r[1] * geom.rect.height());
            ui.painter().rect_filled(egui::Rect::from_min_size(min, Vec2::new(r[2] * geom.rect.width(), r[3] * geom.rect.height())), 1.0, color);
        }
    }
}

/// Poignées d'un élément : quatre coins et quatre milieux ; une zone de texte n'a que
/// les côtés gauche et droit (sa hauteur suit le texte).
fn handles(o: &Overlay, r: egui::Rect) -> Vec<(Handle, Pos2)> {
    HANDLES
        .iter()
        .filter(|h| !matches!(o, Overlay::Text { .. }) || matches!(h, Handle::Left | Handle::Right))
        .map(|h| {
            let (ax, ay) = h.anchor();
            (*h, r.min + Vec2::new(r.width() * ax, r.height() * ay))
        })
        .collect()
}

/// Élément sous le pointeur (le plus haut d'abord), avec une petite tolérance.
fn hit_test(page: &model::PageRef, p: (f32, f32), tolerance: f32) -> Option<usize> {
    page.overlays
        .iter()
        .enumerate()
        .rev()
        .find(|(_, o)| {
            let b = o.bounds();
            Rect::new(b.x - tolerance, b.y - tolerance, b.w + 2.0 * tolerance, b.h + 2.0 * tolerance).contains(p.0, p.1)
        })
        .map(|(i, _)| i)
}

fn interact(app: &mut App, ui: &mut egui::Ui, i: usize, geom: PageGeom) {
    let uid = app.doc.as_ref().unwrap().project.pages[i].uid;
    let resp = ui.interact(geom.rect, egui::Id::new(("page", uid)), Sense::click_and_drag());
    let tool = app.viewer.tool;
    let cursor = match tool {
        Tool::Select => egui::CursorIcon::Default,
        Tool::Text => egui::CursorIcon::Text,
        Tool::EditContent => egui::CursorIcon::PointingHand,
        _ => egui::CursorIcon::Crosshair,
    };
    let resp = resp.on_hover_cursor(cursor);
    // Zone de texte en cours de saisie : la souris place le curseur et sélectionne.
    if text_edit::pointer(app, ui, i, geom, &resp) {
        return;
    }
    // Pointeur sur un menu, une barre ou une bulle posés sur la page : le clic leur
    // appartient, la page ne réagit pas (sauf geste déjà commencé sur elle).
    let gesture = app.viewer.drag.is_some() || app.viewer.text.sel.is_some_and(|s| s.dragging);
    if ui.ctx().is_pointer_over_area() && !gesture {
        return;
    }
    let Some(pos) = resp.interact_pointer_pos().or(resp.hover_pos()) else {
        return;
    };
    let p = geom.to_page(pos);
    let (pw, ph) = (geom.rect.width() / geom.scale, geom.rect.height() / geom.scale);
    let p = (p.0.clamp(0.0, pw), p.1.clamp(0.0, ph));

    // Sélection : curseur « I » au-dessus du texte d'origine (hors éléments ajoutés), où
    // un glisser sélectionne le texte au lieu de rien faire.
    if tool == Tool::Select && resp.hovered() && app.viewer.drag.is_none() {
        let on_overlay = hit_test(&app.doc.as_ref().unwrap().project.pages[i], p, 3.0 / geom.scale).is_some();
        if text_select::over_handle(app, i, geom, pos) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        } else if !on_overlay && text_select::over_text(app, i, geom, pos) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
    }

    // Outil « Modifier le contenu » : il reste actif jusqu'à un nouveau clic sur son bouton.
    // Un élément déjà modifié ou ajouté (ou une poignée de l'élément choisi) se manipule
    // comme avec la sélection : clic pour réécrire un texte, glisser pour déplacer.
    let tool = if tool == Tool::EditContent {
        let page = &app.doc.as_ref().unwrap().project.pages[i];
        let on_handle = app
            .viewer
            .selected
            .filter(|(pg, _)| *pg == i)
            .and_then(|(_, oi)| page.overlays.get(oi))
            .is_some_and(|o| handles(o, geom.rect(o.bounds())).iter().any(|(_, hp)| hp.distance(pos) <= HANDLE * 1.5));
        let hit = hit_test(page, p, 3.0 / geom.scale);
        if resp.clicked() && !on_handle {
            app.viewer.current = i;
            match hit {
                // Texte déjà modifié : saisie tout de suite, au point cliqué.
                Some(oi) if matches!(page.overlays[oi], Overlay::Text { .. }) => {
                    let at = match &page.overlays[oi] {
                        Overlay::Text { rect, text } => Some(crate::richtext::layout(text, rect.w).hit(p.0 - rect.x, p.1 - rect.y)),
                        _ => None,
                    };
                    app.viewer.select(Some((i, oi)));
                    text_edit::start(app, i, oi, at);
                }
                Some(oi) => app.viewer.select(Some((i, oi))),
                None => super::content_edit::click(app, i, p),
            }
            return;
        }
        if app.viewer.drag.is_some() || on_handle || hit.is_some() {
            Tool::Select
        } else {
            if resp.hovered() {
                super::content_edit::hover(app, ui, i, geom, p);
            }
            return;
        }
    } else {
        tool
    };

    // Gomme « contenu » : un clic retire du PDF le texte (ligne) ou l'image d'origine visé.
    if tool == Tool::Whiteout && app.viewer.whiteout == WhiteoutMode::Content {
        if resp.clicked() {
            app.viewer.current = i;
            super::content_edit::erase(app, i, p);
        } else if resp.hovered() {
            super::content_edit::hover_erase(app, ui, i, geom, p);
        }
        return;
    }
    if tool == Tool::Eraser {
        eraser_input(app, ui, &resp, i, geom, p, pos);
        return;
    }
    let brush = tool == Tool::Whiteout && app.viewer.whiteout == WhiteoutMode::Brush;

    if resp.drag_started() {
        app.viewer.current = i;
        match tool {
            Tool::Select => {
                let doc = app.doc.as_mut().unwrap();
                // Poignée de l'élément sélectionné ?
                let handle = app.viewer.selected.filter(|(pg, _)| *pg == i).and_then(|(_, oi)| {
                    let o = doc.project.pages[i].overlays.get(oi)?;
                    let b = o.bounds();
                    handles(o, geom.rect(b)).into_iter().find(|(_, hp)| hp.distance(pos) <= HANDLE * 1.5).map(|(h, _)| (h, b))
                });
                if let Some((handle, orig)) = handle {
                    doc.edit();
                    app.viewer.drag = Some(Drag::Resize { page: i, handle, orig });
                } else if let Some(oi) = hit_test(&doc.project.pages[i], p, 3.0 / geom.scale) {
                    app.viewer.select(Some((i, oi)));
                    doc.edit();
                    app.viewer.drag = Some(Drag::Move { page: i, last: p });
                } else {
                    app.viewer.select(None);
                    // Sur du texte d'origine : début d'une sélection de texte (le glisser
                    // part du point pressé, pas de celui où il a été reconnu).
                    let origin = ui.input(|inp| inp.pointer.press_origin()).unwrap_or(pos);
                    // Poignée de la sélection : on ajuste ce bout au lieu de recommencer.
                    if !text_select::begin_handle(app, i, geom, origin) && !text_select::begin(app, i, geom, origin) {
                        text_select::clear(app);
                    }
                }
            }
            Tool::Ink => app.viewer.drag = Some(Drag::Ink { page: i, points: vec![p] }),
            _ if brush => app.viewer.drag = Some(Drag::Ink { page: i, points: vec![p] }),
            _ => app.viewer.drag = Some(Drag::Create { page: i, start: p, now: p }),
        }
    }
    if resp.dragged() && tool == Tool::Select {
        text_select::drag(app, i, geom, pos);
    }
    if resp.dragged() {
        match app.viewer.drag.as_mut() {
            Some(Drag::Create { page, now, .. }) if *page == i => *now = p,
            Some(Drag::Ink { page, points }) if *page == i => {
                // Points trop proches ignorés : tracé léger, sans perte visible.
                if points.last().map(|l| (l.0 - p.0).hypot(l.1 - p.1) > 0.8).unwrap_or(true) {
                    points.push(p);
                }
            }
            Some(Drag::Move { page, last }) if *page == i => {
                let (dx, dy) = (p.0 - last.0, p.1 - last.1);
                *last = p;
                if let Some((_, oi)) = app.viewer.selected {
                    if let Some(o) = app.doc.as_mut().unwrap().project.pages[i].overlays.get_mut(oi) {
                        o.translate(dx, dy);
                    }
                }
            }
            Some(Drag::Resize { page, handle, orig }) if *page == i => {
                // Proportions : réglage de l'élément (images : gardées), Maj inverse.
                let shift = ui.input(|inp| inp.modifiers.shift);
                let (handle, orig) = (*handle, *orig);
                if let Some((_, oi)) = app.viewer.selected {
                    let overlays = &mut app.doc.as_mut().unwrap().project.pages[i].overlays;
                    if let Some(o) = overlays.get_mut(oi) {
                        let keep = o.keeps_ratio() != shift;
                        let r = geometry::resize_rect(orig, handle, p, keep, 4.0);
                        match o {
                            // Texte : seule la largeur change, la hauteur suit les lignes.
                            Overlay::Text { rect, text } => {
                                rect.x = r.x;
                                rect.w = r.w.max(20.0);
                                rect.h = text_edit::fit_height(text, rect.w);
                            }
                            _ => o.set_bounds(r),
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if resp.drag_stopped() {
        text_select::finish(app);
        if let Some(drag) = app.viewer.drag.take() {
            finish_drag(app, i, drag, (pw, ph));
        }
    } else if resp.clicked() {
        match tool {
            Tool::Select => {
                let doc = app.doc.as_ref().unwrap();
                let hit = hit_test(&doc.project.pages[i], p, 3.0 / geom.scale);
                let already = hit.is_some() && hit.map(|oi| (i, oi)) == app.viewer.selected;
                let is_text = hit.map(|oi| matches!(doc.project.pages[i].overlays[oi], Overlay::Text { .. })).unwrap_or(false);
                app.viewer.select(hit.map(|oi| (i, oi)));
                // Texte d'origine : un double-clic choisit le mot, un clic retire la sélection
                // (sauf un simple clic sur l'une de ses poignées).
                let on_sel_handle = hit.is_none() && !resp.double_clicked() && text_select::over_handle(app, i, geom, pos);
                if !on_sel_handle && (hit.is_some() || !resp.double_clicked() || !text_select::select_word(app, i, geom, pos)) {
                    text_select::clear(app);
                }
                // Double-clic, ou clic sur une zone de texte déjà sélectionnée : saisie.
                if is_text && (resp.double_clicked() || already) {
                    let oi = hit.unwrap();
                    let at = match &app.doc.as_ref().unwrap().project.pages[i].overlays[oi] {
                        Overlay::Text { rect, text } => Some(crate::richtext::layout(text, rect.w).hit(p.0 - rect.x, p.1 - rect.y)),
                        _ => None,
                    };
                    text_edit::start(app, i, oi, at);
                }
            }
            Tool::Ink => finish_drag(app, i, Drag::Ink { page: i, points: vec![p] }, (pw, ph)),
            _ if brush => finish_drag(app, i, Drag::Ink { page: i, points: vec![p] }, (pw, ph)),
            _ => finish_drag(app, i, Drag::Create { page: i, start: p, now: p }, (pw, ph)),
        }
    }
    // Aperçu de l'élément en cours de création.
    match &app.viewer.drag {
        Some(Drag::Create { page, start, now }) if *page == i => {
            let stroke = egui::Stroke::new(1.0, tk::ACCENT_RUST);
            if tool == Tool::Line {
                ui.painter()
                    .line_segment([geom.to_screen(*start), geom.to_screen(*now)], egui::Stroke::new(app.viewer.stroke.width * geom.scale, app.viewer.stroke.color.to_egui()));
            } else {
                ui.painter().rect_stroke(geom.rect(Rect::from_corners(*start, *now)), 0.0, stroke, egui::StrokeKind::Middle);
            }
        }
        Some(Drag::Ink { page, points }) if *page == i => {
            let pts: Vec<Pos2> = points.iter().map(|p| geom.to_screen(*p)).collect();
            // Stylo effaceur : trait gris translucide pendant le tracé (du blanc ne se
            // verrait pas sur la page), blanc une fois posé.
            let stroke = if brush {
                egui::Stroke::new(app.viewer.eraser_width * geom.scale, Color32::from_rgba_unmultiplied(160, 160, 160, 140))
            } else {
                egui::Stroke::new(app.viewer.stroke.width * geom.scale, app.viewer.stroke.color.to_egui())
            };
            ui.painter().add(egui::Shape::line(pts, stroke));
        }
        _ => {}
    }
}

/// Outil « Gomme » : aperçu du pinceau, puis effacement à chaque déplacement (clic seul :
/// une touche). Un passage complet s'annule d'un seul Ctrl+Z.
#[allow(clippy::too_many_arguments)]
fn eraser_input(app: &mut App, ui: &egui::Ui, resp: &egui::Response, i: usize, geom: PageGeom, p: (f32, f32), pos: Pos2) {
    let radius = app.viewer.eraser_width / 2.0;
    if resp.hovered() || matches!(app.viewer.drag, Some(Drag::Erase { page, .. }) if page == i) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        ui.painter().circle_stroke(pos, radius * geom.scale, egui::Stroke::new(1.5, tk::ACCENT_RUST));
    }
    // Trace du passage en cours : les retouches de pixels (images, ellipses pleines) ne
    // s'appliquent qu'en relâchant ; la trace montre d'ici là ce qui sera retiré.
    if let Some(Drag::Erase { page, strokes, .. }) = app.viewer.drag.as_ref() {
        if *page == i && app.viewer.erase_mode != crate::erase::Mode::Whole {
            let trail = egui::Color32::from_rgba_unmultiplied(196, 92, 52, 60);
            for &(a, b) in strokes {
                let (pa, pb) = (geom.to_screen(a), geom.to_screen(b));
                ui.painter().line_segment([pa, pb], egui::Stroke::new(radius * 2.0 * geom.scale, trail));
                ui.painter().circle_filled(pb, radius * geom.scale, trail);
            }
        }
    }
    let start = resp.drag_started() || (resp.clicked() && app.viewer.drag.is_none());
    if start {
        app.viewer.current = i;
        // Les index des éléments vont changer : plus de sélection.
        app.viewer.select(None);
        app.viewer.drag = Some(Drag::Erase { page: i, last: p, recorded: false, strokes: vec![] });
    }
    let segment = match app.viewer.drag.as_mut() {
        Some(Drag::Erase { page, last, strokes, .. }) if *page == i && (start || resp.dragged()) => {
            let from = *last;
            *last = p;
            strokes.push((from, p));
            Some(from)
        }
        _ => None,
    };
    if let Some(from) = segment {
        erase_pass(app, i, from, p, radius);
    }
    if resp.drag_stopped() || (resp.clicked() && !resp.dragged()) {
        if let Some(Drag::Erase { page, recorded, strokes, .. }) = app.viewer.drag.take_if(|d| matches!(d, Drag::Erase { .. })) {
            finish_erase(app, page, recorded, &strokes, radius);
        }
    }
}

/// Fin d'un passage : retouches de pixels des images et ellipses pleines touchées.
fn finish_erase(app: &mut App, i: usize, recorded: bool, strokes: &[crate::erase::Segment], radius: f32) {
    let (targets, mode) = (app.viewer.erase, app.viewer.erase_mode);
    let Some(doc) = app.doc.as_mut() else { return };
    let Some(page) = doc.project.pages.get(i) else { return };
    let mut overlays = page.overlays.clone();
    if !crate::erase::erase_pixels(&mut overlays, strokes, radius, targets, mode) {
        return;
    }
    // Rien d'autre n'a été effacé pendant le passage : l'étape d'annulation est créée ici.
    if !recorded {
        doc.edit();
    }
    doc.project.pages[i].overlays = overlays;
    doc.dirty = true;
}

/// Un passage de la gomme de `from` à `to` sur la page `i`.
fn erase_pass(app: &mut App, i: usize, from: (f32, f32), to: (f32, f32), radius: f32) {
    let (targets, mode) = (app.viewer.erase, app.viewer.erase_mode);
    // Texte d'origine : lignes touchées le long du passage (centre et bords du pinceau).
    let points = if targets.pdf_text {
        let len = (to.0 - from.0).hypot(to.1 - from.1);
        let n = (len / radius.max(1.0)).ceil().max(1.0) as usize;
        let mut pts = Vec::new();
        for k in 0..=n {
            let t = k as f32 / n as f32;
            let c = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            pts.extend([c, (c.0 - radius, c.1), (c.0 + radius, c.1), (c.0, c.1 - radius), (c.0, c.1 + radius)]);
        }
        pts
    } else {
        vec![]
    };
    // Mode « entier » : lignes touchées masquées. Sinon chaque ligne touchée devient une
    // zone de texte, dont la gomme retire les mots ou les lettres sous le pinceau.
    let (hidden, replacements) = if points.is_empty() {
        (vec![], vec![])
    } else if mode == crate::erase::Mode::Whole {
        (super::content_edit::text_objects_at(app, i, &points), vec![])
    } else {
        let lines = super::content_edit::text_lines_at(app, i, &points);
        let mut hidden = Vec::new();
        let mut added = Vec::new();
        for (objects, overlay) in lines {
            // Ligne effectivement entamée (le pinceau peut ne toucher que son cadre).
            if let Some(rest) = crate::erase::erase_text_overlay(&overlay, from, to, radius, mode) {
                hidden.extend(objects);
                added.extend(rest);
            }
        }
        (hidden, added)
    };
    let doc = app.doc.as_mut().unwrap();
    let mut overlays = doc.project.pages[i].overlays.clone();
    let changed = crate::erase::erase(&mut overlays, from, to, radius, targets, mode);
    if !changed && hidden.is_empty() {
        return;
    }
    overlays.extend(replacements);
    // Étape d'annulation créée au premier effacement réel du passage (état d'avant).
    if let Some(Drag::Erase { recorded, .. }) = app.viewer.drag.as_mut() {
        if !*recorded {
            doc.edit();
            *recorded = true;
        }
    }
    let page = &mut doc.project.pages[i];
    page.overlays = overlays;
    page.hidden.extend(hidden);
    doc.dirty = true;
}

/// Crée l'élément dessiné (ou posé d'un clic).
fn finish_drag(app: &mut App, i: usize, drag: Drag, page_size: (f32, f32)) {
    let default_compression = app.settings.image_compression;
    let v = &app.viewer;
    let overlay = match drag {
        Drag::Ink { mut points, .. } if v.tool == Tool::Whiteout => {
            // Stylo effaceur ; un simple clic pose une pastille.
            if points.len() == 1 {
                let (x, y) = points[0];
                points.push((x + 0.01, y));
            }
            Some(Overlay::Ink { points, stroke: Stroke { color: Color::WHITE, width: v.eraser_width } })
        }
        Drag::Ink { points, .. } => Some(Overlay::Ink { points, stroke: v.stroke }),
        Drag::Create { start, now, .. } => {
            let r = Rect::from_corners(start, now);
            // Simple clic : taille par défaut à partir du point cliqué.
            let tiny = r.w < 3.0 && r.h < 3.0;
            let sized = |w: f32, h: f32| {
                if tiny {
                    Rect::new(start.0, start.1, w.min(page_size.0 - start.0).max(20.0), h)
                } else {
                    r
                }
            };
            match v.tool {
                Tool::Text => {
                    // Zone vide, saisie directe : un clic va jusqu'à la marge de droite,
                    // un glisser choisit la largeur.
                    let w = if tiny { text_edit::default_width(r.x, page_size.0) } else { r.w.max(20.0) };
                    let text = RichText::new(v.style.into(), v.style.align);
                    let rect = Rect::new(r.x, r.y, w, text_edit::fit_height(&text, w));
                    Some(Overlay::Text { rect, text })
                }
                Tool::Image => v.pending_image.clone().map(|image| {
                    // Clic : taille naturelle (dans la page) ; glisser : largeur choisie.
                    let w = if tiny { natural_size(&image, (page_size.0 - r.x, page_size.1 - r.y)).0 } else { r.w.max(10.0) };
                    Overlay::Image { rect: Rect::new(r.x, r.y, w, w * image.aspect()), image, keep_ratio: true, compression: default_compression }
                }),
                Tool::Rectangle => Some(Overlay::Shape { rect: sized(120.0, 60.0), kind: ShapeKind::Rectangle, stroke: Some(v.stroke), fill: v.fill }),
                Tool::Ellipse => Some(Overlay::Shape { rect: sized(80.0, 80.0), kind: ShapeKind::Ellipse, stroke: Some(v.stroke), fill: v.fill }),
                Tool::Line if !tiny => Some(Overlay::Line { a: start, b: now, stroke: v.stroke }),
                Tool::Highlight => Some(Overlay::Highlight { rect: sized(150.0, 14.0), color: v.highlight }),
                Tool::Whiteout if v.whiteout == WhiteoutMode::Ellipse => {
                    Some(Overlay::Shape { rect: sized(60.0, 60.0), kind: ShapeKind::Ellipse, stroke: None, fill: Some(Color::WHITE) })
                }
                Tool::Whiteout => Some(Overlay::Whiteout { rect: sized(120.0, 20.0) }),
                _ => None,
            }
        }
        // Déplacement / redimensionnement : déjà appliqués pendant le glisser.
        Drag::Move { .. } | Drag::Resize { .. } | Drag::Erase { .. } => None,
    };
    let Some(overlay) = overlay else { return };
    let is_text = matches!(overlay, Overlay::Text { .. });
    let doc = app.doc.as_mut().unwrap();
    let page = &mut doc.edit().pages[i];
    page.overlays.push(overlay);
    let idx = page.overlays.len() - 1;
    // Texte et image : on revient à la sélection, l'élément est prêt à être modifié ;
    // une nouvelle zone de texte est tout de suite en saisie.
    if is_text || app.viewer.tool == Tool::Image {
        app.viewer.tool = Tool::Select;
        app.viewer.pending_image = None;
        app.viewer.select(Some((i, idx)));
        if is_text {
            text_edit::start(app, i, idx, None);
        }
    }
}

fn paint_selection(app: &App, ui: &egui::Ui, i: usize, geom: PageGeom) {
    let Some((pg, oi)) = app.viewer.selected else {
        return;
    };
    if pg != i {
        return;
    }
    let Some(o) = app.doc.as_ref().and_then(|d| d.project.pages.get(i)).and_then(|p| p.overlays.get(oi)) else {
        return;
    };
    // En saisie : cadre, curseur et sélection dessinés par l'éditeur.
    if text_edit::is_editing(app, i, oi) {
        return text_edit::paint(app, ui, i, geom);
    }
    let r = geom.rect(o.bounds()).expand(2.0);
    let painter = ui.painter();
    for w in [[r.left_top(), r.right_top()], [r.right_top(), r.right_bottom()], [r.right_bottom(), r.left_bottom()], [r.left_bottom(), r.left_top()]] {
        painter.extend(egui::Shape::dashed_line(&w, egui::Stroke::new(1.0, tk::ACCENT_TEAL), 4.0, 3.0));
    }
    for (_, p) in handles(o, geom.rect(o.bounds())) {
        let h = egui::Rect::from_center_size(p, Vec2::splat(HANDLE * 1.4));
        painter.rect(h, 1.0, Color32::WHITE, egui::Stroke::new(1.0, tk::ACCENT_TEAL), egui::StrokeKind::Middle);
    }
}

/// Raccourcis de l'éditeur (hors saisie de texte).
fn keyboard(app: &mut App, ctx: &egui::Context) {
    use egui::Key;
    let (del, esc, arrows, shift) = ctx.input(|i| {
        let d = |k: Key| if i.key_pressed(k) { 1.0 } else { 0.0 };
        (
            i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
            i.key_pressed(Key::Escape),
            (d(Key::ArrowRight) - d(Key::ArrowLeft), d(Key::ArrowDown) - d(Key::ArrowUp)),
            i.modifiers.shift,
        )
    });
    // Ctrl+C : texte d'origine sélectionné.
    if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
        text_select::copy(app, ctx);
    }
    if esc {
        // Échap ferme d'abord la bulle de traduction, puis retire les sélections.
        if super::translate::close_bubble(app) {
            return;
        }
        text_select::clear(app);
        app.viewer.select(None);
        app.viewer.tool = Tool::Select;
        app.viewer.pending_image = None;
    }
    let Some((pg, oi)) = app.viewer.selected else {
        // Sans sélection : flèches gauche / droite = page précédente / suivante.
        if let (true, Some(doc)) = (arrows.0 != 0.0, app.doc.as_ref()) {
            let n = doc.project.pages.len();
            let c = app.viewer.current as i64 + arrows.0 as i64;
            app.viewer.scroll_to = Some(c.clamp(0, n as i64 - 1) as usize);
        }
        return;
    };
    let Some(doc) = app.doc.as_mut() else { return };
    if del {
        if oi < doc.project.pages.get(pg).map(|p| p.overlays.len()).unwrap_or(0) {
            doc.edit().pages[pg].overlays.remove(oi);
        }
        app.viewer.select(None);
    } else if arrows != (0.0, 0.0) {
        let step = if shift { 10.0 } else { 1.0 };
        if let Some(o) = doc.edit().pages.get_mut(pg).and_then(|p| p.overlays.get_mut(oi)) {
            o.translate(arrows.0 * step, arrows.1 * step);
        }
    }
}

#[cfg(test)]
mod thumb_tests {
    use super::*;

    #[test]
    fn moving_a_page_lands_where_the_insertion_line_was() {
        // 4 pages ; la page 0 posée avant la page 3 se retrouve en 2e position (index 2).
        assert_eq!(moved_index(0, 3), Some(2));
        assert_eq!(moved_index(3, 0), Some(0));
        assert_eq!(moved_index(1, 4), Some(3)); // à la fin
        // Juste avant ou juste après elle-même : rien ne bouge.
        assert_eq!(moved_index(2, 2), None);
        assert_eq!(moved_index(2, 3), None);
    }

    #[test]
    fn drop_index_follows_the_middle_of_the_thumbnails() {
        let r = |y: f32| egui::Rect::from_min_size(egui::pos2(0.0, y), egui::vec2(100.0, 100.0));
        let rects = [r(0.0), r(110.0), r(220.0)];
        assert_eq!(drop_index(&rects, 10.0), 0);
        assert_eq!(drop_index(&rects, 60.0), 1); // sous le milieu de la première
        assert_eq!(drop_index(&rects, 400.0), 3);
    }
}

#[cfg(test)]
mod tab_bar_guard {
    /// Garde-fou (plantage du 2026-12-17, et déjà le 2026-12-01 et le 2026-12-10 sous
    /// d'autres numéros de ligne) : fermer un onglet pendant le dessin faisait planter le
    /// programme, et la croix de l'onglet semblait fermer tout le programme. La barre des
    /// onglets doit rester en lecture seule et renvoyer son action ; l'écran des pages ne
    /// doit jamais supposer qu'un document existe.
    #[test]
    fn tab_bar_never_changes_the_document_while_drawing() {
        // Nom en deux morceaux : le test des clés de langue y verrait sinon une clé « viewer.rs ».
        let src = include_str!(concat!("viewer", ".rs"));
        let body = |name: &str| {
            let start = src.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("fonction {name} introuvable"));
            let end = src[start + 1..].find("\nfn ").map_or(src.len(), |e| start + 1 + e);
            &src[start..end]
        };
        let tabs = body("tabs_row");
        assert!(tabs.starts_with("fn tabs_row(app: &App,"), "la barre des onglets doit recevoir l'application en lecture seule");
        for forbidden in ["request_close_tab", "close_document", "switch_tab(", "new_document("] {
            assert!(!tabs.contains(forbidden), "la barre des onglets ne doit pas appeler {forbidden} pendant le dessin");
        }
        let pages = body("pages_view");
        assert!(!pages.contains("app.doc.as_ref().unwrap()") && !pages.contains("app.doc.as_mut().unwrap()"), "l'écran des pages doit tolérer l'absence de document");
        // L'action est appliquée après le dessin, dans `show`.
        let show = body("show");
        let drawn = show.find("pages_view(app, ui)").expect("dessin des pages");
        let applied = show.find("apply_tab_action(app, action)").expect("application de l'action d'onglet");
        assert!(applied > drawn, "l'action d'onglet doit être appliquée après le dessin");
    }
}
