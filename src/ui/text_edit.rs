//! Saisie directe du texte sur la page, comme dans un traitement de texte : curseur,
//! sélection à la souris ou au clavier, styles par mot (barre flottante), retours à la
//! ligne automatiques, paragraphes, listes.
//!
//! Le texte est un `richtext::RichText` ; sa mise en page sert à la fois au curseur, à
//! l'affichage et au PDF. L'éditeur a son propre historique pendant la saisie
//! (Ctrl+Z / Ctrl+Y) ; une seule étape d'annulation globale couvre toute la session.

use super::page_view::PageGeom;
use super::{color_button, family_select, icons, toggle_icon};
use crate::app::App;
use crate::fonts;
use crate::geometry::Rect;
use crate::model::{Align, Overlay};
use crate::richtext::{self, ListKind, Pos, RichText, RunStyle};
use egui::{Color32, Vec2};
use rusty_ui::tokens as tk;

/// Nombre d'étapes d'annulation pendant la saisie.
const UNDO_LIMIT: usize = 200;
/// Marge de droite par défaut d'une zone créée d'un simple clic (points).
const RIGHT_MARGIN: f32 = 36.0;

fn id() -> egui::Id {
    egui::Id::new("rusty_pdf_text_edit")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Typing,
    Other,
}

/// Zone de texte en cours de saisie.
pub struct Editing {
    pub page: usize,
    pub idx: usize,
    pub cursor: Pos,
    pub anchor: Pos,
    /// Style du prochain texte tapé (gras activé sans sélection…).
    typing: Option<RunStyle>,
    undo: Vec<(RichText, Pos)>,
    redo: Vec<(RichText, Pos)>,
    last_op: Option<Op>,
    /// Étape d'annulation globale déjà créée pour cette session.
    recorded: bool,
    /// Abscisse visée par Haut / Bas (garde la colonne d'une ligne à l'autre).
    goal_x: Option<f32>,
    selecting: bool,
}

impl Editing {
    fn range(&self) -> (Pos, Pos) {
        if self.cursor <= self.anchor {
            (self.cursor, self.anchor)
        } else {
            (self.anchor, self.cursor)
        }
    }

    fn has_selection(&self) -> bool {
        self.cursor != self.anchor
    }
}

/// Largeur d'une nouvelle zone créée d'un clic : jusqu'à la marge de droite.
pub fn default_width(x: f32, page_w: f32) -> f32 {
    (page_w - x - RIGHT_MARGIN).max(60.0)
}

/// Hauteur d'une zone : celle du texte mis en page (une ligne au moins).
pub fn fit_height(text: &RichText, width: f32) -> f32 {
    let style = text.style_at(Pos::default());
    richtext::layout(text, width).height.max(fonts::line_height(style.size))
}

/// Texte et rectangle de la zone en cours de saisie.
fn target(app: &mut App) -> Option<(&mut RichText, &mut Rect, &mut Editing)> {
    let e = app.viewer.editing.as_mut()?;
    let doc = app.doc.as_mut()?;
    match doc.project.pages.get_mut(e.page)?.overlays.get_mut(e.idx)? {
        Overlay::Text { rect, text } => Some((text, rect, e)),
        _ => None,
    }
}

pub fn is_editing(app: &App, page: usize, idx: usize) -> bool {
    app.viewer.editing.as_ref().map(|e| e.page == page && e.idx == idx).unwrap_or(false)
}

/// Commence la saisie dans une zone (curseur à `at`, sinon en fin de texte).
pub fn start(app: &mut App, page: usize, idx: usize, at: Option<Pos>) {
    let Some(Overlay::Text { text, .. }) = app.doc.as_ref().and_then(|d| d.project.pages.get(page)).and_then(|p| p.overlays.get(idx)) else {
        return;
    };
    let cursor = text.clamp(at.unwrap_or_else(|| text.end()));
    app.viewer.select(Some((page, idx)));
    app.viewer.editing =
        Some(Editing { page, idx, cursor, anchor: cursor, typing: None, undo: vec![], redo: vec![], last_op: None, recorded: false, goal_x: None, selecting: false });
}

/// Termine la saisie (une zone restée vide est retirée par l'éditeur).
pub fn stop(app: &mut App) {
    app.viewer.editing = None;
}

