//! HICONs for the tray and windows, made from the snowflake drawn in
//! `core::icon` at the size Windows asks for.

use snowdrift::core::icon::snowflake;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};
use windows::core::Result;

/// The snowflake icon, `size` px square. The caller owns it (DestroyIcon).
pub fn snowflake_icon(size: u32) -> Result<HICON> {
    let px = snowflake(size, [255, 255, 255]);
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        // Icon colour data is straight (not premultiplied) alpha.
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, px.len());
        for (d, s) in dst
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(px.as_chunks::<4>().0)
        {
            let a = u32::from(s[3]);
            for k in 0..3 {
                d[k] = ((u32::from(s[k]) * 255 + a / 2).checked_div(a).unwrap_or(0)).min(255) as u8;
            }
            d[3] = s[3];
        }
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, None);
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}
