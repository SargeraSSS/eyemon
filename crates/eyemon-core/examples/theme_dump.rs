//! Prints the derived status colors of a theme: `cargo run --example theme_dump -- <colors.toml>`.
use eyemon_core::theme::Theme;

fn main() {
    for path in std::env::args().skip(1) {
        let text = std::fs::read_to_string(&path).expect("readable file");
        let theme = Theme::from_omarchy_toml(&path, &text).expect("valid theme");
        let rgb = theme.rgb.expect("rgb theme");
        let names = ["calm", "alert", "critical", "down"];
        print!("{:<50} bg {}", path, rgb.bg);
        for (n, c) in names.iter().zip(rgb.status) {
            print!("  {n} {c} ({:.1})", c.contrast(rgb.bg));
        }
        println!();
    }
}
