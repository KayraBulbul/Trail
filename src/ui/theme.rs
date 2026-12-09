//! Colours for the TUI. Reads the active Omarchy theme when running on Omarchy,
//! falling back to the built-in Vigil palette everywhere else.

use ratatui::style::{Color, Modifier, Style};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub background: Color,
    pub text: Color,
    pub bright: Color,
    pub muted: Color,
    pub border: Color,
    pub accent: Color,
    pub selection: Color,
    pub error: Color,
    pub added: Color,
    pub removed: Color,
}

impl Default for Theme {
    /// Built-in palette from the Omarchy theme "Vigil".
    fn default() -> Self {
        Self {
            background: Color::Rgb(0x19, 0x19, 0x1D),
            text: Color::Rgb(0xC5, 0xBD, 0xB6),
            bright: Color::Rgb(0xDD, 0xD3, 0xC9),
            muted: Color::Rgb(0x89, 0x81, 0x81),
            border: Color::Rgb(0x5A, 0x55, 0x5E),
            accent: Color::Rgb(0xC6, 0x5D, 0x2E),
            selection: Color::Rgb(0x48, 0x34, 0x2F),
            error: Color::Rgb(0xCA, 0x8D, 0x8D),
            added: Color::Rgb(0xA3, 0xAD, 0x9D),
            removed: Color::Rgb(0xCA, 0x8D, 0x8D),
        }
    }
}

impl Theme {
    pub fn base(&self) -> Style {
        Style::new().fg(self.text).bg(self.background)
    }

    pub fn secondary(&self) -> Style {
        Style::new().fg(self.muted)
    }

    pub fn heading(&self) -> Style {
        Style::new().fg(self.accent).add_modifier(Modifier::BOLD)
    }

    pub fn row(&self) -> Style {
        Style::new().bg(self.selection)
    }

    pub fn cell(&self) -> Style {
        let fg = match (
            to_rgb(self.accent),
            to_rgb(self.background),
            to_rgb(self.bright),
        ) {
            (Some(accent), Some(bg), Some(bright)) => {
                let (r, g, b) = higher_contrast_rgb(accent, bg, bright);
                Color::Rgb(r, g, b)
            }
            _ => self.background,
        };
        Style::new()
            .fg(fg)
            .bg(self.accent)
            .add_modifier(Modifier::BOLD)
    }

    pub fn border(&self, focused: bool) -> Style {
        Style::new().fg(if focused { self.accent } else { self.border })
    }

    /// Parses an Omarchy `colors.toml` file into a `Theme`. Returns `None` if
    /// the text contains no usable `#RRGGBB` entries.
    pub fn from_omarchy_str(contents: &str) -> Option<Self> {
        let colors = parse_omarchy_colors(contents);
        if colors.is_empty() {
            return None;
        }

        let fallback = Self::default();
        let bg = lookup(&colors, &["background", "bg", "color0"])
            .unwrap_or_else(|| to_rgb(fallback.background).unwrap());
        let text = lookup(&colors, &["foreground", "fg", "color7"])
            .unwrap_or_else(|| to_rgb(fallback.text).unwrap());
        let bright = lookup(&colors, &["bright_foreground", "color15"]).unwrap_or(text);
        let accent = lookup(&colors, &["accent", "blue", "color4"])
            .unwrap_or_else(|| to_rgb(fallback.accent).unwrap());

        let dark_fg = lookup(&colors, &["dark_foreground"]);
        let muted_key = lookup(&colors, &["muted", "color8"]);
        let muted = match (dark_fg, muted_key) {
            (Some(a), Some(b)) => higher_contrast_rgb(bg, a, b),
            (Some(c), None) | (None, Some(c)) => c,
            (None, None) => mix_rgb(bg, text, 0.55),
        };
        let border = match (dark_fg, muted_key) {
            (Some(a), Some(b)) if a != b => {
                let dim = lower_contrast_rgb(bg, a, b);
                if contrast_ratio(bg, dim) >= 1.3 {
                    dim
                } else {
                    mix_rgb(bg, text, 0.30)
                }
            }
            _ => mix_rgb(bg, text, 0.30),
        };

        // Some legacy terminal themes set `selection_background` equal to
        // `foreground` (inverting text selection). Soften it against the
        // background when normal text would become unreadable on top of it.
        let raw_selection = lookup(
            &colors,
            &[
                "selection",
                "selection_background",
                "lighter_background",
                "color8",
            ],
        );
        let selection = match raw_selection {
            Some(sel) if contrast_ratio(sel, text) >= 2.5 => sel,
            Some(sel) => lookup(&colors, &["lighter_background"])
                .filter(|&lighter| lighter != bg && contrast_ratio(lighter, text) >= 2.5)
                .unwrap_or_else(|| mix_rgb(bg, sel, 0.25)),
            None => mix_rgb(bg, accent, 0.25),
        };

        let error = pick_readable_accent(
            bg,
            lookup(&colors, &["bright_red", "color9"]),
            lookup(&colors, &["red", "color1"]),
            to_rgb(fallback.error).unwrap(),
        );
        let added = pick_readable_accent(
            bg,
            lookup(&colors, &["bright_green", "color10"]),
            lookup(&colors, &["green", "color2"]),
            to_rgb(fallback.added).unwrap(),
        );

        Some(Self {
            background: rgb(bg),
            text: rgb(text),
            bright: rgb(bright),
            muted: rgb(muted),
            border: rgb(border),
            accent: rgb(accent),
            selection: rgb(selection),
            error: rgb(error),
            added: rgb(added),
            removed: rgb(error),
        })
    }

