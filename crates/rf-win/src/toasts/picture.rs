//! The pictures of a notification (a screenshot's preview). WinRT's listener hands over a toast's texts only, so the picture's path
//! is read from the toast's XML in Windows' notification database (`activate.rs`), read-only and once per notification, while the
//! panel is open.
//!
//! SNIPPING TOOL keeps ONE notification: a new screenshot takes the place of the one before it (three in six seconds left one in the
//! list). So its notification also carries the earlier screenshots of the same folder, and the panel stacks them.
//!
//! Only picture files on this computer are taken. An `http` address would be fetched and a `\\server\share` one would sign in to
//! that server, both without the user doing anything.
//!
//! PRIVACY: a picture's path is the user's. It is never logged.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{Toast, activate, now_unix};

/// One picture of a notification.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub path: PathBuf,
    /// When an earlier screenshot was taken (seconds since 1970, UTC); 0 for the notification's own picture, which has its time.
    pub created: i64,
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Picture({})", self.created)
    }
}

/// The most screenshots one notification carries, its own included.
pub const SHOTS_MAX: usize = 8;
/// How much older than the newest screenshot an earlier one may be, seconds.
pub const SHOTS_AGE: i64 = 86_400;
const SNIPPING: &str = "Microsoft.ScreenSketch_";

/// When the user last dismissed Snipping Tool's notification here: older screenshots do not come back with the next one.
static DISMISSED: AtomicI64 = AtomicI64::new(0);

/// Whether a notification of `app_id` carries earlier screenshots beside its own picture.
pub(super) fn has_shots(app_id: &str) -> bool {
    app_id.starts_with(SNIPPING)
}

/// The user removed or opened a notification of `app_id`.
pub fn dismissed(app_id: &str) {
    if app_id.starts_with(SNIPPING) {
        DISMISSED.store(now_unix(), Ordering::Relaxed);
    }
}

/// Earlier screenshots the user took out of the list. In memory only: the paths are the user's.
static HIDDEN: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);

/// Leaves these earlier screenshots out of the list and of the bell's count from now on.
pub fn hide(paths: &[PathBuf]) {
    HIDDEN.lock().unwrap_or_else(|e| e.into_inner()).extend(paths.iter().cloned());
}

fn is_picture(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["png", "jpg", "jpeg", "gif", "bmp", "webp"].iter().any(|k| e.eq_ignore_ascii_case(k)))
}

fn percent_decode(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        let code = (b == b'%').then(|| tail.get(..2)).flatten().filter(|h| h.iter().all(u8::is_ascii_hexdigit));
        match code.and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                rest = &tail[2..];
            }
            None => {
                out.push(b);
                rest = tail;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The file an `<image src>` names, when it is a picture on a drive letter: `file:///C:/…` (percent-encoded) or `C:\…`.
pub fn local_path(src: &str) -> Option<PathBuf> {
    let text = match src.get(..8) {
        Some(head) if head.eq_ignore_ascii_case("file:///") => percent_decode(&src[8..])?,
        _ => src.to_string(),
    };
    let text = text.replace('/', "\\");
    let b = text.as_bytes();
    let on_a_drive = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\';
    if !on_a_drive || text.chars().any(char::is_control) {
        return None;
    }
    let path = PathBuf::from(text);
    is_picture(&path).then_some(path)
}

/// The picture a toast shows: its hero image, else its first inline one (the small logo is not a preview).
pub fn parse_picture(payload: &[u8]) -> Option<PathBuf> {
    let doc = roxmltree::Document::parse(activate::xml_text(payload)?).ok()?;
    let mut found: Vec<(bool, PathBuf)> = doc
        .descendants()
        .filter(|n| n.has_tag_name("binding") && n.attribute("template") == Some("ToastGeneric"))
        .flat_map(|b| b.descendants().filter(|n| n.has_tag_name("image")))
        .filter_map(|n| {
            let placement = n.attribute("placement").unwrap_or_default();
            if placement.eq_ignore_ascii_case("appLogoOverride") {
                return None;
            }
            Some((placement.eq_ignore_ascii_case("hero"), local_path(n.attribute("src")?)?))
        })
        .collect();
    // (false sorts first: the hero is wanted first, the others stay in their order)
    found.sort_by_key(|(hero, _)| !*hero);
    found.into_iter().next().map(|(_, p)| p)
}

fn modified(meta: &std::fs::Metadata) -> Option<i64> {
    let t: SystemTime = meta.modified().ok()?;
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

/// The screenshots taken before `newest` in its folder, newest first: files named as it is up to the first digit ("Screenshot "),
/// none older than [`SHOTS_AGE`] before it and none from before `after`.
pub fn earlier_shots(newest: &Path, after: i64) -> Vec<Picture> {
    let Some(name) = newest.file_name().and_then(|n| n.to_str()) else { return Vec::new() };
    let prefix = &name[..name.find(|c: char| c.is_ascii_digit()).unwrap_or(0)];
    let own = std::fs::metadata(newest).ok().as_ref().and_then(modified);
    let (Some(folder), Some(own), false) = (newest.parent(), own, prefix.is_empty()) else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let oldest = (own - SHOTS_AGE).max(after);
    let mut shots: Vec<Picture> = entries
        .filter_map(|e| {
            let e = e.ok()?;
            let file = e.file_name();
            let file = file.to_str()?;
            if file == name || !file.starts_with(prefix) || !is_picture(Path::new(file)) {
                return None;
            }
            let meta = e.metadata().ok()?;
            let created = modified(&meta)?;
            (meta.is_file() && created > oldest && created <= own).then(|| Picture { path: e.path(), created })
        })
        .collect();
    shots.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.path.cmp(&a.path)));
    shots.truncate(SHOTS_MAX - 1);
    shots
}

