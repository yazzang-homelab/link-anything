use std::collections::BTreeMap;
use std::sync::Arc;

use egui::epaint::Shadow;
use egui::{
    Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Frame,
    Margin, Stroke, TextStyle, Visuals,
};

use super::i18n::{self, Language};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    pub fn from_config_str(s: &str) -> Self {
        if s.eq_ignore_ascii_case("light") {
            Self::Light
        } else {
            Self::Dark
        }
    }

    pub fn as_config_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub mode: ThemeMode,
    pub bg_canvas: Color32,
    pub bg_sidebar: Color32,
    pub bg_card: Color32,
    pub bg_elevated: Color32,
    pub bg_hover: Color32,
    pub bg_input: Color32,
    pub bg_hud: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,
    pub accent_indigo: Color32,
    pub accent_indigo_hover: Color32,
    pub accent_cyan: Color32,
    pub accent_violet: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub ok_fg: Color32,
    pub ok_bg: Color32,
    pub warn_fg: Color32,
    pub warn_bg: Color32,
    pub err_fg: Color32,
    pub err_bg: Color32,
    pub info_fg: Color32,
    pub info_bg: Color32,
    pub shadow_color: Color32,
    pub top_highlight: Color32,
}

impl ThemePalette {
    pub fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            bg_canvas: Color32::from_rgb(9, 11, 16), // #090B10
            bg_sidebar: Color32::from_rgb(14, 17, 24), // #0E1118
            bg_card: Color32::from_rgb(19, 23, 34),  // #131722
            bg_elevated: Color32::from_rgb(26, 32, 48), // #1A2030
            bg_hover: Color32::from_rgb(34, 41, 61), // #22293D
            bg_input: Color32::from_rgb(12, 15, 23), // #0C0F17
            bg_hud: Color32::from_rgba_unmultiplied(14, 18, 28, 238),
            border_subtle: Color32::from_rgb(33, 40, 59), // #21283B
            border_strong: Color32::from_rgb(48, 59, 86), // #303B56
            accent_indigo: Color32::from_rgb(99, 102, 241), // #6366F1
            accent_indigo_hover: Color32::from_rgb(115, 118, 248),
            accent_cyan: Color32::from_rgb(56, 189, 248), // #38BDF8
            accent_violet: Color32::from_rgb(168, 85, 247), // #A855F7
            text_primary: Color32::from_rgb(244, 246, 251), // #F4F6FB
            text_secondary: Color32::from_rgb(148, 160, 184), // #94A0B8
            text_muted: Color32::from_rgb(100, 114, 140), // #64728C
            ok_fg: Color32::from_rgb(52, 211, 153),
            ok_bg: Color32::from_rgba_unmultiplied(16, 185, 129, 32),
            warn_fg: Color32::from_rgb(251, 191, 36),
            warn_bg: Color32::from_rgba_unmultiplied(245, 158, 11, 32),
            err_fg: Color32::from_rgb(248, 113, 113),
            err_bg: Color32::from_rgba_unmultiplied(239, 68, 68, 32),
            info_fg: Color32::from_rgb(56, 189, 248),
            info_bg: Color32::from_rgba_unmultiplied(56, 189, 248, 28),
            shadow_color: Color32::from_rgba_unmultiplied(0, 0, 0, 120),
            top_highlight: Color32::from_rgba_unmultiplied(255, 255, 255, 26),
        }
    }

    pub fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            bg_canvas: Color32::from_rgb(243, 245, 250), // #F3F5FA
            bg_sidebar: Color32::from_rgb(234, 239, 247), // #EAEFF7
            bg_card: Color32::from_rgb(255, 255, 255),   // #FFFFFF
            bg_elevated: Color32::from_rgb(241, 245, 251), // #F1F5FB
            bg_hover: Color32::from_rgb(228, 235, 248),  // #E4EBF8
            bg_input: Color32::from_rgb(248, 250, 253),  // #F8FAFD
            bg_hud: Color32::from_rgba_unmultiplied(255, 255, 255, 242),
            border_subtle: Color32::from_rgb(220, 227, 240), // #DCE3F0
            border_strong: Color32::from_rgb(192, 203, 224),
            accent_indigo: Color32::from_rgb(79, 70, 229), // #4F46E5
            accent_indigo_hover: Color32::from_rgb(67, 56, 202),
            accent_cyan: Color32::from_rgb(2, 132, 199), // #0284C7
            accent_violet: Color32::from_rgb(124, 58, 237), // #7C3AED
            text_primary: Color32::from_rgb(15, 23, 42), // #0F172A
            text_secondary: Color32::from_rgb(71, 85, 105), // #475569
            text_muted: Color32::from_rgb(125, 140, 163), // #7D8CA3
            ok_fg: Color32::from_rgb(5, 150, 105),
            ok_bg: Color32::from_rgba_unmultiplied(16, 185, 129, 28),
            warn_fg: Color32::from_rgb(180, 83, 9),
            warn_bg: Color32::from_rgba_unmultiplied(245, 158, 11, 30),
            err_fg: Color32::from_rgb(220, 38, 38),
            err_bg: Color32::from_rgba_unmultiplied(239, 68, 68, 24),
            info_fg: Color32::from_rgb(2, 132, 199),
            info_bg: Color32::from_rgba_unmultiplied(2, 132, 199, 22),
            shadow_color: Color32::from_rgba_unmultiplied(15, 23, 42, 28),
            top_highlight: Color32::from_rgba_unmultiplied(255, 255, 255, 90),
        }
    }

    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }
}

