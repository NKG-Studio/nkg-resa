use std::{
    error::Error,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    },
    thread,
};

use eframe::egui;
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage, metadata::Orientation,
};
use lru::LruCache;

const MAX_EDGE: u32 = 2048;
const MAX_BYTES: usize = 192 << 20;
const MAX_CARDS: usize = 4096;
const MAX_SOURCE_EDGE: u32 = 32768;
const MAX_PIXELS: usize = 64 << 20;
const MAX_DECODE_BYTES: usize = 256 << 20;
const STOPPED: &str = "图片解码线程已停止";

struct Job {
    path: Weak<PathBuf>,
    width: u32,
    send: SyncSender<Result<Thumbnail, String>>,
    ctx: egui::Context,
}

struct Thumbnail {
    image: egui::ColorImage,
    aspect: f32,
    // The source or the texture height limit can cap resolution before MAX_EDGE.
    max_width: u32,
}

struct Texture {
    handle: egui::TextureHandle,
    aspect: f32,
    width: u32,
    max_width: u32,
    bytes: usize,
}

struct Pending {
    receive: Receiver<Result<Thumbnail, String>>,
    reserved: usize,
}

struct Card {
    path: Arc<PathBuf>,
    last_pass: u64,
    texture: Option<Texture>,
    pending: Option<Pending>,
    error: Option<String>,
}

impl Card {
    fn bytes(&self) -> usize {
        self.texture.as_ref().map_or(0, |t| t.bytes)
            + self.pending.as_ref().map_or(0, |p| p.reserved)
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.pending else { return };
        match pending.receive.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => self.error = Some(STOPPED.into()),
            Ok(Err(message)) => self.error = Some(message),
            Ok(Ok(Thumbnail {
                image,
                aspect,
                max_width,
            })) => {
                let bytes = image.pixels.len() * 4;
                let width = image.width() as u32;
                let handle = ctx.load_texture("picture", image, egui::TextureOptions::LINEAR);
                self.texture = Some(Texture {
                    handle,
                    aspect,
                    width,
                    max_width,
                    bytes,
                });
            }
        }
        self.pending = None;
    }
}

pub struct Pictures {
    jobs: SyncSender<Job>,
    cards: LruCache<i64, Card>,
    bytes: usize,
    full_pass: Option<u64>,
}

impl Pictures {
    pub fn new() -> Self {
        let (jobs, queue) = mpsc::sync_channel::<Job>(16);
        // One full-size source in memory at a time. A cancelled card releases its
        // receiver and weak path without waiting for the decoder on the UI thread.
        thread::spawn(move || {
            for job in queue {
                if let Some(path) = job.path.upgrade() {
                    let result = decode(&path, job.width).map_err(|e| format!("图片解码失败：{e}"));
                    let _ = job.send.send(result);
                }
                job.ctx.request_repaint();
            }
        });
        Self {
            jobs,
            cards: LruCache::unbounded(),
            bytes: 0,
            full_pass: None,
        }
    }

    pub fn preview(
        &mut self,
        ctx: &egui::Context,
        id: i64,
        path: &Path,
        width: u32,
    ) -> Result<Option<(egui::TextureId, f32)>, String> {
        let pass = ctx.cumulative_pass_nr();
        if self
            .cards
            .peek(&id)
            .is_some_and(|c| c.path.as_path() != path)
        {
            self.remove(id);
        }
        let mut displayed = None;
        let mut level = width.clamp(32, MAX_EDGE).next_power_of_two();
        if let Some(card) = self.cards.get_mut(&id) {
            card.last_pass = pass;
            if card.pending.is_some() {
                self.bytes -= card.bytes();
                card.poll(ctx);
                self.bytes += card.bytes();
            }
            if let Some(message) = &card.error {
                return Err(message.clone());
            }
            if let Some(texture) = &card.texture {
                displayed = Some((texture.handle.id(), texture.aspect));
                level = level.min(texture.max_width);
                // Keep the old level while zooming. Shrink only across two levels
                // to avoid repeatedly decoding near a power-of-two boundary.
                if texture.width >= level && texture.width < level * 4 {
                    return Ok(displayed);
                }
            }
            if card.pending.is_some() {
                return Ok(displayed);
            }
        }
        if self.full_pass == Some(pass) {
            return Ok(displayed);
        }

        // Account for completed jobs even if their cards have left the viewport.
        // Until we know the aspect ratio, reserve for the tallest possible result.
        let reserved = (level * MAX_EDGE * 4) as usize;
        while self.bytes + reserved > MAX_BYTES
            || (displayed.is_none() && self.cards.len() == MAX_CARDS)
        {
            let Some((&old, card)) = self.cards.peek_lru() else {
                break;
            };
            if card.last_pass == pass {
                return Ok(displayed);
            }
            self.remove(old);
        }
        let card = self.cards.get_or_insert_mut(id, || Card {
            path: Arc::new(path.to_owned()),
            last_pass: pass,
            texture: None,
            pending: None,
            error: None,
        });
        let (send, receive) = mpsc::sync_channel(1);
        let job = Job {
            path: Arc::downgrade(&card.path),
            width: level,
            send,
            ctx: ctx.clone(),
        };
        match self.jobs.try_send(job) {
            Ok(()) => {
                card.pending = Some(Pending { receive, reserved });
                self.bytes += reserved;
            }
            Err(TrySendError::Full(_)) => {
                self.full_pass = Some(pass);
                if displayed.is_none() {
                    self.remove(id);
                }
            }
            Err(TrySendError::Disconnected(_)) => return Err(STOPPED.into()),
        }
        Ok(displayed)
    }

