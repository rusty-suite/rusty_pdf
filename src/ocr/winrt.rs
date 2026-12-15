//! OCR intégré à Windows (Windows.Media.Ocr, Windows 10 et suivants) : appel direct de
//! l'API WinRT, aucun programme lancé. Langues : celles du profil de l'utilisateur pour
//! lesquelles Windows a installé la reconnaissance (français, allemand, anglais, etc.).

use super::{Line, Word};
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

/// Initialise WinRT sur le fil appelant (sans effet s'il l'est déjà : l'erreur « déjà
/// initialisé autrement » est sans conséquence pour des appels sans interface graphique).
fn init() {
    // SAFETY : simple initialisation de l'environnement WinRT du fil courant.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
}

fn engine() -> Result<OcrEngine, String> {
    init();
    OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| super::UNAVAILABLE.to_string())
}

pub fn available() -> bool {
    engine().is_ok()
}

pub fn max_dimension() -> u32 {
    init();
    OcrEngine::MaxImageDimension().unwrap_or(4096)
}

pub fn recognize(image: &image::RgbaImage) -> Result<Vec<Line>, String> {
    let engine = engine()?;
    let (w, h) = (image.width(), image.height());
    // Le moteur attend des pixels BGRA.
    let mut bgra = image.as_raw().clone();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let err = |e: windows::core::Error| e.message().to_string();
    let writer = DataWriter::new().map_err(err)?;
    writer.WriteBytes(&bgra).map_err(err)?;
    let buffer = writer.DetachBuffer().map_err(err)?;
    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&buffer, BitmapPixelFormat::Bgra8, w as i32, h as i32, BitmapAlphaMode::Premultiplied).map_err(err)?;
    let result = engine.RecognizeAsync(&bitmap).map_err(err)?.get().map_err(err)?;

    let (fw, fh) = (w as f32, h as f32);
    let mut lines = Vec::new();
    for line in result.Lines().map_err(err)? {
        let mut words = Vec::new();
        for word in line.Words().map_err(err)? {
            let text = word.Text().map_err(err)?.to_string_lossy();
            let r = word.BoundingRect().map_err(err)?;
            if text.trim().is_empty() {
                continue;
            }
            words.push(Word { text, rect: [r.X / fw, r.Y / fh, r.Width / fw, r.Height / fh] });
        }
        if !words.is_empty() {
            lines.push(Line { words });
        }
    }
    Ok(lines)
}
