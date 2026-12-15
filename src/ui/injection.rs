//! Outil « Injections de prompt » : analyse du document à la demande, jamais d'elle-même.
//!
//! Étapes, sans bloquer l'affichage :
//! 1. le moteur rassemble les textes de chaque fichier du document (texte des pages avec
//!    la raison pour laquelle il serait caché, propriétés, annotations, signets) ;
//! 2. les images assez grandes sont lues par OCR, normalement puis avec le contraste
//!    renforcé (un texte très pâle, invisible à l'œil, n'apparaît que dans la seconde) ;
//! 3. `crate::injection::analyze` classe les trouvailles, montrées dans une fenêtre ;
//!    « Voir » amène à la page et entoure l'endroit.

use super::viewer::Hit;
use crate::app::App;
use crate::engine::{Collected, ImageRef, Reply};
use crate::injection::{self, Finding, Origin, Reason, Severity, Snippet};
use crate::model::{PageSource, SourceId};
use crate::ocr;
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text};
use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver};

/// Images lues au plus (un document de centaines de photos reste analysable).
const MAX_IMAGES: usize = 200;
/// Plus petit côté (pixels) d'une image qui peut porter du texte lisible.
const MIN_IMAGE_SIDE: u32 = 48;

/// Extrait et le fichier d'où il vient.
type Sourced = (SourceId, Snippet);

enum Stage {
    /// Collecte des textes, fichier par fichier.
    Collect(VecDeque<SourceId>, Option<(SourceId, Reply<Collected>)>),
    /// Lecture des images (PNG) une par une auprès du moteur.
    Images(VecDeque<(SourceId, ImageRef)>, Option<(SourceId, ImageRef, Reply<Vec<u8>>)>),
    /// OCR des images, dans un fil à part.
    Ocr(Receiver<Vec<Sourced>>),
}

struct Run {
    stage: Stage,
    snippets: Vec<Sourced>,
    images: Vec<(SourceId, ImageRef)>,
    pngs: Vec<(SourceId, ImageRef, Vec<u8>)>,
}

/// Résultat affiché : trouvailles avec leur extrait et la page du document (si connue).
pub struct Report {
    pub findings: Vec<(Finding, Snippet, Option<usize>)>,
    pub images: usize,
    pub ocr: bool,
}

#[derive(Default)]
pub struct InjectionState {
    pub open: bool,
    run: Option<Run>,
    report: Option<Report>,
}

/// Lance l'analyse du document affiché (bouton de la barre de la visionneuse).
pub fn start(app: &mut App) {
    let Some(doc) = app.doc.as_ref() else { return };
    let mut sources = VecDeque::new();
    for p in &doc.project.pages {
        if let PageSource::Pdf { src, .. } = p.source {
            if !sources.contains(&src) {
                sources.push_back(src);
            }
        }
    }
    let st = &mut app.injection;
    st.open = true;
    st.report = None;
    st.run = Some(Run { stage: Stage::Collect(sources, None), snippets: vec![], images: vec![], pngs: vec![] });
}

/// Avance l'analyse en cours (une étape au plus par appel).
pub fn poll(app: &mut App, ctx: &egui::Context) {
    let Some(mut run) = app.injection.run.take() else { return };
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
    let next = match run.stage {
        Stage::Collect(mut queue, current) => match current {
            None => match queue.pop_front() {
                Some(src) => Stage::Collect(queue, Some((src, app.engine.collect_text(src)))),
                None => {
                    // Images : les plus grandes d'abord, nombre borné.
                    let mut images = std::mem::take(&mut run.images);
                    images.sort_by(|a, b| (b.1.rect[2] * b.1.rect[3]).total_cmp(&(a.1.rect[2] * a.1.rect[3])));
                    images.truncate(MAX_IMAGES);
                    Stage::Images(images.into(), None)
                }
            },
            Some((src, rx)) => match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => Stage::Collect(queue, Some((src, rx))),
                Err(_) | Ok(Err(_)) => Stage::Collect(queue, None),
                Ok(Ok(c)) => {
                    run.snippets.extend(c.snippets.into_iter().map(|s| (src, s)));
                    run.images.extend(c.images.into_iter().map(|i| (src, i)));
                    Stage::Collect(queue, None)
                }
            },
        },
        Stage::Images(mut queue, current) => match current {
            None => match queue.pop_front() {
                Some((src, img)) => {
                    let rx = app.engine.content_image(src, img.page, img.object);
                    Stage::Images(queue, Some((src, img, rx)))
                }
                None if run.pngs.is_empty() || !ocr::available() => {
                    finish(app, run.snippets, run.pngs.len());
                    return;
                }
                None => {
                    let pngs = std::mem::take(&mut run.pngs);
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(read_images(pngs));
                    });
                    Stage::Ocr(rx)
                }
            },
            Some((src, img, rx)) => match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => Stage::Images(queue, Some((src, img, rx))),
                Err(_) | Ok(Err(_)) => Stage::Images(queue, None),
                Ok(Ok(png)) => {
                    run.pngs.push((src, img, png));
                    Stage::Images(queue, None)
                }
            },
        },
        Stage::Ocr(rx) => match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => Stage::Ocr(rx),
            Err(_) => {
                finish(app, run.snippets, 0);
                return;
            }
            Ok(found) => {
                let n = run.images.len().max(found.len());
                run.snippets.extend(found);
                finish(app, run.snippets, n);
                return;
            }
        },
    };
    run.stage = next;
    app.injection.run = Some(run);
}

