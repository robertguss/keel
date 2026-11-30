use std::path::Path;

pub const SKILL_MD: &str = include_str!("../SKILL.md");

pub fn handle_skill(install_dir: Option<&Path>) -> Result<(), String> {
    if let Some(dir) = install_dir {
        let target_file = keel_core::skill::install_skill_file(dir, "driftkeel", SKILL_MD)
            .map_err(|e| e.to_string())?;
        eprintln!("installed driftkeel skill to {}", target_file.display());
    } else {
        print!("{SKILL_MD}");
    }
    Ok(())
}
