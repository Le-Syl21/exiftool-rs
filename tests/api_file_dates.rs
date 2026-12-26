//! `FileModifyDate` and `FileCreateDate`: the dates of the file itself,
//! which `write_info` sets as the exiftool application does.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use exiftool_rs::ExifTool;

/// 2020:01:02 03:04:05+05:00
const SET: u64 = 1577916245;
const DATE: &str = "2020:01:02 03:04:05+05:00";

fn copy(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("file_dates");
    std::fs::create_dir_all(&dir).unwrap();
    let to = dir.join(name);
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/images/Canon.jpg"), &to).unwrap();
    to
}

fn secs(t: std::io::Result<SystemTime>) -> u64 {
    t.unwrap().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

#[test]
fn the_modification_date_alone_leaves_the_content() {
    let f = copy("alone.jpg");
    let before = std::fs::read(&f).unwrap();
    let mut et = ExifTool::new();
    et.set_new_value("FileModifyDate", Some(DATE));
    assert_eq!(et.write_info(&f, &f).unwrap(), 1);
    assert_eq!(secs(std::fs::metadata(&f).unwrap().modified()), SET);
    assert_eq!(std::fs::read(&f).unwrap(), before);
}

#[test]
fn with_other_tags_and_to_another_file() {
    let f = copy("source.jpg");
    let out = f.with_file_name("out.jpg");
    for (n, dst) in [&out, &f].into_iter().enumerate() {
        let mut et = ExifTool::new();
        et.set_new_value("File:FileModifyDate", Some(DATE));
        et.set_new_value("Artist", Some("Me"));
        assert_eq!(et.write_info(&f, dst).unwrap(), 2, "{n}");
        assert_eq!(secs(std::fs::metadata(dst).unwrap().modified()), SET, "{n}");
    }
    // the date alone, to another file: a copy with that date
    let mut et = ExifTool::new();
    et.set_new_value("FileModifyDate", Some(DATE));
    let copy = f.with_file_name("dated_copy.jpg");
    assert_eq!(et.write_info(&f, &copy).unwrap(), 1);
    assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(&f).unwrap());
    assert_eq!(secs(std::fs::metadata(&copy).unwrap().modified()), SET);
}

#[test]
fn a_date_exiftool_refuses_changes_nothing() {
    let f = copy("refused.jpg");
    let before = secs(std::fs::metadata(&f).unwrap().modified());
    let mut et = ExifTool::new();
    et.set_new_value("FileModifyDate", Some("yesterday"));
    assert!(et.write_info(&f, &f).is_err());
    assert_eq!(et.write_warnings().len(), 1, "{:?}", et.write_warnings());
    assert_eq!(secs(std::fs::metadata(&f).unwrap().modified()), before);
}

#[cfg(windows)]
#[test]
fn the_creation_date() {
    let f = copy("created.jpg");
    let mut et = ExifTool::new();
    et.set_new_value("FileCreateDate", Some(DATE));
    assert_eq!(et.write_info(&f, &f).unwrap(), 1);
    assert_eq!(secs(std::fs::metadata(&f).unwrap().created()), SET);
}
