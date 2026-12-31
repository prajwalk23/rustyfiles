//! Windows' mobile hotspot (Settings > Network & internet > Mobile hotspot): whether it is on, and switching it.
//!
//! WinRT `NetworkOperatorTetheringManager` over the connection the PC reaches the internet through, which is what Windows' own page
//! shares unless the user picked another, with the name and password set there. Documented, and it answers a program with no
//! package identity: read on Windows 11 25H2 (build 26200) on a PC on a cable whose hotspot was on, with the state and the number of
//! devices Settings showed.
//!
//! `None` is a PC that cannot share: no connection to the internet, no Wi-Fi adapter that can host, or a policy against it. The
//! control centre's button then opens Windows' page, which says why.
//!
//! Starting and stopping take a few seconds: [`set`] blocks, so it is called from a thread of its own, and so is [`is_on`] (WinRT).
//! Each write is the user's press on the button and nothing else.

use windows::Networking::Connectivity::NetworkInformation;
use windows::Networking::NetworkOperators::{NetworkOperatorTetheringManager, TetheringCapability, TetheringOperationStatus, TetheringOperationalState};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

/// Runs `f` with COM ready on this thread as a multithreaded apartment (WinRT), and leaves the thread as it was.
fn in_mta<T>(f: impl FnOnce() -> T) -> T {
    let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let out = f();
    if init.is_ok() {
        unsafe { CoUninitialize() };
    }
    out
}

/// The manager for the connection to the internet, when that connection may be shared.
fn manager() -> Option<NetworkOperatorTetheringManager> {
    let profile = NetworkInformation::GetInternetConnectionProfile().ok()?;
    let able = NetworkOperatorTetheringManager::GetTetheringCapabilityFromConnectionProfile(&profile).ok()?;
    if able != TetheringCapability::Enabled {
        return None;
    }
    NetworkOperatorTetheringManager::CreateFromConnectionProfile(&profile).ok()
}

/// Whether the hotspot is on (one that is starting or stopping counts as what it is going to; Windows does not say which, so it
/// counts as on). `None`: this PC cannot share its connection now.
pub fn is_on() -> Option<bool> {
    state().map(|(on, _)| on)
}

/// Whether the hotspot is on ([`is_on`]) and how many devices are connected to it now (what Settings' page counts).
pub fn state() -> Option<(bool, u32)> {
    in_mta(|| {
        let m = manager()?;
        let on = match m.TetheringOperationalState().ok()? {
            TetheringOperationalState::On | TetheringOperationalState::InTransition => true,
            TetheringOperationalState::Off => false,
            _ => return None,
        };
        Some((on, if on { m.ClientCount().unwrap_or(0) } else { 0 }))
    })
}

/// The user pressed the button: starts or stops the hotspot, and waits for Windows to answer (a few seconds). True when it did.
pub fn set(on: bool) -> bool {
    in_mta(|| {
        let Some(m) = manager() else {
            log::warn!("hotspot: this PC cannot share its connection now");
            return false;
        };
        let asked = if on { m.StartTetheringAsync() } else { m.StopTetheringAsync() };
        match asked.and_then(|op| op.join()).and_then(|r| r.Status()) {
            Ok(TetheringOperationStatus::Success) => true,
            Ok(status) => {
                log::warn!("hotspot: Windows did not {} it ({})", if on { "start" } else { "stop" }, status.0);
                false
            }
            Err(e) => {
                log::warn!("hotspot: cannot {} it: {e}", if on { "start" } else { "stop" });
                false
            }
        }
    })
}

#[cfg(test)]
mod tests {
    /// On the PC it is run on, by hand: what Windows says (nothing is changed).
    #[test]
    #[ignore = "reads the hotspot of the PC it runs on; run by hand"]
    fn what_this_pc_says() {
        println!("hotspot (on, devices) {:?}", super::state());
    }

    /// By hand, on a real desktop: the hotspot is switched and put back. Devices on it drop meanwhile:
    /// `cargo test -p rf-win --lib sysstatus::hotspot -- --ignored --nocapture --test-threads=1`.
    #[test]
    #[ignore = "switches the hotspot of the PC it runs on; run by hand"]
    fn the_switch_reads_back_what_was_written_and_the_users_value_is_put_back() {
        let before = super::is_on().expect("this PC can share its connection");
        assert!(super::set(!before));
        assert_eq!(super::is_on(), Some(!before));
        assert!(super::set(before));
        assert_eq!(super::is_on(), Some(before));
    }
}
