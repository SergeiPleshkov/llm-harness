//! Pictures for the chat, from the clipboard or a file: what the model gets, and a small copy for the window.

use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Rgb, RgbImage, RgbaImage};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The model makes bigger pictures smaller itself.
const LARGEST: u32 = 2560;
/// The window shows half of this, so that it is sharp on a screen with double density.
const PREVIEW: u32 = 480;
/// A bigger PNG is a photo, and JPEG suits it better.
const LARGEST_PNG: usize = 1_500_000;
const UNKNOWN: &str = "Не удалось прочитать картинку. Подойдут PNG, JPEG, WebP, GIF и BMP.";

#[derive(Clone)]
pub struct Picture {
    /// Different for every picture: "1798035007668.png".
    pub name: String,
    pub data: Arc<Vec<u8>>,
    preview: SharedPixelBuffer<Rgba8Pixel>,
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

impl Picture {
    fn new(picture: &DynamicImage) -> Result<Self, String> {
        let mut picture = on_white(picture);
        if picture.width().max(picture.height()) > LARGEST {
            picture = DynamicImage::from(picture).thumbnail(LARGEST, LARGEST).into_rgb8();
        }
        let (mut data, mut ending) = (Vec::new(), "png");
        picture.write_to(&mut Cursor::new(&mut data), ImageFormat::Png).map_err(|e| e.to_string())?;
        if data.len() > LARGEST_PNG {
            data.clear();
            ending = "jpg";
            picture.write_with_encoder(JpegEncoder::new_with_quality(&mut data, 90)).map_err(|e| e.to_string())?;
        }
        let name = new_name(ending);
        Ok(Self { name, data: Arc::new(data), preview: preview(&picture.into()) })
    }

    /// Its file is on another computer.
    pub fn missing(name: &str) -> Self {
        Self { name: name.into(), data: Arc::default(), preview: SharedPixelBuffer::new(1, 1) }
    }

    pub fn is_missing(&self) -> bool {
        self.data.is_empty()
    }

    /// A small copy, for a file that is not a picture itself.
    pub fn small(data: &[u8]) -> Option<Self> {
        Self::new(&image::load_from_memory(data).ok()?.thumbnail(2 * PREVIEW, 2 * PREVIEW)).ok()
    }

    /// As it was saved.
    pub fn saved(name: &str, data: Vec<u8>) -> Result<Self, String> {
        let picture = image::load_from_memory(&data).map_err(|e| format!("{name}: {e}"))?;
        Ok(Self { name: name.into(), data: Arc::new(data), preview: preview(&picture) })
    }

    pub fn file(path: &Path) -> Result<Self, String> {
        let read = || {
            let mut decoder = ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
            let orientation = decoder.orientation().ok()?;
            let mut picture = DynamicImage::from_decoder(decoder).ok()?;
            picture.apply_orientation(orientation);
            Some(picture)
        };
        Self::new(&read().ok_or(UNKNOWN)?)
    }

    pub fn image(&self) -> slint::Image {
        slint::Image::from_rgba8(self.preview.clone())
    }

    pub fn url(&self) -> String {
        let kind = if self.name.ends_with(".png") { "png" } else { "jpeg" };
        format!("data:image/{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(&*self.data))
    }
}

/// The pictures in the clipboard, None when it is to be pasted as text. A copied file comes with its name as text, and
/// a copied piece of a document with a picture of itself.
pub fn clipboard() -> Option<Vec<Result<Picture, String>>> {
    let mut clipboard = arboard::Clipboard::new().ok()?;
    let files = clipboard.get().file_list().unwrap_or_default();
    if !files.is_empty() {
        return Some(files.iter().map(|f| Picture::file(f)).collect());
    }
    if clipboard.get_text().is_ok_and(|t| !t.is_empty()) {
        return None;
    }
    let found = clipboard.get_image().ok()?;
    let picture = RgbaImage::from_raw(found.width as u32, found.height as u32, found.bytes.into_owned())?;
    Some(vec![Picture::new(&picture.into())])
}

/// For a file of a conversation.
pub fn new_name(ending: &str) -> String {
    format!("{}.{ending}", number())
}

/// The time in milliseconds, or the next one that was not given out yet.
fn number() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    let next = |last: u64| now.max(last + 1);
    next(LAST.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |last| Some(next(last))).unwrap_or_default())
}

/// The model does not know transparency.
fn on_white(picture: &DynamicImage) -> RgbImage {
    if !picture.color().has_alpha() {
        return picture.to_rgb8();
    }
    let picture = picture.to_rgba8();
    let mix = |c: u8, alpha: u8| ((u32::from(c) * u32::from(alpha) + 255 * (255 - u32::from(alpha))) / 255) as u8;
    RgbImage::from_fn(picture.width(), picture.height(), |x, y| {
        let [r, g, b, a] = picture.get_pixel(x, y).0;
        Rgb([mix(r, a), mix(g, a), mix(b, a)])
    })
}

fn preview(picture: &DynamicImage) -> SharedPixelBuffer<Rgba8Pixel> {
    let small = if picture.width().max(picture.height()) > PREVIEW { picture.thumbnail(PREVIEW, PREVIEW).into_rgba8() } else { picture.to_rgba8() };
    SharedPixelBuffer::clone_from_slice(small.as_raw(), small.width(), small.height())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn sample(width: u32, height: u32) -> Picture {
        Picture::new(&RgbaImage::from_pixel(width, height, image::Rgba([200, 0, 0, 0])).into()).unwrap()
    }

    #[test]
    fn makes_pictures_ready_for_the_model() {
        let picture = sample(5120, 100);
        let sent = image::load_from_memory(&picture.data).unwrap().to_rgb8();
        assert_eq!((sent.dimensions(), sent.get_pixel(0, 0).0), ((2560, 50), [255; 3]));
        assert_eq!(picture.image().size().width, 480);
        assert!(picture.url().starts_with("data:image/png;base64,iVBOR"));
        assert_ne!(sample(1, 1).name, sample(1, 1).name);
        // Nothing like a drawing: a photo.
        let mut seed = 1u32;
        let noise = RgbImage::from_fn(900, 900, |_, _| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            Rgb([(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8])
        });
        assert!(Picture::new(&noise.into()).unwrap().url().starts_with("data:image/jpeg;base64,/9j/"));
        assert!(Picture::file(Path::new("Cargo.toml")).is_err());
    }
}
