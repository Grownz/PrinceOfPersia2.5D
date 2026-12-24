//! Optional download of the user's own copy of the original game from the Internet Archive, when the app finds no game data
//! at start (missing-data window in main.rs) or from Settings > Downloads (menu.rs). Two sources: the PC (DOS) version
//! (https://archive.org/details/PERSIA_VGA, a zip unpacked into `Original_data`) and the Macintosh version
//! (https://archive.org/details/PrinceOfPersia_img, a raw HFS disk image saved into `Original_data_mac`). Same approach as
//! `soundfont.rs`, whose plumbing it shares: Windows' own `curl.exe` and `tar.exe` (no HTTP or archive crates), a worker thread,
//! a cancel flag per source, state in a static for the UI to read, the same `Status` enum. Nothing is bundled or fetched
//! without the user confirming the licence sentence. The download is checked (size and SHA-1) first; the PC zip is unpacked
//! into a temporary folder and only the `.DAT` files and PRINCE.EXE are copied (existing files stay).
//! `POP_DL_BASE` (development) replaces `https://archive.org/download` (tests against a local server, docs/DEVELOPING.md).
use crate::soundfont::{curl, run, Status, CANCELLED};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

pub struct Game {
    pub id: &'static str,
    /// title of the Downloads row
    pub name: &'static str,
    pub page: &'static str,
    /// Internet Archive item and file inside it
    item: &'static str,
    file: &'static str,
    /// size and SHA-1 of the file as the item's metadata (https://archive.org/metadata/<item>) lists them (2026-11)
    pub bytes: u64,
    sha1: &'static str,
    /// folder next to the exe the game is installed into
    folder: &'static str,
    /// a zip to unpack (PC) or the disk image itself (Mac)
    zip: bool,
}

pub const PC: usize = 0;
pub const MAC: usize = 1;
pub const GAMES: [Game; 2] = [
    Game {
        id: "pc",
        name: "Original game (PC, DOS)",
        page: "https://archive.org/details/PERSIA_VGA",
        item: "PERSIA_VGA",
        file: "PERSIA.zip",
        bytes: 353_211,
        sha1: "8705853e34426ed216fe2769ddcacb61f16513a3",
        folder: "Original_data",
        zip: true,
    },
    Game {
        id: "mac",
        name: "Original game (Macintosh)",
        page: "https://archive.org/details/PrinceOfPersia_img",
        item: "PrinceOfPersia_img",
        file: "PrinceOfPersia.img",
        bytes: 6_291_456,
        sha1: "c4c43663409d8db8e96fc51358016150f23cc439",
        folder: "Original_data_mac",
        zip: false,
    },
];
pub const LICENCE: &str = "User confirms that they will comply with the licenses in accordance with the laws of their country.";
const BASE: &str = "https://archive.org/download";

/// Download base: `POP_DL_BASE` (no trailing slash) or the Internet Archive.
pub fn base() -> String {
    std::env::var("POP_DL_BASE").ok().filter(|v| !v.is_empty()).map_or_else(|| BASE.into(), |v| v.trim_end_matches('/').into())
}

pub fn url(i: usize) -> String {
    format!("{}/{}/{}", base(), GAMES[i].item, GAMES[i].file)
}

/// Where the game is installed: a folder next to the exe.
pub fn dest(i: usize) -> PathBuf {
    crate::flow::exe_dir().join(GAMES[i].folder)
}

pub fn size_text(i: usize) -> String {
    match GAMES[i].bytes {
        b if b >= 1_000_000 => format!("{:.1} MB", b as f64 / 1e6),
        b => format!("{} KB", b / 1000),
    }
}

static STATE: Mutex<[Option<Status>; 2]> = Mutex::new([None, None]);
static CANCEL: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
/// when the disk was last looked at, and what was there
static DISK: Mutex<Option<(std::time::Instant, [bool; 2])>> = Mutex::new(None);

/// Is the game in `dir` (PC: the required files; Mac: a disk-image-sized file, checked by content only at start-up)?
fn present(i: usize, dir: &Path) -> bool {
    if i == PC {
        return crate::missing_files(dir).is_empty();
    }
    std::fs::read_dir(dir).is_ok_and(|d| d.flatten().any(|e| e.metadata().is_ok_and(|m| m.is_file() && (400_000..200_000_000).contains(&m.len()))))
}

