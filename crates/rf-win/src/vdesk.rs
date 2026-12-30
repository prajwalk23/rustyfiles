//! Windows' virtual desktops, for the task view.
//!
//! What a program may read is read the documented way: the desktops, their names and backgrounds from the registry, a window's
//! desktop from `IVirtualDesktopManager`. Switching, making, closing and moving other programs' windows have no public API:
//! `winvd` speaks the shell's undocumented one (Windows 11 24H2 and later). Where it cannot, Windows' own shortcuts are pressed,
//! which switch, make and close desktops but cannot move a window.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use rf_core::desktop::registry::{Hive, RegRead};
use rf_core::desktop::wallpaper::{KEY_VIRTUAL_DESKTOPS, virtual_desktops};

use crate::dock::layout::Rect;
use crate::dock::triggers::{self, KeyStep, VK_LWIN};

/// The first update of Windows 11 24H2 that has the interfaces `winvd` speaks: (build, revision).
const DIRECT_FROM: (u32, u32) = (26100, 2605);
/// How long one question or order to the shell may take.
const LIMIT: Duration = Duration::from_secs(3);

const VK_CONTROL: u16 = 0x11;
const VK_LEFT: u16 = 0x25;
const VK_RIGHT: u16 = 0x27;
const VK_D: u16 = 0x44;
const VK_F4: u16 = 0x73;

/// One virtual desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Desk {
    /// Windows' own id of it (0 while Windows has never made a second desktop, and so has not written one down).
    pub id: u128,
    /// The name the user gave it; without one Windows shows "Desktop N".
    pub name: Option<String>,
    pub current: bool,
    /// Its background picture.
    pub wallpaper: Option<PathBuf>,
}

/// The desktops in Windows' order; never empty.
pub fn list() -> Vec<Desk> {
    list_from(&crate::desktop::registry::SystemRegistry)
}

fn list_from(reg: &dyn RegRead) -> Vec<Desk> {
    let mut desks: Vec<Desk> = virtual_desktops(reg)
        .into_iter()
        .filter_map(|d| {
            let key = format!(r"{KEY_VIRTUAL_DESKTOPS}\Desktops\{}", d.desktop);
            let name = reg.string(Hive::CurrentUser, &key, "Name").map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
            Some(Desk { id: id_of(&d.desktop)?, name, current: d.current, wallpaper: d.picture })
        })
        .collect();
    if desks.is_empty() {
        desks.push(Desk { id: 0, name: None, current: true, wallpaper: None });
    }
    desks
}

/// `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}` as a number, in the order it is written.
fn id_of(guid: &str) -> Option<u128> {
    let hex: String = guid.chars().filter(|c| !matches!(c, '{' | '}' | '-')).collect();
    (hex.len() == 32).then(|| u128::from_str_radix(&hex, 16).ok()).flatten()
}

/// The desktop of each of `hwnds`. A window Windows cannot answer for is missing.
pub fn of_windows(hwnds: Vec<isize>) -> HashMap<isize, u128> {
    if hwnds.is_empty() {
        return HashMap::new();
    }
    crate::sta::call_desktops(LIMIT, move || {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
        use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
        crate::shell::ensure_com();
        let mgr: windows::core::Result<IVirtualDesktopManager> = unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL) };
        let Ok(mgr) = mgr else { return HashMap::new() };
        hwnds
            .into_iter()
            .filter_map(|h| {
                let id = unsafe { mgr.GetWindowDesktopId(HWND(h as *mut _)) }.ok()?.to_u128();
                (id != 0).then_some((h, id))
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Where a window is on the screen (where it would be again, when minimized), device px, and whether it is minimized.
pub fn window_place(hwnd: isize) -> Option<(Rect, bool)> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, GetWindowRect, IsIconic, WINDOWPLACEMENT};
    let h = HWND(hwnd as *mut _);
    let mut r = RECT::default();
    // SAFETY: plain reads about a window into values of our own
    let minimized = unsafe { IsIconic(h) }.as_bool();
    unsafe {
        if minimized {
            let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            GetWindowPlacement(h, &mut p).ok()?;
            r = p.rcNormalPosition;
        } else if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut RECT as *mut _, size_of::<RECT>() as u32).is_err() {
            GetWindowRect(h, &mut r).ok()?;
        }
    }
    (r.right > r.left && r.bottom > r.top).then(|| (Rect::new(r.left, r.top, r.right, r.bottom), minimized))
}

/// Whether desktops can be driven directly, windows moved between them included.
pub fn direct() -> bool {
    static REVISION: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let revision = *REVISION.get_or_init(|| {
        windows_registry::LOCAL_MACHINE
            .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
            .and_then(|k| k.get_u32("UBR"))
            .unwrap_or(0)
    });
    // (asked before every call: on an older Windows the interfaces differ, and calling them can end the program)
    speaks_to(crate::osver::build(), revision) && crate::desktop::showdesktop::explorer_running()
}

