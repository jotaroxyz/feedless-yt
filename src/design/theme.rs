use crate::design::tokens::MOTION_HOVER;
use eframe::egui::{self, Color32, Stroke, Vec2};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Theme {
    DarkBlue,
    DarkTeal,
    DarkAmber,
    DarkRose,
    LightViolet,
    LightBlue,
    LightTeal,
    LightAmber,
    LightRose,
    #[default]
    #[serde(other)]
    DarkViolet,
}

pub(crate) struct Palette {
    pub(crate) name: &'static str,
    pub(crate) dark: bool,
    pub(crate) background: Color32,
    pub(crate) accent: Color32,
}

impl Theme {
    pub(crate) const ALL: [Self; 10] = [
        Self::LightViolet,
        Self::LightBlue,
        Self::LightTeal,
        Self::LightAmber,
        Self::LightRose,
        Self::DarkViolet,
        Self::DarkBlue,
        Self::DarkTeal,
        Self::DarkAmber,
        Self::DarkRose,
    ];

    pub(crate) fn palette(self) -> Palette {
        let (name, dark, background, accent) = match self {
            Self::DarkViolet => ("Dark violet", true, [17, 17, 17], [180, 78, 255]),
            Self::DarkBlue => ("Dark blue", true, [15, 20, 29], [100, 170, 255]),
            Self::DarkTeal => ("Dark teal", true, [14, 23, 22], [65, 205, 173]),
            Self::DarkAmber => ("Dark amber", true, [25, 21, 15], [245, 186, 75]),
            Self::DarkRose => ("Dark rose", true, [26, 17, 21], [247, 125, 163]),
            Self::LightViolet => ("Light violet", false, [252, 250, 255], [112, 48, 180]),
            Self::LightBlue => ("Light blue", false, [248, 251, 255], [30, 93, 185]),
            Self::LightTeal => ("Light teal", false, [247, 253, 251], [0, 112, 96]),
            Self::LightAmber => ("Light amber", false, [255, 252, 245], [142, 88, 0]),
            Self::LightRose => ("Light rose", false, [255, 249, 251], [176, 48, 86]),
        };
        Palette {
            name,
            dark,
            background: Color32::from_rgb(background[0], background[1], background[2]),
            accent: Color32::from_rgb(accent[0], accent[1], accent[2]),
        }
    }
}

pub(crate) fn configure_ui(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "IBM Plex Sans".into(),
        egui::FontData::from_static(include_bytes!("../../assets/fonts/IBMPlexSans-Regular.ttf")),
    );
    fonts.font_data.insert(
        "Signika".into(),
        egui::FontData::from_static(include_bytes!("../../assets/fonts/Signika-Semibold.ttf")),
    );
    let proportional = fonts
        .families
        .get_mut(&egui::FontFamily::Proportional)
        .unwrap();
    proportional.insert(0, "IBM Plex Sans".into());
    let mut header = proportional.clone();
    header.insert(0, "Signika".into());
    fonts
        .families
        .insert(egui::FontFamily::Name("Signika".into()), header);
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = Vec2::new(10.0, 10.0);
        // twice egui's default button padding.
        style.spacing.button_padding = Vec2::new(8.0, 2.0);
        style.animation_time = MOTION_HOVER;
    });
}

