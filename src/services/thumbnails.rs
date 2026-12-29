//! Descarga las miniaturas, las reduce y las guarda en disco.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};
use std::{fs, io};

use iced::widget::image::Handle;
use image::{DynamicImage, ImageReader, Limits};
use reqwest::{Client, Url};
use tokio::sync::Semaphore;
use tokio::task::spawn_blocking;

use super::cache_dir;
use crate::models::VideoId;
use crate::storage::write_atomic;

const MAX_DOWNLOADS: usize = 6;
const MAX_BYTES: usize = 2 * 1024 * 1024;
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
    let path = folder().ok()?.join(id.file_stem());
    let cached = {
        let path = path.clone();
        spawn_blocking(move || decode(&fs::read(path).ok()?)).await
    };
    if let Ok(Some(handle)) = cached {
        return Some(handle);
    }

    let bytes = {
        let _permit = DOWNLOADS.acquire().await.ok()?;
        download(&url).await?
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

/// Borra las miniaturas más antiguas si ocupan demasiado.
pub async fn prune() {
    let _ = spawn_blocking(|| prune_folder(&folder()?, MAX_DISK_BYTES)).await;
}

fn folder() -> io::Result<PathBuf> {
    Ok(cache_dir()?.join("thumbnails"))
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
        && url
            .host_str()
            .is_some_and(|host| host == "ytimg.com" || host.ends_with(".ytimg.com"))
}

fn decode(bytes: &[u8]) -> Option<Handle> {
    let mut reader = ImageReader::new(io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let mut picture = crop_to_16_9(reader.decode().ok()?);
    if picture.width() > MAX_SIZE.0 || picture.height() > MAX_SIZE.1 {
        picture = picture.thumbnail(MAX_SIZE.0, MAX_SIZE.1);
    }
    let pixels = picture.into_rgba8();
    Some(Handle::from_rgba(
        pixels.width(),
        pixels.height(),
        pixels.into_raw(),
    ))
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
    fn solo_descarga_de_youtube() {
        let allowed = |url: &str| is_youtube_image(&Url::parse(url).unwrap());
        assert!(allowed("https://i.ytimg.com/vi/x/hq720.jpg?a=b"));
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
