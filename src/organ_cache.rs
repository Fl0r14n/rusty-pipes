//! Where the converted and preloaded samples of each organ are kept. Organs are told apart by
//! their ID, because several can have the same name.

use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Result, anyhow};

use crate::organ_library;

fn get_cache_root(folder: &str) -> Result<PathBuf> {
    let settings_path = confy::get_configuration_file_path("rusty-pipes", "settings")?;
    let config_dir = settings_path
        .parent()
        .ok_or_else(|| anyhow!("Could not determine config directory"))?;
    Ok(config_dir.join(folder))
}

/// Returns the folder for the converted samples of an organ, and creates it if needed. Its
/// definition has to be read before: a file that isn't an organ shouldn't change anything.
pub fn prepare_sample_folder(organ_file: &Path) -> Result<PathBuf> {
    // Saved before the folder is filled, so that no other organ can get the same ID
    let organ_id = organ_library::register_organ(organ_file);
    let name = get_old_name(organ_file);
    let is_shared = organ_library::has_namesake(&organ_id, organ_file);
    prepare_folder(&get_cache_root("cache")?, &organ_id, &name, is_shared)
}

/// File systems allow 255 bytes for a name, and an ID can be as long as the name of its file.
fn to_short_id(organ_id: &str) -> String {
    const MAX_BYTES: usize = 200;
    if organ_id.len() <= MAX_BYTES {
        return organ_id.to_string();
    }
    let start = &organ_id[..organ_id.floor_char_boundary(MAX_BYTES)];
    format!("{}-{:08x}", start, crc32fast::hash(organ_id.as_bytes()))
}

/// Older versions named the folder after the definition file.
fn get_old_name(organ_file: &Path) -> String {
    let name = organ_file.file_stem().unwrap_or_default();
    name.to_string_lossy().replace(".Organ_Hauptwerk_xml", "")
}

/// The ending keeps the folder apart from those that are named after a file, also on systems
/// that don't distinguish upper and lower case. An old folder is left alone if it isn't known
/// whether several organs used it.
fn prepare_folder(
    root: &Path,
    organ_id: &str,
    old_name: &str,
    is_shared: Option<bool>,
) -> Result<PathBuf> {
    let folder = root.join(format!("{}.samples", to_short_id(organ_id)));
    if folder.exists() {
        return Ok(folder);
    }

    // A name such as ".." would lead to another folder
    let mut parts = Path::new(old_name).components();
    let is_plain = matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    );
    let old_folder = root.join(old_name);
    if is_plain && old_folder.is_dir() {
        let result = match is_shared {
            Some(true) => {
                // Nothing tells which organ a file in it belongs to. They are converted again.
                log::info!("[Cache] Removing {:?}, several organs used it", old_folder);
                fs::remove_dir_all(&old_folder)
            }
            Some(false) => {
                log::info!("[Cache] Renaming {:?} to {:?}", old_folder, folder);
                fs::rename(&old_folder, &folder)
            }
            None => Ok(()),
        };
        if let Err(e) = result {
            log::warn!("[Cache] Could not take over {:?}: {}", old_folder, e);
        }
    }
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// Returns the file for the preloaded samples of an organ. Compressed ones are kept next to it.
pub fn prepare_preload_file(organ_id: &str, organ_name: &str) -> Result<PathBuf> {
    let root = get_cache_root("transientcache")?;
    fs::create_dir_all(&root)?;
    Ok(prepare_file(&root, organ_id, organ_name))
}

/// The files contain the path of each sample, so it does no harm if an old one belongs to another
/// organ of the same name: nothing in it matches then, and it is written again.
fn prepare_file(root: &Path, organ_id: &str, organ_name: &str) -> PathBuf {
    let to_safe = |c: char| match c {
        '-' | '_' => c,
        c if c.is_alphanumeric() => c,
        _ => '_',
    };
    let old_name: String = organ_name.chars().map(to_safe).collect();
    let file = root.join(format!("{}.preload.bin", to_short_id(organ_id)));
    let old_file = root.join(format!("{}.bin", old_name));
    for extension in ["bin", "flac.bin"] {
        let old_file = old_file.with_extension(extension);
        let file = file.with_extension(extension);
        if old_file.exists() && !file.exists() {
            log::info!("[Cache] Renaming {:?} to {:?}", old_file, file);
            if let Err(e) = fs::rename(&old_file, &file) {
                log::warn!("[Cache] Could not rename {:?}: {}", old_file, e);
            }
        }
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("rusty-pipes-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn write(path: PathBuf) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "sound").unwrap();
    }

    #[test]
    fn takes_over_the_folder_of_an_older_version() {
        let root = make_root("takeover");
        write(root.join("Friesach/Noises/a.wav"));
        let folder = prepare_folder(&root, "friesach", "Friesach", Some(false)).unwrap();
        assert!(folder.join("Noises/a.wav").exists());
        assert!(!root.join("Friesach").exists());

        // One that appears later isn't mixed with it
        write(root.join("Friesach/b.wav"));
        assert_eq!(
            prepare_folder(&root, "friesach", "Friesach", Some(false)).unwrap(),
            folder
        );
        assert!(!folder.join("b.wav").exists() && root.join("Friesach/b.wav").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn does_not_use_a_folder_of_several_organs() {
        let root = make_root("shared");
        write(root.join("Friesach/a.wav"));
        write(root.join("Other/a.wav"));
        let first = prepare_folder(&root, "friesach", "Friesach", Some(true)).unwrap();
        let second = prepare_folder(&root, "friesach-2", "Friesach", Some(true)).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read_dir(first).unwrap().count(), 0);
        assert!(!root.join("Friesach").exists() && root.join("Other/a.wav").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn leaves_other_folders_alone() {
        let root = make_root("outside");
        write(root.join("settings.toml"));
        for name in ["..", ".", "", "a/b"] {
            write(root.join("cache/a/b/c.wav"));
            let folder = prepare_folder(&root.join("cache"), "organ", name, Some(true)).unwrap();
            assert!(root.join("settings.toml").exists(), "{}", name);
            assert!(root.join("cache/a/b/c.wav").exists(), "{}", name);
            fs::remove_dir(folder).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn takes_over_preloaded_samples() {
        let root = make_root("preload");
        write(root.join("Munich__St__Margaret.bin"));
        write(root.join("Munich__St__Margaret.flac.bin"));
        let file = prepare_file(&root, "munich", "Munich, St. Margaret");
        assert_eq!(file, root.join("munich.preload.bin"));
        assert!(file.exists() && file.with_extension("flac.bin").exists());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn keeps_an_old_folder_if_the_library_cannot_be_read() {
        let root = make_root("unknown");
        write(root.join("Friesach/a.wav"));
        let folder = prepare_folder(&root, "friesach-1234", "Friesach", None).unwrap();
        assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
        assert!(root.join("Friesach/a.wav").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn long_names_fit_into_the_file_system() {
        let root = make_root("long");
        let (a, b) = ("琴".repeat(83), format!("{}a", "琴".repeat(82)));
        let first = prepare_folder(&root, &a, "x", Some(false)).unwrap();
        let second = prepare_folder(&root, &b, "x", Some(false)).unwrap();
        assert_ne!(first, second);
        write(prepare_file(&root, &a, "x").with_extension("flac.bin"));
        fs::remove_dir_all(root).unwrap();
    }
}
