//! What Windows shows for an executable: its friendly name and its icon.

use std::path::Path;

use anyhow::{Context, Result, bail};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::UI::Shell::ExtractIconExW;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
use windows::core::{HSTRING, PCWSTR};

/// US English, Unicode: the version-resource language most executables carry when the
/// translation table is missing.
const FALLBACK_TRANSLATION: (u16, u16) = (0x0409, 0x04B0);

/// An icon as straight (unpremultiplied) RGBA pixels, rows top to bottom.
pub struct IconImage {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// The name Task Manager shows for an executable: its version resource's file
/// description, or its product name when the description is empty.
pub fn read_friendly_name(executable: &Path) -> Result<String> {
    let version_info = read_version_info(executable)?;
    let translations = translations(&version_info);
    ["FileDescription", "ProductName"]
        .iter()
        .flat_map(|field| {
            translations.iter().map(move |&(language, code_page)| {
                format!("\\StringFileInfo\\{language:04x}{code_page:04x}\\{field}")
            })
        })
        .find_map(|sub_block| query_string(&version_info, &sub_block))
        .with_context(|| format!("{} has no description", executable.display()))
}

/// The executable's own icon at the system's large size (32 px at 100% scaling), so it
/// stays sharp when shown small on a high-DPI screen.
pub fn read_icon(executable: &Path) -> Result<IconImage> {
    let mut icon = HICON::default();
    let extracted =
        unsafe { ExtractIconExW(&HSTRING::from(executable), 0, Some(&mut icon), None, 1) };
    if extracted == 0 || icon.is_invalid() {
        bail!("{} has no icon", executable.display());
    }
    let icon = OwnedIcon(icon);
    icon_pixels(icon.0)
}

fn read_version_info(executable: &Path) -> Result<Vec<u8>> {
    let path = HSTRING::from(executable);
    let size = unsafe { GetFileVersionInfoSizeW(&path, None) };
    if size == 0 {
        bail!("{} has no version information", executable.display());
    }
    let mut block = vec![0_u8; size as usize];
    unsafe { GetFileVersionInfoW(&path, None, size, block.as_mut_ptr().cast()) }
        .with_context(|| format!("reading version information of {}", executable.display()))?;
    Ok(block)
}

/// The (language, code page) pairs the version resource has strings for.
fn translations(version_info: &[u8]) -> Vec<(u16, u16)> {
    let mut pairs: Vec<(u16, u16)> = query_bytes(version_info, "\\VarFileInfo\\Translation")
        .map(|bytes| {
            let (pairs, _) = bytes.as_chunks::<4>();
            pairs
                .iter()
                .map(
                    |&[language_low, language_high, code_page_low, code_page_high]| {
                        (
                            u16::from_le_bytes([language_low, language_high]),
                            u16::from_le_bytes([code_page_low, code_page_high]),
                        )
                    },
                )
                .collect()
        })
        .unwrap_or_default();
    if !pairs.contains(&FALLBACK_TRANSLATION) {
        pairs.push(FALLBACK_TRANSLATION);
    }
    pairs
}

fn query_bytes<'a>(version_info: &'a [u8], sub_block: &str) -> Option<&'a [u8]> {
    let (pointer, length) = query_value(version_info, sub_block)?;
    // For binary values the length is in bytes; the data lives inside `version_info`.
    Some(unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), length) })
}

fn query_string(version_info: &[u8], sub_block: &str) -> Option<String> {
    let (pointer, length) = query_value(version_info, sub_block)?;
    // For string values the length is in UTF-16 units, terminator included.
    let units = unsafe { std::slice::from_raw_parts(pointer.cast::<u16>(), length) };
    let text = String::from_utf16_lossy(units);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn query_value(version_info: &[u8], sub_block: &str) -> Option<(*const std::ffi::c_void, usize)> {
    let sub_block = HSTRING::from(sub_block);
    let mut pointer = std::ptr::null_mut();
    let mut length = 0_u32;
    let found = unsafe {
        VerQueryValueW(
            version_info.as_ptr().cast(),
            PCWSTR(sub_block.as_ptr()),
            &mut pointer,
            &mut length,
        )
    };
    (found.as_bool() && !pointer.is_null() && length > 0)
        .then_some((pointer.cast_const(), length as usize))
}

fn icon_pixels(icon: HICON) -> Result<IconImage> {
    let mut info = ICONINFO::default();
    unsafe { GetIconInfo(icon, &mut info) }.context("reading the icon's bitmaps")?;
    let color = OwnedBitmap(info.hbmColor);
    let mask = OwnedBitmap(info.hbmMask);
    if color.0.is_invalid() {
        bail!("monochrome icons are not supported");
    }
    let (width, height) = bitmap_size(color.0)?;
    let mut bgra = bitmap_bgra(color.0, width, height)?;
    let has_alpha = bgra.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 0);
    if !has_alpha {
        let mask_bgra = bitmap_bgra(mask.0, width, height)?;
        apply_mask(&mut bgra, &mask_bgra);
    }
    Ok(IconImage {
        width,
        height,
        rgba: bgra_to_rgba(bgra),
    })
}

