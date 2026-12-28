//! The root crate's `ExifTool` API (`exiftool_rs::ExifTool`), over
//! Image::ExifTool itself: each method calls the ExifTool method a Perl
//! program would (see `docs/port/API.md`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io::{BufWriter, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::interp::eval::io::{FileHandle, Output};
use crate::interp::Want;
use crate::perl::Value as PV;

use super::engine::{self, call, pv_array, pv_path, pv_str, Engine};
use super::error::{Error, Result};
use super::extension::{self, FormatExtension};
use super::file_type::{self, FileType};
use super::tag::Tag;
use super::value::Value;

/// Processing options for metadata extraction.
#[derive(Debug, Clone)]
pub struct Options {
    /// Include duplicate tags (different groups may have same tag name).
    /// ExifTool's `Duplicates` option.
    pub duplicates: bool,
    /// Apply print conversions (human-readable values) in
    /// [`ExifTool::image_info`]. A [`Tag`] always has both its
    /// `print_value` and its `raw_value`.
    pub print_conv: bool,
    /// Fast scan level (ExifTool's `FastScan` option).
    pub fast_scan: u8,
    /// Only extract these tags (empty = all): the tag list of ExifTool's
    /// `ImageInfo`, so `Group:Tag` and `Group:*` work as there.
    pub requested_tags: Vec<String>,
    /// Extract embedded documents/data (ExifTool's `ExtractEmbedded`; like
    /// the exiftool application's `-ee`, it turns `Duplicates` on).
    pub extract_embedded: u8,
    /// Show unknown tags: 0=off, 1=-u, 2=-U (ExifTool's `Unknown` option).
    pub show_unknown: u8,
    /// Process compressed data in files (ExifTool's `Compress`, `-z`).
    pub process_compressed: bool,
    /// Use the MWG (Metadata Working Group) composite tags for reading and
    /// writing (Image::ExifTool::MWG, `-use MWG`).
    pub use_mwg: bool,
    /// Reverse-geocode `Geolocation*` tags from GPS coordinates
    /// (ExifTool's `Geolocation` API option). Off by default, like ExifTool.
    pub geolocation: bool,
    /// Output structured XMP (ExifTool's `Struct` option, `-struct`): a
    /// struct-valued property becomes one tag holding a [`Value::Struct`]
    /// (or a list of them) instead of its flattened fields.
    ///
    /// [`Value::Struct`]: super::value::Value::Struct
    pub struct_output: bool,
    /// Language of tag descriptions and printed values (ExifTool's `Lang`
    /// option, `-lang`): `None` or `"en"` for English, one of ExifTool's
    /// languages (`fr`, `de`, `ja`, `zh_cn`...), or one exiftool-rs adds
    /// (`ar`, `bn`, `hi`, `pt`). `zh` is `zh_cn`, and `zh-CN` is `zh_cn`, as
    /// `-lang` takes it. A language ExifTool does not have is ignored, as
    /// ExifTool ignores it. Writing takes values in this language too.
    pub lang: Option<String>,
    /// Run each call on an interpreter of its own (with a new
    /// Image::ExifTool object), as separate runs of the exiftool
    /// application, so that no call depends on the ones before it. Off by
    /// default: an `ExifTool` keeps one interpreter and one Image::ExifTool
    /// object for all its calls, as a Perl program reusing one
    /// `Image::ExifTool->new` object for file after file, with the state
    /// ExifTool carries from one file to the next in Perl (see
    /// `docs/port/API.md`), and without starting an interpreter (about
    /// 16 ms) for each call.
    pub fresh_interpreter: bool,
    /// Extract binary data (ExifTool's `Binary` option, `-b`): a preview
    /// image, a thumbnail, a JpgFromRaw... has its bytes as its `raw_value`
    /// ([`Value::Binary`]) where ExifTool otherwise leaves them out (the raw
    /// value is then the `(Binary data N bytes, use -b option to extract)`
    /// text). A tag named in `requested_tags` has its bytes either way, as
    /// with ExifTool. The printed value stays the `(Binary data N bytes,
    /// ...)` text.
    ///
    /// [`Value::Binary`]: super::value::Value::Binary
    pub binary: bool,
    /// Trim string values: strip the white space and invisible characters
    /// at the start and end of each printed value and each text raw value
    /// (in a list or a structure, of each item): ASCII white space, NUL and
    /// the other C0 controls, DEL, C1 controls, and Unicode white space, zero-width
    /// characters and BOM (U+00A0, U+2000-U+200F, U+2028, U+2029, U+202F,
    /// U+205F, U+2060, U+3000, U+FEFF...). Binary values are never touched.
    /// Off by default: values are ExifTool's, as `exiftool -j` gives them.
    pub trim: bool,
    /// Keep the original of a file written in place: it is renamed to
    /// `FILE_original` when the new file takes its place, as the exiftool
    /// application does without `-overwrite_original` (its
    /// `-restore_original` puts it back). One that is already there is kept
    /// instead: it is the file as it was before its first write. A write
    /// that changes nothing, or only the dates of the file itself, keeps
    /// none. Off by default.
    pub keep_original: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            duplicates: false,
            print_conv: true,
            fast_scan: 0,
            requested_tags: Vec::new(),
            extract_embedded: 0,
            show_unknown: 0,
            process_compressed: false,
            use_mwg: false,
            geolocation: false,
            struct_output: false,
            lang: None,
            fresh_interpreter: false,
            binary: false,
            trim: false,
            keep_original: false,
        }
    }
}

impl Options {
    /// The ExifTool options for reading.
    fn read_options(&self) -> Vec<PV> {
        let mut o: Vec<(&str, PV)> = vec![
            ("PrintConv", PV::Int(1)),
            ("Duplicates", PV::Int((self.duplicates || self.extract_embedded > 0) as i64)),
            ("Struct", PV::Int(self.struct_output as i64)),
            // the TIFF format of each value (family 6 group), to type numbers
            ("SaveFormat", PV::Int(1)),
        ];
        if self.binary {
            o.push(("Binary", PV::Int(1)));
        }
        if self.fast_scan > 0 {
            o.push(("FastScan", PV::Int(self.fast_scan as i64)));
        }
        if self.extract_embedded > 0 {
            o.push(("ExtractEmbedded", PV::Int(self.extract_embedded as i64)));
        }
        if self.show_unknown > 0 {
            o.push(("Unknown", PV::Int(self.show_unknown as i64)));
        }
        if self.process_compressed {
            o.push(("Compress", PV::Int(1)));
        }
        if self.geolocation {
            o.push(("Geolocation", PV::Int(1)));
        }
        if let Some(lang) = self.lang_code() {
            o.push(("Lang", pv_str(&lang)));
        }
        flatten(o)
    }

    /// The ExifTool options for writing: values are given in their printed
    /// form, as the root crate takes them (a number is still accepted where
    /// ExifTool's inverse conversion takes one).
    fn write_options(&self) -> Vec<PV> {
        let mut o: Vec<(&str, PV)> = vec![("PrintConv", PV::Int(1))];
        if self.process_compressed {
            o.push(("Compress", PV::Int(1)));
        }
        // (ExifTool takes a translated PrintConv value back when its
        // language is set)
        if let Some(lang) = self.lang_code() {
            o.push(("Lang", pv_str(&lang)));
        }
        flatten(o)
    }

    /// `lang` as ExifTool's `Lang` option takes it: lower case with
    /// underlines, as the exiftool application makes it (`zh-CN` is
    /// `zh_cn`), and `zh` for `zh_cn`. `None` for English.
    fn lang_code(&self) -> Option<String> {
        let lang = self.lang.as_deref()?.trim().replace('-', "_").to_ascii_lowercase();
        match lang.as_str() {
            "" | "en" => None,
            "zh" => Some("zh_cn".to_string()),
            _ => Some(lang),
        }
    }
}