/// Lit le texte des images : lecture normale, puis contraste renforcé ; les mots qui
/// n'apparaissent qu'à la seconde lecture sont un texte très pâle (caché à l'œil).
pub(crate) fn read_images(pngs: Vec<(SourceId, ImageRef, Vec<u8>)>) -> Vec<Sourced> {
    let max = ocr::max_dimension();
    let mut out = Vec::new();
    for (src, img, png) in pngs {
        let Ok(decoded) = image::load_from_memory(&png) else { continue };
        if decoded.width().min(decoded.height()) < MIN_IMAGE_SIDE {
            continue;
        }
        let decoded = if decoded.width().max(decoded.height()) > max { decoded.resize(max, max, image::imageops::FilterType::Triangle) } else { decoded };
        let rgba = decoded.to_rgba8();
        let text_of = |lines: Vec<ocr::Line>| lines.iter().map(|l| l.text()).collect::<Vec<_>>().join("\n");
        let normal = ocr::recognize(&rgba).map(text_of).unwrap_or_default();
        let strong = ocr::recognize(&ocr::stretch_contrast(&rgba)).map(text_of).unwrap_or_default();
        let seen: HashSet<String> = normal.split_whitespace().map(injection::normalize).collect();
        let faint: Vec<&str> = strong.split_whitespace().filter(|w| !seen.contains(&injection::normalize(w))).collect();
        let snip = |origin: Origin, text: String| (src, Snippet { page: Some(img.page), origin, text, rect: Some(img.rect) });
        if !normal.trim().is_empty() {
            out.push(snip(Origin::Image, normal));
        }
        // Quelques mots isolés en plus sont du bruit de lecture ; une phrase, un message.
        if faint.len() >= 3 {
            out.push(snip(Origin::FaintImage, faint.join(" ")));
        }
    }
    out
}

/// Analyse terminée : trouvailles rattachées aux pages du document.
fn finish(app: &mut App, snippets: Vec<Sourced>, images: usize) {
    let plain: Vec<Snippet> = snippets.iter().map(|(_, s)| s.clone()).collect();
    let findings = injection::analyze(&plain);
    let pages = app.doc.as_ref().map(|d| d.project.pages.clone()).unwrap_or_default();
    let page_of = |src: SourceId, index: Option<u16>| {
        let index = index?;
        pages.iter().position(|p| p.source == PageSource::Pdf { src, index })
    };
    let findings = findings
        .into_iter()
        .map(|f| {
            let (src, s) = &snippets[f.snippet];
            let page = page_of(*src, s.page);
            (f, s.clone(), page)
        })
        .collect();
    app.injection.report = Some(Report { findings, images, ocr: ocr::available() });
}

/// Ligne de la fenêtre de résultat, préparée avant l'affichage.
struct Row {
    severity: Severity,
    place: String,
    excerpt: String,
    why: String,
    page: Option<usize>,
    rect: Option<[f32; 4]>,
}

fn severity_color(s: Severity) -> egui::Color32 {
    match s {
        Severity::High => tk::DANGER,
        Severity::Medium => tk::WARNING,
        Severity::Low => tk::TEXT_SECONDARY,
    }
}

/// Raison en clair.
fn reason_text(app: &App, r: &Reason) -> String {
    let l = &app.lang;
    match r {
        Reason::Phrase(p) => l.tf("injection.reason_phrase", &[("text", p)]),
        Reason::Token(t) => l.tf("injection.reason_token", &[("text", t)]),
        Reason::AiMention(m) => l.tf("injection.reason_ai", &[("text", m)]),
        Reason::InvisibleChars(n) => l.tf("injection.reason_invisible", &[("count", &n.to_string())]),
        Reason::ConcealedText => l.t("injection.reason_concealed"),
    }
}

