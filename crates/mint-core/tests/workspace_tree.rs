use mint_core::workspace::{WorkspaceOperation, snapshot};

#[test]
fn large_folders_are_listed_and_the_rest_is_counted() {
    let root = std::env::temp_dir().join(format!("mint-workspace-tree-{}", std::process::id()));
    let photos = root.join("photos");
    std::fs::create_dir_all(&photos).unwrap();
    for index in 0..5003 {
        std::fs::File::create(photos.join(format!("photo_{index:05}.jpg"))).unwrap();
    }
    let operation = WorkspaceOperation {
        root: root.clone(),
        relative_path: String::new(),
        revision: 0,
    };
    let tree = snapshot(&operation).unwrap().tree;
    let folder = &tree.children[0];
    assert_eq!(folder.children.len(), 5000);
    assert_eq!(folder.hidden, 3);
    assert_eq!(tree.hidden, 0);

    let json = serde_json::to_value(&tree).unwrap();
    assert_eq!(json["children"][0]["hidden"], 3);
    assert!(json.get("hidden").is_none());
    std::fs::remove_dir_all(root).unwrap();
}
