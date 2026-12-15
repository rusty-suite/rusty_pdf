//! Sélection du texte d'origine des pages avec l'outil Sélection, sans passer en
//! modification : surlignage, copie (Ctrl+C ou bouton), correction et traduction dans une
//! bulle posée par-dessus la page (voir `translate::Source::Selection`).
//!
//! Rien ici ne modifie le document : la sélection n'est qu'un calque d'affichage. Les
//! caractères de chaque page sont lus une fois par le moteur (fil PDFium) puis gardés en
//! cache ; le calcul (caractère visé, texte, rectangles) est dans `crate::textsel`.

use super::page_view::PageGeom;
use super::translate::{self, Source};
use crate::app::App;
use crate::engine::{Reply, TextChar};
use crate::geometry::Rotation;
use crate::model::{PageSource, SourceId};
use crate::textsel;
use egui::{Color32, Vec2};
use rusty_ui::icons::phosphor as ph;
use rusty_ui::{tokens as tk, Tone};
use std::collections::HashMap;
use std::sync::Arc;

/// Couleur du surlignage : celle d'une sélection de texte habituelle, translucide pour
/// laisser lire la page.
const HIGHLIGHT: Color32 = Color32::from_rgba_premultiplied(30, 90, 170, 80);

/// Poignées de la sélection : rayon de la pastille et zone de prise (pixels écran).
const KNOB_RADIUS: f32 = 5.5;
const GRAB_RADIUS: f32 = 11.0;

/// Page d'un fichier PDF, désignée comme le moteur la connaît.
type PageKey = (SourceId, u16);

#[derive(Default)]
pub struct TextSelState {
    /// Caractères des pages déjà lues (vide : page sans texte ou illisible).
    cache: HashMap<PageKey, Arc<Vec<TextChar>>>,
    /// Lectures en cours.
    pending: Vec<(PageKey, Reply<Vec<TextChar>>)>,
    pub sel: Option<Selection>,
}

/// Plage choisie : indices de caractères de la page (ancre = début du glisser).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Selection {
    pub page: usize,
    pub anchor: usize,
    pub end: usize,
    /// Glisser en cours : la barre d'actions attend la fin du geste.
    pub dragging: bool,
}

impl TextSelState {
    /// Nouveau document : cache et sélection oubliés (les identifiants de fichier
    /// pourraient resservir).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Texte d'une page changé (couche de texte ajoutée) : relu au prochain passage.
    pub fn forget_page(&mut self, k: PageKey) {
        self.cache.remove(&k);
        self.pending.retain(|(pk, _)| *pk != k);
    }
}

/// Page dont le texte se sélectionne : page d'un PDF, sans rotation ni changement de
/// format (même limite que la recherche : les positions lues sont celles de l'original).
fn key(app: &App, page: usize) -> Option<PageKey> {
    let p = app.doc.as_ref()?.project.pages.get(page)?;
    match p.source {
        PageSource::Pdf { src, index } if p.rotation == Rotation::R0 && p.size.is_none() => Some((src, index)),
        _ => None,
    }
}

/// Caractères de la page, ou `None` en attendant le moteur (la lecture est lancée au
/// premier passage du pointeur).
fn chars(app: &mut App, page: usize) -> Option<Arc<Vec<TextChar>>> {
    let k = key(app, page)?;
    if let Some(c) = app.viewer.text.cache.get(&k) {
        return Some(c.clone());
    }
    if !app.viewer.text.pending.iter().any(|(pk, _)| *pk == k) {
        let rx = app.engine.page_text(k.0, k.1);
        app.viewer.text.pending.push((k, rx));
    }
    None
}

/// Lectures arrivées.
pub fn poll(app: &mut App) {
    let st = &mut app.viewer.text;
    let mut i = 0;
    while i < st.pending.len() {
        match st.pending[i].1.try_recv() {
            Ok(r) => {
                let (k, _) = st.pending.remove(i);
                // Erreur de lecture : page traitée comme sans texte (pas de nouvel essai
                // à chaque image).
                st.cache.insert(k, Arc::new(r.unwrap_or_default()));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => i += 1,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                st.pending.remove(i);
            }
        }
    }
}

/// Point de la page en fractions (coordonnées des caractères).
fn frac(geom: PageGeom, pos: egui::Pos2) -> (f32, f32) {
    ((pos.x - geom.rect.left()) / geom.rect.width(), (pos.y - geom.rect.top()) / geom.rect.height())
}

