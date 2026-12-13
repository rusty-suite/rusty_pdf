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
    if s.dragging {
        return;
    }
    let Some(bounds) = textsel::bounds(&rects) else { return };
    let b = screen_rect(geom, bounds);
    let ctx = ui.ctx().clone();
    // Au-dessus de la sélection (la bulle de résultat se place dessous).
    let pos = b.left_top() - Vec2::new(0.0, 6.0);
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
