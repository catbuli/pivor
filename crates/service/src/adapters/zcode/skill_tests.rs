use super::*;

#[test]
fn installs_the_delegation_skill_in_the_user_skill_directory() {
    let home = Path::new("/clients");
    let files = plugin_files(home);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].id, "plugin_skill");
    assert!(!files[0].label.is_empty());
    assert_eq!(files[0].path, home.join(".zcode/skills/pivor/SKILL.md"));
    let contents = std::str::from_utf8(&files[0].contents).unwrap();
    assert!(contents.starts_with("---\nname: pivor\n"));
    assert!(contents.contains("mcp__pivor__"));
    assert!(contents.contains("task_start"));
    assert!(contents.contains("task_resume"));
    assert!(contents.contains("run_in_background: true"));
    assert!(contents.contains(SKILL_VERSION));
    assert!(!contents.contains("{{SKILL_VERSION}}"));
    let description = contents
        .lines()
        .find_map(|line| line.strip_prefix("description:"))
        .unwrap();
    assert!(description.chars().count() <= 1024);
}
