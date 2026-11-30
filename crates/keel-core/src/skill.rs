use crate::error::CoreError;
use std::path::{Path, PathBuf};

pub fn resolve_skill_target_path(base_dir: &Path, tool_name: &str) -> PathBuf {
    if base_dir.file_name().and_then(|name| name.to_str()) == Some(tool_name) {
        base_dir.join("SKILL.md")
    } else {
        base_dir.join(tool_name).join("SKILL.md")
    }
}

pub fn install_skill_file(
    base_dir: &Path,
    tool_name: &str,
    content: &str,
) -> Result<PathBuf, CoreError> {
    let target = resolve_skill_target_path(base_dir, tool_name);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|source| CoreError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    std::fs::write(&target, content).map_err(|source| CoreError::Io {
        path: target.clone(),
        source,
    })?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::{install_skill_file, resolve_skill_target_path};
    use std::path::Path;

    #[test]
    fn resolves_base_and_tool_specific_directories() {
        assert_eq!(
            resolve_skill_target_path(Path::new(".agents/skills"), "maskkeel"),
            Path::new(".agents/skills")
                .join("maskkeel")
                .join("SKILL.md")
        );
        assert_eq!(
            resolve_skill_target_path(Path::new(".agents/skills/maskkeel"), "maskkeel"),
            Path::new(".agents/skills/maskkeel").join("SKILL.md")
        );
    }

    #[test]
    fn installs_without_doubling_tool_directory() {
        let temp = tempfile::tempdir();
        assert!(temp.is_ok());
        let Some(temp) = temp.ok() else { return };
        let base = temp.path().join("skills").join("maskkeel");
        let installed = install_skill_file(&base, "maskkeel", "content");
        assert!(installed.is_ok());
        if let Ok(path) = installed {
            assert_eq!(path, base.join("SKILL.md"));
            assert_eq!(
                std::fs::read_to_string(path).ok().as_deref(),
                Some("content")
            );
        }
    }
}
