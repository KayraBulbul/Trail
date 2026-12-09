use super::*;
use std::fs;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("trail-theme-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const CATPPUCCIN: &str = r##"
mode = "dark"

accent = "#89b4fa"
selection = "#45475a"
muted = "#585b70"

background = "#1e1e2e"
dark_background = "#161622"
darker_background = "#101019"
lighter_background = "#313244"

foreground = "#cdd6f4"
dark_foreground = "#6c7086"
light_foreground = "#bac2de"
bright_foreground = "#cdd6f4"

red = "#f38ba8"
yellow = "#f9e2af"
green = "#a6e3a1"
cyan = "#94e2d5"
blue = "#89b4fa"
magenta = "#f5c2e7"

bright_red = "#f38ba8"
bright_green = "#a6e3a1"
"##;

const CATPPUCCIN_LATTE: &str = r##"
mode = "light"

accent = "#1e66f5"
selection = "#ccd0da"
muted = "#acb0be"

background = "#eff1f5"
foreground = "#4c4f69"
dark_foreground = "#9ca0b0"
bright_foreground = "#4c4f69"

red = "#d20f39"
green = "#40a02b"
bright_red = "#d20f39"
bright_green = "#40a02b"
"##;

#[test]
fn parses_catppuccin_dark_theme() {
    let theme = Theme::from_omarchy_str(CATPPUCCIN).unwrap();

    assert_eq!(theme.background, Color::Rgb(0x1e, 0x1e, 0x2e));
    assert_eq!(theme.text, Color::Rgb(0xcd, 0xd6, 0xf4));
    assert_eq!(theme.bright, Color::Rgb(0xcd, 0xd6, 0xf4));
    // Secondary text uses the higher-contrast shade; borders use the subtler one.
    assert_eq!(theme.muted, Color::Rgb(0x6c, 0x70, 0x86));
    assert_eq!(theme.border, Color::Rgb(0x58, 0x5b, 0x70));
    assert_eq!(theme.accent, Color::Rgb(0x89, 0xb4, 0xfa));
    assert_eq!(theme.selection, Color::Rgb(0x45, 0x47, 0x5a));
    assert_eq!(theme.error, Color::Rgb(0xf3, 0x8b, 0xa8));
    assert_eq!(theme.added, Color::Rgb(0xa6, 0xe3, 0xa1));
    assert_eq!(theme.removed, Color::Rgb(0xf3, 0x8b, 0xa8));
    assert_eq!(theme.cell().fg, Some(theme.background));
}

#[test]
fn parses_light_theme_with_readable_roles() {
    let theme = Theme::from_omarchy_str(CATPPUCCIN_LATTE).unwrap();

    assert_eq!(theme.background, Color::Rgb(0xef, 0xf1, 0xf5));
    assert_eq!(theme.text, Color::Rgb(0x4c, 0x4f, 0x69));
    assert_eq!(theme.muted, Color::Rgb(0x9c, 0xa0, 0xb0));
    assert_eq!(theme.border, Color::Rgb(0xac, 0xb0, 0xbe));
    assert_eq!(theme.accent, Color::Rgb(0x1e, 0x66, 0xf5));
    assert_eq!(theme.selection, Color::Rgb(0xcc, 0xd0, 0xda));
    // Light background has higher contrast against the blue accent than dark foreground.
    assert_eq!(theme.cell().fg, Some(theme.background));
}

#[test]
fn parses_legacy_ansi_theme_and_softens_inverted_selection() {
    let legacy = r##"
accent = "#605d5b"
foreground = "#a4a4a4"
background = "#121212"
selection_foreground = "#121212"
selection_background = "#a4a4a4"

color0 = "#121212"
color1 = "#e19e74"
color2 = "#a5a297"
color8 = "#383735"
color9 = "#984b1e"
color10 = "#637380"
color15 = "#dbd9d3"
"##;

    let theme = Theme::from_omarchy_str(legacy).unwrap();
    assert_eq!(theme.background, Color::Rgb(0x12, 0x12, 0x12));
    assert_eq!(theme.text, Color::Rgb(0xa4, 0xa4, 0xa4));
    assert_eq!(theme.bright, Color::Rgb(0xdb, 0xd9, 0xd3));
    assert_eq!(theme.muted, Color::Rgb(0x38, 0x37, 0x35));
    // Selection matches foreground in legacy themes, so it must be softened to keep text readable.
    assert_ne!(theme.selection, theme.text);
    assert!(
        contrast_ratio(
            to_rgb(theme.selection).unwrap(),
            to_rgb(theme.text).unwrap()
        ) >= 2.5
    );
    // Higher-contrast red/green on the dark background are picked.
    assert_eq!(theme.error, Color::Rgb(0xe1, 0x9e, 0x74));
    assert_eq!(theme.added, Color::Rgb(0xa5, 0xa2, 0x97));
}

#[test]
fn parses_bare_single_quoted_and_commented_values() {
    let input = r##"
# comment line
mode = "dark"
hyprland_active_border = "rgba(26a269ee) rgba(2ec27eee) 45deg"
background = #111213 # trailing comment
foreground = '#eeeeee' # single-quoted
accent = "#ff8800" # double-quoted
"##;

    let theme = Theme::from_omarchy_str(input).unwrap();
    assert_eq!(theme.background, Color::Rgb(0x11, 0x12, 0x13));
    assert_eq!(theme.text, Color::Rgb(0xee, 0xee, 0xee));
    assert_eq!(theme.accent, Color::Rgb(0xff, 0x88, 0x00));
    // Border is derived between background and foreground when muted keys are absent.
    assert_ne!(theme.border, theme.background);
    assert_ne!(theme.border, theme.text);
}

#[test]
fn returns_none_for_empty_or_non_color_files() {
    assert_eq!(Theme::from_omarchy_str(""), None);
    assert_eq!(
        Theme::from_omarchy_str("mode = \"dark\"\n# only comments\n"),
        None
    );
    assert_eq!(Theme::from_omarchy_str("accent = \"not-a-color\"\n"), None);
}

#[test]
fn watcher_loads_reloads_survives_atomic_swap_and_falls_back() {
    let dir = TempDir::new();
    let state_colors = dir.0.join("state/theme/colors.toml");
    let legacy_colors = dir.0.join("config/theme/colors.toml");

    // Neither file exists yet -> built-in Vigil fallback.
    let (mut watcher, mut theme) =
        ThemeWatcher::for_paths(vec![state_colors.clone(), legacy_colors.clone()]);
    assert_eq!(theme, Theme::default());
    assert!(!watcher.refresh(&mut theme));

    // Legacy path appears -> loads it.
    fs::create_dir_all(legacy_colors.parent().unwrap()).unwrap();
    fs::write(&legacy_colors, CATPPUCCIN_LATTE).unwrap();
    assert!(watcher.refresh(&mut theme));
    assert_eq!(theme, Theme::from_omarchy_str(CATPPUCCIN_LATTE).unwrap());
    assert!(!watcher.refresh(&mut theme));

    // State path appears -> takes priority over legacy path.
    fs::create_dir_all(state_colors.parent().unwrap()).unwrap();
    fs::write(&state_colors, CATPPUCCIN).unwrap();
    assert!(watcher.refresh(&mut theme));
    assert_eq!(theme, Theme::from_omarchy_str(CATPPUCCIN).unwrap());

    // Simulate `omarchy-theme-set` briefly removing `current/theme` before moving the next one in.
    fs::remove_file(&state_colors).unwrap();
    fs::remove_file(&legacy_colors).unwrap();
    assert!(!watcher.refresh(&mut theme));
    assert_eq!(theme, Theme::from_omarchy_str(CATPPUCCIN).unwrap());

    // Second missing tick -> cleanly falls back to default Vigil theme.
    assert!(watcher.refresh(&mut theme));
    assert_eq!(theme, Theme::default());
}
