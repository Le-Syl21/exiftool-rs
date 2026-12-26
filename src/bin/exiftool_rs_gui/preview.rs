//! The pictures the window shows: the thumbnails of the folder's files and
//! the larger picture of the current one.
//!
//! A picture is the file itself where the `image` crate decodes its type
//! (JPEG, PNG, GIF, BMP, TIFF, WebP), else, and first for a thumbnail, one
//! ExifTool extracts from it (ThumbnailImage, PreviewImage, JpgFromRaw...),
//! which is what a RAW file has. A file with neither (most HEIC and AVIF
//! files, audio, XMP...) has no picture.
//!
//! They are read on two threads, each with an `ExifTool` of its own, so
//! that neither the window nor the reading of the tags waits for them.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Cursor, Seek};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use eframe::egui::{self, ColorImage, TextureHandle};
use exiftool_rs::{ExifTool, Options, Tag, Value};
use image::metadata::Orientation;
use image::{DynamicImage, ImageReader};

/// The longest side of a thumbnail, in pixels.
const THUMB_SIDE: u32 = 256;
/// An embedded picture smaller than this is a thumbnail only if there is
/// nothing better (EXIF's are 160x120).
const THUMB_ENOUGH: u32 = 120;
/// The longest side of the current file's picture, in pixels.
const LARGE_SIDE: u32 = 2048;
/// Above this many thumbnails, those far from the current file are dropped
/// (one takes up to 256 KB).
const MAX_THUMBS: usize = 300;
/// What decoding a picture may allocate, so that a corrupt header cannot
/// ask for all the memory.
const MAX_ALLOC: u64 = 1 << 30;

/// The tags that hold a picture of the file (`ZoomedPreviewImage`,
/// `JpgFromRaw2`... contain these names).
const PICTURE_TAGS: &[&str] = &[
    "ThumbnailImage",
    "PreviewImage",
    "JpgFromRaw",
    "OtherImage",
    "PhotoshopThumbnail",
    "ThumbnailTIFF",
    "PreviewTIFF",
];

/// The MIME types (as ExifTool finds them, from the content) decoded from
/// the file itself. A RAW file has a type of its own: most are TIFF files
/// whose first image is not the photo.
const DECODED_TYPES: &[&str] = &[
    "image/jpeg",
    "image/png",
    "image/apng",
    "image/gif",
    "image/bmp",
    "image/tiff",
    "image/x-tiff-big",
    "image/webp",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// For the strip: the smallest embedded picture that is large enough
    Thumb,
    /// For the panel and the preview, at most this many pixels a side
    Large(u32),
}

/// The `ExifTool` pictures are read with: the embedded pictures' bytes, and
/// all of them (the full-size one may be a duplicate of a smaller one).
pub fn reader() -> ExifTool {
    ExifTool::with_options(Options { binary: true, duplicates: true, ..Options::default() })
}

/// The picture of a file, upright, or `None` if it has none that can be
/// decoded. Never panics: a corrupt file has no picture.
pub fn load(et: &ExifTool, path: &Path, kind: Kind) -> Option<ColorImage> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load_picture(et, path, kind))).ok().flatten()
}

fn load_picture(et: &ExifTool, path: &Path, kind: Kind) -> Option<ColorImage> {
    let tags = et.extract_info(path).ok()?;
    let (side, enough) = match kind {
        Kind::Thumb => (THUMB_SIDE, THUMB_ENOUGH),
        Kind::Large(side) => (side, side),
    };
    let from_file = || {
        let mime = tags.iter().find(|t| t.name == "MIMEType")?;
        if !DECODED_TYPES.contains(&mime.print_value.as_str()) {
            return None;
        }
        decode(BufReader::new(std::fs::File::open(path).ok()?), side)
    };
    // the smallest that is large enough first, then the largest
    let mut embedded = embedded_pictures(&tags);
    embedded.sort_by_key(|(size, _)| if *size >= enough { (false, *size) } else { (true, u32::MAX - *size) });
    let split = embedded.partition_point(|(size, _)| *size >= enough);
    let from_embedded = |list: &[(u32, &[u8])]| list.iter().find_map(|(_, data)| decode(Cursor::new(*data), side));
    let mut picture = match kind {
        Kind::Thumb => from_embedded(&embedded[..split]).or_else(from_file).or_else(|| from_embedded(&embedded[split..])),
        Kind::Large(_) => from_file().or_else(|| from_embedded(&embedded)),
    }?;
    if let Some(o) = orientation(&tags) {
        picture.apply_orientation(o);
    }
    let rgba = picture.into_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

/// The embedded pictures whose header can be read, with their longest side.
fn embedded_pictures(tags: &[Tag]) -> Vec<(u32, &[u8])> {
    tags.iter()
        .filter(|t| PICTURE_TAGS.iter().any(|name| t.name.contains(name)))
        .filter_map(|t| match &t.raw_value {
            Value::Binary(data) => {
                let (w, h) = image_reader(Cursor::new(data.as_slice()))?.into_dimensions().ok()?;
                Some((w.max(h), data.as_slice()))
            }
            _ => None,
        })
        .collect()
}

/// How the picture is to be turned: the Orientation of the main image
/// (IFD0) if there is one.
fn orientation(tags: &[Tag]) -> Option<Orientation> {
    let mut all = tags.iter().filter(|t| t.name == "Orientation");
    let tag = all.clone().find(|t| t.group.family1 == "IFD0").or_else(|| all.next())?;
    Orientation::from_exif(u8::try_from(tag.raw_value.as_u64()?).ok()?)
}

fn image_reader<R: BufRead + Seek>(data: R) -> Option<ImageReader<R>> {
    let mut reader = ImageReader::new(data).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    Some(reader)
}

/// Decodes a picture, no larger than `side` pixels a side.
fn decode<R: BufRead + Seek>(data: R, side: u32) -> Option<DynamicImage> {
    let picture = image_reader(data)?.decode().ok()?;
    // (`thumbnail` would enlarge a smaller one)
    Some(if picture.width().max(picture.height()) > side { picture.thumbnail(side, side) } else { picture })
}

/// A picture to read. The generation tells a picture read before the file
/// was written from one read after.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Job {
    path: PathBuf,
    kind: Kind,
    generation: u64,
}

