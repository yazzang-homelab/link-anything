use std::collections::BTreeMap;
use std::sync::Arc;

use egui::epaint::Shadow;
use egui::{
    Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Frame,
    Margin, Stroke, TextStyle, Visuals,
};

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

fn load_first_existing(paths: &[&str]) -> Option<Vec<u8>> {
    for p in paths {
        if let Ok(bytes) = std::fs::read(p) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }
    None
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let latin_regular_candidates: &[&str] = &[
        "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
        "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
    ];
    let latin_semibold_candidates: &[&str] = &[
        "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf",
        "/usr/share/fonts/truetype/inter/Inter-Bold.ttf",
        "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
        "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "C:\\Windows\\Fonts\\seguisb.ttf",
        "C:\\Windows\\Fonts\\segoeuib.ttf",
        "/System/Library/Fonts/SFNS.ttf",
    ];
    let cjk_regular_candidates: &[&str] = &[
        "/usr/share/fonts/truetype/nanum/NanumBarunGothic.ttf",
        "/usr/share/fonts/truetype/nanum/NanumSquareR.ttf",
        "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansKR-Regular.ttf",
        "C:\\Windows\\Fonts\\malgun.ttf",
        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
    ];
    let cjk_bold_candidates: &[&str] = &[
        "/usr/share/fonts/truetype/nanum/NanumBarunGothicBold.ttf",
        "/usr/share/fonts/truetype/nanum/NanumSquareB.ttf",
        "/usr/share/fonts/truetype/nanum/NanumGothicBold.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc",
        "C:\\Windows\\Fonts\\malgunbd.ttf",
        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
    ];
    let mono_candidates: &[&str] = &[
        "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "C:\\Windows\\Fonts\\consola.ttf",
        "/System/Library/Fonts/Menlo.ttc",
    ];

    let mut prop_prefix: Vec<String> = Vec::new();
    let mut semi_prefix: Vec<String> = Vec::new();
    let mut mono_prefix: Vec<String> = Vec::new();

    if let Some(bytes) = load_first_existing(latin_regular_candidates) {
        fonts.font_data.insert(
            "studio_latin_reg".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        prop_prefix.push("studio_latin_reg".to_owned());
    }
    if let Some(bytes) = load_first_existing(cjk_regular_candidates) {
        fonts.font_data.insert(
            "studio_cjk_reg".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        prop_prefix.push("studio_cjk_reg".to_owned());
    }

    if let Some(bytes) = load_first_existing(latin_semibold_candidates) {
        fonts.font_data.insert(
            "studio_latin_semi".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        semi_prefix.push("studio_latin_semi".to_owned());
    }
    if let Some(bytes) = load_first_existing(cjk_bold_candidates) {
        fonts.font_data.insert(
            "studio_cjk_bold".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        semi_prefix.push("studio_cjk_bold".to_owned());
    }
    // Fallbacks for semibold family
    for name in &prop_prefix {
        if !semi_prefix.contains(name) {
            semi_prefix.push(name.clone());
        }
    }

    if let Some(bytes) = load_first_existing(mono_candidates) {
        fonts.font_data.insert(
            "studio_mono".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        mono_prefix.push("studio_mono".to_owned());
    }

    // Prepend to Proportional while keeping egui defaults at end
    let prop_defaults = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mut new_prop = prop_prefix.clone();
    new_prop.extend(prop_defaults.iter().cloned());
    fonts
        .families
        .insert(FontFamily::Proportional, new_prop.clone());

    // Register "semibold" family
    let mut new_semi = semi_prefix;
    new_semi.extend(prop_defaults);
    fonts.families.insert(semibold_family(), new_semi);

    // Prepend to Monospace + CJK fallback at end
    let mono_defaults = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    let mut new_mono = mono_prefix;
    new_mono.extend(mono_defaults);
    if fonts.font_data.contains_key("studio_cjk_reg") {
        new_mono.push("studio_cjk_reg".to_owned());
    }
    fonts.families.insert(FontFamily::Monospace, new_mono);

    ctx.set_fonts(fonts);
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
