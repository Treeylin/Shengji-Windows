use crate::win::system::{display_by_id, DisplayInfo};
use shengji_domain::{codes, Fault};
use std::io::Cursor;

#[derive(Clone, Debug)]
pub struct Capture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub display: DisplayInfo,
}

#[cfg(windows)]
pub fn capture_display(display_id: &str) -> Result<Capture, Fault> {
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, RGBQUAD,
        SRCCOPY,
    };

    let display = display_by_id(display_id)
        .ok_or_else(|| Fault::new(codes::SOURCE_UNAVAILABLE, "找不到要截取的显示器，可能已断开。"))?;
    let width = display.width;
    let height = display.height;
    if width <= 0 || height <= 0 {
        return Err(Fault::new(codes::SOURCE_UNAVAILABLE, "显示器尺寸无效。"));
    }
    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err(Fault::new(codes::PERMISSION_DENIED, "无法访问桌面画面。"));
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            let _ = ReleaseDC(None, screen_dc);
            return Err(Fault::new(codes::INTERNAL, "无法创建截图缓冲区。"));
        }
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        bmi.bmiColors = [RGBQUAD::default()];
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(
            Some(mem_dc),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        )
        .map_err(|e| {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            Fault::new(codes::INTERNAL, format!("无法创建截图位图：{e}"))
        })?;
        if bits.is_null() {
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return Err(Fault::new(codes::INTERNAL, "截图位图为空。"));
        }
        let old = SelectObject(mem_dc, bitmap.into());
        let rop = windows::Win32::Graphics::Gdi::ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0);
        let blt = BitBlt(
            mem_dc,
            0,
            0,
            width,
            height,
            Some(screen_dc),
            display.x,
            display.y,
            rop,
        );
        if let Err(e) = blt {
            let _ = SelectObject(mem_dc, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return Err(Fault::new(codes::INTERNAL, format!("截屏失败：{e}")));
        }
        // The DIB pixel memory is owned by the bitmap and becomes invalid when
        // the bitmap is deleted. Copy the pixels while it is still selected.
        let len = width as usize * height as usize * 4;
        let rgba = {
            let bgra = std::slice::from_raw_parts(bits as *const u8, len);
            let mut rgba = Vec::with_capacity(len);
            for px in bgra.chunks_exact(4) {
                rgba.push(px[2]);
                rgba.push(px[1]);
                rgba.push(px[0]);
                rgba.push(255);
            }
            rgba
        };
        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
        let img = image::RgbaImage::from_raw(width as u32, height as u32, rgba)
            .ok_or_else(|| Fault::new(codes::INTERNAL, "截图解码失败。"))?;
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("截图编码失败：{e}")))?;
        Ok(Capture {
            png,
            width: width as u32,
            height: height as u32,
            display,
        })
    }
}

#[cfg(not(windows))]
pub fn capture_display(_display_id: &str) -> Result<Capture, Fault> {
    Err(Fault::new(codes::UNSUPPORTED, "截图仅支持 Windows。"))
}

pub fn validate_png(bytes: &[u8]) -> Result<(u32, u32), Fault> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| Fault::new(codes::INVALID_REQUEST, format!("截图文件无法解码：{e}")))?;
    Ok((img.width(), img.height()))
}

pub fn make_thumbnail(png: &[u8], max_edge: u32) -> Result<Vec<u8>, Fault> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|e| Fault::new(codes::INVALID_REQUEST, format!("截图文件无法解码：{e}")))?;
    let thumb = img.thumbnail(max_edge, max_edge);
    let mut out = Vec::new();
    thumb
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("截图缩略图编码失败：{e}")))?;
    Ok(out)
}
