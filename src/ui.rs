//! Layout-driven UI. All dimensions are logical points; eframe owns the
//! monitor scale, font atlas resolution, hit testing and physical surface.
use crate::controller::{CheckState, Cmd, Controller, Status, UpdateState};
use crate::diagnostics::DisconnectReport;
use crate::draw::{self, Icon};
use crate::theme;
use egui::{vec2, Align2, Color32, FontFamily, FontId, Pos2, RichText, Sense, Stroke};
use std::time::{Duration, Instant};

pub struct App {
    ctrl: Controller,
    status: Status,
    dismissed_error: Option<String>,
    dismissed_autostart_error: Option<String>,
    disconnect_report: Option<DisconnectReport>,
    disconnect_seen: Option<Instant>,
    game_last_seen: Option<Instant>,
    #[cfg(windows)]
    connectivity: crate::diagnostics::Monitor,
    #[cfg(not(windows))]
    shot_requested: bool,
    #[cfg(windows)]
    was_visible: bool,
}

/// Button styles, from the one thing to do to the way out of an error.
#[derive(Clone, Copy)]
enum Tone {
    Primary,
    Quiet,
    Danger,
}

impl App {
    pub fn new(ctrl: Controller) -> Self {
        Self {
            ctrl,
            status: Status::default(),
            dismissed_error: None,
            dismissed_autostart_error: None,
            disconnect_report: None,
            disconnect_seen: None,
            game_last_seen: None,
            #[cfg(all(windows, not(test)))]
            connectivity: crate::diagnostics::Monitor::start(),
            #[cfg(all(windows, test))]
            connectivity: crate::diagnostics::Monitor::default(),
            #[cfg(not(windows))]
            shot_requested: false,
            #[cfg(windows)]
            was_visible: false,
        }
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        self.capture_disconnect_signal();
        let pal = theme::palette(ui.ctx());
        draw::flat_rect(ui.painter(), ui.max_rect(), pal.bg);
        ui.spacing_mut().item_spacing = vec2(12.0, 8.0);
        // Reserve scrollbar space so it cannot intercept clicks on controls
        // underneath, especially on tiny high-DPI viewports.
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        // Very high scaling on a small display can leave fewer than 300
        // logical points. Keep controls usable by scrolling horizontally
        // only in that case, instead of forcing a window wider than the screen.
        let narrow = ui.available_width() < 300.0;
        let mut scroll = egui::ScrollArea::new([narrow, true]);
        if !narrow {
            // Disabling an axis alone retains its previous offset for one
            // frame. Clear it immediately when returning to a normal width.
            scroll = scroll.horizontal_scroll_offset(0.0);
        }
        scroll
            .id_salt("dashboard")
            .min_scrolled_width(0.0)
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(300.0));
                egui::Frame::new().inner_margin(16).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let header = vec2(ui.available_width(), 24.0);
                    let centered = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(header, centered, |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let (logo, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                        draw::brand_mark(ui.painter(), logo, pal.accent_a, pal.accent_b, pal.text);
                        ui.label(
                            RichText::new("AION STABILIZER")
                                .size(12.5)
                                .family(FontFamily::Name("sb".into()))
                                .extra_letter_spacing(1.5)
                                .color(pal.text),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                                        .size(12.0)
                                        .color(pal.dim),
                                )
                                .halign(egui::Align::Min),
                            );
                        });
                    });
                    ui.add_space(4.0);
                    // Wider windows use the extra space, while narrow windows
                    // stack the cards. Text wraps at the actual available width.
                    if ui.available_width() >= 760.0 {
                        ui.columns(2, |cols| {
                            let bottom = self.hero(&mut cols[0]);
                            self.settings(&mut cols[1], Some(bottom));
                        });
                    } else {
                        self.hero(ui);
                        ui.add_space(4.0);
                        self.settings(ui, None);
                    }
                    self.notices(ui);
                    ui.add_space(4.0);
                    ui.vertical_centered(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new("Closing or minimizing keeps the app in the tray.")
                                    .size(11.5)
                                    .color(pal.dim),
                            )
                            .halign(egui::Align::Min),
                        );
                    });
                });
                // egui tracks keyboard focus independently of scrolling.
                // Reveal a newly focused control, including controls reached
                // by Tab while they were below or beside the viewport.
                if let Some(id) = ui.ctx().memory(|m| m.focused()) {
                    if let Some(response) = ui.ctx().read_response(id) {
                        if response.gained_focus() {
                            response.scroll_to_me(None);
                        }
                    }
                }
            });
    }

    /// An engine error the user has not dismissed yet.
    fn engine_error(&self) -> Option<&String> {
        self.status
            .error
            .as_ref()
            .filter(|error| Some(*error) != self.dismissed_error.as_ref())
    }

    /// Everything that asks for a decision: errors, updates and the
    /// post-update rollback. Absent in normal use.
    fn notices(&mut self, ui: &mut egui::Ui) {
        let pal = theme::palette(ui.ctx());
        let error = self
            .engine_error()
            .map(|error| (error.clone(), true))
            .or_else(|| {
                self.status
                    .autostart_error
                    .as_ref()
                    .filter(|error| Some(*error) != self.dismissed_autostart_error.as_ref())
                    .map(|error| (error.clone(), false))
            });
        if let Some((error, engine_details)) = error {
            Self::notice(ui, true, |ui| {
                ui.label(Self::strong(&error, pal.danger));
                if engine_details {
                    ui.label(
                        RichText::new("Engine details are saved in engine.log beside the app.")
                            .size(12.0),
                    );
                }
                if Self::button(ui, "Dismiss", Tone::Danger).clicked() {
                    if engine_details {
                        self.dismissed_error = Some(error);
                    } else {
                        self.dismissed_autostart_error = Some(error);
                    }
                }
            });
        }
        if let Some(update) = self.status.update.clone() {
            let failed = matches!(update.state, UpdateState::Failed(_));
            Self::notice(ui, failed, |ui| match update.state {
                UpdateState::Available => {
                    let title = format!("Version {} is available.", update.version);
                    if Self::ask(ui, &title, &[("Install update", Tone::Primary)]).is_some() {
                        self.ctrl.send(Cmd::ApplyUpdate);
                    }
                }
                UpdateState::Downloading(percent) => {
                    let title = format!("Downloading update… {percent}%");
                    ui.label(Self::strong(&title, pal.text));
                    let (bar, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
                    let mut done = bar;
                    done.set_width(bar.width() * f32::from(percent.min(100)) / 100.0);
                    ui.painter().rect_filled(bar, 2, pal.off_a);
                    ui.painter().rect_filled(done, 2, pal.accent_text);
                }
                UpdateState::Verifying => {
                    ui.label(Self::strong("Verifying update…", pal.text));
                }
                UpdateState::Installing => {
                    ui.label(Self::strong(
                        "Installing update. The app will restart.",
                        pal.text,
                    ));
                }
                UpdateState::Failed(error) => {
                    ui.label(Self::strong(&format!("Update failed: {error}"), pal.danger));
                    if Self::button(ui, "Retry update", Tone::Primary).clicked() {
                        self.ctrl.send(Cmd::ApplyUpdate);
                    }
                }
            });
        }
        // One-time offer on the first launch after a successful update: put
        // the parked previous exe back if this one misbehaves. Dismissal
        // deletes the parked copy.
        if self.status.rollback_offer {
            Self::notice(ui, false, |ui| {
                let title = concat!("Updated to v", env!("CARGO_PKG_VERSION"), ".");
                match Self::ask(
                    ui,
                    title,
                    &[("Roll back", Tone::Quiet), ("Dismiss", Tone::Quiet)],
                ) {
                    Some(0) => self.ctrl.send(Cmd::Rollback),
                    Some(_) => self.ctrl.send(Cmd::DismissRollback),
                    None => {}
                }
            });
        }
    }

    fn card(ui: &mut egui::Ui, margin: egui::Margin, contents: impl FnOnce(&mut egui::Ui)) {
        let pal = theme::palette(ui.ctx());
        Self::panel(ui, pal.card, pal.card_border, margin, contents);
    }

    /// A card that asks for a decision; errors get the danger tint.
    fn notice(ui: &mut egui::Ui, danger: bool, contents: impl FnOnce(&mut egui::Ui)) {
        let pal = theme::palette(ui.ctx());
        let (fill, border) = if danger {
            (pal.danger_bg, draw::lerp(pal.bg, pal.danger, 0.35))
        } else {
            (pal.card, draw::lerp(pal.bg, pal.accent_a, 0.55))
        };
        ui.add_space(4.0);
        Self::panel(ui, fill, border, egui::Margin::symmetric(16, 12), contents);
    }

    fn panel(
        ui: &mut egui::Ui,
        fill: Color32,
        border: Color32,
        margin: egui::Margin,
        contents: impl FnOnce(&mut egui::Ui),
    ) {
        let background = [(); 3].map(|()| ui.painter().add(egui::Shape::Noop));
        let rect = egui::Frame::new()
            .stroke(Stroke::new(CARD_BORDER, Color32::TRANSPARENT))
            .inner_margin(margin)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // The two-column layout justifies its children; cards do not.
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), contents);
            })
            .response
            .rect;
        if ui.is_rect_visible(rect) {
            let border = Stroke::new(CARD_BORDER, border);
            let inside = egui::StrokeKind::Inside;
            let shape = egui::epaint::RectShape::new(rect, 16, fill, border, inside);
            draw::panel(ui.painter(), background, shape);
        }
    }

    /// Hairline in the card border color, `indent` points in from the left.
    fn hairline(ui: &mut egui::Ui, indent: f32) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        draw::hairline(
            ui.painter(),
            egui::Rangef::new(rect.left() + indent, rect.right()),
            rect.center().y,
            theme::palette(ui.ctx()).card_border,
        );
    }

    /// Medium-weight text for row titles and the first line of a notice.
    fn strong(text: &str, color: Color32) -> RichText {
        RichText::new(text)
            .size(13.5)
            .family(FontFamily::Name("md".into()))
            .color(color)
    }

    /// A statement with its actions at the right edge of the same line, or
    /// underneath when they do not fit. Returns the clicked action.
    fn ask(ui: &mut egui::Ui, title: &str, actions: &[(&str, Tone)]) -> Option<usize> {
        const GAP: f32 = 8.0;
        let pal = theme::palette(ui.ctx());
        let width = |text: &str, size| {
            let font = FontId::new(size, FontFamily::Name("md".into()));
            ui.painter()
                .layout_no_wrap(text.to_owned(), font, pal.text)
                .size()
                .x
        };
        let title_width = width(title, 13.5);
        let padding = 2.0 * ui.spacing().button_padding.x;
        let actions_width = actions
            .iter()
            .map(|(text, _)| width(text, 12.5) + padding + GAP)
            .sum::<f32>();
        let spare = ui.available_width() - title_width - actions_width - 1.0;
        let mut clicked = None;
        let mut buttons = |ui: &mut egui::Ui| {
            for (i, &(text, tone)) in actions.iter().enumerate() {
                if Self::button(ui, text, tone).clicked() {
                    clicked = Some(i);
                }
            }
        };
        if spare < 0.0 {
            ui.label(Self::strong(title, pal.text));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            if spare >= 0.0 {
                ui.label(Self::strong(title, pal.text));
                ui.add_space(spare);
            }
            buttons(ui);
        });
        clicked
    }

    fn button(ui: &mut egui::Ui, text: &str, tone: Tone) -> egui::Response {
        let pal = theme::palette(ui.ctx());
        let (color, fill) = match tone {
            Tone::Primary => (Color32::WHITE, Some(pal.accent_a)),
            Tone::Quiet => (pal.accent_text, None),
            Tone::Danger => (pal.danger, Some(pal.danger.gamma_multiply(0.12))),
        };
        let mut button = egui::Button::new(Self::strong(text, color).size(12.5));
        if let Some(fill) = fill {
            button = button
                .fill(fill)
                .stroke(Stroke::new(1.0, color.gamma_multiply(0.3)));
        }
        let response = ui.add(button);
        if response.has_focus() {
            Self::focus_ring(ui, response.rect.expand(3.0), 13);
        }
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    fn focus_ring(ui: &egui::Ui, rect: egui::Rect, radius: u8) {
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.5, theme::palette(ui.ctx()).accent_text),
            egui::StrokeKind::Inside,
        );
    }

    /// Status pills, centered under the ring. They share a line when they
    /// fit and stack when they do not.
    fn chips(ui: &mut egui::Ui, chips: &[(Option<Icon>, &str, Color32)]) {
        const HEIGHT: f32 = 26.0;
        const PAD: f32 = 11.0;
        const ICON: f32 = 13.0;
        const GAP: f32 = 6.0;
        let pal = theme::palette(ui.ctx());
        let laid_out: Vec<_> = chips
            .iter()
            .map(|&(icon, text, color)| {
                let font = FontId::new(11.5, FontFamily::Name("md".into()));
                let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
                let lead = if icon.is_some() { ICON + GAP } else { 0.0 };
                (
                    icon,
                    color,
                    lead,
                    2.0 * PAD + lead + galley.size().x,
                    galley,
                )
            })
            .collect();
        let total = laid_out.iter().map(|chip| chip.3 + GAP).sum::<f32>() - GAP;
        let one_line = total <= ui.available_width();
        let mut line = egui::Rect::NOTHING;
        let mut x = 0.0;
        for (i, (icon, color, lead, width, galley)) in laid_out.into_iter().enumerate() {
            if i == 0 || !one_line {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
                let label = if one_line {
                    chips
                        .iter()
                        .map(|chip| chip.1)
                        .collect::<Vec<_>>()
                        .join(", ")
                } else {
                    chips[i].1.to_owned()
                };
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Label, true, label.as_str())
                });
                line = rect;
                x = rect.center().x - if one_line { total } else { width } / 2.0;
            }
            let pill = egui::Rect::from_min_size(Pos2::new(x, line.top()), vec2(width, HEIGHT));
            let painter = ui.painter();
            painter.rect_filled(pill, 13, draw::lerp(pal.card, color, 0.12));
            if let Some(icon) = icon {
                draw::icon(
                    painter,
                    icon,
                    egui::Rect::from_center_size(
                        pill.left_center() + vec2(PAD + ICON / 2.0, 0.0),
                        vec2(ICON, ICON),
                    ),
                    color,
                );
            }
            painter.galley(
                Pos2::new(
                    pill.left() + PAD + lead,
                    pill.center().y - galley.size().y / 2.0,
                ),
                galley,
                color,
            );
            x += width + GAP;
        }
    }

    /// Returns where the card ends while the disconnect report is closed.
    fn hero(&mut self, ui: &mut egui::Ui) -> f32 {
        /// Outer radius and band width of the power ring.
        const RING: f32 = 56.0;
        const BAND: f32 = 7.0;
        const MARGIN: f32 = 16.0;

        const BOTTOM: i8 = 4;

        let margin = egui::Margin {
            left: MARGIN as i8,
            right: MARGIN as i8,
            top: MARGIN as i8,
            bottom: BOTTOM,
        };
        let mut bottom = 0.0;
        Self::card(ui, margin, |ui| {
            let running = self.status.running;
            let busy = self.status.update.as_ref().is_some_and(|u| {
                matches!(
                    u.state,
                    UpdateState::Downloading(_) | UpdateState::Verifying | UpdateState::Installing
                )
            });
            let pal = theme::palette(ui.ctx());
            let label = if running {
                "Stop engine"
            } else {
                "Start engine"
            };
            let response = ui
                .add_enabled_ui(!busy, |ui| {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 184.0), Sense::click());
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
                    });
                    let center = Pos2::new(rect.center().x, rect.top() + 63.0);
                    // Disabled is drawn in gray, not faded: the power icon's
                    // overlapping strokes would show through each other.
                    let mut painter = ui.painter().clone();
                    painter.set_opacity(1.0);
                    let lit = response.hovered() || response.has_focus();
                    let (low, high) = if busy {
                        (pal.off_a, pal.off_a)
                    } else if running {
                        (pal.on_a, pal.on_b)
                    } else {
                        (pal.accent_a, pal.accent_b)
                    };
                    let outer = if response.is_pointer_button_down_on() {
                        RING - 2.0
                    } else {
                        RING
                    };
                    // Static halo in native-resolution vectors, mixed with the
                    // card color up front so the CPU only fills. No idle pulse
                    // or animation loop.
                    if !busy {
                        let dark = ui.ctx().theme() == egui::Theme::Dark;
                        let halo = match (running, lit) {
                            (true, true) => 0.62,
                            (true, false) => 0.48,
                            (false, true) => 0.42,
                            (false, false) => 0.22,
                        };
                        let halo = if dark { halo } else { halo * 0.7 };
                        // Ends right at the card border above the ring.
                        let (from, to) = (outer - 1.0, outer + 22.0);
                        draw::glow(&painter, center, from, to, |height, light| {
                            draw::lerp(pal.card, draw::lerp(low, high, height), halo * light)
                        });
                    }
                    // Disc first: the ring's inner coverage fringe blends into
                    // it, and the opaque band hides the disc's own edge.
                    draw::disc(
                        &painter,
                        center,
                        outer - BAND * 0.5,
                        if running && !busy {
                            draw::lerp(pal.on_a, pal.card, 0.86)
                        } else {
                            draw::lerp(pal.card, pal.bg, 0.45)
                        },
                    );
                    draw::gradient_ring(&painter, center, outer - BAND, outer, low, high);
                    draw::icon(
                        &painter,
                        Icon::Power,
                        egui::Rect::from_center_size(center, vec2(50.0, 50.0)),
                        if busy {
                            pal.off_a
                        } else if running {
                            pal.on_b
                        } else {
                            pal.text
                        },
                    );
                    painter.text(
                        Pos2::new(rect.center().x, rect.top() + 144.0),
                        Align2::CENTER_CENTER,
                        if running { "Running" } else { "Stopped" },
                        FontId::new(23.0, FontFamily::Name("sb".into())),
                        if running { pal.on_b } else { pal.text },
                    );
                    painter.text(
                        Pos2::new(rect.center().x, rect.top() + 168.0),
                        Align2::CENTER_CENTER,
                        label,
                        FontId::new(13.0, FontFamily::Name("md".into())),
                        if busy {
                            pal.dim
                        } else if response.hovered() {
                            pal.text
                        } else {
                            pal.accent_text
                        },
                    );
                    if response.has_focus() {
                        painter.circle_stroke(
                            center,
                            outer + 5.0,
                            Stroke::new(1.8, pal.accent_text),
                        );
                    }
                    response.on_hover_cursor(egui::CursorIcon::PointingHand)
                })
                .inner;
            if response.clicked() {
                self.ctrl.send(if running {
                    Cmd::Stop { manual: true }
                } else {
                    Cmd::Start { auto: false }
                });
            }
            ui.add_space(4.0);
            let game = if !self.status.watch {
                (Some(Icon::Game), "Detection off", pal.dim)
            } else if self.status.game_present {
                (Some(Icon::Game), "Aion detected", pal.on_b)
            } else {
                (Some(Icon::Game), "Waiting for Aion", pal.dim)
            };
            if self.engine_error().is_some() {
                // The message itself can sit below the fold.
                Self::chips(ui, &[game, (None, "Problem, see below", pal.danger)]);
            } else if self.status.auto_started && running {
                Self::chips(ui, &[game, (None, "Auto-started", pal.accent_text)]);
            } else {
                Self::chips(ui, &[game]);
            }
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            Self::hairline(ui, 0.0);
            bottom = self.disconnect_report(ui) + f32::from(BOTTOM) + CARD_BORDER;
        });
        bottom
    }

    /// Auto-capture a disconnect report when observations fire while the
    /// game is (or just was) running: an unexpected engine exit, or a
    /// connected -> disconnected internet transition. Each new signal
    /// refreshes the report at the signal's own instant, so delayed or
    /// hidden-window frames still reconstruct the right timeline.
    fn capture_disconnect_signal(&mut self) {
        /// A signal counts as a game disconnect when Aion was seen within
        /// this window - covers a game crash arriving in the same poll.
        const GAME_RECENT: Duration = Duration::from_secs(90);

        #[cfg(windows)]
        let connectivity = self.connectivity.snapshot();
        #[cfg(not(windows))]
        let connectivity = crate::diagnostics::Connectivity::default();

        let now = Instant::now();
        if self.status.game_present {
            self.game_last_seen = Some(now);
        }
        let game_recent = self.status.game_present
            || self
                .game_last_seen
                .is_some_and(|t| now.duration_since(t) <= GAME_RECENT);

        let signal = [
            self.status.last_unexpected_engine_exit,
            connectivity.internet_loss_edge(),
        ]
        .into_iter()
        .flatten()
        .max();
        if let Some(at) = signal {
            if self.disconnect_seen.is_none_or(|seen| at > seen) {
                self.disconnect_seen = Some(at);
                if game_recent {
                    self.disconnect_report =
                        Some(DisconnectReport::capture(at, &self.status, connectivity));
                }
            }
        }
    }

    /// Returns the bottom of the header row, above the collapsible body.
    fn disconnect_report(&mut self, ui: &mut egui::Ui) -> f32 {
        const TITLE: &str = "Why did I disconnect?";
        let pal = theme::palette(ui.ctx());
        let small = |text: &str, color| RichText::new(text).size(12.0).color(color);
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            ui.make_persistent_id("disconnect report"),
            false,
        );
        let report = self.disconnect_report.as_ref();

        let (row, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
        let open = state.is_open();
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), open, TITLE)
        });
        let tint = if response.hovered() || open {
            pal.text
        } else {
            pal.dim
        };
        let title = ui.painter().text(
            row.left_center(),
            Align2::LEFT_CENTER,
            TITLE,
            FontId::new(12.5, FontFamily::Name("md".into())),
            tint,
        );
        if report.is_some_and(|report| report.has_warning) {
            // Something was observed: worth noticing without opening it.
            ui.painter()
                .circle_filled(title.right_center() + vec2(10.0, 0.5), 3.5, pal.danger);
        }
        draw::icon(
            ui.painter(),
            Icon::Chevron(state.openness(ui.ctx())),
            egui::Rect::from_center_size(row.right_center() - vec2(8.0, 0.0), vec2(16.0, 16.0)),
            tint,
        );
        if response.has_focus() {
            Self::focus_ring(ui, row.expand2(vec2(8.0, -4.0)), 8);
        }
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            state.toggle(ui);
        }

        state.show_body_unindented(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_space(4.0);
            if let Some(report) = report {
                let finding = if report.has_warning {
                    pal.danger
                } else {
                    pal.text
                };
                ui.label(Self::strong(report.finding, finding));
                ui.label(small(report.explanation, pal.dim));
                for event in &report.events {
                    // Times and descriptions form two columns; long
                    // descriptions wrap inside theirs.
                    let line = egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 42,
                            ..Default::default()
                        })
                        .show(ui, |ui| ui.label(small(event.description, pal.text)))
                        .response
                        .rect;
                    ui.painter().text(
                        line.left_top(),
                        Align2::LEFT_TOP,
                        &event.time,
                        FontId::proportional(12.0),
                        pal.dim,
                    );
                }
                if let Some(detected_at) = &report.detected_at {
                    ui.label(small(&format!("Detected at {detected_at}"), pal.dim));
                }
                ui.label(Self::strong(report.next_step, pal.text).size(12.5));
                if Self::button(ui, "Copy report", Tone::Quiet).clicked() {
                    ui.ctx().copy_text(report.copy_text());
                }
            } else {
                ui.label(small(
                    "When the app detects a disconnect it records what it observed here.",
                    pal.dim,
                ));
            }
            ui.label(small("Start the engine before opening Aion, or enable auto-start. Game detection starts once the game opens. If login fails, stop the engine and retry — a running engine does not confirm connectivity.", pal.dim));
            ui.add_space(4.0);
        });
        row.bottom()
    }

    fn setting(
        ui: &mut egui::Ui,
        icon: Icon,
        title: &str,
        subtitle: &str,
        value: &mut bool,
    ) -> bool {
        let pal = theme::palette(ui.ctx());
        let tint = value.then_some(pal.accent_text);
        let mut row = Row::show(ui, icon, title, subtitle, tint, pal.text);
        row.response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *value, title)
        });
        if row.response.clicked() {
            *value = !*value;
            row.response.mark_changed();
        }
        let track = row.control;
        let track_col = if *value { pal.accent_a } else { pal.off_a };
        let painter = ui.painter();
        painter.rect_filled(
            track,
            10,
            if row.response.hovered() {
                draw::lerp(track_col, pal.text, 0.12)
            } else {
                track_col
            },
        );
        let knob_x = if *value {
            track.right() - 10.0
        } else {
            track.left() + 10.0
        };
        painter.circle_filled(Pos2::new(knob_x, track.center().y), 7.5, Color32::WHITE);
        row.response.changed()
    }

    /// `bottom` is where the engine card beside this one ends. There is room
    /// for taller rows then, and both cards finish on the same line.
    fn settings(&mut self, ui: &mut egui::Ui, bottom: Option<f32>) {
        let margin: i8 = if bottom.is_some() { 7 } else { 5 };
        Self::card(ui, egui::Margin::symmetric(16, margin), |ui| {
            if let Some(bottom) = bottom {
                ui.spacing_mut().interact_size.y = 55.0;
                ui.set_min_height(bottom - ui.min_rect().top() - f32::from(margin) - CARD_BORDER);
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            let pal = theme::palette(ui.ctx());
            let mut watch = self.status.watch;
            if Self::setting(
                ui,
                Icon::Game,
                "Auto-start with Aion",
                "Start and stop with the game",
                &mut watch,
            ) {
                self.ctrl.send(Cmd::SetWatch(watch));
            }
            Self::hairline(ui, ROW_TEXT);
            let mut startup = self.status.startup_engine;
            if Self::setting(
                ui,
                Icon::Power,
                "Start engine on app open",
                "Turn on when this app opens",
                &mut startup,
            ) {
                self.ctrl.send(Cmd::SetStartupEngine(startup));
            }
            Self::hairline(ui, ROW_TEXT);
            let mut autostart = self.status.autostart;
            if Self::setting(
                ui,
                Icon::Window,
                "Launch with Windows",
                "Start in the tray on login",
                &mut autostart,
            ) {
                self.dismissed_autostart_error = None;
                self.ctrl.send(Cmd::SetAutostart(autostart));
            }
            Self::hairline(ui, ROW_TEXT);
            let mut auto_update = self.status.auto_update;
            if Self::setting(
                ui,
                Icon::Download,
                "Auto-update",
                "Install new versions automatically",
                &mut auto_update,
            ) {
                self.ctrl.send(Cmd::SetAutoUpdate(auto_update));
            }
            Self::hairline(ui, ROW_TEXT);
            const CHECK: &str = "Check for updates";
            let (icon, tint, status) = match self.status.check {
                CheckState::Checking => (Icon::Update, None, "Checking for updates…"),
                CheckState::UpToDate => (Icon::Check, Some(pal.on_b), "Latest version installed."),
                CheckState::Failed => (
                    Icon::Update,
                    Some(pal.danger),
                    "Update check failed. Try again.",
                ),
                CheckState::Idle => (Icon::Update, None, "Updates are checked on startup."),
            };
            let checking = matches!(self.status.check, CheckState::Checking);
            let clicked = ui
                .add_enabled_ui(!checking, |ui| {
                    // Disabled, but its status line is what one waits for.
                    ui.set_opacity(1.0);
                    let title = if checking { pal.dim } else { pal.accent_text };
                    let row = Row::show(ui, icon, CHECK, status, tint, title);
                    row.response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), CHECK)
                    });
                    row.response.clicked()
                })
                .inner;
            if clicked {
                self.ctrl.send(Cmd::CheckUpdate);
            }
        });
    }
}