/// Installed in the folder this module installs into (looked at once a second: the menu asks every frame).
fn installed(i: usize) -> bool {
    let Ok(mut g) = DISK.lock() else { return false };
    if g.is_none_or(|(t, _)| t.elapsed().as_secs() >= 1) {
        *g = Some((std::time::Instant::now(), [present(PC, &dest(PC)), present(MAC, &dest(MAC))]));
    }
    g.is_some_and(|(_, v)| v[i])
}

/// Forget the cached disk look (after a download or delete).
fn refresh() {
    if let Ok(mut g) = DISK.lock() {
        *g = None;
    }
}

pub fn status(i: usize) -> Status {
    let s = STATE.lock().map(|g| g[i].clone()).unwrap_or(None);
    s.unwrap_or_else(|| if installed(i) || crate::source_found(GAMES[i].id) { Status::Installed } else { Status::Absent })
}

fn set(i: usize, s: Option<Status>) {
    if let Ok(mut g) = STATE.lock() {
        g[i] = s;
    }
}

/// First step: show the licence sentence.
pub fn ask(i: usize) {
    if matches!(status(i), Status::Absent | Status::Failed(_)) {
        set(i, Some(Status::Confirm));
    }
}

/// Close every open question (licence sentence, delete question).
pub fn back() {
    for i in 0..GAMES.len() {
        if matches!(status(i), Status::Confirm | Status::ConfirmDelete) {
            set(i, None);
        }
    }
}

/// A download just finished in this run (not merely files found on disk): the missing-data window restarts the app.
pub fn finished() -> bool {
    STATE.lock().is_ok_and(|g| g.iter().any(|s| *s == Some(Status::Installed)))
}

/// "PC (DOS) version" / "Macintosh version" for the missing-data window.
pub fn short_name(i: usize) -> &'static str {
    if i == PC { "PC (DOS) version" } else { "Macintosh version" }
}

/// The game in use was found, but not in the folder this module installs into (POP_DATA / POP_MAC_IMG / data_path / the
/// current folder): the user's own files, which `delete` (it only looks in `dest`) must never be offered for.
pub fn external(i: usize) -> bool {
    is_external(crate::source_found(GAMES[i].id), installed(i))
}

fn is_external(found: bool, in_dest: bool) -> bool {
    found && !in_dest
}

pub fn ask_delete(i: usize) {
    if status(i) == Status::Installed && !external(i) {
        set(i, Some(Status::ConfirmDelete));
    }
}

/// Abort a running download (the worker kills curl / tar and removes the partial files within 100 ms).
pub fn cancel(i: usize) {
    if matches!(status(i), Status::Busy { .. }) {
        CANCEL[i].store(true, Ordering::SeqCst);
    }
}

/// Remove what a download of game `i` puts into `dir` (PC: the .DAT files and PRINCE.EXE; Mac: the disk image).
fn delete_in(i: usize, dir: &Path) -> std::io::Result<()> {
    let victims: Vec<PathBuf> = if i == PC {
        std::fs::read_dir(dir)?.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.file_name().is_some_and(|n| wanted(&n.to_string_lossy()))).collect()
    } else {
        pop_core::mac::find_image(dir).into_iter().collect()
    };
    victims.iter().try_for_each(std::fs::remove_file)
}

/// Delete the installed files (after the user confirmed); a failure shows as `Failed`.
pub fn delete(i: usize) {
    let r = match delete_in(i, &dest(i)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Some(Status::Failed(format!("cannot delete: {e}"))),
        _ => None,
    };
    refresh();
    set(i, r);
}

/// Second step: download and unpack into `dest(i)` in a thread.
pub fn start(i: usize) {
    if status(i) != Status::Confirm {
        return;
    }
    CANCEL[i].store(false, Ordering::SeqCst);
    set(i, Some(Status::Busy { phase: "downloading", done: 0, total: GAMES[i].bytes }));
    std::thread::spawn(move || {
        let r = install(i, &dest(i));
        refresh();
        match r {
            Ok(()) => set(i, Some(Status::Installed)),
            Err(e) if e == CANCELLED => set(i, None),
            Err(e) => {
                bevy::log::warn!("game data download ({}): {e}", GAMES[i].id);
                set(i, Some(Status::Failed(e)));
            }
        }
    });
}

