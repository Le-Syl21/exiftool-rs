//! Writing a large file takes a time that grows as its size, as with the
//! exiftool application: ExifTool's output goes to the new file as it comes.
//! Kept in a string that each block copied again, it took a time that grew
//! as the square of the size (64 MB: over 20 seconds, 1 GB: over an hour).
//! The file is over the size up to which the new content is made in memory,
//! so it is written through the temporary file.

use exiftool_rs::ExifTool;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

const TRAILER: u64 = 64 << 20;

#[test]
fn a_large_file_is_written_as_fast_as_it_is_copied() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("large_write");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("large.jpg");
    // a JPEG and a trailer, which ExifTool copies block by block
    let jpeg = std::fs::read("tests/images/Canon.jpg").unwrap();
    {
        let mut f = std::fs::File::create(&file).unwrap();
        f.write_all(&jpeg).unwrap();
        let block = vec![0x55u8; 1 << 20];
        for _ in 0..TRAILER >> 20 {
            f.write_all(&block).unwrap();
        }
    }

    let mut et = ExifTool::new();
    et.set_new_value("Artist", Some("y"));
    let start = Instant::now();
    assert_eq!(et.write_info(&file, &file).unwrap(), 1);
    let elapsed = start.elapsed();

    // the whole trailer is there, after the new metadata
    let written = std::fs::read(&file).unwrap();
    assert!(written.len() as u64 > TRAILER, "{} bytes", written.len());
    let trailer = &written[written.len() - TRAILER as usize..];
    assert!(trailer.iter().all(|&b| b == 0x55), "the trailer was changed");
    let tags = ExifTool::new().extract_info(&file).unwrap();
    assert_eq!(tags.iter().find(|t| t.name == "Artist").map(|t| t.print_value.as_str()), Some("y"));
    // (a fraction of a second: the limit is for a slow machine)
    assert!(elapsed < Duration::from_secs(10), "writing a 64 MB file took {elapsed:?}");

    // the same value again: the file is not touched
    let before = std::fs::metadata(&file).unwrap().modified().unwrap();
    assert_eq!(et.write_info(&file, &file).unwrap(), 0);
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), before);
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["large.jpg"]);

    std::fs::remove_dir_all(&dir).ok();
}