pub fn semibold_family() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// A font file, and which font of it.
type FontFile = (&'static str, u32);

const LATIN: &[FontFile] = &[
    ("/usr/share/fonts/truetype/inter/Inter-Regular.ttf", 0),
    ("/usr/share/fonts/opentype/inter/Inter-Regular.otf", 0),
    ("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf", 0),
    ("/usr/share/fonts/noto/NotoSans-Regular.ttf", 0),
    ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 0),
    ("C:\\Windows\\Fonts\\segoeui.ttf", 0),
    ("/System/Library/Fonts/SFNS.ttf", 0),
    ("/System/Library/Fonts/Supplemental/Arial.ttf", 0),
];
const LATIN_BOLD: &[FontFile] = &[
    ("/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf", 0),
    ("/usr/share/fonts/truetype/inter/Inter-Bold.ttf", 0),
    ("/usr/share/fonts/opentype/inter/Inter-SemiBold.otf", 0),
    ("/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf", 0),
    ("/usr/share/fonts/noto/NotoSans-Bold.ttf", 0),
    ("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", 0),
    ("C:\\Windows\\Fonts\\seguisb.ttf", 0),
    ("C:\\Windows\\Fonts\\segoeuib.ttf", 0),
    ("/System/Library/Fonts/SFNS.ttf", 0),
];
const KOREAN: &[FontFile] = &[
    ("/usr/share/fonts/truetype/nanum/NanumBarunGothic.ttf", 0),
    ("/usr/share/fonts/truetype/nanum/NanumSquareR.ttf", 0),
    ("/usr/share/fonts/truetype/nanum/NanumGothic.ttf", 0),
    ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 1),
    ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 1),
    (
        "/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc",
        1,
    ),
    ("/usr/share/fonts/truetype/noto/NotoSansKR-Regular.ttf", 0),
    ("C:\\Windows\\Fonts\\malgun.ttf", 0),
    ("/System/Library/Fonts/AppleSDGothicNeo.ttc", 0),
];
const KOREAN_BOLD: &[FontFile] = &[
    (
        "/usr/share/fonts/truetype/nanum/NanumBarunGothicBold.ttf",
        0,
    ),
    ("/usr/share/fonts/truetype/nanum/NanumSquareB.ttf", 0),
    ("/usr/share/fonts/truetype/nanum/NanumGothicBold.ttf", 0),
    ("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc", 1),
    ("/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc", 1),
    (
        "/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Bold.ttc",
        1,
    ),
    ("C:\\Windows\\Fonts\\malgunbd.ttf", 0),
    ("/System/Library/Fonts/AppleSDGothicNeo.ttc", 0),
];
const CHINESE: &[FontFile] = &[
    ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 2),
    ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 2),
    (
        "/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc",
        2,
    ),
    ("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc", 0),
    (
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        0,
    ),
    ("C:\\Windows\\Fonts\\msyh.ttc", 0),
    ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
    ("/System/Library/Fonts/STHeiti Light.ttc", 0),
];
const CHINESE_BOLD: &[FontFile] = &[
    ("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc", 2),
    ("/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc", 2),
    (
        "/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Bold.ttc",
        2,
    ),
    ("C:\\Windows\\Fonts\\msyhbd.ttc", 0),
    ("/System/Library/Fonts/STHeiti Medium.ttc", 0),
];
const MONO: &[FontFile] = &[
    (
        "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
        0,
    ),
    ("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 0),
    ("C:\\Windows\\Fonts\\consola.ttf", 0),
    ("/System/Library/Fonts/Menlo.ttc", 0),
];

fn read_font(path: &str, index: u32) -> Option<FontData> {
    let bytes = std::fs::read(path).ok().filter(|b| !b.is_empty())?;
    Some(FontData {
        index,
        ..FontData::from_owned(bytes)
    })
}

fn first_font(files: &[FontFile]) -> Option<FontData> {
    files
        .iter()
        .find_map(|(path, index)| read_font(path, *index))
}

/// Any font for a language that this system knows of, where fonts are in unusual places.
fn font_from_system(language: &str) -> Option<FontData> {
    if cfg!(not(target_os = "linux")) {
        return None;
    }
    let list = std::process::Command::new("fc-list")
        .args([
            &format!(":lang={language}:weight=80"),
            "-f",
            "%{file}|%{index}\n",
        ])
        .output()
        .ok()?;
    String::from_utf8_lossy(&list.stdout).lines().find_map(|l| {
        let (path, index) = l.split_once('|')?;
        // A higher index means a variant of a variable font.
        read_font(path, index.parse().ok().filter(|i| *i < 0x10000)?)
    })
}

/// Loads fonts of this system for the current language. `false` if there is none that can show it.
pub fn install_fonts(ctx: &egui::Context) -> bool {
    let mut fonts = FontDefinitions::default();
    let language = i18n::current();
    let korean = || first_font(KOREAN).or_else(|| font_from_system("ko"));
    let chinese = || first_font(CHINESE).or_else(|| font_from_system("zh-cn"));
    // The order decides: both have the characters that are written the same in both languages.
    let (first, first_bold, second) = match language {
        Language::Chinese => (chinese(), first_font(CHINESE_BOLD), korean()),
        Language::Korean => (korean(), first_font(KOREAN_BOLD), None),
        Language::English => (korean(), first_font(KOREAN_BOLD), None),
    };
    let readable = first.is_some() || language == Language::English;

    let mut add = |name: &str, font: Option<FontData>| -> Option<String> {
        fonts.font_data.insert(name.to_owned(), Arc::new(font?));
        Some(name.to_owned())
    };
    let latin = add("latin", first_font(LATIN));
    let latin_bold = add("latin_bold", first_font(LATIN_BOLD));
    let mono = add("mono", first_font(MONO));
    let east = add("east", first);
    let east_bold = add("east_bold", first_bold);
    let second = add("east_second", second);

    let regular: Vec<String> = [&latin, &east, &second]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    let default_of = |family| fonts.families.get(&family).cloned().unwrap_or_default();
    let proportional = [regular.clone(), default_of(FontFamily::Proportional)].concat();
    let bold = [&latin_bold, &east_bold]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    let semibold = [bold, proportional.clone()].concat();
    let monospace = [
        mono.into_iter().collect(),
        default_of(FontFamily::Monospace),
        regular,
    ]
    .concat();
    fonts
        .families
        .insert(FontFamily::Proportional, proportional);
    fonts.families.insert(semibold_family(), semibold);
    fonts.families.insert(FontFamily::Monospace, monospace);
    ctx.set_fonts(fonts);
    readable
}

pub fn apply_theme(ctx: &egui::Context, mode: ThemeMode) -> ThemePalette {
    let pal = ThemePalette::for_mode(mode);
    let mut visuals = match mode {
        ThemeMode::Dark => Visuals::dark(),
        ThemeMode::Light => Visuals::light(),
    };

    visuals.panel_fill = pal.bg_canvas;
    visuals.window_fill = pal.bg_card;
    visuals.extreme_bg_color = pal.bg_input;
    visuals.faint_bg_color = pal.bg_elevated;
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(
        pal.accent_indigo.r(),
        pal.accent_indigo.g(),
        pal.accent_indigo.b(),
        72,
    );
    visuals.selection.stroke = Stroke::new(1.0_f32, pal.accent_indigo);
    visuals.hyperlink_color = pal.accent_cyan;

    visuals.widgets.noninteractive.bg_fill = pal.bg_card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = pal.bg_elevated;
    visuals.widgets.inactive.weak_bg_fill = pal.bg_elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border_subtle);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = pal.bg_hover;
    visuals.widgets.hovered.weak_bg_fill = pal.bg_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.accent_indigo);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = pal.bg_hover;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2_f32, pal.accent_cyan);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.widgets.open.bg_fill = pal.bg_hover;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, pal.accent_indigo);
    visuals.widgets.open.corner_radius = CornerRadius::same(8);

    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.window_stroke = Stroke::new(1.0_f32, pal.border_strong);
    visuals.window_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: pal.shadow_color,
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: pal.shadow_color,
    };

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.window_margin = Margin::same(14);
    style.interaction.selectable_labels = true;
    style.visuals.interact_cursor = Some(CursorIcon::PointingHand);

    let mut text_styles = BTreeMap::new();
    text_styles.insert(TextStyle::Heading, FontId::new(20.0, semibold_family()));
    text_styles.insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
    text_styles.insert(TextStyle::Button, FontId::new(13.0, semibold_family()));
    text_styles.insert(
        TextStyle::Small,
        FontId::new(11.5, FontFamily::Proportional),
    );
    text_styles.insert(
        TextStyle::Monospace,
        FontId::new(12.5, FontFamily::Monospace),
    );
    style.text_styles = text_styles;

    ctx.set_style(style);
    pal
}

