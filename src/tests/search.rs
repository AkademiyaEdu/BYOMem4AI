use crate::search::chunk::split;

#[test]
fn splits_on_paragraphs_and_preserves_unicode_and_overlap() {
    let original = format!("{}\n\n{}", "🦀".repeat(415), "记忆".repeat(650));
    let parts = split("项目", &original);
    assert!(parts[0].preview.ends_with("\n\n"));
    let mut rebuilt = parts[0].preview.to_owned();
    for part in &parts[1..] {
        let overlap: String = part.preview.chars().take(50).collect();
        assert!(rebuilt.ends_with(&overlap));
        rebuilt.push_str(&part.preview[overlap.len()..]);
    }
    assert_eq!(rebuilt, original);
    for part in parts {
        assert!(part.input.starts_with("项目\n\n"));
        assert!(part.input.chars().count() <= 500);
    }
}