const CARD_BORDER: f32 = 1.0;
/// Icon tile size and where a row's text column starts.
const ROW_TILE: f32 = 32.0;
const ROW_TEXT: f32 = ROW_TILE + 10.0;

/// One line of the settings card: icon tile, title and subtitle, and a
/// control column. The whole row is the click target.
struct Row {
    response: egui::Response,
    /// Switch-sized slot at the right edge, centered on the text block.
    control: egui::Rect,
}

impl Row {
    /// `tint` colors the tile of a row that is on; `None` keeps it neutral.
    fn show(
        ui: &mut egui::Ui,
        icon: Icon,
        title: &str,
        subtitle: &str,
        tint: Option<Color32>,
        title_color: Color32,
    ) -> Self {
        const CONTROL: egui::Vec2 = vec2(36.0, 20.0);
        const CONTROL_GAP: f32 = 8.0;
        let pal = theme::palette(ui.ctx());
        let padding = ((ui.spacing().interact_size.y - ROW_TILE) / 2.0).max(9.0);
        let background = ui.painter().add(egui::Shape::Noop);
        let row = egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(0, padding as i8))
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 0.0),
                    egui::Layout::left_to_right(egui::Align::Min),
                    |ui| {
                        // Exact columns: any stray spacing here makes each
                        // row wider than the one above it.
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let (tile, _) =
                            ui.allocate_exact_size(vec2(ROW_TILE, ROW_TILE), Sense::hover());
                        ui.add_space(ROW_TEXT - ROW_TILE);
                        let text_width = (ui.available_width() - CONTROL_GAP - CONTROL.x).max(80.0);
                        let text = ui.allocate_ui_with_layout(
                            vec2(text_width, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_min_width(text_width);
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.label(App::strong(title, title_color));
                                ui.label(RichText::new(subtitle).size(11.5).color(pal.dim));
                            },
                        );
                        ui.add_space(CONTROL_GAP);
                        let (control, _) = ui.allocate_exact_size(CONTROL, Sense::hover());
                        // Allocation order cannot center on a text column
                        // whose height is only known afterwards.
                        let y = text.response.rect.center().y;
                        let center = |rect: egui::Rect| {
                            egui::Rect::from_center_size(Pos2::new(rect.center().x, y), rect.size())
                        };
                        (center(tile), center(control))
                    },
                )
                .inner
            });
        let (tile, control) = row.inner;
        let response = ui
            .interact(
                row.response.rect,
                ui.make_persistent_id(title),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let area = response.rect.expand2(vec2(9.0, -2.0));
        if response.hovered() {
            ui.painter().set(
                background,
                egui::Shape::rect_filled(area, 11, draw::lerp(pal.card, pal.text, 0.05)),
            );
        }
        if response.has_focus() {
            App::focus_ring(ui, area, 11);
        }
        let color = tint.unwrap_or(pal.dim);
        ui.painter()
            .rect_filled(tile, 9, draw::lerp(pal.card, color, 0.13));
        draw::icon(
            ui.painter(),
            icon,
            egui::Rect::from_center_size(tile.center(), vec2(18.0, 18.0)),
            if response.hovered() && tint.is_none() {
                pal.text
            } else {
                color
            },
        );
        Self { response, control }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.status = self.ctrl.status();
        #[cfg(not(windows))]
        if std::env::var_os("AION_PREVIEW_RUNNING").is_some() {
            self.status.running = true;
            self.status.game_present = true;
            self.status.auto_started = true;
        }
        #[cfg(windows)]
        {
            let visible = crate::sys::main_window_visible();
            if visible && !self.was_visible {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            }
            self.was_visible = visible;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if ctx.input(|i| i.viewport().minimized) == Some(true) {
            // Clear winit's minimized state before hiding so tray restore
            // doesn't immediately re-hide the window on the next frame.
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        // No continuous animation, especially on software fallback. Controller
        // changes wake the UI immediately; this only detects external ShowWindow.
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
        #[cfg(not(windows))]
        if !self.shot_requested {
            if let Ok(path) = std::env::var("AION_SHOT") {
                self.shot_requested = true;
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Screenshot(
                        egui::ScreenshotCallback::new(move |image| {
                            std::fs::write(format!("{path}.raw"), image.as_raw()).unwrap();
                            std::fs::write(
                                format!("{path}.meta"),
                                format!("{} {}", image.width(), image.height()),
                            )
                            .unwrap();
                            std::process::exit(0);
                        }),
                    ));
                ui.ctx().request_repaint();
            }
        }
    }

    fn on_exit(&mut self) {
        self.ctrl.send(Cmd::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::UpdateInfo;
    use egui::{Event, Pos2, Rect, Shape, Vec2};
    use std::sync::mpsc::Receiver;

    // Standard Windows scales, custom fractional scales and stress cases.
    const SCALES: &[f32] = &[
        1.0, 1.1, 1.25, 1.37, 1.5, 1.75, 1.875, 2.0, 2.25, 2.5, 2.625, 3.0, 3.5, 4.0, 4.5, 4.75,
        5.0, 6.0, 8.0,
    ];

    /// Painted non-text output, classified for layout assertions: filled
    /// rects (cards, chips, switch tracks), stroked vector parts (icons,
    /// hairlines) and gradient meshes (rings, brand mark).
    #[derive(Clone, Copy, PartialEq)]
    enum DrawKind {
        Fill,
        Stroke,
        Mesh,
    }

    fn shape_draws(output: &egui::FullOutput) -> Vec<(Rect, DrawKind)> {
        output
            .shapes
            .iter()
            .filter_map(|clipped| {
                let bounds = clipped.shape.visual_bounding_rect();
                let kind = match &clipped.shape {
                    Shape::Rect(r) if r.fill != Color32::TRANSPARENT => DrawKind::Fill,
                    Shape::Mesh(_) => DrawKind::Mesh,
                    Shape::Text(_) => return None,
                    _ => DrawKind::Stroke,
                };
                Some((bounds, kind))
            })
            .collect()
    }

    struct Harness {
        ctx: egui::Context,
        app: App,
        commands: Receiver<Cmd>,
        time: f64,
        text: Vec<(String, Rect)>,
        draws: Vec<(Rect, DrawKind)>,
    }

    impl Harness {
        fn new() -> Self {
            let ctx = egui::Context::default();
            theme::install_fonts(&ctx);
            theme::apply(&ctx);
            let (ctrl, commands) = Controller::for_ui_test_with_commands();
            Self {
                ctx,
                app: App::new(ctrl),
                commands,
                time: 0.0,
                text: Vec::new(),
                draws: Vec::new(),
            }
        }

        fn frame(&mut self, size: Vec2, scale: f32, events: Vec<Event>) {
            self.time += 1.0 / 30.0;
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            let mut output = self.ctx.run_ui(input, |ui| self.app.show(ui));
            // No GPU in headless tests. Explicitly acknowledge texture updates.
            output.textures_delta.clear();
            assert_eq!(output.pixels_per_point, scale);
            self.text.clear();
            for clipped in &output.shapes {
                assert!(clipped.clip_rect.is_finite());
                if let Shape::Text(text) = &clipped.shape {
                    let bounds = Rect::from_min_size(text.pos, text.galley.size());
                    assert!(bounds.is_finite());
                    if bounds.intersects(clipped.clip_rect) {
                        // Below 300 points, horizontal scrolling is intentional.
                        assert!(
                            size.x < 300.0
                                || (bounds.left() >= -1.0 && bounds.right() <= size.x + 1.0),
                            "Text outside window at {size:?}, scale {scale}: {:?} {bounds:?}",
                            text.galley.text()
                        );
                        // Only click labels whose center is actually in the visible clip.
                        if clipped.clip_rect.contains(bounds.center()) {
                            self.text.push((text.galley.text().to_owned(), bounds));
                        }
                    }
                }
            }
            self.draws = shape_draws(&output);
            let meshes = self.ctx.tessellate(output.shapes, output.pixels_per_point);
            if size.x > 0.0 && size.y > 0.0 {
                assert!(!meshes.is_empty());
            }
        }

        fn rect_of(&self, label: &str) -> Option<Rect> {
            self.text
                .iter()
                .find(|(text, _)| text == label)
                .map(|(_, rect)| *rect)
        }

        fn find(&self, label: &str) -> Option<Pos2> {
            self.rect_of(label).map(|rect| rect.center())
        }

        fn click(&mut self, label: &str, size: Vec2, scale: f32) {
            let pos = self
                .find(label)
                .unwrap_or_else(|| panic!("Missing visible control: {label}"));
            self.frame(size, scale, vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.frame(
                    size,
                    scale,
                    vec![Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    }],
                );
            }
        }

        fn wheel(&mut self, size: Vec2, scale: f32, delta: Vec2) {
            self.frame(
                size,
                scale,
                vec![
                    Event::PointerMoved((size * 0.5).to_pos2()),
                    Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                        modifiers: Default::default(),
                    },
                ],
            );
            // Let wheel smoothing settle before hit testing.
            for _ in 0..8 {
                self.frame(size, scale, vec![]);
            }
        }
    }

    #[test]
    fn layout_matrix_across_native_scales_themes_and_app_states() {
        let mut h = Harness::new();
        for theme in [egui::ThemePreference::Dark, egui::ThemePreference::Light] {
            h.ctx.set_theme(theme);
            for &scale in SCALES {
                for size in [
                    vec2(300.0, 240.0),
                    vec2(300.0, 1200.0),
                    vec2(360.0, 480.0),
                    vec2(360.0, 700.0),
                    vec2(1600.0, 240.0),
                    vec2(460.0, 680.0),
                    vec2(791.0, 600.0),
                    vec2(792.0, 600.0),
                    vec2(793.0, 600.0),
                    vec2(803.0, 600.0),
                    vec2(804.0, 600.0),
                    vec2(805.0, 600.0),
                    vec2(2048.0, 1280.0),
                    vec2(1280.0, 720.0) / scale,
                    vec2(2560.0, 1600.0) / scale,
                    vec2(3840.0, 2160.0) / scale,
                    vec2(5120.0, 2880.0) / scale,
                    vec2(7680.0, 4320.0) / scale,
                ] {
                    for state in 0..4 {
                        h.app.status.running = state == 1;
                        h.app.status.game_present = state == 1;
                        h.app.status.error = (state == 2).then(|| {
                            "Driver failure: ".to_owned()
                                + &"very-long-unbroken-path-component".repeat(20)
                        });
                        h.app.status.update = (state == 3).then(|| UpdateInfo {
                            version: "999.999.999".into(),
                            zip_url: String::new(),
                            manifest_url: String::new(),
                            state: UpdateState::Failed("Network error ".repeat(40)),
                        });
                        // The post-update rollback offer stacks with any
                        // banner; state 3 exercises the worst pile-up.
                        h.app.status.rollback_offer = state == 3;
                        h.frame(size, scale, vec![]);
                    }
                }
            }
        }
    }

    #[test]
    fn disconnect_report_auto_captures_engine_exit_with_game_up() {
        let mut h = Harness::new();
        let size = vec2(360.0, 700.0);
        let scale = 2.625;
        h.app.status.watch = true;
        h.app.status.game_present = true;
        h.app.status.last_unexpected_engine_exit =
            Some(Instant::now() - Duration::from_secs(2));
        h.frame(size, scale, vec![]);
        assert!(h.find("Mark disconnect").is_none());
        h.click("Why did I disconnect?", size, scale);
        for _ in 0..8 {
            h.frame(size, scale, vec![]);
        }
        assert!(h.find("The stabilizer stopped").is_some());
        assert!(h.find("Disconnect detected · Aion detected").is_some());
        assert!(h.find("Copy report").is_some());
        assert!(h.commands.try_recv().is_err());
    }

    #[test]
    fn disconnect_report_stays_empty_without_a_recent_game_session() {
        let mut h = Harness::new();
        let size = vec2(360.0, 700.0);
        let scale = 2.625;
        h.app.status.watch = true;
        h.app.status.last_unexpected_engine_exit = Some(Instant::now());
        h.frame(size, scale, vec![]);
        h.click("Why did I disconnect?", size, scale);
        for _ in 0..8 {
            h.frame(size, scale, vec![]);
        }
        assert!(h.find("The stabilizer stopped").is_none());
        assert!(h.find("Copy report").is_none());
        assert!(h
            .find("When the app detects a disconnect it records what it observed here.")
            .is_some());
    }

    #[test]
    fn controls_remain_clickable_after_mixed_dpi_and_resize_transitions() {
        let mut h = Harness::new();
        // Deliberately alternate high/low DPI and wide/narrow windows.
        for (size, scale) in [
            (vec2(900.0, 700.0), 1.0),
            (vec2(300.0, 240.0), 5.0),
            (vec2(1200.0, 800.0), 2.25),
            (vec2(460.0, 680.0), 8.0),
            (vec2(300.0, 240.0), 1.25),
        ] {
            h.frame(size, scale, vec![]);
            h.frame(size, scale, vec![]);
            h.click("Start engine", size, scale);
            assert!(matches!(
                h.commands.try_recv(),
                Ok(Cmd::Start { auto: false })
            ));
            h.app.status.running = true;
            h.frame(size, scale, vec![]);
            h.click("Stop engine", size, scale);
            assert!(matches!(
                h.commands.try_recv(),
                Ok(Cmd::Stop { manual: true })
            ));
            h.app.status.running = false;
            assert!(h.commands.try_recv().is_err(), "One command per click");
        }
    }

    #[test]
    fn scrolling_reaches_settings_and_long_errors_at_high_dpi() {
        for &scale in SCALES {
            let mut h = Harness::new();
            let size = vec2(300.0, 240.0);
            h.app.status.error = Some("Long error message. ".repeat(30));
            h.frame(size, scale, vec![]);
            for _ in 0..24 {
                if h.find("Auto-start with Aion").is_some() {
                    break;
                }
                h.wheel(size, scale, vec2(0.0, -64.0));
            }
            h.click("Auto-start with Aion", size, scale);
            assert!(matches!(h.commands.try_recv(), Ok(Cmd::SetWatch(true))));
            for _ in 0..24 {
                if h.find("Check for updates").is_some() {
                    break;
                }
                h.wheel(size, scale, vec2(0.0, -64.0));
            }
            h.click("Check for updates", size, scale);
            assert!(matches!(h.commands.try_recv(), Ok(Cmd::CheckUpdate)));
            for _ in 0..40 {
                if h.find("Dismiss").is_some() {
                    break;
                }
                h.wheel(size, scale, vec2(0.0, -128.0));
            }
            h.click("Dismiss", size, scale);
            assert!(h.app.dismissed_error.is_some());
            // A shrinking scrollable area must not leave the UI stranded
            // beyond its new content after an error is dismissed.
            h.wheel(size, scale, vec2(0.0, 10000.0));
            assert!(h.find("Start engine").is_some());
        }
    }
    #[test]
    fn small_display_at_extreme_scale_can_scroll_to_both_sides_of_controls() {
        let mut h = Harness::new();
        // 1280x720 at 800% leaves only 160x90 logical points.
        let size = vec2(160.0, 90.0);
        h.frame(size, 8.0, vec![]);
        h.wheel(size, 8.0, vec2(-80.0, 0.0));
        let mut saw_start = false;
        for _ in 0..40 {
            if h.find("Start engine").is_some() {
                saw_start = true;
                break;
            }
            h.wheel(size, 8.0, vec2(0.0, -16.0));
        }
        assert!(
            saw_start,
            "Engine button must be reachable on a tiny viewport"
        );
        h.click("Start engine", size, 8.0);
        assert!(matches!(
            h.commands.try_recv(),
            Ok(Cmd::Start { auto: false })
        ));
        // Horizontal wheel movement must also be possible; then resize back
        // to a normal width and ensure the old offset does not strand controls.
        h.wheel(size, 8.0, vec2(-1000.0, 0.0));
        h.frame(vec2(900.0, 900.0), 1.0, vec![]);
        h.frame(vec2(900.0, 900.0), 1.0, vec![]);
        assert!(h.find("Start engine").is_some());
        h.click("Check for updates", vec2(900.0, 900.0), 1.0);
        assert!(matches!(h.commands.try_recv(), Ok(Cmd::CheckUpdate)));
    }

    #[test]
    fn disabled_controls_and_restore_after_zero_sized_viewport() {
        let mut h = Harness::new();
        let size = vec2(460.0, 680.0);
        h.app.status.update = Some(UpdateInfo {
            version: "999.0.0".into(),
            zip_url: String::new(),
            manifest_url: String::new(),
            state: UpdateState::Downloading(40),
        });
        for &scale in SCALES {
            h.frame(size, scale, vec![]);
            h.frame(size, scale, vec![]);
            h.click("Start engine", size, scale);
            assert!(
                h.commands.try_recv().is_err(),
                "Busy updater must disable engine start"
            );
        }
        h.frame(Vec2::ZERO, 5.0, vec![]);
        h.app.status.update = None;
        h.frame(size, 1.25, vec![]);
        h.frame(size, 1.25, vec![]);
        h.click("Start engine", size, 1.25);
        assert!(matches!(
            h.commands.try_recv(),
            Ok(Cmd::Start { auto: false })
        ));
    }
    #[test]
    fn keyboard_focus_scrolls_controls_into_view_at_high_scaling() {
        let mut h = Harness::new();
        let size = vec2(300.0, 240.0);
        h.frame(size, 5.0, vec![]);
        for key in [
            egui::Key::Tab,
            egui::Key::Enter,
            egui::Key::Tab,
            egui::Key::Tab,
            egui::Key::Space,
        ] {
            for pressed in [true, false] {
                h.frame(
                    size,
                    5.0,
                    vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Default::default(),
                    }],
                );
            }
            for _ in 0..8 {
                h.frame(size, 5.0, vec![]);
            }
            let focused = h
                .ctx
                .memory(|m| m.focused())
                .expect("Keyboard focus must remain on a control");
            let response = h.ctx.read_response(focused).unwrap();
            assert!(
                Rect::from_min_size(Pos2::ZERO, size).contains(response.rect.center()),
                "Focused control should scroll into view: {:?}",
                response.rect
            );
        }
        assert!(matches!(
            h.commands.try_recv(),
            Ok(Cmd::Start { auto: false })
        ));
        assert!(matches!(h.commands.try_recv(), Ok(Cmd::SetWatch(true))));
        assert!(h.commands.try_recv().is_err());
    }

    /// The settings rows: painted icon bounds, painted switch
    /// track and the full title+subtitle text block must all share one
    /// vertical center. Baseline painted the icon ~16pt high (on the
    /// title line) and the track ~4.5pt high.
    impl Harness {
        fn assert_setting_row(&self, title: &str, subtitle: &str) {
            let title_rect = self
                .rect_of(title)
                .unwrap_or_else(|| panic!("{title} not painted"));
            let sub_rect = self
                .rect_of(subtitle)
                .unwrap_or_else(|| panic!("{subtitle} not painted"));
            let block = title_rect.union(sub_rect);
            let center = block.center().y;
            // Icons are ~18pt vectors centered on the block; search a
            // little beyond the text so a misplaced icon still fails
            // instead of just looking absent.
            let band = block.expand(12.0);
            let mut icon = Rect::NOTHING;
            for &(bounds, kind) in &self.draws {
                let c = bounds.center();
                // Icons sit in the 28pt column immediately left of the
                // text; in two-column layouts the hero's vectors are
                // further left and must not be mistaken for them.
                if kind != DrawKind::Fill
                    && c.x > block.left() - 36.0
                    && c.x < block.left() - 4.0
                    && c.y > band.top()
                    && c.y < band.bottom()
                    && bounds.width() <= 24.0
                    && bounds.height() <= 24.0
                {
                    icon = icon.union(bounds);
                }
            }
            assert!(icon.is_finite(), "{title}: no painted icon");
            // The switch track is the only ~36x20 filled pill in a row.
            let mut track = Rect::NOTHING;
            for &(bounds, kind) in &self.draws {
                if kind == DrawKind::Fill
                    && (bounds.width() - 36.0).abs() <= 2.0
                    && (bounds.height() - 20.0).abs() <= 2.0
                    && bounds.center().y > band.top()
                    && bounds.center().y < band.bottom()
                {
                    track = track.union(bounds);
                }
            }
            assert!(track.is_finite(), "{title}: no painted switch track");
            assert!(
                (icon.center().y - center).abs() <= 2.0,
                "{title}: icon center {:.1} vs text center {:.1} ({icon:?} {block:?})",
                icon.center().y,
                center
            );
            assert!(
                (track.center().y - center).abs() <= 2.0,
                "{title}: switch center {:.1} vs text center {:.1} ({track:?} {block:?})",
                track.center().y,
                center
            );
        }
    }

    #[test]
    fn settings_icons_and_switches_center_on_text_blocks() {
        const ROWS: [(&str, &str); 4] = [
            ("Auto-start with Aion", "Start and stop with the game"),
            ("Start engine on app open", "Turn on when this app opens"),
            ("Launch with Windows", "Start in the tray on login"),
            ("Auto-update", "Install new versions automatically"),
        ];
        let mut h = Harness::new();
        for theme in [egui::ThemePreference::Dark, egui::ThemePreference::Light] {
            h.ctx.set_theme(theme);
            for &scale in SCALES {
                // Single column, the narrow scrolling floor and the
                // two-column layout above the 760pt breakpoint.
                for width in [300.0, 420.0, 460.0, 792.0] {
                    h.frame(vec2(width, 700.0), scale, vec![]);
                    for (title, subtitle) in ROWS {
                        h.assert_setting_row(title, subtitle);
                    }
                }
            }
        }
    }

    /// A subtitle wrapped to several lines makes the text block taller
    /// than icon and switch combined; they must still center on it.
    #[test]
    fn setting_row_alignment_holds_when_subtitle_wraps() {
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx);
        theme::apply(&ctx);
        let mut value = false;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(220.0, 400.0))),
                ..Default::default()
            },
            |ui| {
                ui.allocate_ui_with_layout(
                    vec2(140.0, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        App::setting(
                            ui,
                            Icon::Game,
                            "Wrapped",
                            "A subtitle long enough to wrap onto a second line",
                            &mut value,
                        );
                    },
                );
            },
        );
        output.textures_delta.clear();
        let mut block = Rect::NOTHING;
        let mut wrapped_subtitle = false;
        let mut icon = Rect::NOTHING;
        let mut track = Rect::NOTHING;
        let mut text_left = f32::INFINITY;
        for clipped in &output.shapes {
            if let Shape::Text(text) = &clipped.shape {
                let bounds = Rect::from_min_size(text.pos, text.galley.size());
                if matches!(text.galley.text(), "Wrapped" | "A subtitle long enough to wrap onto a second line") {
                    text_left = text_left.min(bounds.left());
                    if text.galley.text() != "Wrapped" {
                        wrapped_subtitle = bounds.height() > 20.0;
                    }
                    block = block.union(bounds);
                }
            }
        }
        assert!(wrapped_subtitle, "subtitle must actually wrap");
        for &(bounds, kind) in &shape_draws(&output) {
            let c = bounds.center();
            if kind != DrawKind::Fill
                && c.x < text_left - 4.0
                && bounds.width() <= 24.0
                && bounds.height() <= 24.0
            {
                icon = icon.union(bounds);
            }
            if kind == DrawKind::Fill
                && (bounds.width() - 36.0).abs() <= 2.0
                && (bounds.height() - 20.0).abs() <= 2.0
            {
                track = track.union(bounds);
            }
        }
        let center = block.center().y;
        assert!(icon.is_finite(), "icon painted");
        assert!(track.is_finite(), "switch track painted");
        assert!(
            (icon.center().y - center).abs() <= 2.0,
            "wrapped row icon center {:.1} vs text center {:.1}",
            icon.center().y,
            center
        );
        assert!(
            (track.center().y - center).abs() <= 2.0,
            "wrapped row switch center {:.1} vs text center {:.1}",
            track.center().y,
            center
        );
    }

    /// The auto-update row toggles like every other setting and
    /// persists through its controller command.
    #[test]
    fn auto_update_toggle_sends_command() {
        let mut h = Harness::new();
        let size = vec2(460.0, 700.0);
        h.frame(size, 1.0, vec![]);
        h.click("Auto-update", size, 1.0);
        assert!(matches!(
            h.commands.try_recv(),
            Ok(Cmd::SetAutoUpdate(true))
        ));
        h.app.status.auto_update = true;
        h.frame(size, 1.0, vec![]);
        h.click("Auto-update", size, 1.0);
        assert!(matches!(
            h.commands.try_recv(),
            Ok(Cmd::SetAutoUpdate(false))
        ));
    }

    /// The post-update rollback offer sends its commands: Roll back
    /// restores the previous exe via --finish-rollback, Dismiss deletes
    /// the parked copy and clears the offer.
    #[test]
    fn rollback_offer_buttons_send_commands() {
        let mut h = Harness::new();
        h.app.status.rollback_offer = true;
        let size = vec2(460.0, 900.0);
        h.frame(size, 1.0, vec![]);
        h.click("Roll back", size, 1.0);
        assert!(matches!(h.commands.try_recv(), Ok(Cmd::Rollback)));
        h.click("Dismiss", size, 1.0);
        assert!(matches!(h.commands.try_recv(), Ok(Cmd::DismissRollback)));
    }

    /// Every row uses the same exact columns. Rows used to grow a little
    /// wider than the one above, so the switches drifted to the right and
    /// the settings card ended wider than the engine card.
    #[test]
    fn switches_share_one_column_inside_the_margin() {
        let mut h = Harness::new();
        for &scale in SCALES {
            for width in [300.0, 360.0, 420.0, 792.0, 1600.0] {
                h.frame(vec2(width, 900.0), scale, vec![]);
                let edges: Vec<f32> = h
                    .draws
                    .iter()
                    .filter(|(bounds, kind)| {
                        *kind == DrawKind::Fill
                            && (bounds.width() - 36.0).abs() <= 2.0
                            && (bounds.height() - 20.0).abs() <= 2.0
                    })
                    .map(|(bounds, _)| bounds.right())
                    .collect();
                assert_eq!(edges.len(), 4, "one switch per setting at {width}");
                for edge in &edges {
                    assert!(
                        (edge - edges[0]).abs() <= 1.0 && *edge <= width - 31.0,
                        "switch column drifts at {width}, scale {scale}: {edges:?}"
                    );
                }
            }
        }
    }

    /// Stacked cards share both edges; side by side they share both heights.
    #[test]
    fn cards_line_up_in_both_layouts() {
        let mut h = Harness::new();
        for &scale in SCALES {
            for (width, stacked) in [(360.0, true), (420.0, true), (900.0, false), (1600.0, false)]
            {
                h.app.status.watch = true;
                h.frame(vec2(width, 900.0), scale, vec![]);
                let mut cards: Vec<Rect> = h
                    .draws
                    .iter()
                    .filter(|(bounds, kind)| {
                        *kind == DrawKind::Fill
                            && bounds.height() > 200.0
                            && bounds.width() < width - 20.0
                    })
                    .map(|(bounds, _)| *bounds)
                    .collect();
                // Both rounded ends of a card are painted from its full rect.
                cards.dedup();
                assert_eq!(cards.len(), 2, "two cards at {width}: {cards:?}");
                let pairs = if stacked {
                    [
                        (cards[0].left(), cards[1].left()),
                        (cards[0].right(), cards[1].right()),
                    ]
                } else {
                    [
                        (cards[0].top(), cards[1].top()),
                        (cards[0].bottom(), cards[1].bottom()),
                    ]
                };
                for (a, b) in pairs {
                    assert!((a - b).abs() <= 1.0, "{width}@{scale}: {cards:?}");
                }
            }
        }
    }

    /// The smallest window the app allows shows everything in normal use.
    #[test]
    fn minimum_window_needs_no_scrolling() {
        let mut h = Harness::new();
        for running in [false, true] {
            h.app.status.watch = true;
            h.app.status.running = running;
            h.app.status.game_present = running;
            h.app.status.auto_started = running;
            h.frame(vec2(360.0, 700.0), 1.0, vec![]);
            let footer = h
                .rect_of("Closing or minimizing keeps the app in the tray.")
                .expect("footer must be visible in the minimum window");
            assert!(footer.bottom() <= 700.0 - 16.0, "{footer:?}");
        }
    }

    /// Default window: the whole footer line and the update button are
    /// reachable without scrolling in every ordinary state - including
    /// the post-update rollback offer - keeping the designed 16pt bottom
    /// margin. Only the update/error banners may push it into scroll.
    #[test]
    fn footer_and_update_button_fit_default_window_without_scrolling() {
        const FOOTER: &str = "Closing or minimizing keeps the app in the tray.";
        let mut h = Harness::new();
        for theme in [egui::ThemePreference::Dark, egui::ThemePreference::Light] {
            h.ctx.set_theme(theme);
            for &scale in &[1.0, 1.25, 1.5, 2.0, 2.625] {
                for running in [false, true] {
                    for rollback in [false, true] {
                        for (check_idx, check) in [
                            CheckState::Idle,
                            CheckState::Checking,
                            CheckState::UpToDate,
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            h.app.status.running = running;
                            h.app.status.game_present = running;
                            h.app.status.check = check;
                            h.app.status.rollback_offer = rollback;
                            h.frame(vec2(420.0, 760.0), scale, vec![]);
                            let footer = h
                                .rect_of(FOOTER)
                                .unwrap_or_else(|| panic!("footer must be visible without scrolling (theme {theme:?}, scale {scale}, running {running}, rollback {rollback}, check state {check_idx})"));
                            let button = h
                                .rect_of("Check for updates")
                                .expect("update button must be visible");
                            assert!(
                                footer.top() > button.bottom(),
                                "footer below update button: {footer:?} {button:?}"
                            );
                            assert!(
                                footer.bottom() <= 760.0 - 16.0,
                                "footer keeps the 16pt bottom margin: {footer:?}"
                            );
                        }
                    }
                }
            }
        }
    }

}

#[cfg(test)]
#[path = "../tools/cpu-renderer/app_capture.rs"]
mod cpu_capture;