pub fn card_frame(pal: &ThemePalette) -> Frame {
    Frame::new()
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .corner_radius(12)
        .inner_margin(Margin::same(16))
}

pub fn elevated_frame(pal: &ThemePalette) -> Frame {
    Frame::new()
        .fill(pal.bg_elevated)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .corner_radius(10)
        .inner_margin(Margin::same(12))
}

pub fn sidebar_frame(pal: &ThemePalette) -> Frame {
    Frame::new()
        .fill(pal.bg_sidebar)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .inner_margin(Margin::symmetric(10, 12))
}

pub fn toolbar_frame(pal: &ThemePalette) -> Frame {
    Frame::new()
        .fill(pal.bg_sidebar)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(10, 6))
}

pub fn popover_frame(pal: &ThemePalette) -> Frame {
    Frame::new()
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0_f32, pal.border_strong))
        .corner_radius(12)
        .shadow(Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: pal.shadow_color,
        })
        .inner_margin(Margin::same(14))
}

pub fn hud_frame(pal: &ThemePalette) -> Frame {
    Frame::new()
        .fill(pal.bg_hud)
        .stroke(Stroke::new(1.0_f32, pal.border_strong))
        .corner_radius(16)
        .shadow(Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: pal.shadow_color,
        })
        .inner_margin(Margin::symmetric(12, 7))
}

pub fn warn_frame(pal: &ThemePalette) -> Frame {
    Frame::new()
        .fill(pal.warn_bg)
        .stroke(Stroke::new(1.2_f32, pal.warn_fg))
        .corner_radius(10)
        .inner_margin(Margin::same(12))
}

pub fn err_frame(pal: &ThemePalette) -> Frame {
    Frame::new()
        .fill(pal.err_bg)
        .stroke(Stroke::new(1.2_f32, pal.err_fg))
        .corner_radius(10)
        .inner_margin(Margin::same(12))
}

pub fn input_well_frame(pal: &ThemePalette) -> Frame {
    Frame::new()
        .fill(pal.bg_input)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(10, 6))
}