struct Done {
    job: Job,
    picture: Option<ColorImage>,
}

#[derive(Default)]
struct Queue {
    jobs: Vec<Job>,
    running: Option<Job>,
    closed: bool,
}

/// A thread reading the pictures last asked for, in order.
struct Worker(Arc<(Mutex<Queue>, Condvar)>);

fn lock(queue: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    queue.lock().unwrap_or_else(|e| e.into_inner())
}

impl Worker {
    fn start(ctx: egui::Context, done: Sender<Done>) -> Worker {
        let shared: Arc<(Mutex<Queue>, Condvar)> = Arc::default();
        let worker = Worker(shared.clone());
        std::thread::spawn(move || {
            let (queue, wake) = &*shared;
            let et = reader();
            loop {
                let job = {
                    let mut q = lock(queue);
                    loop {
                        if q.closed {
                            return;
                        }
                        if !q.jobs.is_empty() {
                            break;
                        }
                        q = wake.wait(q).unwrap_or_else(|e| e.into_inner());
                    }
                    let job = q.jobs.remove(0);
                    q.running = Some(job.clone());
                    job
                };
                let picture = load(&et, &job.path, job.kind);
                let sent = done.send(Done { job, picture });
                lock(queue).running = None;
                if sent.is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        worker
    }

    /// What to read now, in place of what was asked for before and has not
    /// been started: going fast through the files leaves no backlog.
    fn ask(&self, mut jobs: Vec<Job>) {
        let (queue, wake) = &*self.0;
        let mut q = lock(queue);
        jobs.retain(|j| q.running.as_ref() != Some(j));
        q.jobs = jobs;
        if !q.jobs.is_empty() {
            wake.notify_one();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let (queue, wake) = &*self.0;
        lock(queue).closed = true;
        wake.notify_one();
    }
}

struct Workers {
    thumbs: Worker,
    large: Worker,
    done: Receiver<Done>,
}

/// What is known of a file's picture.
#[derive(Clone)]
pub enum Picture {
    Loading,
    Ready(TextureHandle),
    /// The file has none
    Missing,
}

impl Picture {
    fn of(read: Option<&Option<TextureHandle>>) -> Picture {
        match read {
            None => Picture::Loading,
            Some(Some(texture)) => Picture::Ready(texture.clone()),
            Some(None) => Picture::Missing,
        }
    }
}

/// The pictures read so far, and the threads reading the others (started
/// by the first request).
#[derive(Default)]
pub struct Loader {
    thumbs: HashMap<PathBuf, Option<TextureHandle>>,
    /// The current file's only
    large: Option<(PathBuf, Option<TextureHandle>)>,
    generation: u64,
    workers: Option<Workers>,
}

impl Loader {
    /// Takes the pictures read since the last frame.
    pub fn receive(&mut self, ctx: &egui::Context) {
        let Some(workers) = &self.workers else {
            return;
        };
        for Done { job, picture } in workers.done.try_iter() {
            if job.generation != self.generation {
                continue;
            }
            let texture = picture.map(|p| ctx.load_texture(job.path.to_string_lossy(), p, egui::TextureOptions::LINEAR));
            match job.kind {
                Kind::Thumb => {
                    self.thumbs.insert(job.path, texture);
                }
                Kind::Large(_) => self.large = Some((job.path, texture)),
            }
        }
    }

    /// Asks for the pictures the window needs now: the current file's
    /// (`large`), and the thumbnails of `visible`, in this order.
    pub fn request(&mut self, ctx: &egui::Context, large: Option<&Path>, visible: &[PathBuf]) {
        let generation = self.generation;
        let job = |path: &Path, kind: Kind| Job { path: path.to_path_buf(), kind, generation };
        let thumbs: Vec<Job> = visible.iter().filter(|p| !self.thumbs.contains_key(*p)).map(|p| job(p, Kind::Thumb)).collect();
        let max_side = ctx.input(|i| i.max_texture_side).min(LARGE_SIDE as usize) as u32;
        let large: Vec<Job> = large
            .filter(|p| self.large.as_ref().is_none_or(|(have, _)| have != p))
            .map(|p| job(p, Kind::Large(max_side)))
            .into_iter()
            .collect();
        if self.workers.is_none() {
            if thumbs.is_empty() && large.is_empty() {
                return;
            }
            let (sender, done) = std::sync::mpsc::channel();
            self.workers = Some(Workers {
                thumbs: Worker::start(ctx.clone(), sender.clone()),
                large: Worker::start(ctx.clone(), sender),
                done,
            });
        }
        if let Some(workers) = &self.workers {
            workers.thumbs.ask(thumbs);
            workers.large.ask(large);
        }
    }

    /// Drops the thumbnails far from the current file, when there are many.
    pub fn trim(&mut self, files: &[PathBuf], current: usize, visible: &[PathBuf]) {
        if self.thumbs.len() <= MAX_THUMBS {
            return;
        }
        let start = current.saturating_sub(MAX_THUMBS / 3).min(files.len());
        let end = (current + MAX_THUMBS / 3).min(files.len());
        let keep: HashSet<&PathBuf> = files[start..end].iter().chain(visible).collect();
        self.thumbs.retain(|path, _| keep.contains(path));
    }

    /// The file was written: its pictures are to be read again (its
    /// Orientation may have changed), and those being read are out of date.
    pub fn invalidate(&mut self, path: &Path) {
        self.generation += 1;
        self.thumbs.remove(path);
        self.large = self.large.take().filter(|(p, _)| p != path);
    }

    pub fn thumb(&self, path: &Path) -> Picture {
        Picture::of(self.thumbs.get(path))
    }

    /// The current file's picture; its thumbnail until it is read.
    pub fn large(&self, path: &Path) -> Picture {
        let large = Picture::of(self.large.as_ref().filter(|(p, _)| p == path).map(|(_, texture)| texture));
        match (large, self.thumb(path)) {
            (Picture::Loading | Picture::Missing, Picture::Ready(texture)) => Picture::Ready(texture),
            (large, _) => large,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/images").join(name)
    }

    #[test]
    fn embedded_pictures_are_found_with_their_size() {
        let tags = reader().extract_info(file("ExifTool.jpg")).unwrap();
        let mut sizes: Vec<usize> = embedded_pictures(&tags).iter().map(|(_, data)| data.len()).collect();
        sizes.sort();
        assert!(sizes.contains(&1558) && sizes.contains(&5777), "{sizes:?}");
    }

    #[test]
    fn the_types_the_image_crate_decodes_have_a_picture() {
        let et = reader();
        for name in ["ExifTool.jpg", "Canon.jpg", "PNG.png", "GIF.gif", "BMP.bmp", "RIFF.webp"] {
            for kind in [Kind::Thumb, Kind::Large(LARGE_SIDE)] {
                let picture = load(&et, &file(name), kind).unwrap_or_else(|| panic!("{name} {kind:?}"));
                assert!(picture.width() > 0 && picture.height() > 0);
            }
        }
    }

    #[test]
    fn a_file_with_no_picture_has_none() {
        let et = reader();
        // (Nikon.nef's JpgFromRaw is 29 bytes that are no JPEG)
        for name in ["Nikon.nef", "MP3.mp3", "PLUS.xmp", "PDF.pdf", "no_such_file.jpg"] {
            assert!(load(&et, &file(name), Kind::Thumb).is_none(), "{name}");
            assert!(load(&et, &file(name), Kind::Large(LARGE_SIDE)).is_none(), "{name}");
        }
    }

    #[test]
    fn a_picture_is_upright_and_within_its_size() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/scratch/gui_preview");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wide.jpg");
        image::RgbImage::new(800, 400).save(&path).unwrap();
        let et = reader();
        let size = |kind| load(&et, &path, kind).map(|p| [p.width(), p.height()]).unwrap();
        assert_eq!(size(Kind::Large(LARGE_SIDE)), [800, 400]);
        assert_eq!(size(Kind::Large(100)), [100, 50]);
        assert_eq!(size(Kind::Thumb), [256, 128]);
        let mut writer = ExifTool::new();
        writer.set_new_value("Orientation", Some("Rotate 90 CW"));
        writer.write_info(&path, &path).unwrap();
        assert_eq!(size(Kind::Large(LARGE_SIDE)), [400, 800]);
        assert_eq!(size(Kind::Thumb), [128, 256]);
    }
}
