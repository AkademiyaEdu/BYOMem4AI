use rmcp::schemars;

use crate::types::memory::WriteMemoryArgs;

#[test]
fn omitting_a_field_does_not_clear_it() {
    let args: WriteMemoryArgs =
        serde_json::from_str(r#"{"path":"project","summary":null}"#).unwrap();
    assert_eq!(args.summary, Some(None));
    assert_eq!(args.content, None);
    let schema = schemars::schema_for!(WriteMemoryArgs).to_value();
    for field in ["summary", "content"] {
        assert!(schema["properties"][field].get("default").is_none());
    }
}