/// Modifie le texte : étape d'annulation, puis hauteur de la zone ajustée.
fn modify(app: &mut App, op: Op, f: impl FnOnce(&mut RichText, &mut Editing)) {
    {
        let (Some(doc), Some(e)) = (app.doc.as_mut(), app.viewer.editing.as_mut()) else {
            return;
        };
        if !e.recorded {
            doc.history.record(&doc.project);
            e.recorded = true;
        }
        doc.dirty = true;
    }
    let Some((text, rect, e)) = target(app) else {
        return;
    };
    if e.last_op != Some(Op::Typing) || op != Op::Typing {
        e.undo.push((text.clone(), e.cursor));
        if e.undo.len() > UNDO_LIMIT {
            e.undo.remove(0);
        }
        e.redo.clear();
    }
    e.last_op = Some(op);
    f(text, e);
    rect.h = fit_height(text, rect.w);
    e.goal_x = None;
}

/// Remplace la sélection (ou insère au curseur).
fn type_text(app: &mut App, s: &str) {
    modify(app, Op::Typing, |text, e| {
        let (a, b) = e.range();
        let style = e.typing.unwrap_or_else(|| text.style_at(a));
        let at = text.delete(a, b);
        e.cursor = text.insert(at, s, style);
        e.anchor = e.cursor;
    });
}

/// Texte visé par une commande sur le texte (traduction…) : la sélection en cours de
/// saisie, sinon toute la zone choisie. Le texte lu sert à vérifier, au moment de le
/// remplacer, que rien n'a changé entre-temps.
#[derive(Clone, Debug)]
pub struct TextTarget {
    pub page: usize,
    pub idx: usize,
    pub a: Pos,
    pub b: Pos,
    pub text: String,
}

/// Cible de la zone choisie (`None` : pas de zone de texte, ou sélection / zone vide).
pub fn text_target(app: &App) -> Option<TextTarget> {
    let (page, idx) = app.viewer.selected?;
    let Overlay::Text { text, .. } = app.doc.as_ref()?.project.pages.get(page)?.overlays.get(idx)? else {
        return None;
    };
    let (a, b) = match app.viewer.editing.as_ref().filter(|e| e.page == page && e.idx == idx) {
        Some(e) if e.has_selection() => e.range(),
        // En saisie sans sélection : rien à viser (le bouton reste grisé).
        Some(_) => return None,
        None => (Pos::default(), text.end()),
    };
    let slice = text.slice(a, b);
    (!slice.trim().is_empty()).then_some(TextTarget { page, idx, a, b, text: slice })
}

/// Remplace le texte visé par `s` (style du début de la cible, une étape d'annulation).
/// Renvoie `false` si la zone a changé depuis : rien n'est modifié.
pub fn replace_target(app: &mut App, t: &TextTarget, s: &str) -> bool {
    let still = app
        .doc
        .as_ref()
        .and_then(|d| d.project.pages.get(t.page))
        .and_then(|p| p.overlays.get(t.idx))
        .is_some_and(|o| matches!(o, Overlay::Text { text, .. } if text.clamp(t.a) == t.a && text.clamp(t.b) == t.b && text.slice(t.a, t.b) == t.text));
    if !still {
        return false;
    }
    let editing = is_editing(app, t.page, t.idx);
    let put = |text: &mut RichText| {
        let style = text.style_at(text.right(t.a));
        let at = text.delete(t.a, t.b);
        (at, text.insert(at, s, style))
    };
    if editing {
        // Dans l'éditeur : son historique (Ctrl+Z) ; le texte traduit reste sélectionné.
        modify(app, Op::Other, |text, e| {
            let (a, b) = put(text);
            e.anchor = a;
            e.cursor = b;
        });
    } else {
        app.viewer.select(Some((t.page, t.idx)));
        whole_text(app, |text| {
            put(text);
        });
    }
    true
}

/// Style du texte sélectionné, ou de celui qui sera tapé.
pub fn current_style(app: &App) -> Option<RunStyle> {
    let (pg, oi) = app.viewer.selected?;
    let Overlay::Text { text, .. } = app.doc.as_ref()?.project.pages.get(pg)?.overlays.get(oi)? else {
        return None;
    };
    Some(match app.viewer.editing.as_ref().filter(|e| e.page == pg && e.idx == oi) {
        Some(e) if e.has_selection() => {
            let (a, _) = e.range();
            text.style_at(text.right(a))
        }
        Some(e) => e.typing.unwrap_or_else(|| text.style_at(e.cursor)),
        None => text.style_at(Pos::new(0, 1)),
    })
}

