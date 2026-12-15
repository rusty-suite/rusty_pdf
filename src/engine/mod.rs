//! Moteur PDF : un fil dédié possède PDFium et tous les documents ouverts.
//!
//! PDFium n'est pas fait pour être appelé de plusieurs fils à la fois ; plutôt que de
//! verrouiller, l'interface envoie des demandes (`Job`) et lit les réponses sur un canal
//! (`Reply`) sans jamais bloquer l'affichage. Les demandes sont traitées dans l'ordre.

mod compose;
mod content;
mod draw;
mod injection_scan;
mod library;
mod ocr_layer;
mod text;

pub use compose::{stamp_preview, write_atomic};
pub use content::{ContentItem, ContentKind};
pub use library::BUILD as PDFIUM_BUILD;
pub use injection_scan::{Collected, ImageRef};
pub use ocr_layer::PageScan;
pub use text::TextChar;

use crate::convert::ConvertOptions;
use crate::model::{Project, SourceId, SourceInfo};
use crate::stamp::StampOptions;
use pdfium_render::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

/// Erreur renvoyée à l'interface.
#[derive(Clone, Debug, PartialEq)]
pub enum EngineError {
    /// Le document est protégé par un mot de passe (ou le mot de passe est faux).
    Password,
    /// Clé de langue connue (`office_missing`, `unsupported`) ou message technique.
    Failed(String),
}

impl EngineError {
    fn from_pdfium(e: PdfiumError) -> EngineError {
        match e {
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => EngineError::Password,
            other => EngineError::Failed(other.to_string()),
        }
    }
}

impl From<String> for EngineError {
    fn from(s: String) -> Self {
        EngineError::Failed(s)
    }
}

pub type Reply<T> = Receiver<Result<T, EngineError>>;

/// Page rendue (pixels RVBA).
pub struct Rendered {
    pub image: egui::ColorImage,
}

/// Avancement de l'annotation récursive.
#[derive(Clone, Debug)]
pub enum StampEvent {
    Progress { done: usize, total: usize, file: PathBuf },
    Failed { file: PathBuf, error: String },
}

/// Bilan de l'annotation récursive.
#[derive(Clone, Debug, Default)]
pub struct StampReport {
    pub files: usize,
    pub pages: usize,
    pub failed: usize,
}

enum Job {
    OpenFile { path: PathBuf, password: Option<String>, reply: Sender<Result<SourceInfo, EngineError>> },
    OpenBytes { name: String, path: Option<PathBuf>, bytes: Vec<u8>, reply: Sender<Result<SourceInfo, EngineError>> },
    Close(SourceId),
    /// `hidden` : objets d'origine masqués (modifiés), non dessinés.
    Render { src: SourceId, index: u16, width: u32, rotation: crate::geometry::Rotation, print: bool, hidden: Vec<u32>, reply: Sender<Result<Rendered, EngineError>> },
    Content { src: SourceId, index: u16, reply: Sender<Result<Vec<ContentItem>, EngineError>> },
    ContentImage { src: SourceId, index: u16, object: u32, reply: Sender<Result<Vec<u8>, EngineError>> },
    Compose { project: Project, reply: Sender<Result<Vec<u8>, EngineError>> },
    Save { project: Project, path: PathBuf, reply: Sender<Result<(), EngineError>> },
    Convert { path: PathBuf, options: ConvertOptions, reply: Sender<Result<Vec<u8>, EngineError>> },
    ConvertImages { paths: Vec<PathBuf>, options: ConvertOptions, reply: Sender<Result<Vec<u8>, EngineError>> },
    Stamp { files: Vec<(PathBuf, PathBuf, Option<PathBuf>)>, options: StampOptions, events: Sender<StampEvent>, reply: Sender<Result<StampReport, EngineError>> },
    Search { src: SourceId, query: String, reply: Sender<Result<Vec<SearchHit>, EngineError>> },
    /// Texte d'origine d'une page, caractère par caractère (sélection, copie).
    PageText { src: SourceId, index: u16, reply: Sender<Result<Vec<TextChar>, EngineError>> },
    /// Page numérisée ? (texte visible, couche de texte invisible, surface d'images)
    ScanPage { src: SourceId, index: u16, reply: Sender<Result<PageScan, EngineError>> },
    /// Couche de texte invisible (mots reconnus) posée sur la page : numéros des objets ajoutés.
    AddTextLayer { src: SourceId, index: u16, lines: Vec<crate::ocr::Line>, reply: Sender<Result<Vec<u32>, EngineError>> },
    /// Textes du document (pages, propriétés, annotations, signets) et images, pour
    /// l'analyse des injections de prompt (lecture seule).
    CollectText { src: SourceId, reply: Sender<Result<Collected, EngineError>> },
    /// Page remise en page à un autre format, texte réadapté : octets PDF.
    Reflow { src: SourceId, index: u16, size: (f32, f32), reply: Sender<Result<Vec<u8>, EngineError>> },
    /// Tests : PDF dont la page 1 ne contient qu'un formulaire (XObject) reprenant la
    /// première page de `src`, réduit et décalé (comme les PDF produits par des outils).
    #[cfg(test)]
    WrapInForm { src: SourceId, reply: Sender<Result<Vec<u8>, EngineError>> },
}

