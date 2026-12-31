//! Windows' airplane mode: whether it is on, and switching it.
//!
//! Through the radio manager that Windows' own airplane switch and its Settings page use (`IRadioManager` of
//! `RadioManagementAPI`, a COM object of the Radio Management service; not documented). Its "system radio state" is the
//! airplane switch: enabled is airplane mode OFF. Switching it here is switching it there, so Settings and Windows' quick settings
//! show the same state, and the radios come back as they were when it is turned off. (Turning every radio off one by one with WinRT
//! `Radio` would not be airplane mode: Settings would not show it, and a radio that was off before would come back on.)
//! Read on Windows 11 25H2 (build 26200): the registry's `SystemRadioState` and this agree.
//!
//! Each write is the user's press on the button and nothing else.

use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl};

const CLSID_RADIO_MANAGEMENT: GUID = GUID::from_u128(0x581333f6_28db_41be_bc7a_ff201f12f3f6);

// only the first four methods of the table are declared, and the first two only hold their places: nothing else is called
#[windows::core::interface("db3afbfb-08e6-46c6-aa70-bf9a34c30ab7")]
unsafe trait IRadioManager: IUnknown {
    unsafe fn _is_supported(&self, state: *mut u32) -> HRESULT;
    unsafe fn _ui_radio_instances(&self, out: *mut *mut core::ffi::c_void) -> HRESULT;
    unsafe fn system_radio_state(&self, enabled: *mut i32, policy: *mut i32, reason: *mut i32) -> HRESULT;
    unsafe fn set_system_radio_state(&self, enabled: i32) -> HRESULT;
}

/// Runs `f` with the radio manager, with COM ready on this thread.
fn with_manager<T>(f: impl FnOnce(&IRadioManager) -> windows::core::Result<T>) -> windows::core::Result<T> {
    unsafe {
        // a thread that already has another apartment answers with an error: COM is ready there all the same
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let result = CoCreateInstance::<_, IRadioManager>(&CLSID_RADIO_MANAGEMENT, None, CLSCTX_ALL).and_then(|m| f(&m));
        if init.is_ok() {
            CoUninitialize();
        }
        result
    }
}

/// Whether airplane mode is on. `None` where Windows has no radio manager to ask (then there is no switch here).
pub fn is_on() -> Option<bool> {
    with_manager(|m| unsafe {
        let (mut enabled, mut policy, mut reason) = (0, 0, 0);
        m.system_radio_state(&mut enabled, &mut policy, &mut reason).ok()?;
        Ok(enabled == 0)
    })
    // (read every few seconds while the panel is open: a PC without the manager is not told of in the log each time)
    .map_err(|e| log::debug!("airplane mode: cannot read it: {e}"))
    .ok()
}

/// The user pressed the button: turns airplane mode on or off. True when Windows says it is so afterwards.
pub fn set(on: bool) -> bool {
    if let Err(e) = with_manager(|m| unsafe { m.set_system_radio_state(i32::from(!on)).ok() }) {
        log::warn!("airplane mode: cannot change it: {e}");
        return false;
    }
    is_on() == Some(on)
}

#[cfg(test)]
mod tests {
    /// On the PC it is run on, by hand: what Windows says (nothing is changed).
    #[test]
    #[ignore = "reads the airplane mode of the PC it runs on; run by hand"]
    fn what_this_pc_says() {
        println!("airplane mode {:?}", super::is_on());
    }

    /// By hand, on a real desktop: airplane mode goes on for a few seconds and is put back. The Wi-Fi and Bluetooth connections drop
    /// meanwhile (a headset, a hotspot's clients), so run it only where that is fine:
    /// `cargo test -p rf-win --lib sysstatus::airplane -- --ignored --nocapture --test-threads=1`.
    #[test]
    #[ignore = "switches the radios of the PC it runs on; run by hand"]
    fn the_switch_reads_back_what_was_written_and_the_users_value_is_put_back() {
        let before = super::is_on().expect("this PC has a radio manager");
        assert!(super::set(!before));
        assert_eq!(super::is_on(), Some(!before));
        std::thread::sleep(std::time::Duration::from_secs(3));
        assert!(super::set(before));
        assert_eq!(super::is_on(), Some(before));
    }
}
