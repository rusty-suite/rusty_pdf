//! Reconnaissance du texte des pages numérisées, en arrière-plan.
//!
//! À l'ouverture d'un PDF, chaque page est examinée par le moteur (`scan_page`). Une page
//! numérisée sans texte est rendue en haute définition, lue par l'OCR (fil à part), puis
//! reçoit sa couche de texte invisible (solution « A » : affichage inchangé, texte
//! sélectionnable, cherchable, traduisible). Les pages sont traitées une par une, sans
//! jamais bloquer l'affichage.
//!
//! Passer en mode « Modifier le contenu » sur un document numérisé demande d'abord une
//! confirmation (la mise en forme peut changer) ; acceptée, chaque ligne devient une
//! pièce de la couleur du papier et un texte modifiable (solution « B », `ocr_edit`).

use crate::app::{App, Confirm};
use crate::engine::{PageScan, Rendered, Reply};
use crate::model::{PageSource, SourceId, SourceInfo};
use crate::ocr;
use crate::ocr_edit::{self, ColoredLine};
use crate::geometry::Rotation;
use rusty_ui::Tone;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver};

/// Page d'un fichier source, telle que le moteur la connaît.
pub type PageKey = (SourceId, u16);

/// Résolution de lecture (points par pouce) : 300 ppp, celle d'une numérisation courante.
const OCR_DPI: f32 = 300.0;

/// Ce que l'on veut d'une page examinée.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Purpose {
    /// Examiner, et poser la couche invisible si la page est numérisée sans texte.
    Layer,
    /// Examiner seulement (reconnaissance automatique désactivée ou indisponible).
    ScanOnly,
    /// Lire les lignes sans rien poser (page qui a déjà une couche, à convertir).
    LinesOnly,
}

enum Step {
    Scan(Reply<PageScan>),
    Render(PageScan, Reply<Rendered>),
    Recognize(PageScan, Receiver<Result<Vec<ColoredLine>, String>>),
    Layer(PageScan, Vec<ColoredLine>, Reply<Vec<u32>>),
}

struct Running {
    key: PageKey,
    purpose: Purpose,
    step: Step,
}

/// Page numérisée connue : son examen et, une fois lues, ses lignes.
#[derive(Clone, Debug)]
pub struct Scanned {
    pub scan: PageScan,
    pub lines: Option<Vec<ColoredLine>>,
}

#[derive(Default)]
pub struct OcrState {
    queue: VecDeque<(PageKey, Purpose)>,
    job: Option<Running>,
    /// Pages numérisées (avec ou sans couche de texte).
    pub pages: HashMap<PageKey, Scanned>,
    /// Pages (identifiant `PageRef::uid`) déjà rendues modifiables.
    converted: HashSet<u64>,
    /// Conversion acceptée, en attente des lignes de ces pages.
    converting: Option<Vec<PageKey>>,
    /// Avancement de la file en cours : pages traitées, pages à traiter, pages reconnues.
    done: usize,
    total: usize,
    recognized: usize,
    /// « OCR indisponible » déjà signalé (une fois par session).
    warned: bool,
}

impl OcrState {
    /// Avancement à afficher (pages traitées, total) pendant une reconnaissance.
    pub fn progress(&self) -> Option<(usize, usize)> {
        (self.job.is_some() || !self.queue.is_empty()).then_some((self.done, self.total))
    }
}

/// Nouveau fichier ouvert : ses pages sont mises en file d'examen.
pub fn enqueue_source(app: &mut App, info: &SourceInfo) {
    let purpose = if app.settings.ocr_auto { Purpose::Layer } else { Purpose::ScanOnly };
    let st = &mut app.ocr;
    for index in 0..info.pages.len() {
        st.queue.push_back(((info.id, index as u16), purpose));
    }
    st.total += info.pages.len();
}

/// Fichier fermé : ses pages sont oubliées.
pub fn forget(app: &mut App, src: SourceId) {
    let st = &mut app.ocr;
    st.queue.retain(|(k, _)| k.0 != src);
    st.pages.retain(|k, _| k.0 != src);
    if st.job.as_ref().is_some_and(|j| j.key.0 == src) {
        st.job = None;
    }
}

/// Largeur de rendu pour l'OCR : 300 ppp, sans dépasser la taille admise par le moteur.
fn ocr_width(app: &App, key: PageKey) -> u32 {
    let (w, h) = app.sources.iter().find(|s| s.id == key.0).and_then(|s| s.pages.get(key.1 as usize).copied()).unwrap_or((595.0, 842.0));
    let max = ocr::max_dimension() as f32;
    let k = (OCR_DPI / 72.0).min(max / w.max(1.0)).min(max / h.max(1.0));
    (w * k).round().max(16.0) as u32
}