fn flatten(o: Vec<(&str, PV)>) -> Vec<PV> {
    o.into_iter().flat_map(|(k, v)| [pv_str(k), v]).collect()
}

/// A queued tag change for writing.
#[derive(Debug, Clone)]
pub struct NewValue {
    /// Tag name (e.g., "Artist", "Copyright", "XMP:Title")
    pub tag: String,
    /// Group prefix if specified (e.g., "EXIF", "XMP", "IPTC")
    pub group: Option<String>,
    /// New value (None = delete tag)
    pub value: Option<String>,
}

impl NewValue {
    /// `Group:Tag`, as ExifTool's SetNewValue takes it.
    fn name(&self) -> String {
        match &self.group {
            Some(g) => format!("{g}:{}", self.tag),
            None => self.tag.clone(),
        }
    }

    /// Whether this sets a date of the file itself (FileModifyDate,
    /// FileCreateDate), not one of its metadata.
    fn is_file_date(&self) -> bool {
        let is = |s: &str, names: [&str; 2]| names.iter().any(|n| s.eq_ignore_ascii_case(n));
        self.value.is_some() && is(&self.tag, ["FileModifyDate", "FileCreateDate"]) && self.group.as_deref().is_none_or(|g| is(g, ["File", "System"]))
    }

    /// `-Group:Tag=value`, as the request would be written on a command line.
    fn describe(&self) -> String {
        let name = self.name();
        match &self.value {
            Some(v) => format!("{name}={v}"),
            None => format!("{name}= (delete)"),
        }
    }
}

/// One queued request, replayed on ExifTool in order by `write_info`.
#[derive(Debug, Clone)]
enum Request {
    /// `SetNewValue`
    Set(NewValue),
    /// `SetNewValuesFromFile`
    Copy { path: PathBuf, tags: Vec<String> },
}

/// The main ExifTool engine — read, write, and edit metadata.
///
/// # Reading metadata
/// ```no_run
/// use exiftool_rs::ExifTool;
///
/// let et = ExifTool::new();
///
/// // Full tag structs
/// let tags = et.extract_info("photo.jpg").unwrap();
/// for tag in &tags {
///     println!("[{}] {}: {}", tag.group.family0, tag.name, tag.print_value);
/// }
///
/// // Simple name→value map
/// let info = et.image_info("photo.jpg").unwrap();
/// println!("Camera: {}", info.get("Model").unwrap_or(&String::new()));
/// ```
///
/// # Writing metadata
/// ```no_run
/// use exiftool_rs::ExifTool;
///
/// let mut et = ExifTool::new();
/// et.set_new_value("Artist", Some("John Doe"));
/// et.set_new_value("Copyright", Some("2024"));
/// et.write_info("input.jpg", "output.jpg").unwrap();
/// ```
pub struct ExifTool {
    options: Options,
    requests: Vec<Request>,
    /// What the last `write_info` call was warned about (see [`ExifTool::write_warnings`]).
    write_warnings: std::sync::Mutex<Vec<String>>,
    /// The interpreter running Image::ExifTool for this object's calls.
    engine: Engine,
    /// The writers `write_info` calls for a type ExifTool cannot write,
    /// the last registered first.
    extensions: Vec<std::sync::Arc<dyn FormatExtension>>,
}

/// What a read is of: a file, or data in memory.
enum Source {
    Path(PathBuf),
    Data(Vec<u8>),
}

/// Result of metadata extraction: maps tag names to display values.
pub type ImageInfo = HashMap<String, String>;

/// A tag read by ExifTool: its tag key (`Name`, `Name (1)`...), the tag, its
/// write group, and whether ExifTool can write it.
struct ReadTag {
    key: String,
    tag: Tag,
    write_group: Option<String>,
    writable: bool,
}

impl ExifTool {
    /// Create a new ExifTool instance with default options.
    pub fn new() -> Self {
        Self::with_options(Options::default())
    }

    /// Create a new ExifTool instance with custom options.
    pub fn with_options(options: Options) -> Self {
        Self {
            options,
            requests: Vec::new(),
            write_warnings: std::sync::Mutex::new(Vec::new()),
            engine: Engine::default(),
            extensions: extension::builtin(),
        }
    }