/// Résultat de recherche : page et rectangles (en fractions de la page vue, haut-gauche).
#[derive(Clone, Debug)]
pub struct SearchHit {
    pub index: u16,
    pub rects: Vec<[f32; 4]>,
}

/// Poignée vers le moteur (clonable, utilisable depuis n'importe quel fil).
#[derive(Clone)]
pub struct Engine {
    tx: Sender<Job>,
}

impl Engine {
    /// Démarre le moteur. Si PDFium ne peut pas être chargé, chaque demande renvoie l'erreur.
    pub fn start(data_dir: &Path) -> Engine {
        let (tx, rx) = mpsc::channel::<Job>();
        let dir = data_dir.to_path_buf();
        std::thread::Builder::new()
            .name("rusty_pdf-engine".into())
            .spawn(move || match library::load(&dir) {
                Ok(pdfium) => Worker { pdfium, docs: Default::default(), next: 1 }.run(rx),
                Err(e) => {
                    log::error!("PDFium indisponible : {e}");
                    fail_all(rx, e)
                }
            })
            .expect("fil du moteur PDF");
        Engine { tx }
    }

    fn send<T>(&self, make: impl FnOnce(Sender<Result<T, EngineError>>) -> Job) -> Reply<T> {
        let (tx, rx) = mpsc::channel();
        let _ = self.tx.send(make(tx));
        rx
    }

    pub fn open_file(&self, path: &Path, password: Option<String>) -> Reply<SourceInfo> {
        self.send(|reply| Job::OpenFile { path: path.to_path_buf(), password, reply })
    }

    #[cfg(test)]
    pub fn wrap_in_form(&self, src: SourceId) -> Reply<Vec<u8>> {
        self.send(|reply| Job::WrapInForm { src, reply })
    }

    pub fn open_bytes(&self, name: String, path: Option<PathBuf>, bytes: Vec<u8>) -> Reply<SourceInfo> {
        self.send(|reply| Job::OpenBytes { name, path, bytes, reply })
    }

    pub fn close(&self, src: SourceId) {
        let _ = self.tx.send(Job::Close(src));
    }

    /// Rendu d'une page à `width` pixels de large, rotation de l'utilisateur comprise.
    pub fn render(&self, src: SourceId, index: u16, width: u32, rotation: crate::geometry::Rotation, hidden: Vec<u32>) -> Reply<Rendered> {
        self.send(|reply| Job::Render { src, index, width, rotation, print: false, hidden, reply })
    }

    /// Rendu pour l'imprimante (qualité impression, annotations comprises). Sous Linux,
    /// CUPS imprime le PDF directement : ce rendu ne sert qu'à Windows.
    #[cfg(windows)]
    pub fn render_print(&self, src: SourceId, index: u16, width: u32, rotation: crate::geometry::Rotation) -> Reply<Rendered> {
        self.send(|reply| Job::Render { src, index, width, rotation, print: true, hidden: vec![], reply })
    }

    pub fn compose(&self, project: Project) -> Reply<Vec<u8>> {
        self.send(|reply| Job::Compose { project, reply })
    }

    pub fn save(&self, project: Project, path: PathBuf) -> Reply<()> {
        self.send(|reply| Job::Save { project, path, reply })
    }

