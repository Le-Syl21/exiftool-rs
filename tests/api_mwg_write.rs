//! `MWG:` tags are written as EXIF, IPTC and XMP tags and read back under
//! those groups: a write of them alone is counted, and works in place (#65).

use std::path::{Path, PathBuf};

use exiftool_rs::{ExifTool, Options};

const TAGS: [(&str, &str, &str); 8] = [
    ("MWG:Description", "a description", "ImageDescription"),
    ("MWG:DateTimeOriginal", "2026:01:02 03:04:05", "DateTimeOriginal"),
    ("MWG:CreateDate", "2026:01:02 03:04:06", "CreateDate"),
    ("MWG:Creator", "Someone", "Artist"),
    ("MWG:Copyright", "(c) Someone", "Copyright"),
    ("MWG:Keywords", "one", "Subject"),
    ("MWG:City", "Orleans", "City"),
    ("MWG:Rating", "4", "Rating"),
];

fn mwg() -> ExifTool {
    ExifTool::with_options(Options {
        use_mwg: true,
        ..Default::default()
    })
}

fn copy(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("mwg_write");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::copy("tests/images/Canon.jpg", &path).unwrap();
    path
}

fn set(path: &Path, dst: &Path, tag: &str, value: Option<&str>) -> Result<u32, String> {
    let mut et = mwg();
    et.set_new_value(tag, value);
    et.write_info(path, dst).map_err(|e| e.to_string())
}

#[test]
fn only_mwg_tags_in_place() {
    for (tag, value, name) in TAGS {
        let path = copy(&format!("in_place_{name}.jpg"));
        assert_eq!(set(&path, &path, tag, Some(value)), Ok(1), "{tag}");
        let read = mwg().extract_info(&path).unwrap();
        assert!(read.iter().any(|t| t.name == name && t.print_value == value), "{tag} is written");
        // the same value again changes nothing
        assert_eq!(set(&path, &path.with_extension("again.jpg"), tag, Some(value)), Ok(0), "{tag} again");
        // deleting it counts once
        assert_eq!(set(&path, &path, tag, None), Ok(1), "{tag} deleted");
        let read = mwg().extract_info(&path).unwrap();
        assert!(!read.iter().any(|t| t.name == name && t.print_value == value), "{tag} is gone");
    }
}

#[test]
fn another_file_counts_them() {
    let path = copy("src.jpg");
    let mut et = mwg();
    for (tag, value, _) in TAGS {
        et.set_new_value(tag, Some(value));
    }
    assert_eq!(et.write_info(&path, path.with_extension("out.jpg")).unwrap() as usize, TAGS.len());
}
