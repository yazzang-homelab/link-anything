use egui::{
    Color32, CornerRadius, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    BrandLogo,
    Monitor,
    MultiMonitor,
    Broadcast,
    Plug,
    Folder,
    File,
    FileVideo,
    FileImage,
    FileCode,
    FileArchive,
    Activity,
    Shield,
    Lock,
    Unlock,
    Key,
    Users,
    Copy,
    Check,
    Refresh,
    Search,
    Plus,
    Trash,
    Edit,
    Download,
    Upload,
    ChevronRight,
    ChevronLeft,
    ArrowUp,
    ArrowRight,
    ArrowLeft,
    SwapHorizontal,
    Fullscreen,
    ExitFullscreen,
    Pin,
    Keyboard,
    Clipboard,
    Sliders,
    Command,
    Power,
    Globe,
    Wifi,
    QrCode,
    OsWindows,
    OsLinux,
    OsMac,
    Phone,
    Sun,
    Moon,
    Star,
    StarFilled,
    AlertTriangle,
    Info,
    X,
    ExternalLink,
    SidebarCollapse,
    SidebarExpand,
    Sparkles,
}

impl Icon {
    pub const ALL: &'static [Icon] = &[
        Icon::BrandLogo,
        Icon::Monitor,
        Icon::MultiMonitor,
        Icon::Broadcast,
        Icon::Plug,
        Icon::Folder,
        Icon::File,
        Icon::FileVideo,
        Icon::FileImage,
        Icon::FileCode,
        Icon::FileArchive,
        Icon::Activity,
        Icon::Shield,
        Icon::Lock,
        Icon::Unlock,
        Icon::Key,
        Icon::Users,
        Icon::Copy,
        Icon::Check,
        Icon::Refresh,
        Icon::Search,
        Icon::Plus,
        Icon::Trash,
        Icon::Edit,
        Icon::Download,
        Icon::Upload,
        Icon::ChevronRight,
        Icon::ChevronLeft,
        Icon::ArrowUp,
        Icon::ArrowRight,
        Icon::ArrowLeft,
        Icon::SwapHorizontal,
        Icon::Fullscreen,
        Icon::ExitFullscreen,
        Icon::Pin,
        Icon::Keyboard,
        Icon::Clipboard,
        Icon::Sliders,
        Icon::Command,
        Icon::Power,
        Icon::Globe,
        Icon::Wifi,
        Icon::QrCode,
        Icon::OsWindows,
        Icon::OsLinux,
        Icon::OsMac,
        Icon::Phone,
        Icon::Sun,
        Icon::Moon,
        Icon::Star,
        Icon::StarFilled,
        Icon::AlertTriangle,
        Icon::Info,
        Icon::X,
        Icon::ExternalLink,
        Icon::SidebarCollapse,
        Icon::SidebarExpand,
        Icon::Sparkles,
    ];
}

#[inline]
fn pt(rect: Rect, nx: f32, ny: f32) -> Pos2 {
    Pos2::new(
        rect.left() + rect.width() * nx,
        rect.top() + rect.height() * ny,
    )
}

#[inline]
fn sub_rect(rect: Rect, x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
    Rect::from_min_max(pt(rect, x0, y0), pt(rect, x1, y1))
}

fn paint_arc(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    start_rad: f32,
    end_rad: f32,
    segments: usize,
    stroke: Stroke,
) {
    let mut pts = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let t = i as f32 / segments as f32;
        let a = start_rad + (end_rad - start_rad) * t;
        pts.push(Pos2::new(
            center.x + radius * a.cos(),
            center.y + radius * a.sin(),
        ));
    }
    painter.add(egui::Shape::line(pts, stroke));
}

pub fn draw_icon(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_icon(ui.painter(), rect, icon, color);
    }
    resp
}