    pub fn convert(&self, path: PathBuf, options: ConvertOptions) -> Reply<Vec<u8>> {
        self.send(|reply| Job::Convert { path, options, reply })
    }

    pub fn convert_images(&self, paths: Vec<PathBuf>, options: ConvertOptions) -> Reply<Vec<u8>> {
        self.send(|reply| Job::ConvertImages { paths, options, reply })
    }

    /// `files` = (original, fichier produit, copie de sécurité éventuelle).
    pub fn stamp(&self, files: Vec<(PathBuf, PathBuf, Option<PathBuf>)>, options: StampOptions, events: Sender<StampEvent>) -> Reply<StampReport> {
        self.send(|reply| Job::Stamp { files, options, events, reply })
    }

    /// Textes (par ligne) et images d'origine d'une page, pour les modifier.
    pub fn content(&self, src: SourceId, index: u16) -> Reply<Vec<ContentItem>> {
        self.send(|reply| Job::Content { src, index, reply })
    }

    /// Examine une page : est-elle numérisée (image sans texte) ?
    pub fn scan_page(&self, src: SourceId, index: u16) -> Reply<PageScan> {
        self.send(|reply| Job::ScanPage { src, index, reply })
    }

    /// Pose le texte reconnu en couche invisible sur la page (document source en mémoire).
    pub fn add_text_layer(&self, src: SourceId, index: u16, lines: Vec<crate::ocr::Line>) -> Reply<Vec<u32>> {
        self.send(|reply| Job::AddTextLayer { src, index, lines, reply })
    }

    /// Textes et images d'un fichier, pour l'analyse des injections de prompt.
    pub fn collect_text(&self, src: SourceId) -> Reply<Collected> {
        self.send(|reply| Job::CollectText { src, reply })
    }

    /// Image d'origine (PNG) de l'objet `object` de la page.
    pub fn content_image(&self, src: SourceId, index: u16, object: u32) -> Reply<Vec<u8>> {
        self.send(|reply| Job::ContentImage { src, index, object, reply })
    }

    /// Page `index` de `src` remise en page au format `size` (texte réadapté).
    pub fn reflow(&self, src: SourceId, index: u16, size: (f32, f32)) -> Reply<Vec<u8>> {
        self.send(|reply| Job::Reflow { src, index, size, reply })
    }

    pub fn search(&self, src: SourceId, query: String) -> Reply<Vec<SearchHit>> {
        self.send(|reply| Job::Search { src, query, reply })
    }

    /// Caractères de la page `index` de `src`, avec leur place dans la page vue.
    pub fn page_text(&self, src: SourceId, index: u16) -> Reply<Vec<TextChar>> {
        self.send(|reply| Job::PageText { src, index, reply })
    }
}

/// PDFium absent : toutes les demandes échouent avec la même explication.
fn fail_all(rx: Receiver<Job>, e: String) {
    fn f<T>(e: &str) -> Result<T, EngineError> {
        Err(EngineError::Failed(e.to_string()))
    }
    for job in rx {
        match job {
            Job::OpenFile { reply, .. } | Job::OpenBytes { reply, .. } => drop(reply.send(f(&e))),
            Job::Render { reply, .. } => drop(reply.send(f(&e))),
            #[cfg(test)]
            Job::WrapInForm { reply, .. } => drop(reply.send(f(&e))),
            Job::Compose { reply, .. } | Job::Convert { reply, .. } | Job::ConvertImages { reply, .. } => drop(reply.send(f(&e))),
            Job::Save { reply, .. } => drop(reply.send(f(&e))),
            Job::Stamp { reply, .. } => drop(reply.send(f(&e))),
            Job::Search { reply, .. } => drop(reply.send(f(&e))),
            Job::PageText { reply, .. } => drop(reply.send(f(&e))),
            Job::Reflow { reply, .. } => drop(reply.send(f(&e))),
            Job::Content { reply, .. } => drop(reply.send(f(&e))),
            Job::ContentImage { reply, .. } => drop(reply.send(f(&e))),
            Job::ScanPage { reply, .. } => drop(reply.send(f(&e))),
            Job::CollectText { reply, .. } => drop(reply.send(f(&e))),
            Job::AddTextLayer { reply, .. } => drop(reply.send(f(&e))),
            Job::Close(_) => {}
        }
    }
}

struct Worker {
    pdfium: &'static Pdfium,
    docs: compose::Docs,
    next: SourceId,
}