fn speaks_to(build: u32, revision: u32) -> bool {
    (build, revision) >= DIRECT_FROM
}

/// An order to the shell through `winvd`, on the desktop questions' own thread. `None` when it could not be given.
fn order<T: Send + 'static>(what: &'static str, f: impl FnOnce() -> winvd::Result<T> + Send + 'static) -> Option<T> {
    if !direct() {
        return None;
    }
    match crate::sta::call_desktops(LIMIT, f)? {
        Ok(v) => Some(v),
        Err(e) => {
            log::warn!("desktops: {what} failed: {e:?}");
            None
        }
    }
}

fn guid(id: u128) -> windows_058::core::GUID {
    windows_058::core::GUID::from_u128(id)
}

/// Goes to the desktop `id`.
pub fn switch(id: u128) -> bool {
    if order("switching", move || winvd::switch_desktop(guid(id))).is_some() {
        return true;
    }
    let desks = list();
    let (Some(from), Some(to)) = (desks.iter().position(|d| d.current), desks.iter().position(|d| d.id == id)) else { return false };
    from == to || triggers::send(&arrow_steps(from, to))
}

/// Makes a new desktop: its id, when it is known. With the shortcut Windows also goes to it, and the id stays unknown.
pub fn create() -> Option<u128> {
    let made = order("making a desktop", || winvd::create_desktop().and_then(|d| d.get_id()));
    if let Some(id) = made {
        return Some(id.to_u128());
    }
    triggers::send(&ctrl_win(&[VK_D]));
    None
}

/// Closes the desktop `id`; its windows go to `fallback`.
pub fn remove(id: u128, fallback: u128) -> bool {
    if order("closing a desktop", move || winvd::remove_desktop(guid(id), guid(fallback))).is_some() {
        return true;
    }
    // (the shortcut closes the desktop in front, so that one first; Windows picks where its windows go)
    if !switch(id) {
        return false;
    }
    std::thread::sleep(Duration::from_millis(400));
    triggers::send(&ctrl_win(&[VK_F4]))
}

/// Puts the window `hwnd` on the desktop `id`. Only where [`direct`].
pub fn move_window(hwnd: isize, id: u128) -> bool {
    order("moving a window", move || {
        winvd::move_window_to_desktop(guid(id), &windows_058::Win32::Foundation::HWND(hwnd as *mut core::ffi::c_void))
    })
    .is_some()
}

/// Win+Ctrl held while `keys` are tapped in turn.
fn ctrl_win(keys: &[u16]) -> Vec<KeyStep> {
    let mut v = vec![KeyStep { vk: VK_LWIN, up: false }, KeyStep { vk: VK_CONTROL, up: false }];
    for &k in keys {
        v.push(KeyStep { vk: k, up: false });
        v.push(KeyStep { vk: k, up: true });
    }
    v.push(KeyStep { vk: VK_CONTROL, up: true });
    v.push(KeyStep { vk: VK_LWIN, up: true });
    v
}

/// The shortcut presses from the desktop at `from` to the one at `to`.
fn arrow_steps(from: usize, to: usize) -> Vec<KeyStep> {
    let arrow = if to > from { VK_RIGHT } else { VK_LEFT };
    ctrl_win(&vec![arrow; from.abs_diff(to)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_core::desktop::registry::MemRegistry;

    #[test]
    fn a_guid_reads_in_the_order_it_is_written() {
        assert_eq!(id_of("{11223344-5566-7788-99aa-bbccddeeff00}"), Some(0x11223344_5566_7788_99aa_bbccddeeff00));
        assert_eq!(id_of("{1234}"), None);
    }

    #[test]
    fn with_nothing_written_down_there_is_one_desktop() {
        let desks = list_from(&MemRegistry::default());
        assert_eq!(desks.len(), 1);
        assert!(desks[0].current && desks[0].id == 0);
    }

    #[test]
    fn only_windows_11_24h2_and_later_is_spoken_to_directly() {
        assert!(!speaks_to(19045, 5000), "Windows 10");
        assert!(!speaks_to(22631, 5000), "23H2");
        assert!(!speaks_to(26100, 2604));
        assert!(speaks_to(26100, 2605));
        assert!(speaks_to(26200, 1), "a newer build, whatever its revision");
    }

    #[test]
    fn the_shortcuts_step_the_right_way_and_leave_nothing_held() {
        let right = arrow_steps(1, 4);
        assert_eq!(right.iter().filter(|s| s.vk == VK_RIGHT && !s.up).count(), 3);
        let left = arrow_steps(4, 2);
        assert_eq!(left.iter().filter(|s| s.vk == VK_LEFT && !s.up).count(), 2);
        for steps in [right, left, ctrl_win(&[VK_D]), ctrl_win(&[VK_F4])] {
            assert!(triggers::is_balanced(&steps));
        }
    }
}
