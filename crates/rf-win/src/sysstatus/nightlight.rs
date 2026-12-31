//! Windows' night light (Settings > System > Display > Night light): whether it is on now, and switching it.
//!
//! Windows has no call a program may make for it. Its state is a small record in the user's "cloud store" in the registry, the one
//! Windows' own Settings write, and Windows watches that key: a record written there turns night light on or off at once, and
//! Settings' page shows the same ("Turn on now" / "Turn off now"). Tried on Windows 11 25H2 (build 26200) against that page, both
//! ways. Not documented, so the record is read before anything is written, and nothing is written when it is not the shape it is
//! known to have: the control centre's button then opens Windows' page, as it did before.
//!
//! The record (`Data`, binary): `43 42 01 00 0A 02 01 00 2A 06`, the time it was written (seconds since 1970, LEB128), `2A 2B 0E`,
//! the length of what follows, `43 42 01 00`, and then `10 00` WHILE NIGHT LIGHT IS ON, then the rest (when it last changed). Only
//! the flag and the length that counts it change; the time is moved forward, or Windows takes the record for an older one.
//!
//! Each write is the user's press on the button and nothing else.

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";
const VALUE: &str = "Data";

const HEAD: [u8; 10] = [0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x06];
const MARK: [u8; 3] = [0x2A, 0x2B, 0x0E];
const INNER: [u8; 4] = [0x43, 0x42, 0x01, 0x00];
const FLAG: [u8; 2] = [0x10, 0x00];

/// Where the parts of a record are.
struct Parts {
    /// The time it was written, and the place of its length byte.
    time: u64,
    len_at: usize,
    on: bool,
}

fn parts(d: &[u8]) -> Option<Parts> {
    if !d.starts_with(&HEAD) {
        return None;
    }
    let mut i = HEAD.len();
    let (mut time, mut shift) = (0u64, 0u32);
    loop {
        let b = *d.get(i)?;
        if shift > 56 {
            return None;
        }
        time |= u64::from(b & 0x7F) << shift;
        shift += 7;
        i += 1;
        if b & 0x80 == 0 {
            break;
        }
    }
    if d.get(i..i + MARK.len())? != MARK {
        return None;
    }
    let len_at = i + MARK.len();
    let len = *d.get(len_at)?;
    // (a length of one byte is all this knows: a longer record is not one it has seen)
    if len & 0x80 != 0 {
        return None;
    }
    let inner = len_at + 1;
    if d.get(inner..inner + INNER.len())? != INNER || inner + usize::from(len) > d.len() {
        return None;
    }
    let on = d.get(inner + INNER.len()..inner + INNER.len() + FLAG.len()) == Some(&FLAG[..]);
    Some(Parts { time, len_at, on })
}