/// Paragraphe du curseur (pour l'alignement et la liste affichés).
fn current_paragraph(app: &App) -> Option<(Align, ListKind)> {
    let (pg, oi) = app.viewer.selected?;
    let Overlay::Text { text, .. } = app.doc.as_ref()?.project.pages.get(pg)?.overlays.get(oi)? else {
        return None;
    };
    let para = app.viewer.editing.as_ref().map(|e| e.cursor.para).unwrap_or(0).min(text.paragraphs.len() - 1);
    Some((text.paragraphs[para].align, text.paragraphs[para].list))
}

/// Applique un style : à la sélection, au prochain texte tapé (sans sélection), ou à
/// toute la zone si elle n'est pas en cours de saisie.
pub fn apply_style(app: &mut App, f: impl Fn(&mut RunStyle)) {
    if app.viewer.editing.is_some() {
        if app.viewer.editing.as_ref().map(|e| e.has_selection()).unwrap_or(false) {
            modify(app, Op::Other, |text, e| {
                let (a, b) = e.range();
                text.apply(a, b, &f);
            });
        } else if let Some((text, _, e)) = target(app) {
            let mut s = e.typing.unwrap_or_else(|| text.style_at(e.cursor));
            f(&mut s);
            e.typing = Some(s);
        }
        return;
    }
    whole_text(app, |text| {
        let end = text.end();
        text.apply(Pos::default(), end, &f);
    });
}

/// Modification de toute la zone sélectionnée (hors saisie), avec annulation globale.
fn whole_text(app: &mut App, f: impl FnOnce(&mut RichText)) {
    let Some((pg, oi)) = app.viewer.selected else {
        return;
    };
    let Some(doc) = app.doc.as_mut() else { return };
    doc.history.record(&doc.project);
    doc.dirty = true;
    if let Some(Overlay::Text { text, rect }) = doc.project.pages.get_mut(pg).and_then(|p| p.overlays.get_mut(oi)) {
        f(text);
        rect.h = fit_height(text, rect.w);
    }
}

pub fn set_align(app: &mut App, align: Align) {
    if app.viewer.editing.is_some() {
        modify(app, Op::Other, |text, e| text.set_align(e.anchor, e.cursor, align));
    } else {
        whole_text(app, |text| {
            let end = text.end();
            text.set_align(Pos::default(), end, align);
        });
    }
}

pub fn toggle_list(app: &mut App, kind: ListKind) {
    if app.viewer.editing.is_some() {
        modify(app, Op::Other, |text, e| text.toggle_list(e.anchor, e.cursor, kind));
    } else {
        whole_text(app, |text| {
            let end = text.end();
            text.toggle_list(Pos::default(), end, kind);
        });
    }
}

/// Barre de style (flottante pendant la saisie, et dans le panneau des propriétés).
pub fn style_bar(app: &mut App, ui: &mut egui::Ui) {
    let Some(style) = current_style(app) else {
        return;
    };
    let (align, list) = current_paragraph(app).unwrap_or((Align::Left, ListKind::None));
    let lang = app.lang.clone();
    let mut s = style;
    let mut changed_family = false;
    let mut size_changed = false;
    let (mut toggles, mut color_changed) = (vec![], false);
    let (mut new_align, mut new_list) = (None, None);
    let target = text_target(app);
    let mut menu = super::translate::Menu::load(app, target.is_some());
    let mut text_task = None;
    ui.horizontal_wrapped(|ui| {
        changed_family = family_select(ui, "rich_family", &lang, &mut s.font.family);
        size_changed = ui.add(egui::DragValue::new(&mut s.size).range(4.0..=144.0).speed(0.2).suffix(" pt")).changed();
        if toggle_icon(ui, style.font.bold, icons::BOLD, &lang.t("props.bold")).clicked() {
            toggles.push(0);
        }
        if toggle_icon(ui, style.font.italic, icons::ITALIC, &lang.t("props.italic")).clicked() {
            toggles.push(1);
        }
        if toggle_icon(ui, style.underline, icons::UNDERLINE, &lang.t("props.underline")).clicked() {
            toggles.push(2);
        }
        color_changed = color_button(ui, &mut s.color, false);
        ui.separator();
        for (a, icon, key) in [
            (Align::Left, icons::ALIGN_LEFT, "props.align_left"),
            (Align::Center, icons::ALIGN_CENTER, "props.align_center"),
            (Align::Right, icons::ALIGN_RIGHT, "props.align_right"),
        ] {
            if toggle_icon(ui, align == a, icon, &lang.t(key)).clicked() {
                new_align = Some(a);
            }
        }
        if toggle_icon(ui, list == ListKind::Bullet, icons::LIST_BULLETS, &lang.t("props.list_bullets")).clicked() {
            new_list = Some(ListKind::Bullet);
        }
        if toggle_icon(ui, list == ListKind::Numbered, icons::LIST_NUMBERS, &lang.t("props.list_numbers")).clicked() {
            new_list = Some(ListKind::Numbered);
        }
        ui.separator();
        text_task = super::translate::menu(ui, &lang, &mut menu);
    });
    menu.store(app);
    // Le résultat s'affiche dans une bulle sous la zone : rien n'est remplacé sans « Remplacer ».
    if let (Some(task), Some(target)) = (text_task, target) {
        let ctx = ui.ctx().clone();
        super::translate::start(app, &ctx, task, super::translate::Source::Box(target));
    }
    // Chaque réglage ne change que sa propre propriété : un mot gras reste gras quand on
    // change la couleur de toute la sélection.
    if changed_family {
        let f = s.font.family;
        apply_style(app, move |x| x.font.family = f);
    }
    if size_changed {
        let v = s.size;
        apply_style(app, move |x| x.size = v);
    }
    if color_changed {
        let c = s.color;
        apply_style(app, move |x| x.color = c);
    }
    for t in toggles {
        match t {
            0 => apply_style(app, move |x| x.font.bold = !style.font.bold),
            1 => apply_style(app, move |x| x.font.italic = !style.font.italic),
            _ => apply_style(app, move |x| x.underline = !style.underline),
        }
    }
    if let Some(a) = new_align {
        set_align(app, a);
    }
    if let Some(k) = new_list {
        toggle_list(app, k);
    }
}