    /// Add a writer for file types ExifTool cannot write (see
    /// [`FormatExtension`]). It goes before those already there, the
    /// built-in ones included: the last registered for a type writes it.
    pub fn register_extension<E: FormatExtension + 'static>(&mut self, ext: E) {
        self.extensions.push(std::sync::Arc::new(ext));
    }

    /// Remove every extension, the built-in ones too: `write_info` then
    /// writes what ExifTool writes, and refuses the rest as ExifTool does.
    pub fn clear_extensions(&mut self) {
        self.extensions.clear();
    }

    /// Get a mutable reference to the options.
    pub fn options_mut(&mut self) -> &mut Options {
        &mut self.options
    }

    /// Get a reference to the options.
    pub fn options(&self) -> &Options {
        &self.options
    }

    // ================================================================
    // Writing API
    // ================================================================

    /// Queue a new tag value for writing: ExifTool's `SetNewValue`, as the
    /// exiftool application calls it for `-TAG=VALUE` (so several values
    /// for a list tag add up, and a protected tag named explicitly is
    /// written).
    ///
    /// # Arguments
    /// * `tag` - Tag name, optionally prefixed with group (e.g., "Artist", "XMP:Title", "EXIF:Copyright")
    /// * `value` - New value, or None to delete the tag
    pub fn set_new_value(&mut self, tag: &str, value: Option<&str>) {
        let (group, tag_name) = match tag.find(':') {
            Some(colon_pos) => (Some(tag[..colon_pos].to_string()), tag[colon_pos + 1..].to_string()),
            None => (None, tag.to_string()),
        };
        self.requests.push(Request::Set(NewValue {
            tag: tag_name,
            group,
            value: value.map(|v| v.to_string()),
        }));
    }

    /// Clear all queued new values.
    pub fn clear_new_values(&mut self) {
        self.requests.clear();
    }

    /// Copy tags from a source file, queuing them as new values: ExifTool's
    /// `SetNewValuesFromFile` (which reads the source with duplicates).
    /// Optionally filter by tag names (its tag list).
    ///
    /// Returns the number of tags it sets, as the exiftool application
    /// counts them for `-tagsFromFile`. A request queued after this one
    /// overrides it, as with ExifTool (a deletion queued after a copy wins).
    pub fn set_new_values_from_file<P: AsRef<Path>>(&mut self, src_path: P, tags_to_copy: Option<&[&str]>) -> Result<u32> {
        let path = src_path.as_ref().to_path_buf();
        fs::File::open(&path).map_err(Error::Io)?;
        let tags: Vec<String> = tags_to_copy.unwrap_or(&[]).iter().map(|t| t.to_string()).collect();
        let options = self.options.clone();
        let (p, t) = (path.clone(), tags.clone());
        let (count, error) = self.run(move |it| -> Result<(u32, Option<String>)> {
            let args = vec![pv_path(&p), pv_array(t.iter().map(|t| pv_str(t)).collect()), pv_array(options.write_options())];
            let r = call(it, "CountCopy", args, Want::Scalar)?;
            let f = engine::array(r.first().unwrap_or(&PV::Undef));
            let n = f.first().map(PV::to_i64).unwrap_or(0).max(0) as u32;
            Ok((n, f.get(1).and_then(engine::opt_text)))
        })?;
        if let Some(e) = error {
            return Err(Error::InvalidData(e));
        }
        self.requests.push(Request::Copy { path, tags });
        Ok(count)
    }

    /// Set a file's name based on a tag value.
    pub fn set_file_name_from_tag<P: AsRef<Path>>(&self, path: P, tag_name: &str, template: &str) -> Result<String> {
        let path = path.as_ref();
        let tags = self.extract_info(path)?;

        let tag_value = tags
            .iter()
            .find(|t| t.name.to_lowercase() == tag_name.to_lowercase())
            .map(|t| &t.print_value)
            .ok_or_else(|| Error::TagNotFound(tag_name.to_string()))?;

        // Template: "prefix%vsuffix.ext", or the tag value with the file's extension
        let new_name = if template.contains('%') {
            template.replace("%v", value_to_filename(tag_value).as_str())
        } else {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let clean = value_to_filename(tag_value);
            if ext.is_empty() {
                clean
            } else {
                format!("{}.{}", clean, ext)
            }
        };

        let parent = path.parent().unwrap_or(Path::new(""));
        let new_path = parent.join(&new_name);

        fs::rename(path, &new_path).map_err(Error::Io)?;
        Ok(new_path.to_string_lossy().to_string())
    }

    /// Write queued changes to a file: ExifTool's `WriteInfo`, with the
    /// requests replayed in the order they were queued.
    ///
    /// If `dst_path` is the same as `src_path`, the file is modified in place.
    /// Either way the output goes to a new temporary file next to `dst_path`
    /// (with the permissions of the file it replaces), renamed over it once
    /// complete, and removed if anything fails. The file replaced in place
    /// is lost, unless [`Options::keep_original`] is set.
    ///
    /// Returns the number of queued requests that changed the file, checked
    /// by reading the result back: a written tag must be there with a value
    /// the file did not have, a deleted tag or group must be gone. Deleting a
    /// tag the file does not have, or writing the value it already has,
    /// changes nothing, so it is not counted, but it is not an error either.
    /// When the write changes nothing (ExifTool's `WriteInfo` returns 2,
    /// "1 image files unchanged"; or the new file has the same bytes, as
    /// when every value written is the one already there, which `WriteInfo`
    /// still reports as an update; for an extension, also a file with the
    /// same values), the call returns `Ok(0)`: in place, the file is left
    /// alone (no rename, the same modification time, and no temporary file
    /// for a file up to 64 MB: a larger one is written to it as ExifTool
    /// goes, not held in memory); a distinct `dst_path` gets the unchanged
    /// copy (ExifTool's "1 image files copied").
    ///
    /// When none of the queued requests can be written at all (a tag
    /// ExifTool does not define, a group the file cannot have), a distinct
    /// `dst_path` gets ExifTool's unchanged copy and the call returns
    /// `Ok(0)`; in place, the call fails and leaves the file alone
    /// (ExifTool's "Nothing to do."). ExifTool's
    /// warnings ("Tag 'X' is not defined"...) are kept for
    /// [`write_warnings`](Self::write_warnings).
    ///
    /// `FileModifyDate` and `FileCreateDate` (Windows only) set the dates of
    /// `dst_path` itself, once its content is written; each one set is
    /// counted.
    pub fn write_info<P: AsRef<Path>, Q: AsRef<Path>>(&self, src_path: P, dst_path: Q) -> Result<u32> {
        let src_path = src_path.as_ref();
        let dst_path = dst_path.as_ref();
        self.set_write_warnings(Vec::new());
        fs::File::open(src_path).map_err(Error::Io)?;

        let dates: Vec<NewValue> = self.requests.iter().filter_map(|r| match r {
            Request::Set(nv) if nv.is_file_date() => Some(nv.clone()),
            _ => None,
        }).collect();
        if dates.is_empty() {
            return self.write_content(src_path, dst_path)?.map_err(Error::UnsupportedFileType);
        }
        // (the content is left alone when only the file's dates change)
        let content = if dates.len() == self.requests.len() && same_file(src_path, dst_path) {
            Err(nothing_to_do(&dates))
        } else {
            self.write_content(src_path, dst_path)?
        };
        let set = self.write_file_dates(dst_path, &dates)?;
        match content {
            Ok(n) => Ok(n + set),
            Err(_) if set > 0 => Ok(set),
            Err(e) => Err(Error::UnsupportedFileType(e)),
        }
    }

    /// Set the dates of the file itself: ExifTool's `SetFileModifyDate`.
    /// Returns how many were set, and adds its warnings to those of the write.
    fn write_file_dates(&self, path: &Path, dates: &[NewValue]) -> Result<u32> {
        let (path, dates, options) = (path.to_path_buf(), dates.to_vec(), self.options.clone());
        let (set, new) = self.run(move |it| -> Result<_> {
            let ops = dates.iter().map(|nv| pv_array(vec![pv_str("set"), pv_str(&nv.name()), nv.value.as_deref().map(pv_str).unwrap_or(PV::Undef)])).collect();
            let r = call(it, "WriteFileDates", vec![pv_path(&path), pv_array(ops), pv_array(options.write_options())], Want::Scalar)?;
            let f = engine::array(r.first().unwrap_or(&PV::Undef));
            let warnings: Vec<String> = f.get(1).map(engine::array).unwrap_or_default().iter().map(engine::text).collect();
            Ok((f.first().map(PV::to_i64).unwrap_or(0) as u32, warnings))
        })?;
        let mut warnings = self.write_warnings();
        for w in new {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
        self.set_write_warnings(warnings);
        Ok(set)
    }

    /// The content's part of [`write_info`](Self::write_info). The inner
    /// error is "nothing to do": the file was left alone.
    fn write_content(&self, src_path: &Path, dst_path: &Path) -> Result<std::result::Result<u32, String>> {
        let requests = self.requests.clone();
        let options = self.options.clone();
        let (src, dst) = (src_path.to_path_buf(), dst_path.to_path_buf());
        let in_place = same_file(src_path, dst_path);
        let (rtn, output, warnings, error) = self.run(move |it| -> Result<_> {
            let ops: Vec<PV> = requests
                .iter()
                .map(|r| match r {
                    Request::Set(nv) => pv_array(vec![pv_str("set"), pv_str(&nv.name()), nv.value.as_deref().map(pv_str).unwrap_or(PV::Undef)]),
                    Request::Copy { path, tags } => pv_array(vec![pv_str("copy"), pv_path(path), pv_array(tags.iter().map(|t| pv_str(t)).collect())]),
                })
                .collect();
            let len = fs::metadata(&src).map_err(Error::Io)?.len();
            let (output, temp) = if len <= MAX_IN_MEMORY {
                // (with room for the metadata added)
                (Output::Memory(Cursor::new(Vec::with_capacity(len as usize + 0x10000))), None)
            } else {
                let (temp, file) = TempFile::create(&dst)?;
                (Output::File(BufWriter::new(file)), Some(temp))
            };
            let handle = Rc::new(RefCell::new(FileHandle { output: Some(output), ..Default::default() }));
            let args = vec![pv_path(&src), pv_path(&dst), PV::Handle(handle.clone()), pv_array(ops), pv_array(options.write_options())];
            let r = call(it, "Write", args, Want::Scalar)?;
            let f = engine::array(r.first().unwrap_or(&PV::Undef));
            let rtn = f.first().map(PV::to_i64).unwrap_or(0);
            let output = match (handle.take().output, temp) {
                (Some(Output::File(file)), Some(temp)) => {
                    // (closed here: it is read back by its name)
                    let file = file.into_inner().map_err(|e| Error::Io(e.into_error()))?;
                    if rtn == 1 || !in_place {
                        file.sync_all().ok();
                    }
                    NewContent::File(temp)
                }
                (Some(Output::Memory(bytes)), _) => NewContent::Memory(bytes.into_inner()),
                _ => return Err(Error::InvalidData("ExifTool closed the output file".into())),
            };
            let warnings: Vec<String> = f.get(1).map(engine::array).unwrap_or_default().iter().map(engine::text).collect();
            Ok((rtn, output, warnings, f.get(2).and_then(engine::opt_text)))
        })?;
        self.set_write_warnings(warnings);
        // Unchanged: ExifTool's WriteInfo returns 2 for a file it left as it
        // was (nothing written: a deletion of what is not there), and a
        // rewrite with the same bytes (the values already there, which
        // WriteInfo still reports as written) changes nothing either.
        let (output, unchanged, by_extension_edits) = if rtn != 0 {
            let unchanged = rtn == 2 || output.is_in(src_path).map_err(Error::Io)?;
            (output, unchanged, None)
        } else if let Some((output, edits)) = self.write_by_extension(src_path, dst_path)? {
            // (ExifTool's warnings about these requests, "Sorry, ID3:Title
            // doesn't exist or isn't writable"..., do not hold)
            self.set_write_warnings(Vec::new());
            let output = NewContent::Memory(output);
            let unchanged = output.is_in(src_path).map_err(Error::Io)?;
            (output, unchanged, Some(edits))
        } else {
            let msg = error.unwrap_or_else(|| "ExifTool could not write the file".to_string());
            return Err(if msg.contains("not yet supported") || msg.contains("Can't write") || msg.contains("not supported") {
                Error::UnsupportedFileType(msg)
            } else {
                Error::InvalidData(msg)
            });
        };

        // (an extension's: the edits it was given)
        let by_extension = by_extension_edits.is_some();
        let requests = match by_extension_edits {
            Some(edits) => edits,
            None => self.counted_requests(None),
        };
        // (the dates of the file itself are not in its content: write_info
        // sets and counts them)
        let requests: Vec<NewValue> = requests.into_iter().filter(|nv| !nv.is_file_date()).collect();
        let none_written = |skipped: usize| !requests.is_empty() && skipped == requests.len();
        if unchanged {
            // Nothing is counted. In place, the file is left alone, as the
            // exiftool application leaves it ("1 image files unchanged": no
            // rename), unless none of the requests could be written
            // ("Nothing to do."); a new destination gets the unchanged copy
            // ("1 image files copied").
            if in_place {
                let (_, skipped) = self.count_applied(src_path, src_path, &requests);
                return Ok(if none_written(skipped) { Err(nothing_to_do(&requests)) } else { Ok(0) });
            }
            output.into_temp(dst_path)?.persist(dst_path)?;
            return Ok(Ok(0));
        }
        let temp = output.into_temp(dst_path)?;
        let (applied, skipped) = self.count_applied(src_path, temp.path(), &requests);
        if in_place {
            if none_written(skipped) {
                return Ok(Err(nothing_to_do(&requests)));
            }
            // (an extension that rewrote the file the same, its values as
            // they were: unchanged too)
            if by_extension && applied == 0 {
                return Ok(Ok(0));
            }
        }
        if in_place && self.options.keep_original {
            temp.persist_keeping_original(dst_path)?;
        } else {
            temp.persist(dst_path)?;
        }
        Ok(Ok(if none_written(skipped) { 0 } else { applied }))
    }

    /// The new file an extension writes for a source ExifTool cannot
    /// write, and the edits it was given: `None` when ExifTool can write
    /// the source's type (`CanWrite`) or no extension writes it, or when
    /// ExifTool gives the destination's name a type the extension does not
    /// write.
    fn write_by_extension(&self, src: &Path, dst: &Path) -> Result<Option<(Vec<u8>, Vec<NewValue>)>> {
        if self.extensions.is_empty() {
            return Ok(None);
        }
        let (s, d) = (src.to_path_buf(), dst.to_path_buf());
        let (file_type, can_write, dst_type) = self.run(move |it| -> Result<_> {
            let r = call(it, "WriteTypes", vec![pv_path(&s), pv_path(&d)], Want::Scalar)?;
            let f = engine::array(r.first().unwrap_or(&PV::Undef));
            let get = |i: usize| f.get(i).and_then(engine::opt_text);
            Ok((get(0), f.get(1).is_some_and(PV::truthy), get(2)))
        })?;
        let Some(file_type) = file_type.filter(|_| !can_write) else { return Ok(None) };
        let Some(ext) = self.extensions.iter().rev().find(|e| extension::handles(e.as_ref(), &file_type)) else { return Ok(None) };
        if dst_type.is_some_and(|t| !extension::handles(ext.as_ref(), &t)) {
            return Ok(None);
        }
        let input = fs::read(src).map_err(Error::Io)?;
        let edits = self.counted_requests(Some((ext.as_ref(), &file_type)));
        ext.write(&input, &file_type, &edits).map(|output| Some((output, edits)))
    }

    /// The warnings of the last [`write_info`](Self::write_info) call, as
    /// ExifTool gave them: those of `SetNewValue` ("Tag 'X' is not
    /// defined"...), of `SetNewValuesFromFile`, and of `WriteInfo`.
    pub fn write_warnings(&self) -> Vec<String> {
        self.write_warnings.lock().map(|w| w.clone()).unwrap_or_default()
    }

    fn set_write_warnings(&self, warnings: Vec<String>) {
        if let Ok(mut w) = self.write_warnings.lock() {
            *w = warnings;
        }
    }

    /// The requests as `write_info` counts them, and as an extension gets
    /// them: a copy stands for each new value it queues, as ExifTool's
    /// `SetNewValuesFromFile` queues it (see [`copy_edits`](Self::copy_edits)),
    /// unless a later request is for the same tag (or a whole group), which
    /// overrides it. For an extension writing a file of type `file_type`
    /// (`target`), the tags a copy queues without a destination group are
    /// the edits its [`copy_edits`](FormatExtension::copy_edits) gives for
    /// them, in their place.
    fn counted_requests(&self, target: Option<(&dyn FormatExtension, &str)>) -> Vec<NewValue> {
        let mut out = Vec::new();
        for (i, r) in self.requests.iter().enumerate() {
            match r {
                Request::Set(nv) => out.push(nv.clone()),
                Request::Copy { path, tags } => {
                    let later = &self.requests[i + 1..];
                    let overridden = |name: &str| later.iter().any(|r| matches!(r, Request::Set(nv) if nv.tag.eq_ignore_ascii_case(name) || is_all(&nv.tag)));
                    let mut edits: Vec<NewValue> = Vec::new();
                    let mut copied: Vec<extension::CopiedTag> = Vec::new();
                    // (where the group-less ones go, among the others)
                    let mut at = None;
                    for (nv, family0, family1) in self.copy_edits(path, tags) {
                        match (target, &nv.group, nv.value) {
                            (Some(_), None, Some(value)) => {
                                at.get_or_insert(edits.len());
                                copied.push(extension::CopiedTag { tag: nv.tag, value, family0, family1 });
                            }
                            (_, _, value) => edits.push(NewValue { value, ..nv }),
                        }
                    }
                    if let (Some((ext, file_type)), Some(at)) = (target, at) {
                        let translated = ext.copy_edits(file_type, &copied);
                        edits.splice(at..at, translated);
                    }
                    out.extend(edits.into_iter().filter(|nv| !overridden(&nv.tag)));
                }
            }
        }
        out
    }

    /// The new values a copy from `path` queues: those `SetNewValuesFromFile`
    /// sets, each with its destination group as ExifTool gives it. A tag
    /// copied without one (`set_new_values_from_file(src, None)`, a tag list
    /// of `Title`, `-all`) has none, and goes to the destination's preferred
    /// group for its name, whatever group it had in the source; a group the
    /// tag list names (`Vorbis:Title`, `Title>ID3:Title`, `all:all`) is
    /// kept. The value is the one ExifTool copies (the printed value, or
    /// the ValueConv value for a `#` tag), a list's items joined as ExifTool
    /// lists them (", "). Not included: binary data and structures (an edit
    /// is text), the tags of the source's file system and ExifTool groups,
    /// composite tags, and list items to delete (`-<`). When a new value
    /// replaces another of the same tag and group, as ExifTool replaces it,
    /// only the last is kept. Each comes with the family 0 and 1 groups of
    /// the source tag (none for an expression or an assignment).
    fn copy_edits(&self, path: &Path, tags: &[String]) -> Vec<(NewValue, Option<String>, Option<String>)> {
        // (read as the write reads it: MWG adds composite tags only)
        let options = self.options.clone();
        let (p, t) = (path.to_path_buf(), tags.to_vec());
        // (group, tag, value, source family 0 and 1 groups) of each new
        // value, in order
        type Rec = (Option<String>, String, String, Option<String>, Option<String>);
        let recs = self.run(move |it| -> Result<Vec<Rec>> {
            let args = vec![pv_path(&p), pv_array(t.iter().map(|t| pv_str(t)).collect()), pv_array(options.write_options())];
            let r = call(it, "CopyEdits", args, Want::Scalar)?;
            let mut recs = Vec::new();
            for rec in engine::array(r.first().unwrap_or(&PV::Undef)) {
                let f = engine::array(&rec);
                let get = |i: usize| f.get(i).and_then(engine::opt_text);
                let (Some(tag), Some(value)) = (get(1), f.get(2)) else { continue };
                if get(3).is_some_and(|g0| matches!(g0.as_str(), "File" | "System" | "Composite" | "ExifTool")) || f.get(4).is_some_and(PV::truthy) {
                    continue;
                }
                let text = |v: &PV| match v {
                    PV::Undef | PV::ScalarRef(_) | PV::ArrayRef(_) | PV::HashRef(_) | PV::LvRef(_) | PV::Code(_) | PV::Handle(_) => None,
                    v => Some(engine::text(v)),
                };
                let value = match value {
                    PV::ArrayRef(items) => match items.borrow().iter().map(text).collect::<Option<Vec<_>>>() {
                        Some(items) => items.join(", "),
                        None => continue,
                    },
                    v => match text(v) {
                        Some(v) => v,
                        None => continue,
                    },
                };
                recs.push((get(0), tag, value, get(3), get(5)));
            }
            Ok(recs)
        });
        let mut out: Vec<(NewValue, Option<String>, Option<String>)> = Vec::new();
        for (group, tag, value, family0, family1) in recs.unwrap_or_default() {
            if value.is_empty() || value.starts_with("(Binary data") {
                continue;
            }
            let group = group.filter(|g| !g.is_empty());
            let same = |nv: &NewValue| nv.tag.eq_ignore_ascii_case(&tag) && nv.group.as_deref().map(str::to_ascii_lowercase) == group.as_deref().map(str::to_ascii_lowercase);
            out.retain(|(nv, _, _)| !same(nv));
            out.push((NewValue { tag, group, value: Some(value) }, family0, family1));
        }
        out
    }

    /// How many of `requests` the rewrite of `before` into `after` carried
    /// out, judged by what ExifTool reads in each, and how many do not hold
    /// in `after` (a deletion of something already absent, a value already
    /// there, holds without being counted).
    fn count_applied(&self, before: &Path, after: &Path, requests: &[NewValue]) -> (u32, usize) {
        let keep = |t: &ReadTag| !matches!(t.tag.group.family0.as_str(), "System" | "Composite" | "ExifTool");
        let read = |p: &Path| -> Vec<ReadTag> {
            // (in the language of the requested values)
            let reader = Options {
                duplicates: true,
                use_mwg: self.options.use_mwg,
                lang: self.options.lang.clone(),
                fresh_interpreter: self.options.fresh_interpreter,
                ..Options::default()
            };
            self.read_as(reader, p).map(|v| v.into_iter().filter(keep).collect()).unwrap_or_default()
        };
        let after_tags = read(after);
        let before_tags = read(before);
        let value = |name: &str| before_tags.iter().find(|t| t.tag.name == name).map(|t| t.tag.print_value.as_str());
        let file_type = value("FileType").and_then(|code| file_type::from_exiftool(code, value("FileTypeExtension")));
        let holds = |nv: &NewValue, from: &[ReadTag], to: &[ReadTag]| match png_group_deleted(nv, file_type, to).or_else(|| tiff_exif_all_applied(nv, file_type, from, to)) {
            Some(done) => done,
            None => request_applied(nv, from, to),
        };
        let mut changed = 0;
        let mut skipped = 0;
        for nv in requests {
            if !holds(nv, &before_tags, &after_tags) {
                skipped += 1;
                continue;
            }
            // Only what changed the file counts, as ExifTool reports a file
            // "unchanged" (WriteInfo returns 2) when its edits leave it as it
            // was: deleting a tag it did not have, writing the value already
            // there.
            let counts = match nv.value {
                None => !png_group_deleted(nv, file_type, &before_tags).unwrap_or_else(|| request_applied(nv, &before_tags, &before_tags)),
                Some(_) => request_changed(nv, &before_tags, &after_tags),
            };
            if counts {
                changed += 1;
            }
        }
        (changed, skipped)
    }

    /// Returns the set of tag names (lowercase) that are writable for a given
    /// file type: every tag ExifTool can write (`GetWritableTags`) when
    /// ExifTool can write this type (`CanWrite`), an empty set otherwise.
    /// Never `None`: ExifTool has no open-ended format.
    pub fn writable_tags(file_type: FileType) -> Option<std::collections::HashSet<&'static str>> {
        use std::collections::HashSet;
        use std::sync::OnceLock;
        static ALL: OnceLock<HashSet<&'static str>> = OnceLock::new();
        if file_type.support() == file_type::Support::Read {
            return Some(HashSet::new());
        }
        let all = ALL.get_or_init(|| engine::writable_tags().into_iter().map(|t| &*Box::leak(t.to_ascii_lowercase().into_boxed_str())).collect());
        Some(all.clone())
    }

    // ================================================================
    // Reading API
    // ================================================================

    /// Extract metadata from a file and return a simple name→value map.
    ///
    /// This is the high-level one-shot API, equivalent to ExifTool's
    /// `ImageInfo()`. With `duplicates`, a tag that is not the one ExifTool
    /// gives priority to is keyed `Name [Group0:Group1]`.
    pub fn image_info<P: AsRef<Path>>(&self, path: P) -> Result<ImageInfo> {
        let tags = self.read(path.as_ref())?;
        Ok(self.get_info(&tags))
    }

    /// Extract all metadata tags from a file: ExifTool's `ImageInfo`, in the
    /// order of its `GetTagList` (the order `exiftool` lists them).
    ///
    /// Returns the full `Tag` structs with groups, raw values, etc.
    pub fn extract_info<P: AsRef<Path>>(&self, path: P) -> Result<Vec<Tag>> {
        Ok(self.read(path.as_ref())?.into_iter().map(|t| t.tag).collect())
    }

    /// Extract metadata from in-memory data (ExifTool's `ImageInfo` on a
    /// reference to the data). ExifTool identifies the data by its content
    /// only; `path` is not read.
    pub fn extract_info_from_bytes(&self, data: &[u8], path: &Path) -> Result<Vec<Tag>> {
        let _ = path;
        Ok(self.read_source(self.options.clone(), Source::Data(data.to_vec()))?.into_iter().map(|t| t.tag).collect())
    }

    fn read(&self, path: &Path) -> Result<Vec<ReadTag>> {
        self.read_as(self.options.clone(), path)
    }

    /// Read a file with other options, on this object's interpreter.
    fn read_as(&self, options: Options, path: &Path) -> Result<Vec<ReadTag>> {
        fs::File::open(path).map_err(Error::Io)?;
        self.read_source(options, Source::Path(path.to_path_buf()))
    }

    /// Run `f` on this object's interpreter (see [`Options::fresh_interpreter`]).
    fn run<R: Send + 'static>(&self, f: impl FnOnce(&mut crate::interp::Interp) -> R + Send + 'static) -> R {
        self.engine.run(self.options.fresh_interpreter, self.options.use_mwg, f)
    }

    fn read_source(&self, options: Options, source: Source) -> Result<Vec<ReadTag>> {
        self.engine.run(options.fresh_interpreter, options.use_mwg, move |it| {
            let source = match &source {
                Source::Path(p) => pv_path(p),
                Source::Data(d) => PV::binary(d),
            };
            let tags: Vec<PV> = options.requested_tags.iter().map(|t| pv_str(t)).collect();
            let r = call(it, "Read", vec![source, pv_array(options.read_options()), pv_array(tags)], Want::Scalar)?;
            Ok(engine::array(r.first().unwrap_or(&PV::Undef))
                .iter()
                .map(|rec| {
                    let (key, mut tag, write_group, writable) = engine::record_to_tag(rec);
                    if options.trim {
                        tag.print_value = trim_text(&tag.print_value).to_string();
                        tag.raw_value = trim_value(std::mem::replace(&mut tag.raw_value, Value::String(String::new())));
                    }
                    ReadTag { key, tag, write_group, writable }
                })
                .collect())
        })
    }

    /// The tags read, as a name→value map: ExifTool's tag keys, with a
    /// duplicate (`Name (1)`) keyed `Name [Group0:Group1]`.
    fn get_info(&self, tags: &[ReadTag]) -> ImageInfo {
        let mut info = ImageInfo::new();
        for t in tags {
            let value = if self.options.print_conv { t.tag.print_value.clone() } else { t.tag.raw_value.to_display_string() };
            let key = if t.key.contains(' ') { format!("{} [{}:{}]", t.tag.name, t.tag.group.family0, t.tag.group.family1) } else { t.tag.name.clone() };
            info.entry(key).or_insert(value);
        }
        info
    }
}

