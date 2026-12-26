use std::io::{Cursor, Read};

use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageReader, Limits, codecs::jpeg::JpegEncoder};
use makepad_widgets::image_cache::ImageBuffer;
use napas_telegram::{MAX_PHOTO_BYTES, MediaSource};

fn decode(bytes: &[u8]) -> image::ImageResult<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder()?;
    // `ImageReader::decode` checks this too, but it drops the EXIF rotation of phone photos.
    limits.reserve(decoder.total_bytes())?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

mod animation;

pub(super) fn sticker_buffer(bytes: &[u8]) -> Option<ImageBuffer> {
    decode_sticker(bytes, false)
}

pub(super) fn sticker_thumbnail(bytes: &[u8]) -> Option<ImageBuffer> {
    decode_sticker(bytes, true)
}

pub(super) fn video_still(bytes: &[u8]) -> Option<Vec<u8>> {
    animation::still(bytes)
}

pub(super) fn gif_buffer(bytes: &[u8]) -> Option<ImageBuffer> {
    animation::gif(bytes, false)
}

pub(super) fn gif_thumbnail(bytes: &[u8]) -> Option<ImageBuffer> {
    animation::gif(bytes, true)
}

fn decode_sticker(bytes: &[u8], thumbnail: bool) -> Option<ImageBuffer> {
    if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        return animation::webm(bytes, thumbnail);
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return animation::tgs(bytes, thumbnail);
    }
    use image::{ImageDecoder, codecs::webp::WebPDecoder};

    let decoder = WebPDecoder::new(Cursor::new(bytes)).ok()?;
    let (width, height) = decoder.dimensions();
    if decoder.has_animation() || width.max(height) > 512 || width.min(height) == 0 {
        return None;
    }
    let image = DynamicImage::from_decoder(decoder).ok()?;
    if thumbnail && width.max(height) > 112 {
        let pixels = image
            .resize(112, 112, image::imageops::FilterType::Nearest)
            .into_rgba8();
        return ImageBuffer::new(
            pixels.as_raw(),
            pixels.width() as usize,
            pixels.height() as usize,
        )
        .ok();
    }
    let pixels = image.into_rgba8();
    ImageBuffer::new(pixels.as_raw(), width as usize, height as usize).ok()
}

pub(super) fn image_buffer(bytes: &[u8], side: u32) -> Option<ImageBuffer> {
    let image = decode(bytes).ok()?;
    let pixels = if image.width().max(image.height()) > side {
        image.thumbnail(side, side).into_rgba8()
    } else {
        image.into_rgba8()
    };
    ImageBuffer::new(
        pixels.as_raw(),
        pixels.width() as usize,
        pixels.height() as usize,
    )
    .ok()
}

pub(super) fn prepare_photo(
    source: MediaSource,
    filename: String,
) -> Result<(MediaSource, String), String> {
    let bytes = match source {
        MediaSource::Bytes(bytes) => bytes,
        MediaSource::Path(path) => {
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .and_then(|file| {
                    file.take(MAX_PHOTO_BYTES as u64 + 1)
                        .read_to_end(&mut bytes)
                })
                .map_err(|error| format!("Не удалось прочитать фото: {error}"))?;
            bytes.into()
        }
    };
    if bytes.len() > MAX_PHOTO_BYTES {
        return Err("Фото превышает 16 МиБ. Отправьте его как файл.".into());
    }
    let image = decode(&bytes).map_err(|error| format!("Не удалось открыть фото: {error}"))?;
    let pixels = if image.width().max(image.height()) > 4096 {
        image.thumbnail(4096, 4096).into_rgb8()
    } else {
        image.into_rgb8()
    };
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 92)
        .encode(
            pixels.as_raw(),
            pixels.width(),
            pixels.height(),
            ExtendedColorType::Rgb8,
        )
        .map_err(|error| format!("Не удалось подготовить фото: {error}"))?;
    let filename = std::path::Path::new(&filename)
        .with_extension("jpg")
        .to_string_lossy()
        .into_owned();
    Ok((MediaSource::Bytes(jpeg.into()), filename))
}