/// Clavier pendant la saisie (Échap la termine).
pub fn keyboard(app: &mut App, ctx: &egui::Context) {
    if app.viewer.editing.is_none() {
        // Saisie terminée : le focus est rendu (les raccourcis globaux reviennent).
        if ctx.memory(|m| m.focused()) == Some(id()) {
            ctx.memory_mut(|m| m.surrender_focus(id()));
        }
        return;
    }
    // Focus gardé par l'éditeur (les raccourcis globaux s'effacent), sauf si un champ de
    // la barre de style (taille…) est en cours de modification.
    let focused = ctx.memory(|m| m.focused());
    if focused.is_some() && focused != Some(id()) {
        return;
    }
    // Le focus doit appartenir à un widget présent à chaque image (sinon la couche
    // d'accessibilité d'egui s'arrête) : un point invisible porte l'identifiant de l'éditeur.
    egui::Area::new(egui::Id::new("rich_focus_anchor")).fixed_pos(egui::pos2(0.0, 0.0)).interactable(false).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(1.0), egui::Sense::hover());
        ui.interact(rect, id(), egui::Sense::click());
    });
    ctx.memory_mut(|m| {
        m.request_focus(id());
        m.set_focus_lock_filter(id(), egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
    });
    let events = ctx.input(|i| i.events.clone());
    for ev in events {
        match ev {
            egui::Event::Text(t) => type_text(app, &t),
            egui::Event::Ime(egui::ImeEvent::Commit(t)) => type_text(app, &t),
            egui::Event::Paste(t) => type_text(app, &t),
            egui::Event::Copy => copy(app, ctx, false),
            egui::Event::Cut => copy(app, ctx, true),
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                if key_pressed(app, key, modifiers) {
                    stop(app);
                    return;
                }
            }
            _ => {}
        }
    }
}

fn copy(app: &mut App, ctx: &egui::Context, cut: bool) {
    let Some((text, _, e)) = target(app) else {
        return;
    };
    if !e.has_selection() {
        return;
    }
    let (a, b) = e.range();
    ctx.copy_text(text.slice(a, b));
    if cut {
        modify(app, Op::Other, |text, e| {
            let (a, b) = e.range();
            e.cursor = text.delete(a, b);
            e.anchor = e.cursor;
        });
    }
}

