//! Impression Windows : boîte de dialogue native puis rendu GDI page par page.

use super::{Outcome, PrintOptions};
use crate::engine::Engine;
use crate::geometry::{self, Rotation};
use crate::model::SourceInfo;
use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL};
use windows_sys::Win32::Graphics::Gdi::{
    DeleteDC, GetDeviceCaps, SetStretchBltMode, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HALFTONE, HDC, HORZRES, LOGPIXELSX,
    LOGPIXELSY, SRCCOPY, VERTRES,
};
use windows_sys::Win32::Storage::Xps::{EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};
use windows_sys::Win32::UI::Controls::Dialogs::{PrintDlgW, PD_ALLPAGES, PD_NOSELECTION, PD_PAGENUMS, PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGW};

/// Résolution de rendu maximale : au-delà, l'image devient énorme sans gain visible.
const MAX_DPI: f32 = 300.0;

struct Device {
    hdc: HDC,
    /// Zone imprimable en pixels du périphérique.
    width: i32,
    height: i32,
    dpi_x: f32,
    dpi_y: f32,
}

pub fn print(engine: &Engine, info: &SourceInfo, title: &str, options: &PrintOptions) -> Outcome {
    let count = info.pages.len();
    let mut pd: PRINTDLGW = unsafe { std::mem::zeroed() };
    pd.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
    pd.Flags = PD_RETURNDC | PD_ALLPAGES | PD_NOSELECTION | PD_USEDEVMODECOPIESANDCOLLATE;
    pd.nMinPage = 1;
    pd.nMaxPage = count.min(u16::MAX as usize) as u16;
    pd.nFromPage = 1;
    pd.nToPage = pd.nMaxPage;
    pd.nCopies = 1;
    // Boîte native modale sur ce fil (pas de fenêtre parente : le fil de l'interface reste libre).
    let ok = unsafe { PrintDlgW(&mut pd) } != 0;
    let free = |pd: &PRINTDLGW| unsafe {
        if !pd.hDevMode.is_null() {
            GlobalFree(pd.hDevMode as HGLOBAL);
        }
        if !pd.hDevNames.is_null() {
            GlobalFree(pd.hDevNames as HGLOBAL);
        }
    };
    if !ok || pd.hDC == 0 {
        free(&pd);
        return Outcome::Cancelled;
    }
    let hdc = pd.hDC;
    let pages: Vec<usize> = if pd.Flags & PD_PAGENUMS != 0 {
        (pd.nFromPage.max(1) as usize..=pd.nToPage.max(pd.nFromPage) as usize).filter(|n| *n <= count).map(|n| n - 1).collect()
    } else {
        (0..count).collect()
    };
    // Copies : prises en charge par le pilote (DEVMODE) ; sinon nCopies > 1 et on boucle.
    let copies = pd.nCopies.max(1) as usize;
    let device = unsafe {
        Device {
            hdc,
            width: GetDeviceCaps(hdc, HORZRES as i32),
            height: GetDeviceCaps(hdc, VERTRES as i32),
            dpi_x: GetDeviceCaps(hdc, LOGPIXELSX as i32) as f32,
            dpi_y: GetDeviceCaps(hdc, LOGPIXELSY as i32) as f32,
        }
    };
    let result = print_pages(engine, info, title, options, &device, &pages, copies);
    unsafe {
        DeleteDC(hdc);
    }
    free(&pd);
    result
}

fn print_pages(engine: &Engine, info: &SourceInfo, title: &str, options: &PrintOptions, dev: &Device, pages: &[usize], copies: usize) -> Outcome {
    let name: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    let doc = DOCINFOW { cbSize: std::mem::size_of::<DOCINFOW>() as i32, lpszDocName: name.as_ptr(), lpszOutput: std::ptr::null(), lpszDatatype: std::ptr::null(), fwType: 0 };
    if unsafe { StartDocW(dev.hdc, &doc) } <= 0 {
        return Outcome::Failed("StartDoc".into());
    }
    let mut printed = 0;
    for _ in 0..copies {
        for &index in pages {
            if let Err(e) = print_page(engine, info, index, options, dev) {
                unsafe {
                    EndDoc(dev.hdc);
                }
                return Outcome::Failed(e);
            }
            printed += 1;
        }
    }
    unsafe {
        EndDoc(dev.hdc);
    }
    Outcome::Done { pages: printed }
}

fn print_page(engine: &Engine, info: &SourceInfo, index: usize, options: &PrintOptions, dev: &Device) -> Result<(), String> {
    let (pw, ph) = info.pages[index];
    // Zone imprimable en points.
    let (aw, ah) = (dev.width as f32 / dev.dpi_x * 72.0, dev.height as f32 / dev.dpi_y * 72.0);
    let rotate = options.auto_rotate && (pw > ph) != (aw > ah) && (pw - ph).abs() > 1.0;
    let rotation = if rotate { Rotation::R90 } else { Rotation::R0 };
    let (w, h) = rotation.apply_size(pw, ph);
    let (s, dx, dy) = geometry::fit_into(w, h, aw, ah, options.fit);
    // Rectangle de destination en pixels du périphérique.
    let (rx, ry) = (dev.dpi_x / 72.0, dev.dpi_y / 72.0);
    let (dest_x, dest_y, dest_w, dest_h) = ((dx * rx) as i32, (dy * ry) as i32, (w * s * rx) as i32, (h * s * ry) as i32);
    let render_w = (dest_w as f32).min(w * s / 72.0 * MAX_DPI).max(16.0) as u32;
    let page = engine.render_print(info.id, index as u16, render_w, rotation).recv().map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?;
    let [iw, ih] = page.image.size;
    // RVBA → BGRA (format DIB 32 bits de Windows).
    let mut bgra: Vec<u8> = Vec::with_capacity(iw * ih * 4);
    for px in &page.image.pixels {
        let [r, g, b, a] = px.to_srgba_unmultiplied();
        bgra.extend_from_slice(&[b, g, r, a]);
    }
    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: iw as i32,
        // Hauteur négative : image de haut en bas, comme le rendu PDFium.
        biHeight: -(ih as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..unsafe { std::mem::zeroed() }
    };
    unsafe {
        if StartPage(dev.hdc) <= 0 {
            return Err("StartPage".into());
        }
        SetStretchBltMode(dev.hdc, HALFTONE);
        let lines = StretchDIBits(dev.hdc, dest_x, dest_y, dest_w, dest_h, 0, 0, iw as i32, ih as i32, bgra.as_ptr().cast(), &bmi, DIB_RGB_COLORS, SRCCOPY);
        EndPage(dev.hdc);
        if lines == 0 {
            return Err("StretchDIBits".into());
        }
    }
    Ok(())
}