impl Default for ExifTool {
    fn default() -> Self {
        Self::new()
    }
}

/// Is `c` stripped by [`Options::trim`]: white space, a control
/// character, or an invisible one?
fn is_trimmed(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}')
}

/// `s` without what [`Options::trim`] strips at its ends.
fn trim_text(s: &str) -> &str {
    s.trim_matches(is_trimmed)
}

/// A value with its text trimmed ([`Options::trim`]): a string, the items
/// of a list, the fields of a structure; anything else as it is.
fn trim_value(v: Value) -> Value {
    match v {
        Value::String(s) => match trim_text(&s) {
            t if t.len() == s.len() => Value::String(s),
            t => Value::String(t.to_string()),
        },
        Value::List(items) => Value::List(items.into_iter().map(trim_value).collect()),
        Value::Struct(fields) => Value::Struct(fields.into_iter().map(|(k, v)| (k, trim_value(v))).collect()),
        other => other,
    }
}

/// Detect the file type of a file: the `FileType` ExifTool finds for it
/// from its magic number and extension.
pub fn get_file_type<P: AsRef<Path>>(path: P) -> Result<FileType> {
    let path = path.as_ref();
    fs::File::open(path).map_err(Error::Io)?;
    match engine::type_of_file(path) {
        Some((code, ext)) => file_type::from_exiftool(&code, ext.as_deref()).ok_or(Error::UnsupportedFileType(code)),
        None => Err(Error::UnsupportedFileType("unknown".into())),
    }
}