/// Files worth keeping from the PC archive: the game's data and executable (not the DOS installer).
fn wanted(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    n.ends_with(".DAT") && !n.starts_with("INSTALL") || n == "PRINCE.EXE"
}

fn install(i: usize, dest: &Path) -> Result<(), String> {
    let parent = dest.parent().ok_or("no folder to install into")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let (part, tmp) = (parent.join(format!("{}.part", GAMES[i].file)), parent.join(format!("{}.tmp", GAMES[i].folder)));
    let res = fetch(i, &part, &tmp, dest);
    let _ = std::fs::remove_file(&part);
    let _ = std::fs::remove_dir_all(&tmp);
    res
}

fn fetch(i: usize, part: &Path, tmp: &Path, dest: &Path) -> Result<(), String> {
    let g = &GAMES[i];
    let _ = std::fs::remove_file(part);
    let mut child = curl(&url(i), part).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).spawn().map_err(|e| format!("cannot run curl.exe: {e}"))?;
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        if CANCEL[i].load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CANCELLED.into());
        }
        set(i, Some(Status::Busy { phase: "downloading", done: std::fs::metadata(part).map_or(0, |m| m.len()), total: g.bytes }));
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    if !status.success() {
        return Err("download failed (network?)".into());
    }
    if std::fs::metadata(part).map_or(0, |m| m.len()) != g.bytes || sha1(part)? != g.sha1 {
        return Err("the downloaded file is not the expected one (the source changed?)".into());
    }
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    if !g.zip {
        // the raw disk image: into place (an older copy is replaced), then it must be readable as the Mac game
        let to = dest.join(g.file);
        std::fs::copy(part, &to).map_err(|e| format!("cannot write {}: {e}", to.display()))?;
        return if pop_core::mac::find_image(dest).is_some() {
            Ok(())
        } else {
            let _ = std::fs::remove_file(&to);
            Err("the downloaded disk image is not a readable Macintosh copy of the game".into())
        };
    }
    set(i, Some(Status::Busy { phase: "unpacking", done: 0, total: 0 }));
    let _ = std::fs::remove_dir_all(tmp);
    std::fs::create_dir_all(tmp).map_err(|e| e.to_string())?;
    let mut tar = crate::soundfont::cmd("tar.exe");
    tar.arg("-xf").arg(part).arg("-C").arg(tmp);
    run(&mut tar, &CANCEL[i])?;
    for e in std::fs::read_dir(tmp).map_err(|e| e.to_string())?.flatten() {
        let (name, to) = (e.file_name(), dest.join(e.file_name()));
        if e.path().is_file() && wanted(&name.to_string_lossy()) && !to.exists() {
            if let Err(e) = std::fs::copy(e.path(), &to) {
                let _ = std::fs::remove_file(&to); // a half file would count as installed on the next try
                return Err(format!("cannot write {}: {e}", to.display()));
            }
        }
    }
    match crate::missing_files(dest) {
        m if m.is_empty() => Ok(()),
        m => Err(format!("the archive lacks {}", m.join(", "))),
    }
}