    pub fn remove(&mut self, id: i64) {
        if let Some(card) = self.cards.pop(&id) {
            self.bytes -= card.bytes();
        }
    }
}

fn decode(path: &Path, width: u32) -> Result<Thumbnail, Box<dyn Error>> {
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    if reader.format() == Some(ImageFormat::Avif) {
        let mut data = Vec::new();
        reader
            .into_inner()
            .take((64 << 20) + 1)
            .read_to_end(&mut data)?;
        let limits = avif_rust::NativeDecodeLimits::new(
            64 << 20,
            MAX_SOURCE_EDGE as usize,
            MAX_SOURCE_EDGE as usize,
            MAX_PIXELS,
            MAX_DECODE_BYTES,
            8 << 20,
            4 << 20,
            1024,
            4096,
            256,
            8,
            1,
        )
        .with_max_live_allocation_bytes(MAX_DECODE_BYTES)?;
        let frame = avif_rust::decode_frame_bytes_strict_with_limits(&data, &limits)?;
        let rgba = frame.frame().to_rgba8()?;
        let image = RgbaImage::from_raw(rgba.width as u32, rgba.height as u32, rgba.rgba)
            .ok_or("AVIF 像素数据不完整")?;
        return Ok(thumbnail(image.into(), Orientation::NoTransforms, width));
    }

    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_EDGE);
    limits.max_image_height = Some(MAX_SOURCE_EDGE);
    limits.max_alloc = Some(MAX_DECODE_BYTES as u64);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    if w == 0
        || h == 0
        || u64::from(w) * u64::from(h) > MAX_PIXELS as u64
        || decoder.total_bytes() > MAX_DECODE_BYTES as u64
    {
        return Err("图片尺寸超出预览范围".into());
    }
    let orientation = decoder.orientation()?;
    Ok(thumbnail(
        DynamicImage::from_decoder(decoder)?,
        orientation,
        width,
    ))
}

fn thumbnail(mut source: DynamicImage, orientation: Orientation, width: u32) -> Thumbnail {
    let rotated = matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let (w, h) = if rotated {
        (source.height(), source.width())
    } else {
        (source.width(), source.height())
    };
    let aspect = w as f32 / h as f32;
    if w > width || h > MAX_EDGE {
        let (x, y) = if rotated {
            (MAX_EDGE, width)
        } else {
            (width, MAX_EDGE)
        };
        source = source.thumbnail(x, y);
    }
    // Rotate after reducing to avoid a second full-resolution allocation.
    source.apply_orientation(orientation);
    // Use the resampler's actual rounding at the height cap. A one-pixel
    // mismatch would keep requesting an upgrade that can never be satisfied.
    let max_width = if source.height() == MAX_EDGE {
        source.width()
    } else {
        w.min(MAX_EDGE)
    };
    let size = [source.width() as usize, source.height() as usize];
    let image = match source {
        DynamicImage::ImageRgb8(rgb) => egui::ColorImage::from_rgb(size, &rgb),
        DynamicImage::ImageLuma8(gray) => egui::ColorImage::from_gray(size, &gray),
        other => egui::ColorImage::from_rgba_unmultiplied(size, &other.into_rgba8()),
    };
    Thumbnail {
        image,
        aspect,
        max_width,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotated_preview_uses_original_aspect_not_rounded_texture_size() {
        let t = thumbnail(DynamicImage::new_rgb8(301, 100), Orientation::Rotate90, 32);
        assert_eq!(t.image.size, [32, 96]);
        assert_eq!(t.aspect, 100.0 / 301.0);
        assert_eq!(t.max_width, 100);
    }

    #[test]
    fn portrait_reaches_texture_limit_without_stretching_or_repeated_upgrades() {
        let t = thumbnail(
            DynamicImage::new_luma8(80, 4096),
            Orientation::NoTransforms,
            128,
        );
        assert_eq!(t.image.size, [40, 2048]);
        assert_eq!(t.max_width, 40);
        assert_eq!(t.aspect, 80.0 / 4096.0);
    }

    #[test]
    fn preview_preserves_transparency_and_does_not_enlarge_small_sources() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pixel.png");
        RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 0]))
            .save(&path)
            .unwrap();
        let t = decode(&path, 512).unwrap();
        assert_eq!(t.image.size, [1, 1]);
        assert_eq!(t.image.pixels[0], egui::Color32::TRANSPARENT);
    }
}
