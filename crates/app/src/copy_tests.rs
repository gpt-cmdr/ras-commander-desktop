use super::tests::*;
use super::*;
use egui_kittest::kittest::Queryable as _;

#[test]
fn make_a_copy_opens_at_the_smallest_size_and_escape_closes_it() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("copy-dialog");
    let mut h = harness(app);
    h.set_size(egui::vec2(900.0, 560.0));
    h.run_steps(5);
    press(&mut h, "Make a copy…");
    h.get_by_label("Only the ticked ones (1)");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Only the ticked ones (1)").is_none());
    std::fs::remove_dir_all(dir).unwrap();
}