/// Avance la file : une étape au plus par appel, rien de bloquant.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    if app.ocr.job.is_none() {
        match app.ocr.queue.pop_front() {
            Some((key, purpose)) => {
                let rx = app.engine.scan_page(key.0, key.1);
                app.ocr.job = Some(Running { key, purpose, step: Step::Scan(rx) });
            }
            None => {
                finish_queue(app);
                return;
            }
        }
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
    let Some(job) = app.ocr.job.take() else { return };
    let Running { key, purpose, step } = job;
    let next = match step {
        Step::Scan(rx) => match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => Some(Step::Scan(rx)),
            Err(_) | Ok(Err(_)) => None,
            Ok(Ok(scan)) => on_scan(app, key, purpose, scan),
        },
        Step::Render(scan, rx) => match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => Some(Step::Render(scan, rx)),
            Err(_) | Ok(Err(_)) => None,
            Ok(Ok(page)) => {
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let image = ocr::from_color_image(&page.image);
                    let r = ocr::recognize(&image).map(|lines| lines.into_iter().map(|line| ColoredLine { colors: ocr::line_colors(&image, line.rect()), line }).collect());
                    let _ = tx.send(r);
                });
                Some(Step::Recognize(scan, rx))
            }
        },
        Step::Recognize(scan, rx) => match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => Some(Step::Recognize(scan, rx)),
            Err(_) => None,
            Ok(Err(e)) => {
                unavailable(app, &e);
                None
            }
            Ok(Ok(lines)) => {
                if purpose == Purpose::Layer && scan.needs_ocr() && !lines.is_empty() {
                    let plain = lines.iter().map(|l| l.line.clone()).collect();
                    let rx = app.engine.add_text_layer(key.0, key.1, plain);
                    Some(Step::Layer(scan, lines, rx))
                } else {
                    app.ocr.pages.insert(key, Scanned { scan, lines: Some(lines) });
                    None
                }
            }
        },
        Step::Layer(mut scan, lines, rx) => match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => Some(Step::Layer(scan, lines, rx)),
            Err(_) | Ok(Err(_)) => None,
            Ok(Ok(ids)) => {
                scan.invisible_objects.extend(ids);
                app.ocr.pages.insert(key, Scanned { scan, lines: Some(lines) });
                app.ocr.recognized += 1;
                // Le texte de la page a changé : il est relu à la prochaine sélection.
                app.viewer.text.forget_page(key);
                None
            }
        },
    };
    match next {
        Some(step) => app.ocr.job = Some(Running { key, purpose, step }),
        None => {
            if purpose != Purpose::LinesOnly {
                app.ocr.done += 1;
            }
            try_convert(app);
        }
    }
}

/// Page examinée : numérisée ou non, et suite à donner.
fn on_scan(app: &mut App, key: PageKey, purpose: Purpose, scan: PageScan) -> Option<Step> {
    let scanned = scan.needs_ocr() || scan.has_text_layer();
    if !scanned {
        return None;
    }
    let read = match purpose {
        Purpose::Layer => scan.needs_ocr(),
        Purpose::LinesOnly => true,
        Purpose::ScanOnly => false,
    };
    app.ocr.pages.entry(key).or_insert(Scanned { scan: scan.clone(), lines: None });
    if !read {
        return None;
    }
    if !ocr::available() {
        unavailable(app, ocr::UNAVAILABLE);
        return None;
    }
    let width = ocr_width(app, key);
    Some(Step::Render(scan, app.engine.render(key.0, key.1, width, Rotation::R0, vec![])))
}

/// Signale une seule fois que la reconnaissance ne peut pas se faire.
fn unavailable(app: &mut App, e: &str) {
    if app.ocr.warned {
        return;
    }
    app.ocr.warned = true;
    let text = if e == ocr::UNAVAILABLE { app.lang.t("ocr.unavailable_text") } else { e.to_string() };
    app.toasts.push(Tone::Warning, app.lang.t("ocr.unavailable"), text);
}

/// File vide : bilan, puis compteurs remis à zéro.
fn finish_queue(app: &mut App) {
    let st = &mut app.ocr;
    if st.total == 0 {
        return;
    }
    let n = st.recognized;
    st.done = 0;
    st.total = 0;
    st.recognized = 0;
    if n > 0 {
        let text = app.lang.tf("ocr.done_text", &[("count", &n.to_string())]);
        app.toasts.push(Tone::Success, app.lang.t("ocr.done"), text);
    }
}