pub fn paint_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height());
    let sw = (s * 0.095).clamp(1.2, 2.2);
    let stroke = Stroke::new(sw, color);
    let thin = Stroke::new((sw * 0.85).max(1.0), color);
    let r2 = CornerRadius::same((s * 0.12).round().max(1.0) as u8);
    let r1 = CornerRadius::same((s * 0.08).round().max(1.0) as u8);

    match icon {
        Icon::BrandLogo => {
            // Dual linked screens with glowing indigo/cyan aesthetic
            let back = sub_rect(rect, 0.10, 0.14, 0.68, 0.62);
            let front = sub_rect(rect, 0.32, 0.36, 0.90, 0.84);
            painter.rect_filled(
                back,
                r2,
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 45),
            );
            painter.rect_stroke(back, r2, stroke, StrokeKind::Inside);
            painter.rect_filled(
                front,
                r2,
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 95),
            );
            painter.rect_stroke(front, r2, stroke, StrokeKind::Inside);
            painter.line_segment([pt(rect, 0.44, 0.60), pt(rect, 0.78, 0.60)], stroke);
            painter.circle_filled(pt(rect, 0.76, 0.60), s * 0.06, color);
        }
        Icon::Monitor => {
            let screen = sub_rect(rect, 0.10, 0.16, 0.90, 0.68);
            painter.rect_stroke(screen, r2, stroke, StrokeKind::Inside);
            painter.line_segment([pt(rect, 0.50, 0.68), pt(rect, 0.50, 0.84)], stroke);
            painter.line_segment([pt(rect, 0.32, 0.84), pt(rect, 0.68, 0.84)], stroke);
        }
        Icon::MultiMonitor => {
            let left = sub_rect(rect, 0.08, 0.22, 0.54, 0.66);
            let right = sub_rect(rect, 0.48, 0.14, 0.92, 0.60);
            painter.rect_stroke(left, r1, stroke, StrokeKind::Inside);
            painter.rect_stroke(right, r1, stroke, StrokeKind::Inside);
            painter.line_segment([pt(rect, 0.31, 0.66), pt(rect, 0.31, 0.80)], thin);
            painter.line_segment([pt(rect, 0.20, 0.80), pt(rect, 0.42, 0.80)], thin);
            painter.line_segment([pt(rect, 0.70, 0.60), pt(rect, 0.70, 0.76)], thin);
            painter.line_segment([pt(rect, 0.58, 0.76), pt(rect, 0.82, 0.76)], thin);
        }
        Icon::Broadcast => {
            let c = pt(rect, 0.50, 0.52);
            painter.circle_filled(c, s * 0.09, color);
            paint_arc(painter, c, s * 0.24, -2.35, -0.78, 8, thin);
            paint_arc(painter, c, s * 0.24, 0.78, 2.35, 8, thin);
            paint_arc(painter, c, s * 0.40, -2.35, -0.78, 10, thin);
            paint_arc(painter, c, s * 0.40, 0.78, 2.35, 10, thin);
        }
        Icon::Plug => {
            painter.line_segment([pt(rect, 0.36, 0.14), pt(rect, 0.36, 0.34)], stroke);
            painter.line_segment([pt(rect, 0.64, 0.14), pt(rect, 0.64, 0.34)], stroke);
            let body = sub_rect(rect, 0.26, 0.34, 0.74, 0.64);
            painter.rect_stroke(body, r2, stroke, StrokeKind::Inside);
            painter.line_segment([pt(rect, 0.50, 0.64), pt(rect, 0.50, 0.88)], stroke);
        }
        Icon::Folder => {
            let pts = vec![
                pt(rect, 0.10, 0.24),
                pt(rect, 0.40, 0.24),
                pt(rect, 0.48, 0.34),
                pt(rect, 0.90, 0.34),
                pt(rect, 0.90, 0.80),
                pt(rect, 0.10, 0.80),
                pt(rect, 0.10, 0.24),
            ];
            painter.add(egui::Shape::line(pts, stroke));
        }
        Icon::File | Icon::FileVideo | Icon::FileImage | Icon::FileCode | Icon::FileArchive => {
            let pts = vec![
                pt(rect, 0.20, 0.12),
                pt(rect, 0.60, 0.12),
                pt(rect, 0.80, 0.32),
                pt(rect, 0.80, 0.88),
                pt(rect, 0.20, 0.88),
                pt(rect, 0.20, 0.12),
            ];
            painter.add(egui::Shape::line(pts, stroke));
            painter.line_segment([pt(rect, 0.60, 0.12), pt(rect, 0.60, 0.32)], thin);
            painter.line_segment([pt(rect, 0.60, 0.32), pt(rect, 0.80, 0.32)], thin);
            match icon {
                Icon::FileVideo => {
                    let tri = vec![
                        pt(rect, 0.42, 0.46),
                        pt(rect, 0.64, 0.58),
                        pt(rect, 0.42, 0.70),
                        pt(rect, 0.42, 0.46),
                    ];
                    painter.add(egui::Shape::line(tri, thin));
                }
                Icon::FileImage => {
                    painter.circle_filled(pt(rect, 0.38, 0.50), s * 0.055, color);
                    let mtn = vec![
                        pt(rect, 0.28, 0.74),
                        pt(rect, 0.44, 0.58),
                        pt(rect, 0.54, 0.68),
                        pt(rect, 0.64, 0.54),
                        pt(rect, 0.74, 0.74),
                    ];
                    painter.add(egui::Shape::line(mtn, thin));
                }
                Icon::FileCode => {
                    let l = vec![
                        pt(rect, 0.42, 0.50),
                        pt(rect, 0.32, 0.60),
                        pt(rect, 0.42, 0.70),
                    ];
                    let r = vec![
                        pt(rect, 0.58, 0.50),
                        pt(rect, 0.68, 0.60),
                        pt(rect, 0.58, 0.70),
                    ];
                    painter.add(egui::Shape::line(l, thin));
                    painter.add(egui::Shape::line(r, thin));
                }
                Icon::FileArchive => {
                    for y in [0.46, 0.58, 0.70] {
                        painter.line_segment([pt(rect, 0.44, y), pt(rect, 0.56, y)], thin);
                    }
                }
                _ => {
                    painter.line_segment([pt(rect, 0.34, 0.54), pt(rect, 0.66, 0.54)], thin);
                    painter.line_segment([pt(rect, 0.34, 0.68), pt(rect, 0.58, 0.68)], thin);
                }
            }
        }
        Icon::Activity => {
            let pts = vec![
                pt(rect, 0.10, 0.52),
                pt(rect, 0.28, 0.52),
                pt(rect, 0.40, 0.22),
                pt(rect, 0.58, 0.80),
                pt(rect, 0.70, 0.52),
                pt(rect, 0.90, 0.52),
            ];
            painter.add(egui::Shape::line(pts, stroke));
        }
        Icon::Shield => {
            let pts = vec![
                pt(rect, 0.50, 0.12),
                pt(rect, 0.84, 0.24),
                pt(rect, 0.82, 0.56),
                pt(rect, 0.50, 0.88),
                pt(rect, 0.18, 0.56),
                pt(rect, 0.16, 0.24),
                pt(rect, 0.50, 0.12),
            ];
            painter.add(egui::Shape::line(pts, stroke));
        }
        Icon::Lock => {
            let body = sub_rect(rect, 0.20, 0.46, 0.80, 0.86);
            painter.rect_stroke(body, r2, stroke, StrokeKind::Inside);
            paint_arc(
                painter,
                pt(rect, 0.50, 0.46),
                s * 0.19,
                std::f32::consts::PI,
                std::f32::consts::TAU,
                10,
                stroke,
            );
            painter.circle_filled(pt(rect, 0.50, 0.65), s * 0.055, color);
        }
        Icon::Unlock => {
            let body = sub_rect(rect, 0.20, 0.46, 0.80, 0.86);
            painter.rect_stroke(body, r2, stroke, StrokeKind::Inside);
            paint_arc(
                painter,
                pt(rect, 0.50, 0.42),
                s * 0.19,
                std::f32::consts::PI,
                std::f32::consts::TAU * 0.86,
                10,
                stroke,
            );
            painter.circle_filled(pt(rect, 0.50, 0.65), s * 0.055, color);
        }
        Icon::Key => {
            painter.circle_stroke(pt(rect, 0.32, 0.50), s * 0.18, stroke);
            painter.line_segment([pt(rect, 0.50, 0.50), pt(rect, 0.88, 0.50)], stroke);
            painter.line_segment([pt(rect, 0.72, 0.50), pt(rect, 0.72, 0.66)], stroke);
            painter.line_segment([pt(rect, 0.84, 0.50), pt(rect, 0.84, 0.62)], stroke);
        }
        Icon::Users => {
            painter.circle_stroke(pt(rect, 0.38, 0.34), s * 0.14, stroke);
            paint_arc(
                painter,
                pt(rect, 0.38, 0.82),
                s * 0.24,
                std::f32::consts::PI * 1.1,
                std::f32::consts::PI * 1.9,
                10,
                stroke,
            );
            painter.circle_stroke(pt(rect, 0.68, 0.38), s * 0.11, thin);
            paint_arc(
                painter,
                pt(rect, 0.68, 0.82),
                s * 0.19,
                std::f32::consts::PI * 1.15,
                std::f32::consts::PI * 1.88,
                8,
                thin,
            );
        }
        Icon::Copy => {
            let front = sub_rect(rect, 0.34, 0.34, 0.84, 0.84);
            painter.rect_stroke(front, r1, stroke, StrokeKind::Inside);
            let back = vec![
                pt(rect, 0.34, 0.64),
                pt(rect, 0.16, 0.64),
                pt(rect, 0.16, 0.16),
                pt(rect, 0.64, 0.16),
                pt(rect, 0.64, 0.34),
            ];
            painter.add(egui::Shape::line(back, stroke));
        }
        Icon::Check => {
            let pts = vec![
                pt(rect, 0.18, 0.52),
                pt(rect, 0.42, 0.76),
                pt(rect, 0.84, 0.26),
            ];
            painter.add(egui::Shape::line(pts, stroke));
        }
        Icon::Refresh => {
            paint_arc(
                painter,
                pt(rect, 0.50, 0.50),
                s * 0.32,
                -2.5,
                1.9,
                14,
                stroke,
            );
            let arrow = vec![
                pt(rect, 0.68, 0.16),
                pt(rect, 0.82, 0.30),
                pt(rect, 0.62, 0.34),
            ];
            painter.add(egui::Shape::line(arrow, stroke));
        }
        Icon::Search => {
            painter.circle_stroke(pt(rect, 0.44, 0.44), s * 0.26, stroke);
            painter.line_segment([pt(rect, 0.64, 0.64), pt(rect, 0.86, 0.86)], stroke);
        }
        Icon::Plus => {
            painter.line_segment([pt(rect, 0.50, 0.18), pt(rect, 0.50, 0.82)], stroke);
            painter.line_segment([pt(rect, 0.18, 0.50), pt(rect, 0.82, 0.50)], stroke);
        }
        Icon::Trash => {
            painter.line_segment([pt(rect, 0.18, 0.26), pt(rect, 0.82, 0.26)], stroke);
            painter.line_segment([pt(rect, 0.38, 0.16), pt(rect, 0.62, 0.16)], stroke);
            let body = sub_rect(rect, 0.26, 0.26, 0.74, 0.84);
            painter.rect_stroke(body, r1, stroke, StrokeKind::Inside);
            painter.line_segment([pt(rect, 0.42, 0.40), pt(rect, 0.42, 0.72)], thin);
            painter.line_segment([pt(rect, 0.58, 0.40), pt(rect, 0.58, 0.72)], thin);
        }
        Icon::Edit => {
            let pts = vec![
                pt(rect, 0.18, 0.82),
                pt(rect, 0.24, 0.62),
                pt(rect, 0.68, 0.18),
                pt(rect, 0.82, 0.32),
                pt(rect, 0.38, 0.76),
                pt(rect, 0.18, 0.82),
            ];
            painter.add(egui::Shape::line(pts, stroke));
        }
        Icon::Download => {
            painter.line_segment([pt(rect, 0.50, 0.16), pt(rect, 0.50, 0.66)], stroke);
            let head = vec![
                pt(rect, 0.30, 0.48),
                pt(rect, 0.50, 0.68),
                pt(rect, 0.70, 0.48),
            ];
            painter.add(egui::Shape::line(head, stroke));
            let tray = vec![
                pt(rect, 0.18, 0.72),
                pt(rect, 0.18, 0.86),
                pt(rect, 0.82, 0.86),
                pt(rect, 0.82, 0.72),
            ];
            painter.add(egui::Shape::line(tray, stroke));
        }
        Icon::Upload => {
            painter.line_segment([pt(rect, 0.50, 0.68), pt(rect, 0.50, 0.18)], stroke);
            let head = vec![
                pt(rect, 0.30, 0.36),
                pt(rect, 0.50, 0.16),
                pt(rect, 0.70, 0.36),
            ];
            painter.add(egui::Shape::line(head, stroke));
            let tray = vec![
                pt(rect, 0.18, 0.72),
                pt(rect, 0.18, 0.86),
                pt(rect, 0.82, 0.86),
                pt(rect, 0.82, 0.72),
            ];
            painter.add(egui::Shape::line(tray, stroke));
        }
        Icon::ChevronRight => {
            let pts = vec![
                pt(rect, 0.36, 0.22),
                pt(rect, 0.66, 0.50),
                pt(rect, 0.36, 0.78),
            ];
            painter.add(egui::Shape::line(pts, stroke));
        }
        Icon::ChevronLeft => {
            let pts = vec![
                pt(rect, 0.64, 0.22),
                pt(rect, 0.34, 0.50),
                pt(rect, 0.64, 0.78),
            ];
            painter.add(egui::Shape::line(pts, stroke));
        }
        Icon::ArrowUp => {
            painter.line_segment([pt(rect, 0.50, 0.82), pt(rect, 0.50, 0.20)], stroke);
            let head = vec![
                pt(rect, 0.26, 0.44),
                pt(rect, 0.50, 0.20),
                pt(rect, 0.74, 0.44),
            ];
            painter.add(egui::Shape::line(head, stroke));
        }
        Icon::ArrowRight => {
            painter.line_segment([pt(rect, 0.18, 0.50), pt(rect, 0.80, 0.50)], stroke);
            let head = vec![
                pt(rect, 0.56, 0.26),
                pt(rect, 0.80, 0.50),
                pt(rect, 0.56, 0.74),
            ];
            painter.add(egui::Shape::line(head, stroke));
        }
        Icon::ArrowLeft => {
            painter.line_segment([pt(rect, 0.82, 0.50), pt(rect, 0.20, 0.50)], stroke);
            let head = vec![
                pt(rect, 0.44, 0.26),
                pt(rect, 0.20, 0.50),
                pt(rect, 0.44, 0.74),
            ];
            painter.add(egui::Shape::line(head, stroke));
        }
        Icon::SwapHorizontal => {
            // Top arrow pointing right
            painter.line_segment([pt(rect, 0.18, 0.34), pt(rect, 0.80, 0.34)], stroke);
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.62, 0.18),
                    pt(rect, 0.80, 0.34),
                    pt(rect, 0.62, 0.50),
                ],
                stroke,
            ));
            // Bottom arrow pointing left
            painter.line_segment([pt(rect, 0.82, 0.66), pt(rect, 0.20, 0.66)], stroke);
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.38, 0.50),
                    pt(rect, 0.20, 0.66),
                    pt(rect, 0.38, 0.82),
                ],
                stroke,
            ));
        }
        Icon::Fullscreen => {
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.16, 0.36),
                    pt(rect, 0.16, 0.16),
                    pt(rect, 0.36, 0.16),
                ],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.64, 0.16),
                    pt(rect, 0.84, 0.16),
                    pt(rect, 0.84, 0.36),
                ],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.84, 0.64),
                    pt(rect, 0.84, 0.84),
                    pt(rect, 0.64, 0.84),
                ],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.36, 0.84),
                    pt(rect, 0.16, 0.84),
                    pt(rect, 0.16, 0.64),
                ],
                stroke,
            ));
        }
        Icon::ExitFullscreen => {
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.36, 0.16),
                    pt(rect, 0.36, 0.36),
                    pt(rect, 0.16, 0.36),
                ],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.64, 0.16),
                    pt(rect, 0.64, 0.36),
                    pt(rect, 0.84, 0.36),
                ],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.64, 0.84),
                    pt(rect, 0.64, 0.64),
                    pt(rect, 0.84, 0.64),
                ],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.36, 0.84),
                    pt(rect, 0.36, 0.64),
                    pt(rect, 0.16, 0.64),
                ],
                stroke,
            ));
        }
        Icon::Pin => {
            painter.line_segment([pt(rect, 0.34, 0.20), pt(rect, 0.66, 0.20)], stroke);
            painter.line_segment([pt(rect, 0.40, 0.20), pt(rect, 0.34, 0.56)], stroke);
            painter.line_segment([pt(rect, 0.60, 0.20), pt(rect, 0.66, 0.56)], stroke);
            painter.line_segment([pt(rect, 0.24, 0.56), pt(rect, 0.76, 0.56)], stroke);
            painter.line_segment([pt(rect, 0.50, 0.56), pt(rect, 0.50, 0.86)], stroke);
        }
        Icon::Keyboard => {
            let body = sub_rect(rect, 0.10, 0.24, 0.90, 0.76);
            painter.rect_stroke(body, r2, stroke, StrokeKind::Inside);
            for x in [0.26, 0.42, 0.58, 0.74] {
                painter.circle_filled(pt(rect, x, 0.42), s * 0.04, color);
            }
            painter.line_segment([pt(rect, 0.30, 0.60), pt(rect, 0.70, 0.60)], thin);
        }
        Icon::Clipboard => {
            let board = sub_rect(rect, 0.20, 0.22, 0.80, 0.88);
            painter.rect_stroke(board, r2, stroke, StrokeKind::Inside);
            let clip = sub_rect(rect, 0.36, 0.12, 0.64, 0.28);
            painter.rect_stroke(clip, r1, thin, StrokeKind::Inside);
            painter.line_segment([pt(rect, 0.34, 0.48), pt(rect, 0.66, 0.48)], thin);
            painter.line_segment([pt(rect, 0.34, 0.66), pt(rect, 0.58, 0.66)], thin);
        }
        Icon::Sliders => {
            painter.line_segment([pt(rect, 0.14, 0.28), pt(rect, 0.86, 0.28)], thin);
            painter.line_segment([pt(rect, 0.14, 0.50), pt(rect, 0.86, 0.50)], thin);
            painter.line_segment([pt(rect, 0.14, 0.72), pt(rect, 0.86, 0.72)], thin);
            painter.circle_filled(pt(rect, 0.34, 0.28), s * 0.08, color);
            painter.circle_filled(pt(rect, 0.66, 0.50), s * 0.08, color);
            painter.circle_filled(pt(rect, 0.44, 0.72), s * 0.08, color);
        }
        Icon::Command => {
            let r = s * 0.11;
            painter.circle_stroke(pt(rect, 0.28, 0.28), r, thin);
            painter.circle_stroke(pt(rect, 0.72, 0.28), r, thin);
            painter.circle_stroke(pt(rect, 0.28, 0.72), r, thin);
            painter.circle_stroke(pt(rect, 0.72, 0.72), r, thin);
            let mid = sub_rect(rect, 0.39, 0.39, 0.61, 0.61);
            painter.rect_stroke(mid, CornerRadius::ZERO, thin, StrokeKind::Inside);
        }
        Icon::Power => {
            painter.line_segment([pt(rect, 0.50, 0.14), pt(rect, 0.50, 0.48)], stroke);
            paint_arc(
                painter,
                pt(rect, 0.50, 0.54),
                s * 0.30,
                -0.85,
                std::f32::consts::PI + 0.85,
                14,
                stroke,
            );
        }
        Icon::Globe => {
            let c = pt(rect, 0.50, 0.50);
            painter.circle_stroke(c, s * 0.36, stroke);
            painter.line_segment([pt(rect, 0.14, 0.50), pt(rect, 0.86, 0.50)], thin);
            painter.line_segment([pt(rect, 0.50, 0.14), pt(rect, 0.50, 0.86)], thin);
            paint_arc(painter, pt(rect, 0.34, 0.50), s * 0.30, -0.9, 0.9, 8, thin);
            paint_arc(
                painter,
                pt(rect, 0.66, 0.50),
                s * 0.30,
                std::f32::consts::PI - 0.9,
                std::f32::consts::PI + 0.9,
                8,
                thin,
            );
        }
        Icon::Wifi => {
            let c = pt(rect, 0.50, 0.76);
            painter.circle_filled(c, s * 0.07, color);
            paint_arc(painter, c, s * 0.22, -2.35, -0.78, 8, stroke);
            paint_arc(painter, c, s * 0.38, -2.35, -0.78, 10, stroke);
            paint_arc(painter, c, s * 0.54, -2.25, -0.88, 12, thin);
        }
        Icon::QrCode => {
            painter.rect_stroke(
                sub_rect(rect, 0.14, 0.14, 0.44, 0.44),
                r1,
                thin,
                StrokeKind::Inside,
            );
            painter.rect_stroke(
                sub_rect(rect, 0.56, 0.14, 0.86, 0.44),
                r1,
                thin,
                StrokeKind::Inside,
            );
            painter.rect_stroke(
                sub_rect(rect, 0.14, 0.56, 0.44, 0.86),
                r1,
                thin,
                StrokeKind::Inside,
            );
            painter.rect_filled(
                sub_rect(rect, 0.58, 0.58, 0.70, 0.70),
                CornerRadius::ZERO,
                color,
            );
            painter.rect_filled(
                sub_rect(rect, 0.74, 0.74, 0.86, 0.86),
                CornerRadius::ZERO,
                color,
            );
        }
        Icon::OsWindows => {
            painter.rect_filled(sub_rect(rect, 0.16, 0.16, 0.46, 0.46), r1, color);
            painter.rect_filled(sub_rect(rect, 0.54, 0.16, 0.84, 0.46), r1, color);
            painter.rect_filled(sub_rect(rect, 0.16, 0.54, 0.46, 0.84), r1, color);
            painter.rect_filled(sub_rect(rect, 0.54, 0.54, 0.84, 0.84), r1, color);
        }
        Icon::OsLinux => {
            // Minimal terminal prompt icon for Linux
            let box_r = sub_rect(rect, 0.12, 0.18, 0.88, 0.82);
            painter.rect_stroke(box_r, r2, stroke, StrokeKind::Inside);
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.28, 0.40),
                    pt(rect, 0.42, 0.52),
                    pt(rect, 0.28, 0.64),
                ],
                thin,
            ));
            painter.line_segment([pt(rect, 0.50, 0.64), pt(rect, 0.72, 0.64)], thin);
        }
        Icon::OsMac => {
            // Minimal geometric fruit/leaf silhouette
            painter.circle_stroke(pt(rect, 0.50, 0.58), s * 0.26, stroke);
            painter.line_segment([pt(rect, 0.50, 0.30), pt(rect, 0.58, 0.16)], stroke);
        }
        Icon::Phone => {
            let body = sub_rect(rect, 0.25, 0.08, 0.75, 0.92);
            painter.rect_stroke(body, r2, stroke, StrokeKind::Inside);
            painter.line_segment([pt(rect, 0.43, 0.77), pt(rect, 0.57, 0.77)], thin);
        }
        Icon::Sun => {
            let c = pt(rect, 0.50, 0.50);
            painter.circle_stroke(c, s * 0.18, stroke);
            for i in 0..8 {
                let a = (i as f32) * std::f32::consts::FRAC_PI_4;
                let p0 = Pos2::new(c.x + s * 0.28 * a.cos(), c.y + s * 0.28 * a.sin());
                let p1 = Pos2::new(c.x + s * 0.40 * a.cos(), c.y + s * 0.40 * a.sin());
                painter.line_segment([p0, p1], thin);
            }
        }
        Icon::Moon => {
            paint_arc(
                painter,
                pt(rect, 0.50, 0.50),
                s * 0.34,
                0.55,
                std::f32::consts::TAU - 1.15,
                14,
                stroke,
            );
            paint_arc(
                painter,
                pt(rect, 0.62, 0.38),
                s * 0.26,
                1.1,
                std::f32::consts::PI + 0.5,
                10,
                stroke,
            );
        }
        Icon::Star | Icon::StarFilled => {
            let c = pt(rect, 0.50, 0.52);
            let mut pts = Vec::with_capacity(11);
            for i in 0..10 {
                let r = if i % 2 == 0 { s * 0.38 } else { s * 0.17 };
                let a = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
                pts.push(Pos2::new(c.x + r * a.cos(), c.y + r * a.sin()));
            }
            if icon == Icon::StarFilled {
                painter.add(egui::Shape::convex_polygon(
                    pts.clone(),
                    color,
                    Stroke::NONE,
                ));
            }
            pts.push(pts[0]);
            painter.add(egui::Shape::line(pts, thin));
        }
        Icon::AlertTriangle => {
            let pts = vec![
                pt(rect, 0.50, 0.16),
                pt(rect, 0.88, 0.82),
                pt(rect, 0.12, 0.82),
                pt(rect, 0.50, 0.16),
            ];
            painter.add(egui::Shape::line(pts, stroke));
            painter.line_segment([pt(rect, 0.50, 0.42), pt(rect, 0.50, 0.60)], stroke);
            painter.circle_filled(pt(rect, 0.50, 0.72), s * 0.045, color);
        }
        Icon::Info => {
            painter.circle_stroke(pt(rect, 0.50, 0.50), s * 0.36, stroke);
            painter.circle_filled(pt(rect, 0.50, 0.34), s * 0.045, color);
            painter.line_segment([pt(rect, 0.50, 0.46), pt(rect, 0.50, 0.68)], stroke);
        }
        Icon::X => {
            painter.line_segment([pt(rect, 0.22, 0.22), pt(rect, 0.78, 0.78)], stroke);
            painter.line_segment([pt(rect, 0.78, 0.22), pt(rect, 0.22, 0.78)], stroke);
        }
        Icon::ExternalLink => {
            let box_pts = vec![
                pt(rect, 0.56, 0.22),
                pt(rect, 0.18, 0.22),
                pt(rect, 0.18, 0.82),
                pt(rect, 0.78, 0.82),
                pt(rect, 0.78, 0.44),
            ];
            painter.add(egui::Shape::line(box_pts, stroke));
            painter.line_segment([pt(rect, 0.46, 0.54), pt(rect, 0.84, 0.16)], stroke);
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.62, 0.16),
                    pt(rect, 0.84, 0.16),
                    pt(rect, 0.84, 0.38),
                ],
                stroke,
            ));
        }
        Icon::SidebarCollapse => {
            let box_r = sub_rect(rect, 0.12, 0.18, 0.88, 0.82);
            painter.rect_stroke(box_r, r2, stroke, StrokeKind::Inside);
            painter.line_segment([pt(rect, 0.36, 0.18), pt(rect, 0.36, 0.82)], thin);
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.66, 0.38),
                    pt(rect, 0.52, 0.50),
                    pt(rect, 0.66, 0.62),
                ],
                thin,
            ));
        }
        Icon::SidebarExpand => {
            let box_r = sub_rect(rect, 0.12, 0.18, 0.88, 0.82);
            painter.rect_stroke(box_r, r2, stroke, StrokeKind::Inside);
            painter.line_segment([pt(rect, 0.36, 0.18), pt(rect, 0.36, 0.82)], thin);
            painter.add(egui::Shape::line(
                vec![
                    pt(rect, 0.54, 0.38),
                    pt(rect, 0.68, 0.50),
                    pt(rect, 0.54, 0.62),
                ],
                thin,
            ));
        }
        Icon::Sparkles => {
            // 4-point star + small accent star
            let pts = vec![
                pt(rect, 0.46, 0.14),
                pt(rect, 0.54, 0.42),
                pt(rect, 0.82, 0.50),
                pt(rect, 0.54, 0.58),
                pt(rect, 0.46, 0.86),
                pt(rect, 0.38, 0.58),
                pt(rect, 0.10, 0.50),
                pt(rect, 0.38, 0.42),
                pt(rect, 0.46, 0.14),
            ];
            painter.add(egui::Shape::line(pts, stroke));
            painter.line_segment([pt(rect, 0.78, 0.16), pt(rect, 0.78, 0.30)], thin);
            painter.line_segment([pt(rect, 0.71, 0.23), pt(rect, 0.85, 0.23)], thin);
        }
    }
}

/// `os` is the name of an `OsKind`, in any case.
pub fn os_icon(os: &str) -> Icon {
    match os.to_ascii_lowercase().as_str() {
        "windows" => Icon::OsWindows,
        "macos" => Icon::OsMac,
        "ios" | "android" => Icon::Phone,
        "web" => Icon::Globe,
        "linux" => Icon::OsLinux,
        _ => Icon::Monitor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_icons_render_without_panic_in_headless_context() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for &icon in Icon::ALL {
                    draw_icon(ui, icon, 18.0, Color32::WHITE);
                }
            });
        });
        assert!(Icon::ALL.len() >= 40);
    }

    #[test]
    fn every_kind_of_device_has_its_icon() {
        use link_protocol::OsKind;
        for (os, icon) in [
            (OsKind::Linux, Icon::OsLinux),
            (OsKind::MacOs, Icon::OsMac),
            (OsKind::Windows, Icon::OsWindows),
            (OsKind::Ios, Icon::Phone),
            (OsKind::Android, Icon::Phone),
            (OsKind::Web, Icon::Globe),
            (OsKind::Other, Icon::Monitor),
        ] {
            assert_eq!(os_icon(&format!("{os:?}")), icon);
        }
    }
}