pub(crate) fn apply_theme(ctx: &egui::Context, theme: Theme) {
    let palette = theme.palette();
    ctx.set_theme(if palette.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let mut visuals = if palette.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.window_rounding = egui::Rounding::same(14.0);
    visuals.panel_fill = palette.background;
    visuals.window_fill = palette.background.lerp_to_gamma(palette.accent, 0.06);
    let neutral = if palette.dark {
        Color32::WHITE
    } else {
        Color32::BLACK
    };
    let border = visuals.window_fill.lerp_to_gamma(neutral, 0.22);
    visuals.window_stroke.color = border;
    visuals.widgets.noninteractive.bg_fill = visuals.window_fill;
    visuals.widgets.noninteractive.bg_stroke.color = border;
    for (widget, amount) in [
        (&mut visuals.widgets.inactive, 0.04),
        (&mut visuals.widgets.hovered, 0.08),
        (&mut visuals.widgets.active, 0.10),
        (&mut visuals.widgets.open, 0.06),
    ] {
        let fill = visuals.window_fill.lerp_to_gamma(neutral, amount);
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        // three times egui's default widget rounding.
        widget.rounding *= 3.0;
    }
    // no resting border; hovered/active keep the accent stroke (also the focus ring).
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.open.bg_stroke = Stroke::NONE;
    visuals.extreme_bg_color = palette.background;
    visuals.faint_bg_color = palette.background.lerp_to_gamma(palette.accent, 0.08);
    visuals.code_bg_color = palette.background;
    visuals.selection = egui::style::Selection {
        bg_fill: palette.accent,
        stroke: Stroke::new(
            1.0_f32,
            if palette.dark {
                Color32::BLACK
            } else {
                Color32::WHITE
            },
        ),
    };
    // egui derives weak text by blending toward this fill.
    visuals.widgets.noninteractive.weak_bg_fill = if palette.dark {
        visuals.window_fill
    } else {
        visuals.window_fill.lerp_to_gamma(Color32::BLACK, 0.30)
    };
    visuals.widgets.noninteractive.fg_stroke.color = if palette.dark {
        Color32::WHITE
    } else {
        Color32::from_gray(32)
    };
    visuals.error_fg_color = if palette.dark {
        Color32::from_rgb(255, 120, 120)
    } else {
        Color32::from_rgb(176, 32, 48)
    };
    visuals.hyperlink_color = palette.accent;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    ctx.set_visuals(visuals);
}

#[cfg(test)]
mod tests {
    use super::{configure_ui, Theme};
    use eframe::egui::{self, Color32, Stroke, Vec2};
    use std::collections::HashSet;

    const VIOLET: Color32 = Color32::from_rgb(180, 78, 255);

    fn contrast(a: Color32, b: Color32) -> f32 {
        let luminance = |color: Color32| {
            [color.r(), color.g(), color.b()]
                .into_iter()
                .zip([0.2126, 0.7152, 0.0722])
                .map(|(channel, weight)| {
                    let channel = f32::from(channel) / 255.0;
                    let linear = if channel <= 0.04045 {
                        channel / 12.92
                    } else {
                        ((channel + 0.055) / 1.055).powf(2.4)
                    };
                    linear * weight
                })
                .sum::<f32>()
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn ten_unique_palettes_have_readable_text_accents_and_buttons() {
        let mut ids = HashSet::new();
        let mut colors = HashSet::new();
        let mut surfaces = Vec::<Color32>::new();
        let mut control_colors = HashSet::new();
        let mut borders = HashSet::new();
        let mut dark = 0;
        let ctx = egui::Context::default();
        configure_ui(&ctx);
        for theme in Theme::ALL {
            let palette = theme.palette();
            assert!(ids.insert(serde_json::to_string(&theme).unwrap()));
            assert!(colors.insert((palette.background, palette.accent)));
            dark += usize::from(palette.dark);
            super::apply_theme(&ctx, theme);
            let visuals = &ctx.style().visuals;
            assert_eq!(ctx.style().animation_time, 0.18);
            assert_eq!(ctx.style().spacing.button_padding, Vec2::new(8.0, 2.0));
            assert_eq!(visuals.dark_mode, palette.dark);
            assert_eq!(visuals.panel_fill, palette.background);
            assert_eq!(visuals.selection.bg_fill, palette.accent);
            for previous in &surfaces {
                let distance: u16 = [previous.r(), previous.g(), previous.b()]
                    .into_iter()
                    .zip([
                        visuals.window_fill.r(),
                        visuals.window_fill.g(),
                        visuals.window_fill.b(),
                    ])
                    .map(|(a, b)| u16::from(a.abs_diff(b)))
                    .sum();
                assert!(distance >= 8, "popup surfaces must distinguish palettes");
            }
            surfaces.push(visuals.window_fill);
            assert_ne!(visuals.window_fill, palette.background);
            assert!(borders.insert(visuals.window_stroke.color));
            assert_eq!(
                visuals.window_stroke.color,
                visuals.widgets.noninteractive.bg_stroke.color
            );
            for (foreground, background) in [
                (visuals.text_color(), palette.background),
                (visuals.strong_text_color(), palette.background),
                (visuals.weak_text_color(), palette.background),
                (palette.accent, palette.background),
                (palette.accent, visuals.faint_bg_color),
                (visuals.error_fg_color, palette.background),
                (visuals.error_fg_color, visuals.window_fill),
                (visuals.text_color(), visuals.window_fill),
                (visuals.strong_text_color(), visuals.window_fill),
                (visuals.weak_text_color(), visuals.window_fill),
                (visuals.selection.stroke.color, palette.accent),
                (
                    visuals.widgets.inactive.text_color(),
                    visuals.widgets.inactive.weak_bg_fill,
                ),
                (
                    visuals.widgets.hovered.text_color(),
                    visuals.widgets.hovered.weak_bg_fill,
                ),
                (
                    visuals.widgets.active.text_color(),
                    visuals.widgets.active.weak_bg_fill,
                ),
            ] {
                assert!(
                    contrast(foreground, background) >= 4.5,
                    "{}: {foreground:?} on {background:?}",
                    palette.name
                );
            }
            for (state, widget) in [
                visuals.widgets.inactive,
                visuals.widgets.hovered,
                visuals.widgets.active,
                visuals.widgets.open,
            ]
            .into_iter()
            .enumerate()
            {
                assert!(control_colors.insert((state, widget.weak_bg_fill)));
                assert_eq!(widget.bg_fill, widget.weak_bg_fill);
                assert_eq!(
                    widget.rounding,
                    egui::Rounding::same([6.0, 9.0, 6.0, 6.0][state])
                );
                match state {
                    0 | 3 => assert_eq!(widget.bg_stroke, Stroke::NONE),
                    _ => assert_eq!(widget.bg_stroke, Stroke::new(1.0_f32, palette.accent)),
                }
                assert_ne!(widget.weak_bg_fill, visuals.window_fill);
                let row_fill = widget
                    .weak_bg_fill
                    .lerp_to_gamma(Color32::BLACK, if palette.dark { 0.45 } else { 0.08 });
                for (foreground, background) in [
                    (widget.text_color(), widget.bg_fill),
                    (visuals.text_color(), widget.weak_bg_fill),
                    (visuals.error_fg_color, widget.weak_bg_fill),
                    (visuals.text_color(), row_fill),
                    (widget.text_color(), row_fill),
                ] {
                    assert!(
                        contrast(foreground, background) >= 4.5,
                        "{}: {foreground:?} on {background:?}",
                        palette.name
                    );
                }
            }
        }
        assert_eq!(ids.len(), 10);
        assert_eq!(dark, 5);
        assert_eq!(Theme::default(), Theme::DarkViolet);
        assert_eq!(
            Theme::default().palette().background,
            Color32::from_gray(17)
        );
        assert_eq!(Theme::default().palette().accent, VIOLET);
    }
}