impl Worker {
    fn run(mut self, rx: Receiver<Job>) {
        for job in rx {
            self.handle(job);
        }
    }

    fn register(&mut self, doc: PdfDocument<'static>, name: String, path: Option<PathBuf>) -> SourceInfo {
        let id = self.next;
        self.next += 1;
        let pages = doc.pages().iter().map(|p| (p.width().value, p.height().value)).collect();
        self.docs.insert(id, doc);
        SourceInfo { id, name, path, pages }
    }

    fn open(&mut self, bytes: Vec<u8>, password: Option<&str>, name: String, path: Option<PathBuf>) -> Result<SourceInfo, EngineError> {
        // Chargé depuis la mémoire : le fichier n'est jamais verrouillé et peut être réenregistré.
        let doc = self.pdfium.load_pdf_from_byte_vec(bytes, password).map_err(EngineError::from_pdfium)?;
        Ok(self.register(doc, name, path))
    }

    fn handle(&mut self, job: Job) {
        match job {
            Job::OpenFile { path, password, reply } => {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let r = std::fs::read(&path).map_err(|e| EngineError::Failed(e.to_string())).and_then(|b| self.open(b, password.as_deref(), name, Some(path.clone())));
                let _ = reply.send(r);
            }
            Job::OpenBytes { name, path, bytes, reply } => {
                let r = self.open(bytes, None, name, path);
                let _ = reply.send(r);
            }
            Job::Close(id) => {
                self.docs.remove(&id);
            }
            #[cfg(test)]
            Job::WrapInForm { src, reply } => {
                let r = (|| -> Result<Vec<u8>, PdfiumError> {
                    let source = self.docs.get(&src).ok_or(PdfiumError::PageIndexOutOfBounds)?;
                    let page = source.pages().get(0)?;
                    let (w, h) = (page.width(), page.height());
                    let mut out = self.pdfium.create_new_pdf()?;
                    let mut form = page.objects().copy_into_x_object_form_object(&mut out)?;
                    form.scale(0.8, 0.8)?;
                    form.translate(PdfPoints::new(20.0), PdfPoints::new(30.0))?;
                    let mut target = out.pages_mut().create_page_at_end(PdfPagePaperSize::Custom(w, h))?;
                    target.objects_mut().add_object(form)?;
                    out.save_to_bytes()
                })()
                .map_err(EngineError::from_pdfium);
                let _ = reply.send(r);
            }
            Job::Render { src, index, width, rotation, print, hidden, reply } => {
                let _ = reply.send(self.render(src, index, width, rotation, print, &hidden));
            }
            Job::Content { src, index, reply } => {
                let r = self.docs.get(&src).ok_or_else(|| EngineError::Failed("document fermé".into())).and_then(|d| content::page_content(d, index).map_err(EngineError::from_pdfium));
                let _ = reply.send(r);
            }
            Job::CollectText { src, reply } => {
                let r = self.docs.get(&src).ok_or_else(|| EngineError::Failed("document fermé".into())).map(injection_scan::collect);
                let _ = reply.send(r);
            }
            Job::ScanPage { src, index, reply } => {
                let r = self.docs.get(&src).ok_or_else(|| EngineError::Failed("document fermé".into())).and_then(|d| ocr_layer::scan_page(d, index).map_err(EngineError::from_pdfium));
                let _ = reply.send(r);
            }
            Job::AddTextLayer { src, index, lines, reply } => {
                let r = self.docs.get_mut(&src).ok_or_else(|| EngineError::Failed("document fermé".into())).and_then(|d| ocr_layer::add_text_layer(d, index, &lines).map_err(EngineError::from_pdfium));
                let _ = reply.send(r);
            }
            Job::ContentImage { src, index, object, reply } => {
                let r = self.docs.get(&src).ok_or_else(|| "document fermé".to_string()).and_then(|d| content::object_image(d, index, object));
                let _ = reply.send(r.map_err(EngineError::Failed));
            }
            Job::Compose { project, reply } => {
                let r = compose::compose(self.pdfium, &self.docs, &project).and_then(|d| d.save_to_bytes().map_err(|e| e.to_string()));
                let _ = reply.send(r.map_err(EngineError::Failed));
            }
            Job::Save { project, path, reply } => {
                let r = compose::compose(self.pdfium, &self.docs, &project)
                    .and_then(|d| d.save_to_bytes().map_err(|e| e.to_string()))
                    .and_then(|data| compose::write_atomic(&path, &data));
                let _ = reply.send(r.map_err(EngineError::Failed));
            }
            Job::Convert { path, options, reply } => {
                let _ = reply.send(compose::convert_file(self.pdfium, &path, &options).map_err(EngineError::Failed));
            }
            Job::ConvertImages { paths, options, reply } => {
                let r = compose::write_images(self.pdfium, &paths, &options).and_then(|d| d.save_to_bytes().map_err(|e| e.to_string()));
                let _ = reply.send(r.map_err(EngineError::Failed));
            }
            Job::Stamp { files, options, events, reply } => {
                let now = chrono::Local::now();
                let total = files.len();
                let mut report = StampReport::default();
                for (i, (input, output, backup)) in files.into_iter().enumerate() {
                    let _ = events.send(StampEvent::Progress { done: i, total, file: input.clone() });
                    // Copie de sécurité d'abord : l'original n'est jamais perdu.
                    let saved = match &backup {
                        Some(b) => std::fs::copy(&input, b).map(|_| ()).map_err(|e| e.to_string()),
                        None => Ok(()),
                    };
                    match saved.and_then(|_| compose::stamp_file(self.pdfium, &input, &output, &options, now)) {
                        Ok(pages) => {
                            report.files += 1;
                            report.pages += pages;
                        }
                        Err(error) => {
                            report.failed += 1;
                            let _ = events.send(StampEvent::Failed { file: input, error });
                        }
                    }
                }
                let _ = events.send(StampEvent::Progress { done: total, total, file: PathBuf::new() });
                let _ = reply.send(Ok(report));
            }
            Job::Search { src, query, reply } => {
                let _ = reply.send(self.search(src, &query));
            }
            Job::PageText { src, index, reply } => {
                let _ = reply.send(self.page_text(src, index));
            }
            Job::Reflow { src, index, size, reply } => {
                let r = self.docs.get(&src).ok_or_else(|| "document fermé".to_string()).and_then(|d| compose::reflow_page(self.pdfium, d, index, size));
                let _ = reply.send(r.map_err(EngineError::Failed));
            }
        }
    }