    pub fn from_omarchy_file(path: &Path) -> Option<Self> {
        let contents = fs::read_to_string(path).ok()?;
        Self::from_omarchy_str(&contents)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    path: PathBuf,
    modified: Option<SystemTime>,
    len: u64,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl FileStamp {
    fn of(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        #[cfg(unix)]
        let (dev, ino) = {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino())
        };
        Some(Self {
            path: path.to_path_buf(),
            modified: meta.modified().ok(),
            len: meta.len(),
            #[cfg(unix)]
            dev,
            #[cfg(unix)]
            ino,
        })
    }
}

/// Watches Omarchy's active `colors.toml` so Trail follows theme switches live.
pub struct ThemeWatcher {
    paths: Vec<PathBuf>,
    last_stamp: Option<FileStamp>,
    missing_ticks: u8,
}

impl ThemeWatcher {
    /// Returns a watcher for Omarchy's active theme locations and the initial theme.
    pub fn omarchy() -> (Self, Theme) {
        Self::for_paths(omarchy_theme_paths())
    }

    /// Returns a watcher for custom candidate paths (used in tests) and the initial theme.
    pub fn for_paths(paths: Vec<PathBuf>) -> (Self, Theme) {
        let mut watcher = Self {
            paths,
            last_stamp: None,
            missing_ticks: 0,
        };
        let mut theme = Theme::default();
        watcher.refresh(&mut theme);
        (watcher, theme)
    }

    /// Returns an inert watcher that never reads the filesystem (for deterministic UI tests).
    #[cfg(test)]
    pub fn none() -> Self {
        Self {
            paths: Vec::new(),
            last_stamp: None,
            missing_ticks: 0,
        }
    }

    /// Checks whether the active Omarchy theme file changed and updates `theme`.
    /// Returns `true` if `theme` changed.
    pub fn refresh(&mut self, theme: &mut Theme) -> bool {
        if self.paths.is_empty() {
            return false;
        }

        let current = self.paths.iter().find_map(|path| FileStamp::of(path));
        match current {
            Some(stamp) => {
                self.missing_ticks = 0;
                if self.last_stamp.as_ref() == Some(&stamp) {
                    return false;
                }
                if let Some(loaded) = Theme::from_omarchy_file(&stamp.path) {
                    self.last_stamp = Some(stamp);
                    if loaded != *theme {
                        *theme = loaded;
                        return true;
                    }
                }
                false
            }
            None => {
                if self.last_stamp.is_none() {
                    return false;
                }
                // `omarchy-theme-set` swaps themes with `rm -rf` + `mv`, leaving
                // the directory absent for a fraction of a millisecond. Wait a
                // second tick before falling back to the default palette.
                self.missing_ticks = self.missing_ticks.saturating_add(1);
                if self.missing_ticks >= 2 {
                    self.last_stamp = None;
                    let fallback = Theme::default();
                    if *theme != fallback {
                        *theme = fallback;
                        return true;
                    }
                }
                false
            }
        }
    }
}

fn omarchy_theme_paths() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    vec![
        // Current Omarchy state location.
        home.join(".local/state/omarchy/current/theme/colors.toml"),
        // Legacy Omarchy config location.
        home.join(".config/omarchy/current/theme/colors.toml"),
    ]
}

