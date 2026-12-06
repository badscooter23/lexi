include!("../ui-common/copy.rs");

fn main() {
    copy_ui_common();
    tauri_build::build()
}
