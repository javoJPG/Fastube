//! Descarga las miniaturas, las reduce y las guarda en disco.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};
use std::{fs, io};

use iced::Color;
use iced::widget::image::Handle;
use image::imageops::FilterType;
use image::{DynamicImage, ImageReader, Limits, RgbaImage};
use reqwest::{Client, Url};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use tokio::task::spawn_blocking;

use super::cache_dir;
use crate::models::VideoId;
use crate::storage::write_atomic;

const MAX_DOWNLOADS: usize = 6;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_FACES_BYTES: u64 = 20 * 1024 * 1024;
/// Lado de la foto de un canal, en memoria y al descargarla.
const FACE: u32 = 64;
const DOWNLOADED_FACE: u32 = 88;
const MAX_DISK_BYTES: u64 = 200 * 1024 * 1024;
/// Tamaño máximo en memoria; YouTube suele enviar 360 × 202.
const MAX_SIZE: (u32, u32) = (480, 270);

static DOWNLOADS: Semaphore = Semaphore::const_new(MAX_DOWNLOADS);
static CLIENT: LazyLock<Option<Client>> = LazyLock::new(|| {
    Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .ok()
});

/// Lee la miniatura del disco o la descarga. `None` si no se puede: la tarjeta
/// se queda con el fondo liso.
pub async fn load(id: VideoId, url: String) -> Option<Handle> {
    stored(folder().ok()?.join(id.file_stem()), &url, decode).await
}

async fn stored(path: PathBuf, url: &str, decode: fn(&[u8]) -> Option<Handle>) -> Option<Handle> {
    let cached = {
        let path = path.clone();
        spawn_blocking(move || decode(&fs::read(path).ok()?)).await
    };
    if let Ok(Some(handle)) = cached {
        return Some(handle);
    }

    let bytes = {
        let _permit = DOWNLOADS.acquire().await.ok()?;
        download(url).await?
    };
    spawn_blocking(move || {
        let handle = decode(&bytes)?;
        // Sin caché en disco la miniatura se ve igual.
        let _ = write_atomic(&path, &bytes);
        Some(handle)
    })
    .await
    .ok()?
}

/// La foto de un canal, ya redonda.
pub async fn load_face(url: String) -> Option<Handle> {
    // Se guarda por su dirección: si el canal la cambia, se descarga la nueva.
    let hash = Sha256::digest(&url);
    let name: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    let path = faces_folder().ok()?.join(name);
    stored(path, &smaller_face(&url), decode_face).await
}

/// Borra las imágenes más antiguas si ocupan demasiado.
pub async fn prune() {
    let _ = spawn_blocking(|| {
        prune_folder(&faces_folder()?, MAX_FACES_BYTES)?;
        prune_folder(&folder()?, MAX_DISK_BYTES)
    })
    .await;
}

fn folder() -> io::Result<PathBuf> {
    Ok(cache_dir()?.join("thumbnails"))
}

fn faces_folder() -> io::Result<PathBuf> {
    Ok(cache_dir()?.join("faces"))
}

/// La dirección lleva el tamaño: `…=s900-c-k` es de 900 puntos.
fn smaller_face(url: &str) -> String {
    match url.rsplit_once("=s") {
        Some((start, end)) => {
            let options = end.trim_start_matches(|c: char| c.is_ascii_digit());
            format!("{start}=s{DOWNLOADED_FACE}{options}")
        }
        None => url.to_owned(),
    }
}

