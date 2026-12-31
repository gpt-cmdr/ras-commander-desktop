use super::*;
use std::os::windows::fs::OpenOptionsExt;

#[test]
fn retry_releases_our_own_handle_before_replacing_the_table() {
    let root = std::env::temp_dir().join(format!("save-{:x}", getrandom::u64().unwrap()));
    fs::create_dir(&root).unwrap();
    let mut c: Comparison = serde_json::from_value(serde_json::json!({
        "schema":SCHEMA,"plan":"p01","engine_version":"","engine_hash":"","input_hashes":[],
        "cores_requested":1,"started":"","follow_ras":false,"permissions":[],
        "finished":false,"processor":"","repeats":1,"attempts":[],"rows":[]
    }))
    .unwrap();
    c.path = root.join("table.json");
    c.save().unwrap();
    // Simulate a share that permits reading and writing but denies delete sharing.
    let file = fs::File::options()
        .read(true)
        .share_mode(3)
        .open(&c.path)
        .unwrap();
    file.try_lock_shared().unwrap();
    let mut live = Some(file);
    c.finished = true;
    assert!(c.save().is_err());
    c.checkpoint(&mut live, &mut |_| {});
    drop(live);
    let saved = Comparison::read(&c.path).unwrap();
    fs::remove_dir_all(root).unwrap();
    assert!(saved.finished);
    assert_eq!(c.unsaved, None);
}