/// `*` or `all`: every tag of a group.
fn is_all(tag: &str) -> bool {
    tag == "*" || tag.eq_ignore_ascii_case("all")
}

/// Does `tag` belong to `group` (any family, case-insensitive)? `None`, `*`
/// and `all` match every tag.
fn in_group(tag: &Tag, group: Option<&str>) -> bool {
    match group {
        None => true,
        Some(g) if is_all(g) => true,
        Some(g) => {
            let g = g.to_ascii_lowercase();
            [&tag.group.family0, &tag.group.family1, &tag.group.family2].iter().any(|f| f.to_ascii_lowercase() == g)
        }
    }
}

/// The tags an `MWG:` composite tag is written as (lib/Image/ExifTool/MWG.pm):
/// (family 0 or 1 group, name). They are read back in their own groups.
fn mwg_tags(name: &str) -> &'static [(&'static str, &'static str)] {
    match name.to_ascii_lowercase().as_str() {
        "keywords" => &[("IPTC", "Keywords"), ("XMP-dc", "Subject")],
        "description" => &[("IFD0", "ImageDescription"), ("IPTC", "Caption-Abstract"), ("XMP-dc", "Description")],
        "datetimeoriginal" => &[
            ("ExifIFD", "DateTimeOriginal"),
            ("ExifIFD", "SubSecTimeOriginal"),
            ("ExifIFD", "OffsetTimeOriginal"),
            ("IPTC", "DateCreated"),
            ("IPTC", "TimeCreated"),
            ("XMP-photoshop", "DateCreated"),
        ],
        "createdate" => &[
            ("ExifIFD", "CreateDate"),
            ("ExifIFD", "SubSecTimeDigitized"),
            ("ExifIFD", "OffsetTimeDigitized"),
            ("IPTC", "DigitalCreationDate"),
            ("IPTC", "DigitalCreationTime"),
            ("XMP-xmp", "CreateDate"),
        ],
        "modifydate" => &[("IFD0", "ModifyDate"), ("ExifIFD", "SubSecTime"), ("ExifIFD", "OffsetTime"), ("XMP-xmp", "ModifyDate")],
        "orientation" => &[("IFD0", "Orientation")],
        "rating" => &[("XMP-xmp", "Rating")],
        "copyright" => &[("IFD0", "Copyright"), ("IPTC", "CopyrightNotice"), ("XMP-dc", "Rights")],
        "creator" => &[("IFD0", "Artist"), ("IPTC", "By-line"), ("XMP-dc", "Creator")],
        "country" => &[("IPTC", "Country-PrimaryLocationName"), ("XMP-photoshop", "Country"), ("XMP-iptcExt", "LocationShownCountryName")],
        "state" => &[("IPTC", "Province-State"), ("XMP-photoshop", "State"), ("XMP-iptcExt", "LocationShownProvinceState")],
        "city" => &[("IPTC", "City"), ("XMP-photoshop", "City"), ("XMP-iptcExt", "LocationShownCity")],
        "location" => &[("IPTC", "Sub-location"), ("XMP-iptcCore", "Location"), ("XMP-iptcExt", "LocationShownSublocation")],
        _ => &[],
    }
}