fn bitmap_size(bitmap: HBITMAP) -> Result<(usize, usize)> {
    let mut description = BITMAP::default();
    let written = unsafe {
        GetObjectW(
            HGDIOBJ(bitmap.0),
            size_of::<BITMAP>() as i32,
            Some((&raw mut description).cast()),
        )
    };
    if written == 0 || description.bmWidth <= 0 || description.bmHeight <= 0 {
        bail!("reading the icon's size");
    }
    Ok((description.bmWidth as usize, description.bmHeight as usize))
}

/// The bitmap's top `height` rows as 32-bit BGRA, top row first.
fn bitmap_bgra(bitmap: HBITMAP, width: usize, height: usize) -> Result<Vec<u8>> {
    let mut format = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // Negative height asks for top-down rows.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0_u8; width * height * 4];
    let screen = unsafe { GetDC(None) };
    let rows = unsafe {
        GetDIBits(
            screen,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut format,
            DIB_RGB_COLORS,
        )
    };
    unsafe { ReleaseDC(None, screen) };
    if rows == 0 {
        bail!("reading the icon's pixels");
    }
    Ok(pixels)
}

/// Old icons without an alpha channel mark transparent pixels white in the AND mask.
fn apply_mask(bgra: &mut [u8], mask_bgra: &[u8]) {
    let masks = mask_bgra.as_chunks::<4>().0;
    for (pixel, mask) in bgra.as_chunks_mut::<4>().0.iter_mut().zip(masks) {
        pixel[3] = if mask[0] == 0 { u8::MAX } else { 0 };
    }
}

fn bgra_to_rgba(mut pixels: Vec<u8>) -> Vec<u8> {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    pixels
}

struct OwnedIcon(HICON);

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        if let Err(error) = unsafe { DestroyIcon(self.0) } {
            log::debug!("DestroyIcon failed: {error}");
        }
    }
}

struct OwnedBitmap(HBITMAP);

impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _deleted = unsafe { DeleteObject(HGDIOBJ(self.0.0)) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system_executable(name: &str) -> std::path::PathBuf {
        let windows = std::env::var_os("SystemRoot").expect("SystemRoot is set on Windows");
        Path::new(&windows).join("System32").join(name)
    }

    #[test]
    fn notepad_has_a_friendly_name() {
        let name = read_friendly_name(&system_executable("notepad.exe")).unwrap();
        assert!(name.to_lowercase().contains("notepad"), "got {name:?}");
    }

    #[test]
    fn notepad_icon_is_square_and_visible() {
        let icon = read_icon(&system_executable("notepad.exe")).unwrap();
        assert_eq!(icon.width, icon.height);
        assert_eq!(icon.rgba.len(), icon.width * icon.height * 4);
        assert!(
            icon.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] > 0)
        );
    }

    #[test]
    fn missing_file_is_an_error() {
        let missing = Path::new("C:\\does-not-exist\\nothing.exe");
        assert!(read_friendly_name(missing).is_err());
        assert!(read_icon(missing).is_err());
    }

    #[test]
    fn masked_pixels_become_transparent() {
        let mut bgra = vec![10, 20, 30, 0, 40, 50, 60, 0];
        let mask = vec![0, 0, 0, 0, 255, 255, 255, 0];
        apply_mask(&mut bgra, &mask);
        assert_eq!(bgra_to_rgba(bgra), vec![30, 20, 10, 255, 60, 50, 40, 0]);
    }
}
