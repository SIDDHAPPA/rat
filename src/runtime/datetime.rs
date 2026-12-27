
// ---- The local time, for `import datetime` ----

#[cfg(unix)]
extern "C" {
    fn localtime_r(time: *const i64, out: *mut [i32; 32]) -> *mut [i32; 32];
}

#[cfg(windows)]
extern "C" {
    fn _localtime64_s(out: *mut [i32; 32], time: *const i64) -> i32;
}

/// The local time at `secs` as C's `tm`, which starts with nine ints: seconds, minutes, hours,
/// day, month, year, day of the week, day of the year, and whether it is summer time.
#[repr(align(8))]
struct RatTm([i32; 32]);

fn rat_local_time(secs: i64) -> Option<RatTm> {
    let mut out = RatTm([0; 32]);
    #[cfg(unix)]
    let ok = !unsafe { localtime_r(&secs, &mut out.0) }.is_null();
    #[cfg(windows)]
    let ok = unsafe { _localtime64_s(&mut out.0, &secs) } == 0;
    #[cfg(not(any(unix, windows)))]
    let ok = false;
    ok.then_some(out)
}

/// The seconds that the local time is ahead of UTC at `secs`.
fn rat_utc_offset(secs: i64) -> i64 {
    // Windows has no local times before 1970, so use the offset of the first days it knows.
    let secs = if cfg!(windows) { secs.max(86400) } else { secs };
    let Some(time) = rat_local_time(secs) else { return 0 };
    let part = |i: usize| time.0[i] as i64;
    let before = part(5) + 1899;
    let leaps = before.div_euclid(4) - before.div_euclid(100) + before.div_euclid(400) - 477;
    let days = (before - 1969) * 365 + leaps + part(7);
    days * 86400 + part(2) * 3600 + part(1) * 60 + part(0) - secs
}