#[cfg(not(target_os = "android"))]
pub(super) fn clipboard_image() -> Result<Option<MediaSource>, String> {
    use image::{ImageEncoder, codecs::png::PngEncoder};
    let mut clipboard = arboard::Clipboard::new().map_err(|error| error.to_string())?;
    let image = match clipboard.get_image() {
        Ok(image) => image,
        Err(arboard::Error::ContentNotAvailable) => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if image.width == 0
        || image.height == 0
        || image.width > 8192
        || image.height > 8192
        || image.bytes.len() > 128 * 1024 * 1024
        || image.width * image.height * 4 != image.bytes.len()
    {
        return Err("Некорректный размер картинки в буфере".into());
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(
            &image.bytes,
            image.width as u32,
            image.height as u32,
            ExtendedColorType::Rgba8,
        )
        .map_err(|error| error.to_string())?;
    Ok(Some(MediaSource::Bytes(png.into())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{
        ImageEncoder,
        codecs::{png::PngEncoder, webp::WebPEncoder},
    };

    #[test]
    fn decodes_png_and_webp_and_normalizes_an_upload_to_jpeg() {
        let rgba = [255, 20, 30, 255, 10, 30, 255, 255];
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(&rgba, 2, 1, ExtendedColorType::Rgba8)
            .unwrap();
        let mut webp = Vec::new();
        WebPEncoder::new_lossless(&mut webp)
            .encode(&rgba, 2, 1, ExtendedColorType::Rgba8)
            .unwrap();
        for bytes in [png, webp] {
            let image = image_buffer(&bytes, 640).unwrap();
            assert_eq!((image.width, image.height), (2, 1));
            assert_eq!(image.data, [0xffff141e, 0xff0a1eff]);
            let (MediaSource::Bytes(jpeg), name) =
                prepare_photo(MediaSource::Bytes(bytes.into()), "picture.webp".into()).unwrap()
            else {
                panic!("JPEG upload")
            };
            assert_eq!(name, "picture.jpg");
            assert_eq!(
                image::guess_format(&jpeg).unwrap(),
                image::ImageFormat::Jpeg
            );
            let resized = image_buffer(&jpeg, 1).unwrap();
            assert_eq!((resized.width, resized.height), (1, 1));
        }
    }

    #[test]
    fn a_photo_taken_sideways_is_sent_upright() {
        let mut jpeg = Vec::new();
        JpegEncoder::new(&mut jpeg).encode(&[90; 4 * 2 * 3], 4, 2, ExtendedColorType::Rgb8).unwrap();
        // APP1 with one EXIF tag: orientation 6, a quarter turn clockwise.
        let exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut segment = vec![0xff, 0xe1];
        segment.extend_from_slice(&(exif.len() as u16 + 2).to_be_bytes());
        segment.extend_from_slice(exif);
        jpeg.splice(2..2, segment).for_each(drop);
        let Ok((MediaSource::Bytes(sent), _)) = prepare_photo(MediaSource::Bytes(jpeg.into()), "a.jpg".into()) else {
            panic!("JPEG upload")
        };
        let sent = image::load_from_memory(&sent).unwrap();
        assert_eq!((sent.width(), sent.height()), (2, 4));
    }
}

#[cfg(windows)]
pub(super) mod windows_paste {
    use std::{
        ptr::null_mut,
        sync::atomic::{AtomicBool, Ordering},
    };
    use windows_sys::Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        System::{
            DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW},
            Ole::{CF_DIBV5, CF_UNICODETEXT},
            Threading::GetCurrentThreadId,
        },
        UI::{
            Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_F12, VK_LWIN, VK_RWIN, VK_V},
            WindowsAndMessaging::{
                CallNextHookEx, HHOOK, MSG, PM_REMOVE, SetWindowsHookExW, UnhookWindowsHookEx,
                WH_GETMESSAGE, WM_KEYDOWN, WM_NULL, WM_SYSKEYDOWN,
            },
        },
    };

    // Makepad 2 pumps Win32 messages on the OS thread and runs App on a worker.
    static DRAFT_FOCUSED: AtomicBool = AtomicBool::new(false);
    static IMAGE_PASTE: AtomicBool = AtomicBool::new(false);

    pub(crate) fn set_draft_focused(focused: bool) {
        DRAFT_FOCUSED.store(focused, Ordering::Release);
    }

    pub(crate) fn take_image_paste() -> bool {
        IMAGE_PASTE.swap(false, Ordering::AcqRel)
    }

    pub(crate) struct Hook(HHOOK);

    impl Hook {
        pub(crate) fn install() -> Option<Self> {
            // Limit the hook to the Win32 message thread.
            let hook = unsafe {
                SetWindowsHookExW(
                    WH_GETMESSAGE,
                    Some(on_message),
                    null_mut(),
                    GetCurrentThreadId(),
                )
            };
            (!hook.is_null()).then_some(Self(hook))
        }
    }

    impl Drop for Hook {
        fn drop(&mut self) {
            unsafe { UnhookWindowsHookEx(self.0) };
        }
    }

    fn route_paste(message: &mut MSG, focused: bool, image: bool, text: bool) {
        if focused && image {
            IMAGE_PASTE.store(true, Ordering::Release);
            message.wParam = VK_F12 as usize;
        } else if !text {
            message.message = WM_NULL;
        }
    }

    #[test]
    fn non_text_paste_never_reaches_makepad_key_v() {
        for (focused, image, text, expected) in [
            (false, true, false, WM_NULL),
            (false, false, false, WM_NULL),
            (true, false, false, WM_NULL),
            (true, true, false, WM_KEYDOWN),
            (false, false, true, WM_KEYDOWN),
            (true, false, true, WM_KEYDOWN),
        ] {
            let mut msg = MSG {
                message: WM_KEYDOWN,
                wParam: VK_V as usize,
                ..Default::default()
            };
            route_paste(&mut msg, focused, image, text);
            assert_eq!(msg.message, expected);
            assert_eq!(take_image_paste(), focused && image);
            if !text {
                assert!(msg.message == WM_NULL || msg.wParam == VK_F12 as usize);
            }
        }
    }

    unsafe extern "system" fn on_message(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == 0 && wparam == PM_REMOVE as usize && lparam != 0 {
            // WH_GETMESSAGE supplies a writable MSG during this callback. Route image
            // paste before the platform can enqueue its own text paste event.
            let message = unsafe { &mut *(lparam as *mut MSG) };
            if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN)
                && message.wParam == VK_V as usize
                && [VK_CONTROL, VK_LWIN, VK_RWIN]
                    .into_iter()
                    .any(|key| unsafe { GetKeyState(key as i32) } < 0)
            {
                const PNG: [u16; 4] = [b'P' as u16, b'N' as u16, b'G' as u16, 0];
                let png = unsafe { RegisterClipboardFormatW(PNG.as_ptr()) };
                let image = unsafe {
                    IsClipboardFormatAvailable(CF_DIBV5.into()) != 0
                        || (png != 0 && IsClipboardFormatAvailable(png) != 0)
                };
                let text = unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT.into()) } != 0;
                route_paste(message, DRAFT_FOCUSED.load(Ordering::Acquire), image, text);
            }
        }
        unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
    }
}