async fn download(url: &str) -> Option<Vec<u8>> {
    let url = Url::parse(url).ok().filter(is_youtube_image)?;
    let mut response = CLIENT
        .as_ref()?
        .get(url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

fn is_youtube_image(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str().is_some_and(|host| {
            host == "ytimg.com"
                || host.ends_with(".ytimg.com")
                || host.ends_with(".ggpht.com")
                || host == "yt3.googleusercontent.com"
        })
}

fn decode(bytes: &[u8]) -> Option<Handle> {
    let mut picture = crop_to_16_9(read(bytes)?);
    if picture.width() > MAX_SIZE.0 || picture.height() > MAX_SIZE.1 {
        picture = picture.thumbnail(MAX_SIZE.0, MAX_SIZE.1);
    }
    let mut pixels = picture.into_rgba8();
    let radius = pixels.width() as f32 * 0.032;
    round_corners(&mut pixels, radius);
    Some(handle(pixels))
}

fn decode_face(bytes: &[u8]) -> Option<Handle> {
    let picture = read(bytes)?.resize_to_fill(FACE, FACE, FilterType::Triangle);
    let mut pixels = picture.into_rgba8();
    round_corners(&mut pixels, FACE as f32 / 2.0);
    Some(handle(pixels))
}

fn handle(pixels: RgbaImage) -> Handle {
    Handle::from_rgba(pixels.width(), pixels.height(), pixels.into_raw())
}

fn read(bytes: &[u8]) -> Option<DynamicImage> {
    let mut reader = ImageReader::new(io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    reader.decode().ok()
}

/// Redondea las esquinas en la propia imagen: hacerlo al dibujar sería una capa
/// más por tarjeta, y se notaría al desplazar la lista.
fn round_corners(pixels: &mut RgbaImage, radius: f32) {
    let (width, height) = pixels.dimensions();
    let side = (radius.ceil() as u32).min(width / 2).min(height / 2);
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = (radius - x as f32 - 0.5, radius - y as f32 - 0.5);
            let inside = (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
            for (x, y) in [
                (x, y),
                (width - 1 - x, y),
                (x, height - 1 - y),
                (width - 1 - x, height - 1 - y),
            ] {
                pixels.get_pixel_mut(x, y).0[3] = (inside * 255.0) as u8;
            }
        }
    }
}

/// El color que más se nota en una miniatura, para el resplandor del vídeo.
pub fn main_color(picture: &Handle) -> Option<Color> {
    let Handle::Rgba { pixels, .. } = picture else {
        return None;
    };
    let mut sum = [0.0_f32; 4];
    for [r, g, b, _] in pixels.as_chunks::<4>().0.iter().step_by(37) {
        let [r, g, b] = [*r, *g, *b].map(f32::from);
        // Los grises, negros y blancos apenas cuentan.
        let weight = r.max(g).max(b) - r.min(g).min(b) + 1.0;
        for (sum, value) in sum.iter_mut().zip([r, g, b, 255.0]) {
            *sum += value * weight;
        }
    }
    let [r, g, b, total] = sum;
    (total > 0.0).then(|| Color::from_rgb(r / total, g / total, b / total))
}

/// Las tarjetas son 16:9; las miniaturas antiguas son 4:3 con franjas negras.
fn crop_to_16_9(picture: DynamicImage) -> DynamicImage {
    let (width, height) = (picture.width(), picture.height());
    let (new_width, new_height) = if width * 9 > height * 16 {
        ((height * 16 / 9).max(1), height)
    } else {
        (width, (width * 9 / 16).max(1))
    };
    picture.crop_imm(
        (width - new_width) / 2,
        (height - new_height) / 2,
        new_width,
        new_height,
    )
}

fn prune_folder(folder: &Path, max_bytes: u64) -> io::Result<()> {
    let mut files: Vec<(SystemTime, u64, PathBuf)> = folder
        .read_dir()?
        .flatten()
        .filter_map(|entry| {
            let data = entry.metadata().ok().filter(fs::Metadata::is_file)?;
            Some((data.modified().ok()?, data.len(), entry.path()))
        })
        .collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    let mut total = 0;
    for (_, size, path) in files {
        total += size;
        if total > max_bytes {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageFormat;

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = io::Cursor::new(Vec::new());
        DynamicImage::new_rgb8(width, height)
            .write_to(&mut bytes, ImageFormat::Jpeg)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn ajusta_el_tamano_y_rechaza_lo_que_no_es_imagen() {
        let size = |bytes: &[u8]| match decode(bytes) {
            Some(Handle::Rgba { width, height, .. }) => Some((width, height)),
            _ => None,
        };
        assert_eq!(size(&jpeg(360, 202)), Some((359, 202)));
        assert_eq!(size(&jpeg(1280, 720)), Some((480, 270)));
        assert_eq!(size(&jpeg(480, 360)), Some((480, 270)));
        assert_eq!(size(b"<html>"), None);
        assert_eq!(size(&jpeg(360, 202)[..50]), None);
    }

    #[test]
    fn la_foto_del_canal_es_pequena_y_redonda() {
        let Some(Handle::Rgba {
            width,
            height,
            pixels,
            ..
        }) = decode_face(&jpeg(88, 88))
        else {
            panic!("es una imagen");
        };
        let alpha = |x: usize, y: usize| pixels[(y * FACE as usize + x) * 4 + 3];
        assert_eq!((width, height), (FACE, FACE));
        assert_eq!(
            (alpha(0, 0), alpha(5, 5), alpha(32, 0), alpha(32, 32)),
            (0, 0, 253, 255)
        );
        let url = "https://yt3.ggpht.com/a_b=s900-c-k-no-rj";
        assert_eq!(smaller_face(url), "https://yt3.ggpht.com/a_b=s88-c-k-no-rj");
        assert_eq!(
            smaller_face("https://yt3.ggpht.com/a"),
            "https://yt3.ggpht.com/a"
        );
    }

    #[test]
    fn redondea_y_encuentra_el_color() {
        let mut picture = RgbaImage::from_pixel(160, 90, image::Rgba([20, 20, 20, 255]));
        for (x, _, pixel) in picture.enumerate_pixels_mut() {
            if x > 80 {
                pixel.0 = [200, 30, 30, 255];
            }
        }
        round_corners(&mut picture, 5.0);
        assert_eq!(picture.get_pixel(0, 0).0[3], 0);
        assert_eq!(picture.get_pixel(159, 89).0[3], 0);
        assert_eq!(picture.get_pixel(80, 0).0[3], 255);
        let handle = Handle::from_rgba(160, 90, picture.into_raw());
        let color = main_color(&handle).unwrap();
        assert!(color.r > 0.7 && color.g < 0.2, "{color:?}");
    }

    #[test]
    fn solo_descarga_de_youtube() {
        let allowed = |url: &str| is_youtube_image(&Url::parse(url).unwrap());
        assert!(allowed("https://i.ytimg.com/vi/x/hq720.jpg?a=b"));
        assert!(allowed("https://yt3.ggpht.com/abc=s88-c-k"));
        assert!(allowed("https://yt3.googleusercontent.com/abc=s88-c-k"));
        assert!(!allowed("https://lh3.googleusercontent.com/abc"));
        assert!(!allowed("http://i.ytimg.com/x.jpg"));
        assert!(!allowed("https://ytimg.com.example.org/x.jpg"));
        assert!(!allowed("https://localhost/x.jpg"));
    }

    #[test]
    fn borra_primero_las_mas_antiguas() {
        let dir = std::env::temp_dir().join(format!("fastube-prune-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let now = SystemTime::now();
        for (name, age) in [("vieja", 300), ("media", 200), ("nueva", 100)] {
            let file = fs::File::create(dir.join(name)).unwrap();
            file.set_len(10).unwrap();
            file.set_modified(now - Duration::from_secs(age)).unwrap();
        }
        prune_folder(&dir, 20).unwrap();
        assert!(!dir.join("vieja").exists());
        assert!(dir.join("media").exists() && dir.join("nueva").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
