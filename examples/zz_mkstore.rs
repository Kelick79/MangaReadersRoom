use manga_readers_room::settings::{Store, UiTheme};
fn main() {
    let mut s = Store::load();
    s.roots = vec!["/tmp/pdftest/lib".into()];
    s.language = Some(std::env::args().nth(1).unwrap_or("ko".into()));
    s.ui_theme = if std::env::args().nth(2).as_deref() == Some("day") {
        UiTheme::Day
    } else {
        UiTheme::Night
    };
    s.save_now();
}