/// SHA-1 of a file with Windows' `certutil` (lower-case hex).
fn sha1(f: &Path) -> Result<String, String> {
    let out = crate::soundfont::cmd("certutil.exe").stdout(std::process::Stdio::piped()).arg("-hashfile").arg(f).arg("SHA1").output().map_err(|e| format!("cannot run certutil.exe: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.lines().nth(1).unwrap_or("").replace(' ', "").to_ascii_lowercase())
}

#[cfg(test)]
pub static LOCK: Mutex<()> = Mutex::new(()); // tests share the static state

/// Screenshot hook (POP_MENU_FAKE): show a made-up state without a download.
pub fn debug_set(i: usize, s: Option<Status>) {
    set(i, s);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_game_files_are_kept() {
        assert!(wanted("LEVELS.DAT") && wanted("prince.exe") && wanted("VDUNGEON.DAT"));
        assert!(!wanted("INSTALL.EXE") && !wanted("INSTALL.PDM") && !wanted("DESKTOPD.CFG") && !wanted("PRINCE.PDM"));
    }

    #[test]
    fn external_data_is_not_ours_to_delete() {
        assert!(is_external(true, false) && !is_external(true, true) && !is_external(false, false));
    }

    #[test]
    fn catalog_urls_and_override() {
        // one test touches the variable (tests run in parallel threads)
        std::env::remove_var("POP_DL_BASE");
        assert_eq!(url(PC), "https://archive.org/download/PERSIA_VGA/PERSIA.zip");
        assert_eq!(url(MAC), "https://archive.org/download/PrinceOfPersia_img/PrinceOfPersia.img");
        std::env::set_var("POP_DL_BASE", "http://127.0.0.1:8099/dl/");
        assert_eq!(url(MAC), "http://127.0.0.1:8099/dl/PrinceOfPersia_img/PrinceOfPersia.img");
        std::env::remove_var("POP_DL_BASE");
        assert!(GAMES.iter().all(|g| g.sha1.len() == 40 && g.page.ends_with(g.item) && g.bytes > 0));
        assert_eq!(dest(MAC).file_name().unwrap(), "Original_data_mac");
        assert_eq!(dest(PC).file_name().unwrap(), "Original_data");
        assert_eq!((size_text(PC), size_text(MAC)), ("353 KB".into(), "6.3 MB".into()));
    }

    #[test]
    fn confirm_back_and_cancel() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set(MAC, None);
        if status(MAC) != Status::Absent {
            return; // a copy on this machine
        }
        ask(MAC);
        assert_eq!(status(MAC), Status::Confirm);
        back();
        assert_eq!(status(MAC), Status::Absent);
        set(MAC, Some(Status::Busy { phase: "downloading", done: 1, total: 2 }));
        CANCEL[MAC].store(false, Ordering::SeqCst);
        cancel(MAC);
        assert!(CANCEL[MAC].load(Ordering::SeqCst));
        set(MAC, None);
    }

    #[test]
    fn delete_removes_only_the_downloaded_files() {
        let d = std::env::temp_dir().join(format!("pop_gd_delete_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for f in ["LEVELS.DAT", "PRINCE.EXE", "keep.txt", "INSTALL.EXE"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        delete_in(PC, &d).unwrap();
        assert!(!d.join("LEVELS.DAT").exists() && !d.join("PRINCE.EXE").exists() && d.join("keep.txt").exists() && d.join("INSTALL.EXE").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The reference image (if this checkout has it) is a readable Mac copy and matches the archive item's size and SHA-1.
    #[test]
    fn reference_image_matches_item_metadata() {
        let img = std::env::var("POP_MAC_IMG").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../PoP_Mac/PrinceOfPersia.img").into());
        let Ok(m) = std::fs::metadata(&img) else { return };
        assert_eq!(m.len(), GAMES[MAC].bytes);
        assert_eq!(sha1(Path::new(&img)).unwrap(), GAMES[MAC].sha1);
        assert!(pop_core::mac::find_image(Path::new(&img)).is_some());
    }

    /// Network: downloads the real archive items into a temp folder and checks them (`-- --ignored`).
    #[test]
    #[ignore]
    fn real_download() {
        for i in 0..GAMES.len() {
            let d = std::env::temp_dir().join(format!("pop_getdata_test{i}"));
            let _ = std::fs::remove_dir_all(&d);
            install(i, &d.join(GAMES[i].folder)).unwrap();
            assert!(present(i, &d.join(GAMES[i].folder)));
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    /// End to end against a local server: `POP_DL_BASE=http://127.0.0.1:PORT cargo test ... local_server_download -- --ignored`
    /// (the server holds PrinceOfPersia_img/PrinceOfPersia.img, and PERSIA_VGA/PERSIA.zip for the PC part); no archive.org traffic.
    #[test]
    #[ignore]
    fn local_server_download() {
        assert!(base().starts_with("http://127.0.0.1"), "set POP_DL_BASE to a local server");
        let which: Vec<usize> = match std::env::var("POP_DL_TEST_GAME").as_deref() {
            Ok("pc") => vec![PC],
            Ok("mac") => vec![MAC],
            _ => vec![PC, MAC],
        };
        for i in which {
            let d = std::env::temp_dir().join(format!("pop_getdata_local{i}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            let dest = d.join(GAMES[i].folder);
            install(i, &dest).unwrap();
            assert!(present(i, &dest));
            if i == MAC {
                assert!(pop_core::mac::find_image(&dest).is_some());
            }
            assert!(!d.join(format!("{}.part", GAMES[i].file)).exists());
            delete_in(i, &dest).unwrap();
            assert!(!present(i, &dest));
            let _ = std::fs::remove_dir_all(&d);
        }
    }
}