/// Tolérance de visée : 3 pixels écran, en fraction de la largeur de page.
fn tolerance(geom: PageGeom) -> f32 {
    3.0 / geom.rect.width().max(1.0)
}

/// Pointeur au-dessus du texte de la page (curseur « I » et début de sélection possible).
pub fn over_text(app: &mut App, page: usize, geom: PageGeom, pos: egui::Pos2) -> bool {
    chars(app, page).is_some_and(|c| textsel::char_at(&c, frac(geom, pos), tolerance(geom)).is_some())
}

/// Début d'un glisser : sélection commencée si le point est sur du texte.
pub fn begin(app: &mut App, page: usize, geom: PageGeom, pos: egui::Pos2) -> bool {
    let Some(c) = chars(app, page) else { return false };
    let Some(i) = textsel::char_at(&c, frac(geom, pos), tolerance(geom)) else { return false };
    app.viewer.text.sel = Some(Selection { page, anchor: i, end: i, dragging: true });
    true
}

/// Glisser en cours sur la page de la sélection : la fin suit le pointeur.
pub fn drag(app: &mut App, page: usize, geom: PageGeom, pos: egui::Pos2) -> bool {
    let Some(s) = app.viewer.text.sel.filter(|s| s.dragging && s.page == page) else { return false };
    if let Some(i) = chars(app, page).and_then(|c| textsel::nearest(&c, frac(geom, pos))) {
        app.viewer.text.sel = Some(Selection { end: i, ..s });
    }
    true
}

/// Fin du glisser : la barre d'actions apparaît.
pub fn finish(app: &mut App) -> bool {
    match app.viewer.text.sel.as_mut().filter(|s| s.dragging) {
        Some(s) => {
            s.dragging = false;
            true
        }
        None => false,
    }
}

/// Double-clic sur un mot : il est sélectionné.
pub fn select_word(app: &mut App, page: usize, geom: PageGeom, pos: egui::Pos2) -> bool {
    let Some(c) = chars(app, page) else { return false };
    let Some(i) = textsel::char_at(&c, frac(geom, pos), tolerance(geom)) else { return false };
    let (a, b) = textsel::word(&c, i);
    app.viewer.text.sel = Some(Selection { page, anchor: a, end: b, dragging: false });
    true
}

/// Poignée de début ou de fin de la sélection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handle {
    /// Barre verticale (écran) le long du premier ou du dernier caractère.
    pub top: egui::Pos2,
    pub bottom: egui::Pos2,
    /// Pastille : au-dessus de la barre de début, au-dessous de celle de fin.
    pub knob: egui::Pos2,
    /// `true` : poignée du début de la sélection.
    pub start: bool,
}

impl Handle {
    /// Le point écran `pos` prend cette poignée (pastille ou barre).
    fn grabs(&self, pos: egui::Pos2) -> bool {
        pos.distance(self.knob) <= GRAB_RADIUS || ((pos.x - self.top.x).abs() <= GRAB_RADIUS * 0.6 && pos.y >= self.top.y - 2.0 && pos.y <= self.bottom.y + 2.0)
    }
}

/// Poignées de la sélection affichée sur `page` (début, fin), une fois le texte lu.
pub fn handles(app: &App, page: usize, geom: PageGeom) -> Option<[Handle; 2]> {
    let (s, _, rects) = selected(app)?;
    if s.page != page {
        return None;
    }
    let (first, last) = (screen_rect(geom, *rects.first()?), screen_rect(geom, *rects.last()?));
    let start = Handle { top: first.left_top(), bottom: first.left_bottom(), knob: first.left_top() - Vec2::new(0.0, KNOB_RADIUS), start: true };
    let end = Handle { top: last.right_top(), bottom: last.right_bottom(), knob: last.right_bottom() + Vec2::new(0.0, KNOB_RADIUS), start: false };
    Some([start, end])
}

/// Pointeur sur une poignée de la sélection (curseur de redimensionnement).
pub fn over_handle(app: &App, page: usize, geom: PageGeom, pos: egui::Pos2) -> bool {
    handles(app, page, geom).is_some_and(|h| h.iter().any(|h| h.grabs(pos)))
}

