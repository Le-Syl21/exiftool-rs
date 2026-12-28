//! `Options::keep_original`: the file as it was before its first write in
//! place stays beside the new one, as `FILE_original`, as the exiftool
//! application leaves it without `-overwrite_original`.

use exiftool_rs::{ExifTool, Options};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A copy of a test image, dated in 2001, alone in a folder.
fn copy(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("keep_original").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Canon.jpg");
    std::fs::copy("tests/images/Canon.jpg", &file).unwrap();
    let f = std::fs::File::options().write(true).open(&file).unwrap();
    f.set_modified(old_date()).unwrap();
    file
}

fn old_date() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

/// The files beside `file`, itself included.
fn files(file: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(file.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn writer(keep_original: bool, tag: &str, value: &str) -> ExifTool {
    let mut et = ExifTool::with_options(Options { keep_original, ..Options::default() });
    et.set_new_value(tag, Some(value));
    et
}

#[test]
fn the_file_before_its_first_write_is_kept() {
    let file = copy("kept");
    let kept = file.with_file_name("Canon.jpg_original");
    let before = std::fs::read(&file).unwrap();

    assert_eq!(writer(true, "Artist", "first").write_info(&file, &file).unwrap(), 1);
    assert_eq!(files(&file), ["Canon.jpg", "Canon.jpg_original"]);
    assert!(std::fs::read(&kept).unwrap() == before, "not the original");
    assert_eq!(std::fs::metadata(&kept).unwrap().modified().unwrap(), old_date());

    // the second write leaves it, and is in the file
    assert_eq!(writer(true, "Artist", "second").write_info(&file, &file).unwrap(), 1);
    assert_eq!(files(&file), ["Canon.jpg", "Canon.jpg_original"]);
    assert!(std::fs::read(&kept).unwrap() == before, "the original was replaced");
    let tags = ExifTool::new().extract_info(&file).unwrap();
    assert_eq!(tags.iter().find(|t| t.name == "Artist").map(|t| t.print_value.as_str()), Some("second"));
}

#[test]
fn a_write_that_replaces_nothing_keeps_none() {
    let file = copy("none");
    // by default, the file is replaced
    assert_eq!(writer(false, "Artist", "y").write_info(&file, &file).unwrap(), 1);
    assert_eq!(files(&file), ["Canon.jpg"]);
    let before = std::fs::read(&file).unwrap();
    // the value already there, a tag that cannot be written
    assert_eq!(writer(true, "Artist", "y").write_info(&file, &file).unwrap(), 0);
    assert!(writer(true, "NoSuchTag", "x").write_info(&file, &file).is_err());
    // the date of the file itself
    assert_eq!(writer(true, "FileModifyDate", "2020:01:02 03:04:05+00:00").write_info(&file, &file).unwrap(), 1);
    assert_eq!(files(&file), ["Canon.jpg"]);
    assert!(std::fs::read(&file).unwrap() == before);
    // another destination
    let out = file.with_file_name("out.jpg");
    assert_eq!(writer(true, "Artist", "z").write_info(&file, &out).unwrap(), 1);
    assert_eq!(files(&file), ["Canon.jpg", "out.jpg"]);
}
