//! The local time on Windows (the C library's, as perl's own). One test, in
//! a process of its own: it changes TZ.
#![cfg(windows)]

use exiftool_rs::interp::time::broken_down;

#[test]
fn local_time_follows_the_zone() {
    let hour = |t: i64| broken_down(t, true)[2];
    std::env::set_var("TZ", "EST5EDT");
    assert_eq!(hour(1577880000), 7); // 2020-01-01 12:00 UTC
    assert_eq!(hour(1593604800), 8); // 2020-07-01 12:00 UTC, daylight time
    assert_eq!(broken_down(1593604800, true)[8], 1);
    // before 1970, which the C library does not take: 1960-01-01 00:00 UTC
    assert_eq!(broken_down(-315619200, true)[..6], [0, 0, 19, 31, 11, 59]);
    std::env::set_var("TZ", "UTC0");
    assert_eq!(hour(1593604800), 12);
}