    fn render(&self, src: SourceId, index: u16, width: u32, rotation: crate::geometry::Rotation, print: bool, hidden: &[u32]) -> Result<Rendered, EngineError> {
        let doc = self.docs.get(&src).ok_or_else(|| EngineError::Failed("document fermé".into()))?;
        let page = doc.pages().get(index as i32).map_err(EngineError::from_pdfium)?;
        let config = PdfRenderConfig::new()
            .set_target_width(width.clamp(16, 8000) as i32)
            .rotate(draw::pdfium_rotation(rotation), true)
            .render_form_data(true)
            .render_annotations(true)
            .use_print_quality(print);
        // Objets d'origine modifiés : désactivés le temps du rendu, la source reste intacte.
        content::set_hidden_active(&page, hidden, false);
        let bitmap = page.render_with_config(&config);
        content::set_hidden_active(&page, hidden, true);
        let bitmap = bitmap.map_err(EngineError::from_pdfium)?;
        let rgba = bitmap.as_image().map_err(EngineError::from_pdfium)?.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        Ok(Rendered { image: egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()) })
    }

    fn search(&self, src: SourceId, query: &str) -> Result<Vec<SearchHit>, EngineError> {
        let doc = self.docs.get(&src).ok_or_else(|| EngineError::Failed("document fermé".into()))?;
        let mut hits = vec![];
        for (i, page) in doc.pages().iter().enumerate() {
            let map = text::ViewMap::of(&page);
            let text = page.text().map_err(EngineError::from_pdfium)?;
            let search = text.search(query, &PdfSearchOptions::new()).map_err(EngineError::from_pdfium)?;
            let mut rects = vec![];
            for segments in search.iter(PdfSearchDirection::SearchForward) {
                for seg in segments.iter() {
                    rects.push(map.rect(&seg.bounds()));
                }
            }
            if !rects.is_empty() {
                hits.push(SearchHit { index: i as u16, rects });
            }
        }
        Ok(hits)
    }
}

#[cfg(test)]
mod tests;