/// Début d'un glisser sur une poignée : l'autre bout de la sélection reste fixe et le
/// bout saisi suit le pointeur (voir `drag`).
pub fn begin_handle(app: &mut App, page: usize, geom: PageGeom, pos: egui::Pos2) -> bool {
    let Some(h) = handles(app, page, geom).and_then(|h| h.into_iter().find(|h| h.grabs(pos))) else { return false };
    let Some(s) = app.viewer.text.sel else { return false };
    let (lo, hi) = textsel::ordered(s.anchor, s.end);
    let (anchor, end) = if h.start { (hi, lo) } else { (lo, hi) };
    app.viewer.text.sel = Some(Selection { page, anchor, end, dragging: true });
    true
}

/// Dessin des deux poignées : barre fine et pastille, couleur d'accent.
fn paint_handles(ui: &egui::Ui, hs: &[Handle; 2]) {
    let color = tk::ACCENT_RUST;
    for h in hs {
        ui.painter().line_segment([h.top, h.bottom], egui::Stroke::new(2.0, color));
        ui.painter().circle(h.knob, KNOB_RADIUS, color, egui::Stroke::new(1.5, Color32::WHITE));
    }
}

pub fn clear(app: &mut App) {
    app.viewer.text.sel = None;
}

/// Texte et rectangles (fractions de page) de la sélection.
fn selected(app: &App) -> Option<(Selection, String, Vec<[f32; 4]>)> {
    let s = app.viewer.text.sel?;
    let c = app.viewer.text.cache.get(&key(app, s.page)?)?;
    let text = textsel::text(c, s.anchor, s.end);
    (!text.is_empty()).then(|| (s, text, textsel::rects(c, s.anchor, s.end)))
}

/// Ctrl+C sur une sélection : texte copié. Renvoie `false` sans sélection.
pub fn copy(app: &mut App, ctx: &egui::Context) -> bool {
    let Some((_, text, _)) = selected(app) else { return false };
    ctx.copy_text(text);
    app.toasts.push(Tone::Info, app.lang.t("select.copied"), String::new());
    true
}

/// Rectangle écran d'un rectangle en fractions de page.
pub fn screen_rect(geom: PageGeom, r: [f32; 4]) -> egui::Rect {
    let (w, h) = (geom.rect.width(), geom.rect.height());
    egui::Rect::from_min_size(geom.rect.min + Vec2::new(r[0] * w, r[1] * h), Vec2::new(r[2] * w, r[3] * h))
}

/// Surlignage de la sélection et, une fois le geste fini, petite barre d'actions au-dessus
/// (Copier, Corriger, Traduire).
pub fn paint(app: &mut App, ui: &egui::Ui, page: usize, geom: PageGeom) {
    let Some((s, text, rects)) = selected(app).filter(|(s, ..)| s.page == page) else { return };
    for r in &rects {
        ui.painter().rect_filled(screen_rect(geom, *r), 1.0, HIGHLIGHT);
    }
    // Poignées : visibles aussi pendant le glisser, pour voir le bout qui bouge.
    if let Some(hs) = handles(app, page, geom) {
        paint_handles(ui, &hs);
    }
    if s.dragging {
        return;
    }
    let Some(bounds) = textsel::bounds(&rects) else { return };
    let b = screen_rect(geom, bounds);
    let ctx = ui.ctx().clone();
    // Au-dessus de la sélection (la bulle de résultat se place dessous).
    // Assez haut pour laisser voir la pastille de la poignée de début.
    let pos = b.left_top() - Vec2::new(0.0, 2.0 * KNOB_RADIUS + 6.0);
    let lang = app.lang.clone();
    let mut menu = translate::Menu::load(app, true);
    let (mut task, mut copy_clicked) = (None, false);
    // Plan « Middle » : devant la page, derrière les menus qu'elle ouvre (langues).
    egui::Area::new(egui::Id::new("text_sel_bar")).order(egui::Order::Middle).pivot(egui::Align2::LEFT_BOTTOM).fixed_pos(pos).constrain_to(ui.clip_rect()).show(&ctx, |ui| {
        egui::Frame::popup(ui.style()).inner_margin(rusty_ui::theme::margin(tk::SPACE_1)).show(ui, |ui| {
            ui.horizontal(|ui| {
                copy_clicked = super::toggle_icon(ui, false, ph::COPY, &lang.t("select.copy")).clicked();
                task = translate::menu(ui, &lang, &mut menu);
            });
        });
    });
    menu.store(app);
    if copy_clicked {
        copy(app, &ctx);
    }
    if let Some(task) = task {
        translate::start(app, &ctx, task, Source::Selection { page, rect: bounds, text });
    }
}
