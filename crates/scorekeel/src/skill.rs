use std::path::Path;

const SKILL_MD: &str = include_str!("../SKILL.md");

pub fn handle_skill(install_dir: Option<&Path>) -> Result<(), String> {
    if let Some(dir) = install_dir {
        let target_file = keel_core::skill::install_skill_file(dir, "scorekeel", SKILL_MD)
            .map_err(|e| e.to_string())?;
        eprintln!("installed scorekeel skill to {}", target_file.display());
    } else {
        print!("{SKILL_MD}");
    }
    Ok(())
}
