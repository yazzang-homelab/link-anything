use egui::{Align2, Color32, Context, CornerRadius, FontId, Id, Key, Order, RichText, Stroke};
use link_protocol::DisplayInfo;

use crate::config::RecentHostEntry;

use super::icons::{draw_icon, os_icon, Icon};
use super::peers::DiscoveredPeer;
use super::theme::{self, semibold_family, ThemePalette};
use super::ActiveTab;

#[derive(Debug, Default)]
pub struct CommandPaletteState {
    pub open: bool,
    pub query: String,
    pub selected_idx: usize,
    pub focus_input: bool,
}

#[derive(Debug, Clone)]
pub enum PaletteAction {
    SwitchTab(ActiveTab),
    ToggleHost,
    ToggleTheme,
    RefreshPeers,
    ConnectUrl { url: String, name: String },
    SelectDisplay(String),
    ToggleFullscreen,
    RefreshDoctor,
}

#[derive(Debug, Clone)]
pub struct PaletteItem {
    pub icon: Icon,
    pub title: String,
    pub subtitle: String,
    pub category: &'static str,
    pub action: PaletteAction,
}

pub fn fuzzy_match_score(query: &str, candidate: &str) -> Option<i32> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Some(100);
    }
    let c = candidate.to_ascii_lowercase();
    if c == q {
        return Some(1000);
    }
    if c.starts_with(&q) {
        return Some(600);
    }
    if let Some(pos) = c.find(&q) {
        return Some(400 - pos as i32);
    }
    // Subsequence match
    let mut score = 0i32;
    let mut c_chars = c.chars().enumerate();
    let mut last_match = 0usize;
    for qc in q.chars() {
        let mut found = false;
        for (idx, cc) in c_chars.by_ref() {
            if cc == qc {
                score += if idx == last_match + 1 { 15 } else { 5 };
                last_match = idx;
                found = true;
                break;
            }
        }
        if !found {
            return None;
        }
    }
    Some(score)
}

pub fn build_palette_items(
    host_running: bool,
    is_streaming: bool,
    peers: &[DiscoveredPeer],
    recent_hosts: &[RecentHostEntry],
    displays: &[DisplayInfo],
) -> Vec<PaletteItem> {
    let mut items = vec![
        PaletteItem {
            icon: Icon::Broadcast,
            title: "호스트 미션 컨트롤".into(),
            subtitle: "호스트 탭으로 이동".into(),
            category: "탐색",
            action: PaletteAction::SwitchTab(ActiveTab::Host),
        },
        PaletteItem {
            icon: Icon::Plug,
            title: "원격 접속 / 기기 허브".into(),
            subtitle: "접속 탭으로 이동".into(),
            category: "탐색",
            action: PaletteAction::SwitchTab(ActiveTab::Connect),
        },
        PaletteItem {
            icon: Icon::Folder,
            title: "원격 파일 탐색기".into(),
            subtitle: "파일 탭으로 이동".into(),
            category: "탐색",
            action: PaletteAction::SwitchTab(ActiveTab::Files),
        },
        PaletteItem {
            icon: Icon::Activity,
            title: "시스템 준비도 진단 (Doctor)".into(),
            subtitle: "진단 탭으로 이동".into(),
            category: "탐색",
            action: PaletteAction::SwitchTab(ActiveTab::Doctor),
        },
        PaletteItem {
            icon: Icon::Power,
            title: if host_running {
                "호스트 서버 중지".into()
            } else {
                "호스트 서버 시작".into()
            },
            subtitle: "로컬 원격 호스트 데몬 토글".into(),
            category: "빠른 작업",
            action: PaletteAction::ToggleHost,
        },
        PaletteItem {
            icon: Icon::Sparkles,
            title: "테마 전환 (Obsidian Dark / Studio Light)".into(),
            subtitle: "UI 컬러 테마 변경".into(),
            category: "빠른 작업",
            action: PaletteAction::ToggleTheme,
        },
        PaletteItem {
            icon: Icon::Refresh,
            title: "주변 기기 다시 검색".into(),
            subtitle: "mDNS · Tailscale 피어 스캔".into(),
            category: "빠른 작업",
            action: PaletteAction::RefreshPeers,
        },
        PaletteItem {
            icon: Icon::Activity,
            title: "시스템 진단 다시 실행".into(),
            subtitle: "캡처 · 인코더 · 네트워크 재점검".into(),
            category: "빠른 작업",
            action: PaletteAction::RefreshDoctor,
        },
    ];

    if is_streaming {
        items.push(PaletteItem {
            icon: Icon::Fullscreen,
            title: "전체화면 토글 (F11)".into(),
            subtitle: "원격 뷰포트 전체화면 전환".into(),
            category: "뷰포트",
            action: PaletteAction::ToggleFullscreen,
        });

        for (i, d) in displays.iter().enumerate() {
            items.push(PaletteItem {
                icon: Icon::Monitor,
                title: format!("모니터 {} · {}", i + 1, d.name),
                subtitle: format!("{}×{} 디스플레이로 전환", d.width, d.height),
                category: "디스플레이",
                action: PaletteAction::SelectDisplay(d.id.clone()),
            });
        }
    }

    for r in recent_hosts {
        items.push(PaletteItem {
            icon: if r.pinned {
                Icon::StarFilled
            } else {
                os_icon(&r.os)
            },
            title: r.name.clone(),
            subtitle: format!("최근 접속 · {}", r.url),
            category: "최근 호스트",
            action: PaletteAction::ConnectUrl {
                url: r.url.clone(),
                name: r.name.clone(),
            },
        });
    }

    for p in peers {
        let src_label = match p.source {
            super::peers::PeerSource::LanMdns => "LAN",
            super::peers::PeerSource::Tailscale => "Tailscale",
        };
        let url = p.url();
        items.push(PaletteItem {
            icon: os_icon(&format!("{:?}", p.os)),
            title: p.name.clone(),
            subtitle: format!("{src_label} · {url}"),
            category: "발견된 기기",
            action: PaletteAction::ConnectUrl {
                url,
                name: p.name.clone(),
            },
        });
    }

    items
}

