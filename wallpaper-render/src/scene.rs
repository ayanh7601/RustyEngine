//! On-disk shader scene packages and the embedded default scene.

use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum SceneError {
    #[error("scene package not found: {0}")]
    NotFound(PathBuf),
    #[error("scene package I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid scene manifest: {0}")]
    Parse(String),
    #[error("unsupported scene type: {0}")]
    UnsupportedType(String),
    #[error("scene shader compilation failed: {0}")]
    ShaderCompile(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScenePackage {
    pub name: String,
    pub shader_source: String,
    pub speed: f32,
    pub hue: f32,
}

/// Loads a manifest and WGSL shader from a scene package directory.
pub fn load_scene_package(dir: &Path) -> Result<ScenePackage, SceneError> {
    match std::fs::metadata(dir) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Err(SceneError::NotFound(dir.to_path_buf())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(SceneError::NotFound(dir.to_path_buf()));
        }
        Err(error) => return Err(SceneError::Io(error)),
    }

    let manifest_path = dir.join("manifest.toml");
    let manifest_text = std::fs::read_to_string(manifest_path)?;
    let manifest: toml::Value =
        toml::from_str(&manifest_text).map_err(|error| SceneError::Parse(error.to_string()))?;

    let scene = manifest
        .get("scene")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| SceneError::Parse("missing [scene] table".into()))?;
    let name = scene
        .get("name")
        .and_then(toml::Value::as_str)
        .ok_or_else(|| SceneError::Parse("[scene].name must be a string".into()))?
        .to_owned();
    let scene_type = scene
        .get("type")
        .and_then(toml::Value::as_str)
        .ok_or_else(|| SceneError::Parse("[scene].type must be a string".into()))?;
    if scene_type != "shader" {
        return Err(SceneError::UnsupportedType(scene_type.to_owned()));
    }

    let params = match manifest.get("params") {
        None => None,
        Some(value) => Some(
            value
                .as_table()
                .ok_or_else(|| SceneError::Parse("[params] must be a table".into()))?,
        ),
    };
    let mut speed = 1.0;
    let mut hue = 210.0;
    if let Some(params) = params {
        for (key, value) in params {
            let number = value_as_f32(value)
                .ok_or_else(|| SceneError::Parse(format!("[params].{key} must be an f32 value")))?;
            match key.as_str() {
                "speed" => speed = number,
                "hue" => hue = number,
                _ => tracing::debug!(param = %key, "ignoring unrecognized scene parameter"),
            }
        }
    }

    let shader_source = std::fs::read_to_string(dir.join("shader.wgsl"))?;
    validate_shader(&shader_source)?;
    Ok(ScenePackage {
        name,
        shader_source,
        speed,
        hue,
    })
}

/// Returns the embedded gradient used when no scene is selected or a scene
/// package cannot be loaded.
pub fn builtin_gradient() -> ScenePackage {
    ScenePackage {
        name: "Built-in Gradient".into(),
        shader_source: include_str!("gradient.wgsl").into(),
        speed: 1.0,
        hue: 210.0,
    }
}

pub(crate) fn validate_shader(source: &str) -> Result<(), SceneError> {
    let module = naga::front::wgsl::parse_str(source)
        .map_err(|error| SceneError::ShaderCompile(error.emit_to_string(source)))?;
    naga::valid::Validator::new(Default::default(), Default::default())
        .validate(&module)
        .map_err(|error| SceneError::ShaderCompile(error.to_string()))?;
    Ok(())
}

fn value_as_f32(value: &toml::Value) -> Option<f32> {
    let value = value
        .as_float()
        .or_else(|| value.as_integer().map(|number| number as f64))? as f32;
    value.is_finite().then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TempScene(PathBuf);

    impl TempScene {
        fn new() -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("rusty-engine-scene-{}-{id}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn write(&self, manifest: &str, shader: &str) {
            std::fs::write(self.0.join("manifest.toml"), manifest).unwrap();
            std::fs::write(self.0.join("shader.wgsl"), shader).unwrap();
        }
    }

    impl Drop for TempScene {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const VALID_MANIFEST: &str = r#"
[scene]
name = "Test Scene"
type = "shader"

[params]
speed = 0.8
hue = 210.0
"#;

    #[test]
    fn loads_valid_scene_package() {
        let dir = TempScene::new();
        dir.write(VALID_MANIFEST, include_str!("gradient.wgsl"));

        let scene = load_scene_package(&dir.0).unwrap();
        assert_eq!(scene.name, "Test Scene");
        assert_eq!(scene.speed, 0.8);
        assert_eq!(scene.hue, 210.0);
        assert!(!scene.shader_source.is_empty());
    }

    #[test]
    fn missing_directory_returns_not_found() {
        let dir =
            std::env::temp_dir().join(format!("rusty-engine-missing-scene-{}", std::process::id()));
        assert!(matches!(
            load_scene_package(&dir),
            Err(SceneError::NotFound(path)) if path == dir
        ));
    }

    #[test]
    fn unsupported_scene_type_is_reported() {
        let dir = TempScene::new();
        dir.write("[scene]\nname = 'Video'\ntype = 'video'\n", "");
        assert!(matches!(
            load_scene_package(&dir.0),
            Err(SceneError::UnsupportedType(kind)) if kind == "video"
        ));
    }

    #[test]
    fn malformed_manifest_returns_parse_error() {
        let dir = TempScene::new();
        dir.write("[scene\nname = 'Broken'", "");
        assert!(matches!(
            load_scene_package(&dir.0),
            Err(SceneError::Parse(_))
        ));
    }

    #[test]
    fn invalid_shader_returns_compile_error() {
        let dir = TempScene::new();
        let shader = "@group(0) @binding(0) var<uniform> invalid: array<f32, 4>;";
        assert!(naga::front::wgsl::parse_str(shader).is_ok());
        dir.write(VALID_MANIFEST, shader);
        assert!(matches!(
            load_scene_package(&dir.0),
            Err(SceneError::ShaderCompile(_))
        ));
    }

    #[test]
    fn builtin_gradient_has_expected_defaults() {
        let scene = builtin_gradient();
        assert_eq!(scene.name, "Built-in Gradient");
        assert_eq!(scene.speed, 1.0);
        assert_eq!(scene.hue, 210.0);
        assert!(!scene.shader_source.is_empty());
    }
}