/// Fenêtre de l'analyse : avancement, puis résultat.
pub fn window(app: &mut App, ctx: &egui::Context) {
    if !app.injection.open {
        return;
    }
    let lang = app.lang.clone();
    let mut open = true;
    let mut show: Option<(usize, Option<[f32; 4]>)> = None;
    let mut again = false;
    let running = app.injection.run.as_ref().map(|r| match r.stage {
        Stage::Collect(..) => lang.t("injection.step_text"),
        Stage::Images(ref q, _) => lang.tf("injection.step_images", &[("count", &(q.len() + 1).to_string())]),
        Stage::Ocr(_) => lang.t("injection.step_ocr"),
    });
    let rows: Vec<Row> = app
        .injection
        .report
        .as_ref()
        .map(|rep| {
            rep.findings
                .iter()
                .map(|(f, s, page)| {
                    let mut place = lang.t(s.origin.key());
                    if let Origin::Metadata(field) = &s.origin {
                        place = format!("{place} ({field})");
                    }
                    if let Some(p) = page {
                        place = format!("{} {} · {place}", lang.t("injection.page"), p + 1);
                    }
                    let why = f.reasons.iter().map(|r| reason_text(app, r)).collect::<Vec<_>>().join(" · ");
                    Row { severity: f.severity, place, excerpt: f.excerpt.clone(), why, page: *page, rect: s.rect }
                })
                .collect()
        })
        .unwrap_or_default();
    let summary = app.injection.report.as_ref().map(|rep| {
        let mut s = if rep.findings.is_empty() { lang.t("injection.none") } else { lang.tf("injection.found", &[("count", &rep.findings.len().to_string())]) };
        if !rep.ocr {
            s = format!("{s} {}", lang.t("injection.no_ocr"));
        } else if rep.images > 0 {
            s = format!("{s} {}", lang.tf("injection.images_read", &[("count", &rep.images.to_string())]));
        }
        s
    });
    ui_kit::dialog(
        ctx,
        "injection",
        ui_kit::icons::phosphor::SHIELD_WARNING,
        &lang.t("injection.title"),
        &mut open,
        |ui| {
            ui.set_max_width(560.0);
            ui.label(Text::Caption.rich(lang.t("injection.intro")).color(tk::TEXT_SECONDARY));
            ui.add_space(tk::SPACE_2);
            if let Some(step) = &running {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(Text::Body.rich(step).color(tk::TEXT_PRIMARY));
                });
                return;
            }
            if let Some(s) = &summary {
                ui.label(Text::Body.rich(s).color(tk::TEXT_PRIMARY));
            }
            let max_h = ui.ctx().screen_rect().height() * 0.55;
            egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
                for Row { severity: sev, place, excerpt, why, page, rect } in &rows {
                    egui::Frame::new().stroke(egui::Stroke::new(1.0, tk::BORDER)).inner_margin(egui::Margin::same(8)).corner_radius(ui_kit::theme::radius(tk::RADIUS_LG)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(Text::Label.rich(lang.t(sev.key())).color(severity_color(*sev)).strong());
                            ui.label(Text::Label.rich(place).color(tk::TEXT_SECONDARY));
                            if let Some(p) = page {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui_kit::button(ui, &lang.t("injection.show"), ButtonKind::Quiet).clicked() {
                                        show = Some((*p, *rect));
                                    }
                                });
                            }
                        });
                        ui.label(Text::Body.rich(format!("« {excerpt} »")).color(tk::TEXT_PRIMARY));
                        ui.label(Text::Caption.rich(why).color(tk::TEXT_SECONDARY));
                    });
                    ui.add_space(tk::SPACE_1);
                }
            });
        },
        |ui| {
            if running.is_none() && ui_kit::button(ui, &lang.t("injection.again"), ButtonKind::Secondary).clicked() {
                again = true;
            }
        },
    );
    if let Some((page, rect)) = show {
        app.viewer.hits = vec![Hit { page, rects: rect.into_iter().collect() }];
        app.viewer.hit = 0;
        app.viewer.scroll_to = Some(page);
        app.viewer.current = page;
        open = false;
    }
    if again {
        start(app);
        return;
    }
    if !open {
        app.injection.open = false;
        // Fermée pendant l'analyse : elle s'arrête.
        app.injection.run = None;
    }
}
