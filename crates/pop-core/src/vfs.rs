//! In-memory game files: a data source that is not a DOS folder (the Mac disk image, `crate::mac`) is mounted under a
//! virtual folder name; `Dat::open` / `Exe::open` read `<folder>/<NAME>` from the mount first, everything else from disk.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

static MOUNT: OnceLock<(String, BTreeMap<String, Vec<u8>>)> = OnceLock::new();

/// Mounts `files` (upper-case file names) under the folder `dir` for the rest of the process. Once: a later call changes nothing and
/// returns false.
pub fn mount(dir: &str, files: BTreeMap<String, Vec<u8>>) -> bool {
    MOUNT.set((norm(dir), files)).is_ok()
}

/// The mounted folder name, if any.
pub fn mounted() -> Option<&'static str> {
    MOUNT.get().map(|m| m.0.as_str())
}

/// True when `name` exists in the mounted folder `dir`.
pub fn has(dir: &str, name: &str) -> bool {
    MOUNT.get().is_some_and(|(d, f)| *d == norm(dir) && f.contains_key(&name.to_ascii_uppercase()))
}

fn norm(p: &str) -> String {
    p.replace('\\', "/").trim_end_matches('/').to_string()
}

/// The file at `path` from the mount (when its folder is the mounted one) or from disk.
pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    if let (Some((dir, files)), Some(parent), Some(name)) = (MOUNT.get(), path.parent(), path.file_name()) {
        if norm(&parent.to_string_lossy()) == *dir {
            return files.get(&name.to_string_lossy().to_ascii_uppercase()).cloned().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, format!("{} is not in the Mac data", name.to_string_lossy())));
        }
    }
    std::fs::read(path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn mounted_files_shadow_only_their_folder() {
        super::mount("vfs-test-dir", [("A.DAT".to_string(), vec![1, 2])].into());
        if super::mounted() != Some("vfs-test-dir") {
            return; // another test mounted first (one mount per process)
        }
        assert_eq!(super::read("vfs-test-dir/a.dat".as_ref()).unwrap(), [1, 2]);
        assert!(super::read("vfs-test-dir\\B.DAT".as_ref()).is_err() && super::has("vfs-test-dir/", "a.dat"));
        assert!(super::read(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml").as_ref()).is_ok());
    }
}