/// Pages numérisées du document affiché, pas encore rendues modifiables.
fn pending_pages(app: &App) -> Vec<PageKey> {
    let Some(doc) = app.doc.as_ref() else { return vec![] };
    let mut keys = Vec::new();
    for p in &doc.project.pages {
        if let PageSource::Pdf { src, index } = p.source {
            let k = (src, index);
            if app.ocr.pages.contains_key(&k) && !app.ocr.converted.contains(&p.uid) && !keys.contains(&k) {
                keys.push(k);
            }
        }
    }
    keys
}

/// Passage en mode « Modifier le contenu » : `true` si une confirmation est demandée
/// (document numérisé), le mode n'étant alors activé qu'après l'accord.
pub fn ask_before_edit(app: &mut App) -> bool {
    if pending_pages(app).is_empty() {
        return false;
    }
    app.confirm = Some(Confirm::ScannedEdit);
    true
}

/// Conversion acceptée : lignes lues au besoin, puis pages converties.
pub fn accept_conversion(app: &mut App) {
    let keys = pending_pages(app);
    if keys.iter().any(|k| app.ocr.pages.get(k).is_some_and(|s| s.lines.is_none())) && !ocr::available() {
        unavailable(app, ocr::UNAVAILABLE);
        return;
    }
    // Pages sans lignes : lues en priorité (sans couche ajoutée si elles en ont une).
    for k in keys.iter().rev() {
        let needs = app.ocr.pages.get(k).is_some_and(|s| s.lines.is_none());
        let running = app.ocr.job.as_ref().is_some_and(|j| j.key == *k && j.purpose == Purpose::Layer);
        if needs && !running {
            app.ocr.queue.retain(|(q, _)| q != k);
            app.ocr.queue.push_front((*k, Purpose::LinesOnly));
        }
    }
    app.ocr.converting = Some(keys);
    try_convert(app);
}

/// Conversion en attente : appliquée dès que toutes ses pages ont leurs lignes.
fn try_convert(app: &mut App) {
    let Some(keys) = app.ocr.converting.clone() else { return };
    let ready = keys.iter().all(|k| app.ocr.pages.get(k).is_none_or(|s| s.lines.is_some()));
    if !ready {
        return;
    }
    app.ocr.converting = None;
    let Some(doc) = app.doc.as_mut() else { return };
    // Pages concernées : même fichier, ni tournées ni remises à un autre format (les
    // positions lues sont celles de la page d'origine).
    let targets: Vec<usize> = doc
        .project
        .pages
        .iter()
        .enumerate()
        .filter(|(_, p)| match p.source {
            PageSource::Pdf { src, index } => keys.contains(&(src, index)) && p.rotation == Rotation::R0 && p.size.is_none() && !app.ocr.converted.contains(&p.uid),
            PageSource::Blank => false,
        })
        .map(|(i, _)| i)
        .collect();
    let mut count = 0;
    if !targets.is_empty() {
        let project = doc.edit();
        for i in targets {
            let page = &mut project.pages[i];
            let PageSource::Pdf { src, index } = page.source else { continue };
            let Some(scanned) = app.ocr.pages.get(&(src, index)) else { continue };
            let Some(size) = app.sources.iter().find(|s| s.id == src).and_then(|s| s.pages.get(index as usize).copied()) else { continue };
            page.overlays.extend(ocr_edit::overlays_for(scanned.lines.as_deref().unwrap_or_default(), size));
            // Couche invisible retirée : le texte n'existe plus qu'une fois, modifiable.
            for id in &scanned.scan.invisible_objects {
                if !page.hidden.contains(id) {
                    page.hidden.push(*id);
                }
            }
            app.ocr.converted.insert(page.uid);
            count += 1;
        }
    }
    if count > 0 {
        let text = app.lang.tf("ocr.converted_text", &[("count", &count.to_string())]);
        app.toasts.push(Tone::Success, app.lang.t("ocr.converted"), text);
    }
    super::viewer::set_tool(app, super::viewer::Tool::EditContent);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_only_while_busy() {
        let mut st = OcrState::default();
        assert_eq!(st.progress(), None);
        st.queue.push_back(((1, 0), Purpose::Layer));
        st.total = 1;
        assert_eq!(st.progress(), Some((0, 1)));
    }
}