fn leb128(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

/// Whether the record says night light is on; `None` for a record of another shape.
pub fn is_on_in(record: &[u8]) -> Option<bool> {
    parts(record).map(|p| p.on)
}

/// The record with night light `on`, written at `now` (seconds since 1970; moved past the record's own time when it is not later).
/// `None` for a record of another shape. A record that already says so comes back as it is.
pub fn with_state(record: &[u8], on: bool, now: u64) -> Option<Vec<u8>> {
    let p = parts(record)?;
    if p.on == on {
        return Some(record.to_vec());
    }
    let len = record[p.len_at];
    let new_len = if on { len.checked_add(FLAG.len() as u8).filter(|l| l & 0x80 == 0)? } else { len.checked_sub(FLAG.len() as u8)? };
    let inner = p.len_at + 1;
    let rest = inner + INNER.len();
    let mut out = Vec::with_capacity(record.len() + FLAG.len() + 2);
    out.extend_from_slice(&HEAD);
    leb128(now.max(p.time + 1), &mut out);
    out.extend_from_slice(&MARK);
    out.push(new_len);
    out.extend_from_slice(&INNER);
    if on {
        out.extend_from_slice(&FLAG);
        out.extend_from_slice(&record[rest..]);
    } else {
        out.extend_from_slice(&record[rest + FLAG.len()..]);
    }
    Some(out)
}

/// Whether night light is on now. `None` where Windows keeps no record this knows (it was never used on this PC, or a Windows that
/// keeps it in another shape): then there is nothing to switch from here.
pub fn is_on() -> Option<bool> {
    let key = windows_registry::CURRENT_USER.open(KEY).ok()?;
    let v = key.get_value(VALUE).ok()?;
    is_on_in(&v)
}

/// The user pressed the button: turns night light on or off. True when the record now says so.
pub fn set(on: bool) -> bool {
    let Ok(key) = windows_registry::CURRENT_USER.options().read().write().open(KEY) else {
        log::warn!("night light: the key could not be opened");
        return false;
    };
    let Ok(old) = key.get_value(VALUE) else {
        log::warn!("night light: no record to change");
        return false;
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let Some(new) = with_state(&old, on, now) else {
        log::warn!("night light: the record is not in the shape this knows ({} bytes)", old.len());
        return false;
    };
    if let Err(e) = key.set_bytes(VALUE, windows_registry::Type::Bytes, &new) {
        log::warn!("night light: the record was not written: {e}");
        return false;
    }
    is_on() == Some(on)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read off a PC on Windows 11 25H2 with night light on (Settings said "Turn off now").
    const ON: [u8; 43] = [
        0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x06, 0xE1, 0x81, 0xD7, 0xD9, 0x06, 0x2A, 0x2B, 0x0E, 0x15, 0x43, 0x42,
        0x01, 0x00, 0x10, 0x00, 0xD0, 0x0A, 0x02, 0xC6, 0x14, 0xE0, 0x91, 0xC4, 0xA8, 0xA2, 0x9C, 0xDB, 0xEE, 0x01, 0x00, 0x00, 0x00,
        0x00,
    ];

    #[test]
    fn the_flag_says_on_and_its_absence_off() {
        assert_eq!(is_on_in(&ON), Some(true));
        let off = with_state(&ON, false, 0).unwrap();
        assert_eq!(off.len(), 41, "the two bytes of the flag go, as in the record Windows writes for off");
        assert_eq!(off[18], 0x13, "and the length that counted them");
        assert_eq!(is_on_in(&off), Some(false));
        let back = with_state(&off, true, 0).unwrap();
        assert_eq!(is_on_in(&back), Some(true));
        assert_eq!(back[19..], ON[19..], "on again is the same record but for the time");
    }

    #[test]
    fn the_time_moves_forward_even_when_the_clock_is_behind() {
        let time_of = |d: &[u8]| parts(d).unwrap().time;
        let was = time_of(&ON);
        assert_eq!(was, 1_798_684_897);
        assert_eq!(time_of(&with_state(&ON, false, was + 60).unwrap()), was + 60);
        assert_eq!(time_of(&with_state(&ON, false, 5).unwrap()), was + 1, "a clock behind the record still writes a later one");
    }

    #[test]
    fn a_record_of_another_shape_is_left_alone() {
        assert_eq!(is_on_in(&[]), None);
        assert_eq!(is_on_in(&ON[..20]), None);
        let mut other = ON;
        other[16] = 0x00;
        assert_eq!(is_on_in(&other), None);
        assert_eq!(with_state(&other, false, 0), None);
        // a length that runs past the end
        let mut long = ON;
        long[18] = 0x7F;
        assert_eq!(is_on_in(&long), None);
    }

    #[test]
    fn asking_for_the_state_it_is_in_changes_nothing() {
        assert_eq!(with_state(&ON, true, 0).unwrap(), ON.to_vec());
    }

    /// By hand, on a real desktop (night light changes for a moment and is put back):
    /// `cargo test -p rf-win --lib sysstatus::nightlight -- --ignored --nocapture`.
    #[test]
    #[ignore = "switches the night light of the PC it runs on; run by hand"]
    fn the_switch_reads_back_what_was_written_and_the_users_value_is_put_back() {
        let before = is_on().expect("this PC keeps a night light record");
        assert!(set(!before));
        assert_eq!(is_on(), Some(!before));
        std::thread::sleep(std::time::Duration::from_secs(2));
        assert!(set(before));
        assert_eq!(is_on(), Some(before));
    }
}