pub fn filter_palette_items(items: Vec<PaletteItem>, query: &str) -> Vec<PaletteItem> {
    let mut scored: Vec<(i32, PaletteItem)> = items
        .into_iter()
        .filter_map(|item| {
            let haystack = format!("{} {} {}", item.title, item.subtitle, item.category);
            fuzzy_match_score(query, &haystack).map(|s| (s, item))
        })
        .collect();
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
    scored.into_iter().take(12).map(|(_, it)| it).collect()
}

#[allow(clippy::too_many_arguments)]
pub fn render_command_palette(
    ctx: &Context,
    pal: &ThemePalette,
    state: &mut CommandPaletteState,
    allow_shortcut: bool,
    host_running: bool,
    is_streaming: bool,
    peers: &[DiscoveredPeer],
    recent_hosts: &[RecentHostEntry],
    displays: &[DisplayInfo],
) -> Option<PaletteAction> {
    if allow_shortcut {
        let ctrl_k = ctx.input(|i| {
            i.key_pressed(Key::K) && (i.modifiers.ctrl || i.modifiers.command) && !i.modifiers.alt
        });
        if ctrl_k {
            state.open = !state.open;
            if state.open {
                state.query.clear();
                state.selected_idx = 0;
                state.focus_input = true;
            }
        }
    }

    if !state.open {
        return None;
    }

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.open = false;
        return None;
    }

    let all_items = build_palette_items(host_running, is_streaming, peers, recent_hosts, displays);
    let filtered = filter_palette_items(all_items, &state.query);
    if !filtered.is_empty() && state.selected_idx >= filtered.len() {
        state.selected_idx = filtered.len() - 1;
    }

    let mut chosen: Option<PaletteAction> = None;

    if ctx.input(|i| i.key_pressed(Key::ArrowDown)) && !filtered.is_empty() {
        state.selected_idx = (state.selected_idx + 1) % filtered.len();
    }
    if ctx.input(|i| i.key_pressed(Key::ArrowUp)) && !filtered.is_empty() {
        state.selected_idx = if state.selected_idx == 0 {
            filtered.len() - 1
        } else {
            state.selected_idx - 1
        };
    }
    if ctx.input(|i| i.key_pressed(Key::Enter)) {
        if let Some(item) = filtered.get(state.selected_idx) {
            chosen = Some(item.action.clone());
            state.open = false;
        }
    }

    // Dim backdrop
    let screen = ctx.screen_rect();
    let backdrop = egui::Area::new(Id::new("cmd_palette_backdrop"))
        .fixed_pos(screen.min)
        .order(Order::Foreground)
        .show(ctx, |ui| {
            let resp = ui.allocate_response(screen.size(), egui::Sense::click());
            ui.painter().rect_filled(
                screen,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, 120),
            );
            if resp.clicked() {
                state.open = false;
            }
        });
    let _ = backdrop;

    egui::Area::new(Id::new("cmd_palette_modal"))
        .anchor(Align2::CENTER_TOP, egui::vec2(0.0, 96.0))
        .order(Order::Foreground)
        .show(ctx, |ui| {
            ui.set_width(520.0_f32.min(screen.width() - 32.0));
            theme::popover_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    draw_icon(ui, Icon::Search, 18.0, pal.accent_indigo);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut state.query)
                            .hint_text("명령, 탭, 호스트, 모니터 검색…")
                            .frame(false)
                            .desired_width(f32::INFINITY),
                    );
                    if state.focus_input {
                        resp.request_focus();
                        state.focus_input = false;
                    }
                    ui.label(
                        RichText::new("ESC")
                            .small()
                            .monospace()
                            .color(pal.text_muted),
                    );
                });

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                if filtered.is_empty() {
                    ui.label(
                        RichText::new("일치하는 명령이나 기기가 없습니다.").color(pal.text_muted),
                    );
                } else {
                    for (idx, item) in filtered.iter().enumerate() {
                        let selected = idx == state.selected_idx;
                        let fill = if selected {
                            Color32::from_rgba_unmultiplied(
                                pal.accent_indigo.r(),
                                pal.accent_indigo.g(),
                                pal.accent_indigo.b(),
                                56,
                            )
                        } else {
                            Color32::TRANSPARENT
                        };
                        let row = egui::Frame::new()
                            .fill(fill)
                            .stroke(if selected {
                                Stroke::new(1.0_f32, pal.accent_indigo)
                            } else {
                                Stroke::NONE
                            })
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    draw_icon(
                                        ui,
                                        item.icon,
                                        16.0,
                                        if selected {
                                            pal.accent_cyan
                                        } else {
                                            pal.text_secondary
                                        },
                                    );
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.label(
                                            RichText::new(&item.title)
                                                .font(FontId::new(13.0, semibold_family()))
                                                .color(pal.text_primary),
                                        );
                                        ui.label(
                                            RichText::new(&item.subtitle)
                                                .size(11.0)
                                                .color(pal.text_muted),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(item.category)
                                                    .size(10.5)
                                                    .color(pal.text_muted),
                                            );
                                        },
                                    );
                                });
                            });
                        let resp = ui.interact(
                            row.response.rect,
                            ui.id().with(("palette_row", idx)),
                            egui::Sense::click(),
                        );
                        if resp.hovered() {
                            state.selected_idx = idx;
                        }
                        if resp.clicked() {
                            chosen = Some(item.action.clone());
                            state.open = false;
                        }
                    }
                }
            });
        });

    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_match_ranks_exact_and_prefix_above_subsequence() {
        let exact = fuzzy_match_score("doctor", "doctor").unwrap();
        let prefix = fuzzy_match_score("doc", "doctor").unwrap();
        let subseq = fuzzy_match_score("dtr", "doctor").unwrap();
        assert!(exact > prefix);
        assert!(prefix > subseq);
        assert!(fuzzy_match_score("xyz", "doctor").is_none());
    }

    #[test]
    fn palette_filters_tabs_and_peers() {
        let items = build_palette_items(false, false, &[], &[], &[]);
        let hits = filter_palette_items(items, "Doctor");
        assert!(!hits.is_empty());
        assert!(hits[0].title.contains("Doctor"));
    }
}