/// The tags a request in the `MWG` group is judged by, `None` for any other
/// group (and for an MWG tag unknown here).
fn mwg_request(nv: &NewValue) -> Option<&'static [(&'static str, &'static str)]> {
    nv.group.as_deref().filter(|g| g.eq_ignore_ascii_case("MWG"))?;
    Some(mwg_tags(&nv.tag)).filter(|tags| !tags.is_empty())
}

fn is_one_of(t: &Tag, tags: &[(&str, &str)]) -> bool {
    tags.iter().any(|(group, name)| t.name == *name && (t.group.family0 == *group || t.group.family1 == *group))
}

/// Values compared loosely: case, surrounding space and list spacing aside.
fn same_value(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.trim().split(',').map(|p| p.trim().to_ascii_lowercase()).collect::<Vec<_>>();
    norm(a) == norm(b)
}

fn is_tiff_based(file_type: Option<FileType>) -> bool {
    matches!(file_type, Some(FileType::Tiff | FileType::Dng | FileType::Cr2 | FileType::Nef | FileType::Arw | FileType::Orf | FileType::Pef))
}

/// `EXIF:all=` on a TIFF-based file: ExifTool never deletes IFD0 there, so
/// the request is done when an ExifIFD was there and is gone. `None` for
/// any other request.
fn tiff_exif_all_applied(nv: &NewValue, file_type: Option<FileType>, before: &[ReadTag], after: &[ReadTag]) -> Option<bool> {
    let exif_all = nv.value.is_none() && is_all(&nv.tag) && nv.group.as_deref().is_some_and(|g| g.eq_ignore_ascii_case("EXIF"));
    if !is_tiff_based(file_type) || !exif_all {
        return None;
    }
    let in_exif_ifd = |t: &&ReadTag| matches!(t.tag.group.family1.as_str(), "ExifIFD" | "InteropIFD");
    Some(before.iter().any(|t| in_exif_ifd(&t)) && !after.iter().any(|t| in_exif_ifd(&t)))
}