/// Touche spéciale ; renvoie `true` pour Échap (fin de la saisie).
fn key_pressed(app: &mut App, key: egui::Key, m: egui::Modifiers) -> bool {
    use egui::Key;
    match key {
        Key::Escape => return true,
        Key::Backspace | Key::Delete => modify(app, Op::Other, |text, e| {
            let (a, b) = e.range();
            e.cursor = if a != b {
                text.delete(a, b)
            } else if key == Key::Backspace {
                text.backspace(e.cursor)
            } else {
                text.delete_forward(e.cursor)
            };
            e.anchor = e.cursor;
        }),
        Key::Enter => modify(app, Op::Other, |text, e| {
            let (a, b) = e.range();
            let at = text.delete(a, b);
            // Entrée dans un élément de liste vide : fin de la liste (comme un traitement de texte).
            let p = &text.paragraphs[at.para];
            e.cursor = if p.list != ListKind::None && p.len() == 0 {
                text.paragraphs[at.para].list = ListKind::None;
                at
            } else {
                text.split(at)
            };
            e.anchor = e.cursor;
        }),
        Key::Tab => type_text(app, "    "),
        Key::A if m.command => {
            if let Some((text, _, e)) = target(app) {
                e.anchor = Pos::default();
                e.cursor = text.end();
            }
        }
        Key::B if m.command => {
            let bold = current_style(app).map(|s| s.font.bold).unwrap_or(false);
            apply_style(app, move |s| s.font.bold = !bold);
        }
        Key::I if m.command => {
            let it = current_style(app).map(|s| s.font.italic).unwrap_or(false);
            apply_style(app, move |s| s.font.italic = !it);
        }
        Key::U if m.command => {
            let u = current_style(app).map(|s| s.underline).unwrap_or(false);
            apply_style(app, move |s| s.underline = !u);
        }
        Key::Z if m.command && !m.shift => undo(app, false),
        Key::Y if m.command => undo(app, true),
        Key::Z if m.command && m.shift => undo(app, true),
        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End => move_cursor(app, key, m),
        _ => {}
    }
    false
}

fn undo(app: &mut App, redo: bool) {
    let Some((text, rect, e)) = target(app) else {
        return;
    };
    let (from, to) = if redo { (&mut e.redo, &mut e.undo) } else { (&mut e.undo, &mut e.redo) };
    if let Some((t, c)) = from.pop() {
        to.push((text.clone(), e.cursor));
        *text = t;
        e.cursor = text.clamp(c);
        e.anchor = e.cursor;
        e.last_op = None;
        rect.h = fit_height(text, rect.w);
    }
}

fn move_cursor(app: &mut App, key: egui::Key, m: egui::Modifiers) {
    use egui::Key;
    let Some((text, rect, e)) = target(app) else {
        return;
    };
    let layout = richtext::layout(text, rect.w);
    // Sans Maj, une flèche sur une sélection va à son bord.
    if !m.shift && e.has_selection() && matches!(key, Key::ArrowLeft | Key::ArrowRight) {
        let (a, b) = e.range();
        e.cursor = if key == Key::ArrowLeft { a } else { b };
        e.anchor = e.cursor;
        return;
    }
    let line = layout.line_of(e.cursor);
    let (x, _, _) = layout.caret(e.cursor);
    let next = match key {
        Key::ArrowLeft => text.left(e.cursor),
        Key::ArrowRight => text.right(e.cursor),
        Key::ArrowUp | Key::ArrowDown => {
            let goal = *e.goal_x.get_or_insert(x);
            let target_line = if key == Key::ArrowUp { line.checked_sub(1) } else { Some(line + 1).filter(|l| *l < layout.lines.len()) };
            match target_line {
                Some(l) => layout.hit_line(l, goal),
                None if key == Key::ArrowUp => Pos::default(),
                None => text.end(),
            }
        }
        Key::Home => {
            let l = &layout.lines[line];
            Pos::new(l.para, l.start)
        }
        _ => {
            let l = &layout.lines[line];
            Pos::new(l.para, l.end)
        }
    };
    if !matches!(key, Key::ArrowUp | Key::ArrowDown) {
        e.goal_x = None;
    }
    e.cursor = next;
    if !m.shift {
        e.anchor = next;
    }
    e.last_op = None;
}

