
// ---- The local time, for `import datetime` ----

#[cfg(unix)]
extern "C" {
    fn localtime_r(time: *const i64, out: *mut [i32; 32]) -> *mut [i32; 32];
}

/// The seconds that the local time is ahead of UTC at `secs`. Windows gives UTC for now.
fn rat_utc_offset(secs: i64) -> i64 {
    #[cfg(unix)]
    {
        // `tm` starts with nine ints: seconds, minutes, hours, day, month, year, ...
        #[repr(align(8))]
        struct Time([i32; 32]);
        let mut out = Time([0; 32]);
        if unsafe { localtime_r(&secs, &mut out.0) }.is_null() {
            return 0;
        }
        let part = |i: usize| out.0[i] as i64;
        let before = part(5) + 1899;
        let leaps = before.div_euclid(4) - before.div_euclid(100) + before.div_euclid(400) - 477;
        let days = (before - 1969) * 365 + leaps + part(7);
        days * 86400 + part(2) * 3600 + part(1) * 60 + part(0) - secs
    }
    #[cfg(not(unix))]
    0
}