/// The writable PNG tags `PNG:all=` leaves: the name of the ICC profile,
/// which goes with the profile.
fn kept_by_png_all(name: &str) -> bool {
    matches!(name, "ProfileName" | "ICC_Profile")
}

/// Is a PNG group deletion done, judged from what `tags` still holds?
/// `PNG:all` reaches the tags ExifTool can write (the textual ones, the
/// tIME/gAMA/sRGB chunks), not those it only reads (the image header,
/// cHRM, sBIT, PLTE...) that the PNG group also names; `all` reaches every
/// group ExifTool deletes in a PNG. `None` for any other request.
fn png_group_deleted(nv: &NewValue, file_type: Option<FileType>, tags: &[ReadTag]) -> Option<bool> {
    if file_type != Some(FileType::Png) || nv.value.is_some() || !is_all(&nv.tag) {
        return None;
    }
    let png = |t: &ReadTag| t.tag.group.family1 == "PNG" && t.writable && !kept_by_png_all(&t.tag.name);
    let phys = |t: &ReadTag| t.tag.group.family1 == "PNG-pHYs";
    let icc = |t: &ReadTag| t.tag.group.family0 == "ICC_Profile";
    let g = nv.group.as_deref().unwrap_or("").to_ascii_lowercase();
    let hit: Box<dyn Fn(&ReadTag) -> bool> = match g.as_str() {
        "" | "*" | "all" => Box::new(|t: &ReadTag| png(t) || phys(t) || icc(t) || matches!(t.tag.group.family0.as_str(), "EXIF" | "XMP" | "IPTC" | "MakerNotes")),
        "png" => Box::new(png),
        "png-phys" => Box::new(phys),
        "icc_profile" => Box::new(icc),
        _ => return None,
    };
    Some(!tags.iter().any(hit))
}

/// Did `nv` take effect, comparing what ExifTool reads before and after?
///
/// - a deleted tag (or `Group:all`) must be absent afterwards, from where
///   the request reaches (an EXIF tag from its write group: `EXIF:Model=`
///   leaves `IFD1:Model`);
/// - a written tag must be present afterwards, either holding the requested
///   value or with a value it did not have before (a value ExifTool
///   formats differently, such as a GPS coordinate given in degrees).
fn request_applied(nv: &NewValue, before: &[ReadTag], after: &[ReadTag]) -> bool {
    let group = nv.group.as_deref().filter(|g| !g.is_empty());
    let all = is_all(&nv.tag);
    if let Some(tags) = mwg_request(nv) {
        let Some(v) = &nv.value else {
            return !after.iter().any(|t| is_one_of(&t.tag, tags));
        };
        return after.iter().filter(|t| is_one_of(&t.tag, tags)).any(|t| {
            let t = &t.tag;
            same_value(&t.print_value, v) || same_value(&t.raw_value.to_display_string(), v) || !before.iter().any(|b| b.tag.name == t.name && b.tag.group.family1 == t.group.family1 && b.tag.print_value == t.print_value)
        });
    }
    match &nv.value {
        None => {
            if all && group.is_none_or(is_all) {
                return !after.iter().any(|t| matches!(t.tag.group.family0.as_str(), "EXIF" | "XMP" | "IPTC" | "MakerNotes"));
            }
            // `QuickTime:all` is the metadata (ItemList, UserData, Keys), not
            // the movie structure the QuickTime group also names.
            let qt_all = all && group.is_some_and(|g| g.eq_ignore_ascii_case("quicktime"));
            let reached = |t: &ReadTag| {
                all || t.tag.group.family0 != "EXIF" || group.is_some_and(|g| g.eq_ignore_ascii_case(&t.tag.group.family1)) || t.write_group.as_deref().is_none_or(|w| w == t.tag.group.family1)
            };
            !after.iter().any(|t| {
                in_group(&t.tag, group)
                    && (all || t.tag.name.eq_ignore_ascii_case(&nv.tag))
                    && reached(t)
                    && (!qt_all || matches!(t.tag.group.family1.as_str(), "ItemList" | "UserData" | "Keys" | "iTunes"))
            })
        }
        Some(v) => {
            if all {
                return false;
            }
            let new_here = |t: &Tag| !before.iter().any(|b| b.tag.name == t.name && b.tag.group.family1 == t.group.family1 && b.tag.print_value == t.print_value);
            after.iter().any(|t| {
                let t = &t.tag;
                if !in_group(t, group) {
                    return false;
                }
                let holds = same_value(&t.print_value, v) || same_value(&t.raw_value.to_display_string(), v);
                if t.name.eq_ignore_ascii_case(&nv.tag) {
                    holds || new_here(t)
                } else {
                    // under another name the tag is written as (an alias,
                    // a shortcut)
                    holds && new_here(t)
                }
            })
        }
    }
}

/// Did writing a value (a request that holds in `after`) change the file:
/// is a tag it wrote (of its name, or under another name with its value) in
/// `after` with a value it did not have in `before`?
fn request_changed(nv: &NewValue, before: &[ReadTag], after: &[ReadTag]) -> bool {
    let Some(v) = &nv.value else { return false };
    let group = nv.group.as_deref().filter(|g| !g.is_empty());
    let new_here = |t: &Tag| !before.iter().any(|b| b.tag.name == t.name && b.tag.group.family1 == t.group.family1 && b.tag.print_value == t.print_value);
    if let Some(tags) = mwg_request(nv) {
        return after.iter().any(|t| is_one_of(&t.tag, tags) && new_here(&t.tag));
    }
    after.iter().any(|t| {
        let t = &t.tag;
        let named = t.name.eq_ignore_ascii_case(&nv.tag) || same_value(&t.print_value, v) || same_value(&t.raw_value.to_display_string(), v);
        in_group(t, group) && named && new_here(t)
    })
}