/// Souris dans la zone en cours de saisie : place le curseur, sélectionne (glisser,
/// Maj+clic, double-clic = mot). Renvoie `true` si l'évènement est pour l'éditeur.
pub fn pointer(app: &mut App, ui: &egui::Ui, page: usize, geom: PageGeom, resp: &egui::Response) -> bool {
    let Some(e) = app.viewer.editing.as_ref().filter(|e| e.page == page) else {
        return false;
    };
    let idx = e.idx;
    let Some(Overlay::Text { rect, .. }) = app.doc.as_ref().and_then(|d| d.project.pages.get(page)).and_then(|p| p.overlays.get(idx)) else {
        return false;
    };
    let r = *rect;
    let (pressed, down, double, shift) =
        ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.button_double_clicked(egui::PointerButton::Primary), i.modifiers.shift));
    let Some(pos) = ui.input(|i| i.pointer.interact_pos()) else {
        return false;
    };
    let screen = geom.rect(r).expand(4.0);
    let inside = screen.contains(pos);
    let selecting = app.viewer.editing.as_ref().map(|e| e.selecting).unwrap_or(false);
    if !inside && !selecting {
        // Clic hors de la zone : fin de la saisie, le clic sert ensuite normalement.
        if pressed && resp.hovered() {
            stop(app);
        }
        return false;
    }
    let p = geom.to_page(pos);
    let Some((text, rect, e)) = target(app) else {
        return false;
    };
    let layout = richtext::layout(text, rect.w);
    let at = layout.hit(p.0 - rect.x, p.1 - rect.y);
    if double && inside {
        let (a, b) = text.word_at(at);
        e.anchor = a;
        e.cursor = b;
        e.selecting = false;
    } else if pressed && inside {
        e.cursor = at;
        if !shift {
            e.anchor = at;
        }
        e.selecting = true;
        e.goal_x = None;
        e.last_op = None;
    } else if down && e.selecting {
        e.cursor = at;
    } else if !down {
        e.selecting = false;
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    true
}

/// Sélection, curseur clignotant et cadre de la zone en cours de saisie.
pub fn paint(app: &App, ui: &egui::Ui, page: usize, geom: PageGeom) {
    let Some(e) = app.viewer.editing.as_ref().filter(|e| e.page == page) else {
        return;
    };
    let Some(Overlay::Text { rect, text }) = app.doc.as_ref().and_then(|d| d.project.pages.get(page)).and_then(|p| p.overlays.get(e.idx)) else {
        return;
    };
    let painter = ui.painter();
    let layout = richtext::layout(text, rect.w);
    let s = geom.scale;
    for (x, y, w, h) in layout.selection(e.anchor, e.cursor) {
        let r = geom.rect(Rect::new(rect.x + x, rect.y + y, w, h));
        painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(56, 189, 248, 70));
    }
    if text.is_empty() {
        let style = text.style_at(Pos::default());
        let font = egui::FontId::new(style.size * s, style.font.egui_family());
        painter.text(geom.to_screen((rect.x, rect.y)), egui::Align2::LEFT_TOP, app.lang.t("viewer.new_text"), font, Color32::from_gray(160));
    }
    let blink = (ui.input(|i| i.time) * 1.6) % 2.0 < 1.3;
    if blink && !e.has_selection() {
        let (x, top, h) = layout.caret(e.cursor);
        let a = geom.to_screen((rect.x + x, rect.y + top));
        let b = geom.to_screen((rect.x + x, rect.y + top + h));
        painter.line_segment([a, b], egui::Stroke::new(1.5, Color32::BLACK));
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(350));
    let frame = geom.rect(*rect).expand(3.0);
    painter.rect_stroke(frame, 2.0, egui::Stroke::new(1.0, tk::ACCENT_TEAL), egui::StrokeKind::Outside);
}

/// Barre de style flottante, au-dessus de la zone en cours de saisie.
pub fn floating_bar(app: &mut App, ctx: &egui::Context, page: usize, geom: PageGeom) {
    let Some(e) = app.viewer.editing.as_ref().filter(|e| e.page == page) else {
        return;
    };
    let Some(Overlay::Text { rect, .. }) = app.doc.as_ref().and_then(|d| d.project.pages.get(page)).and_then(|p| p.overlays.get(e.idx)) else {
        return;
    };
    let r = geom.rect(*rect);
    // Au-dessus de la zone (posée par son bord bas, elle ne recouvre jamais le texte) ;
    // en dessous s'il n'y a pas la place en haut de l'écran.
    let room_above = r.top() - ctx.screen_rect().top() > 160.0;
    let (pos, pivot) = if room_above { (r.left_top() - Vec2::new(0.0, 10.0), egui::Align2::LEFT_BOTTOM) } else { (r.left_bottom() + Vec2::new(0.0, 10.0), egui::Align2::LEFT_TOP) };
    // Plan « Middle » : devant la page, derrière ses propres menus (polices, langues).
    egui::Area::new(egui::Id::new("rich_bar")).order(egui::Order::Middle).pivot(pivot).fixed_pos(pos).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).inner_margin(rusty_ui::theme::margin(tk::SPACE_2)).show(ui, |ui| {
            ui.set_max_width(900.0);
            style_bar(app, ui);
        });
    });
}