fn parse_omarchy_colors(contents: &str) -> HashMap<String, (u8, u8, u8)> {
    let mut colors = HashMap::new();
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, rest)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            continue;
        }
        if let Some(rgb) = parse_value_hex(rest.trim()) {
            colors.insert(key.to_ascii_lowercase(), rgb);
        }
    }
    colors
}

fn parse_value_hex(value: &str) -> Option<(u8, u8, u8)> {
    let hex = if let Some(quote) = value.bytes().next().filter(|&b| b == b'"' || b == b'\'') {
        let rest = &value[1..];
        let end = rest.find(quote as char)?;
        let trailing = rest[end + 1..].trim();
        if !trailing.is_empty() && !trailing.starts_with('#') {
            return None;
        }
        &rest[..end]
    } else {
        let mut parts = value.split_whitespace();
        let token = parts.next()?;
        if let Some(next) = parts.next()
            && !next.starts_with('#')
        {
            return None;
        }
        token
    };
    parse_hex_rgb(hex)
}

fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let digits = hex.strip_prefix('#')?;
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&digits[0..2], 16).ok()?;
    let g = u8::from_str_radix(&digits[2..4], 16).ok()?;
    let b = u8::from_str_radix(&digits[4..6], 16).ok()?;
    Some((r, g, b))
}

fn lookup(colors: &HashMap<String, (u8, u8, u8)>, keys: &[&str]) -> Option<(u8, u8, u8)> {
    keys.iter().find_map(|key| colors.get(*key).copied())
}

fn pick_readable_accent(
    background: (u8, u8, u8),
    primary: Option<(u8, u8, u8)>,
    secondary: Option<(u8, u8, u8)>,
    fallback: (u8, u8, u8),
) -> (u8, u8, u8) {
    match (primary, secondary) {
        (Some(a), Some(b)) => higher_contrast_rgb(background, a, b),
        (Some(c), None) | (None, Some(c)) => c,
        (None, None) => fallback,
    }
}

fn rgb((r, g, b): (u8, u8, u8)) -> Color {
    Color::Rgb(r, g, b)
}

fn to_rgb(color: Color) -> Option<(u8, u8, u8)> {
    match color {
        Color::Rgb(r, g, b) => Some((r, g, b)),
        _ => None,
    }
}

fn mix_rgb(a: (u8, u8, u8), b: (u8, u8, u8), weight_b: f64) -> (u8, u8, u8) {
    let mix = |x: u8, y: u8| -> u8 {
        ((f64::from(x) * (1.0 - weight_b) + f64::from(y) * weight_b).round()).clamp(0.0, 255.0)
            as u8
    };
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

fn relative_luminance((r, g, b): (u8, u8, u8)) -> f64 {
    let channel = |c: u8| -> f64 {
        let v = f64::from(c) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

fn contrast_ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (light, dark) = if la >= lb { (la, lb) } else { (lb, la) };
    (light + 0.05) / (dark + 0.05)
}

fn higher_contrast_rgb(against: (u8, u8, u8), a: (u8, u8, u8), b: (u8, u8, u8)) -> (u8, u8, u8) {
    if contrast_ratio(against, a) >= contrast_ratio(against, b) {
        a
    } else {
        b
    }
}

fn lower_contrast_rgb(against: (u8, u8, u8), a: (u8, u8, u8), b: (u8, u8, u8)) -> (u8, u8, u8) {
    if contrast_ratio(against, a) <= contrast_ratio(against, b) {
        a
    } else {
        b
    }
}

#[cfg(test)]
mod tests;
