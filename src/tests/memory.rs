use crate::memory::node_path;

#[test]
fn paths_do_not_collide_with_directory_syntax() {
    for path in [
        "",
        "/",
        "a//b",
        "a/",
        "[project]/b",
        "a/__summary__",
        "__no_content__",
    ] {
        assert!(node_path(path).is_err(), "{path}");
    }
    assert_eq!(node_path("/项目/技术选型").unwrap(), "项目/技术选型");
}