fn pictures_of(payload: &[u8], app_id: &str) -> Vec<Picture> {
    let Some(path) = parse_picture(payload).filter(|p| !crate::drives::is_network_path(p) && p.is_file()) else { return Vec::new() };
    let mut all = vec![Picture { path, created: 0 }];
    if app_id.starts_with(SNIPPING) {
        let earlier = earlier_shots(&all[0].path, DISMISSED.load(Ordering::Relaxed));
        all.extend(earlier);
    }
    all
}

/// The pictures of the listed notifications, each looked up once.
#[derive(Default)]
pub(super) struct Cache(HashMap<u32, Vec<Picture>>);

impl Cache {
    /// Gives each toast its pictures. `dir` is Windows' notification folder.
    pub(super) fn fill(&mut self, toasts: &mut [Toast], dir: &Path) {
        self.0.retain(|id, _| toasts.iter().any(|t| t.id == *id));
        let unseen: Vec<u32> = toasts.iter().map(|t| t.id).filter(|id| !self.0.contains_key(id)).collect();
        if !unseen.is_empty() {
            // (one the database does not hand over this time is asked for again at the next reading)
            for (id, payload) in activate::read_payloads(&dir.join("wpndatabase.db"), &unseen) {
                if let Some(t) = toasts.iter().find(|t| t.id == id) {
                    self.0.insert(id, pictures_of(&payload, &t.app_id));
                }
            }
        }
        let hidden = HIDDEN.lock().unwrap_or_else(|e| e.into_inner());
        for t in toasts {
            t.pictures = self.0.get(&t.id).cloned().unwrap_or_default();
            // (a notification's own picture, `created` 0, goes only with the notification)
            t.pictures.retain(|p| p.created == 0 || !hidden.contains(&p.path));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_screenshot_toasts_hero_image_is_its_picture() {
        let xml = br#"<toast><visual><binding template="ToastGeneric"><image placement="appLogoOverride" src="C:\a\logo.png"/><image src="C:\a\inline.png"/><image placement="hero" src="file:///C%3A%5CUsers%5Ca%5CScreenshots%201%5CScreenshot%202026-12-29%20115225.png" alt="x"/><text>t</text></binding></visual></toast>"#;
        assert_eq!(parse_picture(xml), Some(PathBuf::from(r"C:\Users\a\Screenshots 1\Screenshot 2026-12-29 115225.png")));
        assert_eq!(parse_picture(br#"<toast><visual><binding template="ToastGeneric"><text>t</text></binding></visual></toast>"#), None);
        assert_eq!(parse_picture(b"<toast broken"), None);
    }

    #[test]
    fn only_a_picture_on_a_drive_is_taken() {
        assert_eq!(local_path("file:///C:/a/b%20c.PNG"), Some(PathBuf::from(r"C:\a\b c.PNG")));
        for bad in [
            "",
            "https://example.com/a.png",
            "file://server/share/a.png",
            "file:////server/share/a.png",
            r"\\server\share\a.png",
            r"\\?\C:\a.png",
            "file:///%5C%5Cserver%5Cshare%5Ca.png",
            "ms-appx:///Assets/a.png",
            r"C:\a\run.exe",
            "relative.png",
            "file:///C:/a%00.png",
        ] {
            assert_eq!(local_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn earlier_screenshots_are_those_named_alike_and_not_dismissed() {
        let dir = std::env::temp_dir().join(format!("rf-toast-shots-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, secs: i64| {
            let p = dir.join(name);
            let f = std::fs::File::create(&p).unwrap();
            f.set_modified(UNIX_EPOCH + Duration::from_secs(secs as u64)).unwrap();
            p
        };
        let now = 2_000_000_000;
        let newest = file("Screenshot 3.png", now);
        file("Screenshot 2.png", now - 10);
        file("Screenshot 1.png", now - 20);
        file("Screenshot old.png", now - SHOTS_AGE - 1);
        file("Screenshot later.png", now + 60);
        file("holiday 1.png", now - 5);
        file("Screenshot 4.txt", now - 5);
        let names = |after| earlier_shots(&newest, after).iter().map(|p| p.path.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(names(0), ["Screenshot 2.png", "Screenshot 1.png"]);
        assert_eq!(names(now - 15), ["Screenshot 2.png"], "dismissed ones stay away");
        for i in 0..20 {
            file(&format!("Screenshot 9{i}.png"), now - 1);
        }
        assert_eq!(names(0).len(), SHOTS_MAX - 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