/// Convert a tag value to a safe filename.
fn value_to_filename(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Parse a date shift string like "+1:0:0" (add 1 hour) or "-0:30:0" (subtract 30 min).
/// Returns (sign, hours, minutes, seconds).
pub fn parse_date_shift(shift: &str) -> Option<(i32, u32, u32, u32)> {
    let (sign, rest) = if let Some(stripped) = shift.strip_prefix('-') {
        (-1, stripped)
    } else if let Some(stripped) = shift.strip_prefix('+') {
        (1, stripped)
    } else {
        (1, shift)
    };

    let parts: Vec<&str> = rest.split(':').collect();
    match parts.len() {
        1 => {
            let h: u32 = parts[0].parse().ok()?;
            Some((sign, h, 0, 0))
        }
        2 => {
            let h: u32 = parts[0].parse().ok()?;
            let m: u32 = parts[1].parse().ok()?;
            Some((sign, h, m, 0))
        }
        3 => {
            let h: u32 = parts[0].parse().ok()?;
            let m: u32 = parts[1].parse().ok()?;
            let s: u32 = parts[2].parse().ok()?;
            Some((sign, h, m, s))
        }
        _ => None,
    }
}

/// Shift a datetime string by the given amount.
/// Input format: "YYYY:MM:DD HH:MM:SS"
pub fn shift_datetime(datetime: &str, shift: &str) -> Option<String> {
    let (sign, hours, minutes, seconds) = parse_date_shift(shift)?;

    // Parse date/time
    if datetime.len() < 19 {
        return None;
    }
    let year: i32 = datetime[0..4].parse().ok()?;
    let month: u32 = datetime[5..7].parse().ok()?;
    let day: u32 = datetime[8..10].parse().ok()?;
    let hour: u32 = datetime[11..13].parse().ok()?;
    let min: u32 = datetime[14..16].parse().ok()?;
    let sec: u32 = datetime[17..19].parse().ok()?;

    // Convert to total seconds, shift, convert back
    let total_secs = (hour * 3600 + min * 60 + sec) as i64
        + sign as i64 * (hours * 3600 + minutes * 60 + seconds) as i64;

    let days_shift = if total_secs < 0 {
        -1 - (-total_secs - 1) / 86400
    } else {
        total_secs / 86400
    };

    let time_secs = ((total_secs % 86400) + 86400) % 86400;
    let new_hour = (time_secs / 3600) as u32;
    let new_min = ((time_secs % 3600) / 60) as u32;
    let new_sec = (time_secs % 60) as u32;

    // Simple day shifting (doesn't handle month/year rollover perfectly for large shifts)
    let mut new_day = day as i32 + days_shift as i32;
    let mut new_month = month;
    let mut new_year = year;

    let days_in_month = |m: u32, y: i32| -> i32 {
        match m {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 => {
                if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                    29
                } else {
                    28
                }
            }
            _ => 30,
        }
    };

    while new_day > days_in_month(new_month, new_year) {
        new_day -= days_in_month(new_month, new_year);
        new_month += 1;
        if new_month > 12 {
            new_month = 1;
            new_year += 1;
        }
    }
    while new_day < 1 {
        new_month = if new_month == 1 { 12 } else { new_month - 1 };
        if new_month == 12 {
            new_year -= 1;
        }
        new_day += days_in_month(new_month, new_year);
    }

    Some(format!(
        "{:04}:{:02}:{:02} {:02}:{:02}:{:02}",
        new_year, new_month, new_day, new_hour, new_min, new_sec
    ))
}

/// ExifTool's "Nothing to do.", with the requests that could not be written.
fn nothing_to_do(requests: &[NewValue]) -> String {
    let described: Vec<String> = requests.iter().map(NewValue::describe).collect();
    format!("nothing to do: none of the requested changes could be written to this file ({})", described.join(", "))
}

/// Do `a` and `b` name the same file (the destination may not exist yet)?
fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// The size of the largest file whose new content is made in memory, so
/// that a write that changes nothing leaves no trace on the disk. That of a
/// larger one goes to the temporary file as ExifTool writes it, as the
/// exiftool application does for every file.
const MAX_IN_MEMORY: u64 = 64 << 20;

/// The new content of a file, before it takes the place of the old one.
enum NewContent {
    Memory(Vec<u8>),
    File(TempFile),
}

impl NewContent {
    /// Is it what the file `path` holds already?
    fn is_in(&self, path: &Path) -> std::io::Result<bool> {
        match self {
            NewContent::Memory(bytes) => Ok(fs::metadata(path)?.len() == bytes.len() as u64 && fs::read(path)? == *bytes),
            NewContent::File(temp) => same_content(path, temp.path()),
        }
    }

    /// The temporary file, next to `dst`, that holds it.
    fn into_temp(self, dst: &Path) -> Result<TempFile> {
        match self {
            NewContent::Memory(bytes) => {
                let (temp, mut file) = TempFile::create(dst)?;
                file.write_all(&bytes).map_err(Error::Io)?;
                file.sync_all().ok();
                Ok(temp)
            }
            NewContent::File(temp) => Ok(temp),
        }
    }
}

/// Do two files hold the same bytes?
fn same_content(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (mut a, mut b) = (fs::File::open(a)?, fs::File::open(b)?);
    let mut left = a.metadata()?.len();
    if left != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut x, mut y) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    while left > 0 {
        let n = left.min(x.len() as u64) as usize;
        a.read_exact(&mut x[..n])?;
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
        left -= n as u64;
    }
    Ok(true)
}

/// The output of a write, in a new file next to its destination: created
/// exclusively under a fresh name (that keeps the destination's extension,
/// so that ExifTool can read it back), with the permissions of the file it
/// replaces, and removed unless it is persisted.
struct TempFile {
    path: Option<PathBuf>,
}

impl TempFile {
    /// The file, and the handle that writes it.
    fn create(dst: &Path) -> Result<(TempFile, fs::File)> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = match dst.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let name = dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let replaced = fs::metadata(dst).ok().filter(|m| m.is_file()).map(|m| m.permissions());
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        let mut attempt = 0;
        loop {
            let seq = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!(".exiftool-{}-{seq}-{nanos:x}-{name}", std::process::id()));
            match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => {
                    let temp = TempFile { path: Some(path) };
                    if let Some(p) = replaced {
                        file.set_permissions(p).map_err(Error::Io)?;
                    }
                    return Ok((temp, file));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 100 => attempt += 1,
                Err(e) => return Err(Error::Io(e)),
            }
        }
    }

    fn path(&self) -> &Path {
        self.path.as_deref().unwrap_or(Path::new(""))
    }

    /// Rename over `dst`.
    fn persist(mut self, dst: &Path) -> Result<()> {
        let path = self.path.take().unwrap_or_default();
        if let Err(e) = fs::rename(&path, dst) {
            let _ = fs::remove_file(&path);
            return Err(Error::Io(e));
        }
        Ok(())
    }

    /// Rename over `dst`, renamed first to `dst_original` unless there is
    /// one already.
    fn persist_keeping_original(self, dst: &Path) -> Result<()> {
        let mut original = dst.as_os_str().to_owned();
        original.push("_original");
        if fs::symlink_metadata(&original).is_ok() {
            return self.persist(dst);
        }
        fs::rename(dst, &original).map_err(Error::Io)?;
        self.persist(dst).inspect_err(|_| {
            // (the file is back, as it was)
            let _ = fs::rename(&original, dst);
        })
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            let _ = fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim() {
        assert_eq!(trim_text(" \t\0Canon\u{1}\u{7f}\r\n"), "Canon");
        assert_eq!(trim_text("\u{feff}\u{200b}\u{a0}a b\u{3000}\u{2028}\u{2029}\u{202f}\u{205f}\u{2000}\u{200f}"), "a b");
        assert_eq!(trim_text("  "), "");
        assert_eq!(trim_text("x\u{a0}y"), "x\u{a0}y");
        let v = Value::List(vec![Value::String(" a ".into()), Value::U8(1), Value::Struct(vec![("F".into(), Value::String("\0b\0".into()))])]);
        assert_eq!(trim_value(v), Value::List(vec![Value::String("a".into()), Value::U8(1), Value::Struct(vec![("F".into(), Value::String("b".into()))])]));
        assert_eq!(trim_value(Value::Binary(b" \0 ".to_vec())), Value::Binary(b" \0 ".to_vec()));
        assert_eq!(trim_value(Value::Undefined(b" x ".to_vec())), Value::Undefined(b" x ".to_vec()));
    }

    #[test]
    fn date_shift() {
        assert_eq!(parse_date_shift("+1:30:00"), Some((1, 1, 30, 0)));
        assert_eq!(parse_date_shift("-2"), Some((-1, 2, 0, 0)));
        assert_eq!(shift_datetime("2024:12:31 23:30:00", "+1:0:0").as_deref(), Some("2025:01:01 00:30:00"));
    }
}
