use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const WEB_LIBRARY_FILE: &str = "web_urls.toml";

#[derive(Debug, Default, Serialize, Deserialize)]
struct WebLibrary {
    #[serde(default)]
    urls: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaType {
    Video,
    Web,
    Scene,
    Image,
    Unknown,
}

impl MediaType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Video => "Video",
            Self::Web => "Web",
            Self::Scene => "Scene",
            Self::Image => "Image",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryItem {
    pub path: PathBuf,
    pub title: String,
    pub media_type: MediaType,
}

impl LibraryItem {
    pub fn from_path(path: PathBuf) -> Self {
        let title = path.file_stem().or_else(|| path.file_name()).map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let media_type = if path.is_dir() {
            MediaType::Scene
        } else {
            path.extension()
                .and_then(|ext| ext.to_str())
                .map_or(MediaType::Unknown, classify_extension)
        };
        Self {
            path,
            title,
            media_type,
        }
    }
}

pub fn scan_library(directory: &Path, active: Option<&Path>) -> Vec<LibraryItem> {
    let mut items: Vec<LibraryItem> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.file_name().is_none_or(|name| name != WEB_LIBRARY_FILE))
        .map(LibraryItem::from_path)
        .collect();
    items.extend(load_web_urls(directory).into_iter().map(web_item));
    if let Some(active) = active {
        if !items.iter().any(|item| item.path == active) {
            items.push(LibraryItem::from_path(active.to_path_buf()));
        }
    }
    items.sort_by_key(|item| item.title.to_lowercase());
    items
}

pub fn add_web_url(directory: &Path, url: &str) -> Result<()> {
    std::fs::create_dir_all(directory)
        .with_context(|| format!("creating library folder {}", directory.display()))?;
    let mut library = read_web_library(directory);
    if !library.urls.iter().any(|existing| existing == url) {
        library.urls.push(url.to_owned());
    }
    write_web_library(directory, &library)
}

pub fn remove_web_url(directory: &Path, url: &str) -> Result<()> {
    let mut library = read_web_library(directory);
    library.urls.retain(|existing| existing != url);
    write_web_library(directory, &library)
}

fn load_web_urls(directory: &Path) -> Vec<String> {
    read_web_library(directory).urls
}

fn read_web_library(directory: &Path) -> WebLibrary {
    std::fs::read_to_string(directory.join(WEB_LIBRARY_FILE))
        .ok()
        .and_then(|contents| toml::from_str(&contents).ok())
        .unwrap_or_default()
}

fn write_web_library(directory: &Path, library: &WebLibrary) -> Result<()> {
    let contents = toml::to_string_pretty(library).context("serializing web wallpaper library")?;
    let path = directory.join(WEB_LIBRARY_FILE);
    let temporary = directory.join(format!("{WEB_LIBRARY_FILE}.tmp"));
    std::fs::write(&temporary, contents)
        .with_context(|| format!("writing {}", temporary.display()))?;
    std::fs::rename(&temporary, &path).with_context(|| format!("saving {}", path.display()))
}

fn web_item(url: String) -> LibraryItem {
    let title = url
        .split(['?', '#'])
        .next()
        .unwrap_or(&url)
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("Web wallpaper")
        .to_owned();
    LibraryItem {
        path: PathBuf::from(url),
        title,
        media_type: MediaType::Web,
    }
}

pub fn import_local(source: &Path, library_dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(library_dir)
        .with_context(|| format!("creating library folder {}", library_dir.display()))?;
    let name = source
        .file_name()
        .context("selected path has no file name")?;
    let mut destination = library_dir.join(name);
    if let (Ok(source_path), Ok(destination_path)) =
        (source.canonicalize(), destination.canonicalize())
    {
        if source_path == destination_path {
            return Ok(destination);
        }
    }
    if destination.exists() {
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        let extension = source.extension().map(|value| value.to_string_lossy());
        let mut suffix = 2_u32;
        loop {
            let candidate_name = match &extension {
                Some(extension) => format!("{stem} ({suffix}).{extension}"),
                None => format!("{stem} ({suffix})"),
            };
            let candidate = library_dir.join(candidate_name);
            if !candidate.exists() {
                destination = candidate;
                break;
            }
            suffix += 1;
        }
    }
    if source.is_dir() {
        copy_directory(source, &destination)?;
    } else {
        std::fs::copy(source, &destination).with_context(|| {
            format!(
                "importing {} to {}",
                source.display(),
                destination.display()
            )
        })?;
    }
    Ok(destination)
}

fn copy_directory(source: &Path, destination: &Path) -> Result<()> {
    std::fs::create_dir_all(destination)
        .with_context(|| format!("creating scene folder {}", destination.display()))?;
    for entry in
        std::fs::read_dir(source).with_context(|| format!("reading {}", source.display()))?
    {
        let entry = entry?;
        let from = entry.path();
        let to = destination.join(entry.file_name());
        if from.is_dir() {
            copy_directory(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)
                .with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
        }
    }
    Ok(())
}

fn classify_extension(extension: &str) -> MediaType {
    match extension.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" | "webm" | "mov" | "avi" | "mkv" | "wmv" | "gif" => MediaType::Video,
        "html" | "htm" | "url" => MediaType::Web,
        "png" | "jpg" | "jpeg" | "bmp" | "webp" => MediaType::Image,
        _ => MediaType::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "rustyengine-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn classifies_local_media_types() {
        assert_eq!(classify_extension("MP4"), MediaType::Video);
        assert_eq!(classify_extension("m4v"), MediaType::Video);
        assert_eq!(classify_extension("wmv"), MediaType::Video);
        assert_eq!(classify_extension("gif"), MediaType::Video);
        assert_eq!(classify_extension("html"), MediaType::Web);
        assert_eq!(classify_extension("png"), MediaType::Image);
        assert_eq!(classify_extension("webp"), MediaType::Image);
        assert_eq!(classify_extension("zip"), MediaType::Unknown);
    }

    #[test]
    fn web_wallpapers_are_persistent_and_removable() {
        let directory = temp_dir("web-library");
        let url = "https://example.com/wallpaper.html";
        add_web_url(&directory, url).unwrap();
        add_web_url(&directory, url).unwrap();
        let items = scan_library(&directory, None);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].path, PathBuf::from(url));
        assert_eq!(items[0].media_type, MediaType::Web);
        remove_web_url(&directory, url).unwrap();
        assert!(scan_library(&directory, None).is_empty());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn importing_same_name_keeps_both_files() {
        let root = temp_dir("import-collision");
        let library = root.join("library");
        let first = root.join("first");
        let second = root.join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let first_file = first.join("wallpaper.mp4");
        let second_file = second.join("wallpaper.mp4");
        std::fs::write(&first_file, "first").unwrap();
        std::fs::write(&second_file, "second").unwrap();
        let first_import = import_local(&first_file, &library).unwrap();
        let second_import = import_local(&second_file, &library).unwrap();
        assert_ne!(first_import, second_import);
        assert_eq!(std::fs::read_to_string(first_import).unwrap(), "first");
        assert_eq!(std::fs::read_to_string(second_import).unwrap(), "second");
        std::fs::remove_dir_all(root).unwrap();
    }
}
