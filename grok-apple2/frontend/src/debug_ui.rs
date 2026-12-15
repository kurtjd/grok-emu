//! Debugger views and paused-only inline hex drafts. Writes are dispatched, never applied optimistically.
//! Physical memory inspectors include zero-page storage and a descending byte-by-byte stack.
//! The video card shows modes, the next fetch, and raster timing, and emits video stepping commands.
//! Its optional main-display overlay is painted separately from the framebuffer and screenshots.

use crate::cli::parse_address;
use crate::debugger::{
    BusSignal, ByteRegister, CodeRow, CpuState, DebugCommand, DebugController, DebugEdit,
    DebugSnapshot, ExecutionState, MemorySpace, PreviewKind, RegisterSnapshot, StatusFlag,
    StepKind, StopReason, byte_text,
};
use eframe::egui::{self, Color32, RichText};
use grok_apple2_core::{
    Apple2,
    io::video::{ScanMode, Video},
    settings,
};
use std::ops::Range;

const BACKGROUND: Color32 = Color32::from_rgb(10, 12, 15);
const SURFACE: Color32 = Color32::from_rgb(18, 21, 26);
const BORDER: Color32 = Color32::from_rgb(48, 56, 66);
const HEADING: Color32 = Color32::from_rgb(220, 227, 236);
const TEXT: Color32 = Color32::from_rgb(192, 201, 213);
const MUTED: Color32 = Color32::from_rgb(140, 152, 168);
const ACCENT: Color32 = Color32::from_rgb(104, 165, 230);
const BREAKPOINT_RED: Color32 = Color32::from_rgb(220, 88, 96);
pub(crate) const CHANGED: Color32 = Color32::from_rgb(158, 213, 255);
const FIELD: Color32 = Color32::from_rgb(6, 8, 11);
const SELECTED: Color32 = Color32::from_rgb(26, 46, 70);
const VIDEO_BLANKING: Color32 = Color32::from_rgb(31, 36, 43);
const INPUT_FORMAT_HINT: &str = "Value: $HEX, 0xHEX, or decimal";
const DEFAULT_CODE_ROWS: usize = 12;
const MIN_CODE_ROWS: usize = 4;
const MAX_CODE_ROWS: usize = 32;

fn style(ui: &mut egui::Ui) {
    let visuals = &mut ui.style_mut().visuals;
    *visuals = egui::Visuals::dark();
    visuals.override_text_color = Some(TEXT);
    visuals.panel_fill = BACKGROUND;
    visuals.window_fill = BACKGROUND;
    visuals.window_stroke = egui::Stroke::new(1.0, BORDER);
    visuals.extreme_bg_color = FIELD;
    visuals.faint_bg_color = SURFACE;
    visuals.code_bg_color = FIELD;
    visuals.selection.bg_fill = SELECTED;
    visuals.selection.stroke = egui::Stroke::new(1.0, ACCENT);
    visuals.hyperlink_color = ACCENT;
    visuals.warn_fg_color = CHANGED;
    visuals.error_fg_color = CHANGED;
    for (widget, fill) in [
        (&mut visuals.widgets.noninteractive, SURFACE),
        (&mut visuals.widgets.inactive, Color32::from_rgb(31, 36, 43)),
        (&mut visuals.widgets.hovered, Color32::from_rgb(46, 55, 67)),
        (&mut visuals.widgets.active, SELECTED),
        (&mut visuals.widgets.open, SELECTED),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = egui::Stroke::new(1.0, BORDER);
        widget.fg_stroke = egui::Stroke::new(1.0, TEXT);
        widget.corner_radius = egui::CornerRadius::same(2);
    }
    ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
}

fn section(ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .corner_radius(2)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).monospace().small().color(HEADING));
            ui.add_space(3.0);
            content(ui);
        });
    ui.add_space(4.0);
}

fn visible_video_ranges(video: &Video) -> [Range<u16>; 2] {
    // Keep raster dimensions and blanking boundaries sourced from the core, not duplicated formulas.
    let last = video.timing(settings::CYCLES_PER_FRAME - 1);
    let cycles = last.cycle + 1;
    let scanlines = last.scanline + 1;
    let mut visible_cycles = (0..cycles).filter(|&cycle| !video.timing(cycle).in_hbl);
    let mut visible_scanlines = (0..scanlines).filter(|&line| !video.timing(line * cycles).in_vbl);
    let first_cycle = visible_cycles
        .clone()
        .next()
        .expect("Apple II video must have visible horizontal cycles");
    let last_cycle = visible_cycles
        .next_back()
        .expect("Apple II video must have visible horizontal cycles");
    let first_line = visible_scanlines
        .clone()
        .next()
        .expect("Apple II video must have visible scanlines");
    let last_line = visible_scanlines
        .next_back()
        .expect("Apple II video must have visible scanlines");
    [first_cycle..last_cycle + 1, first_line..last_line + 1]
}

fn video_card(
    ui: &mut egui::Ui,
    machine: &Apple2<'_>,
    paused: bool,
    show_overlay: &mut bool,
    commands: &mut Vec<DebugCommand>,
) {
    let video = machine.video();
    let frame_cycle = machine.frame_cycle();
    let timing = video.timing(frame_cycle);
    let modes = video.modes();
    let configured = if modes.txt {
        "TEXT"
    } else if modes.hires {
        "HIRES"
    } else {
        "LORES"
    };
    let output = match video.scan_mode(frame_cycle) {
        ScanMode::Blank => "BLANK",
        ScanMode::Text => "TEXT",
        ScanMode::Lores => "LORES",
        ScanMode::Hires => "HIRES",
    };
    let read_addr = video.read_addr(frame_cycle);
    let last = video.timing(settings::CYCLES_PER_FRAME - 1);
    let cycles = last.cycle + 1;
    let scanlines = last.scanline + 1;
    let [visible_cycles, visible_lines] = visible_video_ranges(video);

    section(ui, "VIDEO", |ui| {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            ui.horizontal_top(|ui| {
                let button_width = 64.0;
                let controls_width = 2.0 * button_width + ui.spacing().item_spacing.x;
                let readout_width = ui.available_width() - controls_width - ui.spacing().item_spacing.x;
                ui.allocate_ui_with_layout(
                    egui::vec2(readout_width, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(readout_width);
                        ui.horizontal_top(|ui| {
                            let mode_width = 106.0;
                            let output_width = readout_width - mode_width - ui.spacing().item_spacing.x;
                            for (width, fields) in [
                                (mode_width, [
                                    (
                                        "MODE",
                                        format!("{configured}{}", if modes.mixed { " + MIXED" } else { "" }),
                                        HEADING,
                                        "Configured mode and MIXED switch state.\n\
                                         Text mode overrides graphics. In graphics mode, MIXED selects text for the bottom 32 visible scanlines.".to_owned(),
                                    ),
                                    (
                                        "PAGE",
                                        if modes.pg2 { "2" } else { "1" }.to_owned(),
                                        HEADING,
                                        "Selected video memory page, shared by text, lores, and hires modes.".to_owned(),
                                    ),
                                ]),
                                (output_width, [
                                    (
                                        "OUTPUT",
                                        output.to_owned(),
                                        if output == "BLANK" { MUTED } else { ACCENT },
                                        "Output at the next machine cycle.\n\
                                         Mixed-mode text and horizontal/vertical blanking are determined by the core.".to_owned(),
                                    ),
                                    (
                                        "FETCH",
                                        format!("{read_addr:04X}"),
                                        TEXT,
                                        format!(
                                            "Video RAM address read on the next machine cycle, including during blanking.\n{}",
                                            numeric_tooltip(read_addr, 16),
                                        ),
                                    ),
                                ]),
                            ] {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(width, 0.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.set_min_width(width);
                                        for (name, value, color, tooltip) in fields {
                                            ui.label(RichText::new(name).monospace().small().color(MUTED));
                                            ui.label(
                                                RichText::new(value).monospace().size(13.0).strong().color(color),
                                            ).on_hover_text(tooltip);
                                        }
                                    },
                                );
                            }
                        });
                    },
                );
                ui.allocate_ui_with_layout(
                    egui::vec2(controls_width, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                    for row in [
                        [
                        (
                            StepKind::Scanline,
                            "\u{23ED} Line",
                            "Advance to cycle 0 of the next scanline.",
                        ),
                        (
                            StepKind::Frame,
                            "\u{23ED} Frame",
                            "Advance to the next frame boundary (Shift+F10).",
                        ),
                        ],
                        [
                        (
                            StepKind::Hbl,
                            "\u{23ED} HBL",
                            "Advance to the next horizontal blanking entry.\nIf already in HBL, leave it and stop at the following entry.",
                        ),
                        (
                            StepKind::Vbl,
                            "\u{23ED} VBL",
                            "Advance to the next vertical blanking entry.\nIf already in VBL, leave it and stop at the following entry.",
                        ),
                        ],
                    ] {
                        ui.columns(2, |columns| {
                        for (column, (kind, label, tooltip)) in columns.iter_mut().zip(row) {
                        if column
                            .add_enabled(
                                paused,
                                egui::Button::new(label).min_size(egui::vec2(button_width, 24.0)),
                            )
                            .on_hover_text(format!("{tooltip}\nBreakpoints can interrupt stepping."))
                            .on_disabled_hover_text("Pause execution with F5 before stepping.")
                            .clicked()
                        {
                            commands.push(DebugCommand::Step(kind));
                        }
                        }
                        });
                    }
                });
            });
        });
        ui.separator();
        egui::Grid::new("debug_video_timing_readouts")
            .num_columns(4)
            .min_col_width(0.0)
            .spacing(egui::vec2(6.0, 4.0))
            .show(ui, |ui| {
                for (name, value, tooltip, signal, active, description) in [
                    (
                        "Scanline",
                        format!("{:03} / {}", timing.scanline, last.scanline),
                        "Zero-based scanline in the emulated frame, including vertical blanking.",
                        "VBL",
                        timing.in_vbl,
                        "Vertical blanking",
                    ),
                    (
                        "Cycle",
                        format!("{:02} / {}", timing.cycle, last.cycle),
                        "Machine cycle within the scanline, not a pixel coordinate.",
                        "HBL",
                        timing.in_hbl,
                        "Horizontal blanking",
                    ),
                ] {
                    ui.label(RichText::new(name).monospace().size(12.0))
                        .on_hover_text(tooltip);
                    ui.label(RichText::new(value).monospace().size(12.0))
                        .on_hover_text(tooltip);
                    ui.label(
                        RichText::new(format!(" {signal} {} ", if active { "ON" } else { "OFF" }))
                            .monospace()
                            .size(12.0)
                            .strong()
                            .color(if active { ACCENT } else { MUTED })
                            .background_color(if active { SELECTED } else { FIELD }),
                    )
                    .on_hover_text(format!(
                        "{description}: {}.\nRead-only video timing signal.",
                        if active { "active" } else { "inactive" },
                    ));
                    if signal == "VBL" {
                        ui.checkbox(show_overlay, "Overlay").on_hover_text(
                            "Show the current scanline and fetch position over the main display.\n\
                             The line hides during VBL; the dot also hides during HBL.\n\
                             Saved screenshots are unaffected.",
                        );
                    } else {
                        ui.allocate_space(egui::Vec2::ZERO);
                    }
                    ui.end_row();
                }
            });

        let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), 120.0));
        ui.interact(
            rect,
            egui::Id::new("debug_video_timing_map"),
            egui::Sense::hover(),
        )
        .on_hover_text(
            "Full raster timing, including blanking; not a screen preview.\n\
             Gray: HBL or VBL. Dark: visible video.\n\
             The marker shows the next machine cycle to execute.\n\
             While running, sampling at frame boundaries can make the marker appear stationary.",
        );
        let plot = rect.shrink(4.0);
        let position = |cycle: f32, scanline: f32| {
            plot.min
                + egui::vec2(
                    cycle / f32::from(cycles) * plot.width(),
                    scanline / f32::from(scanlines) * plot.height(),
                )
        };
        let visible = egui::Rect::from_min_max(
            position(
                f32::from(visible_cycles.start),
                f32::from(visible_lines.start),
            ),
            position(f32::from(visible_cycles.end), f32::from(visible_lines.end)),
        );
        let painter = ui.painter();
        painter.rect_filled(plot, 0, VIDEO_BLANKING);
        painter.rect_filled(visible, 0, FIELD);
        painter.rect_stroke(
            plot,
            0,
            egui::Stroke::new(1.0, BORDER),
            egui::StrokeKind::Inside,
        );
        painter.rect_stroke(
            visible,
            0,
            egui::Stroke::new(1.0, MUTED.gamma_multiply(0.6)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            visible.center(),
            egui::Align2::CENTER_CENTER,
            "VISIBLE",
            egui::FontId::monospace(10.0),
            MUTED,
        );
        let marker = position(
            f32::from(timing.cycle) + 0.5,
            f32::from(timing.scanline) + 0.5,
        );
        painter.hline(
            plot.x_range(),
            marker.y,
            egui::Stroke::new(1.0, ACCENT.gamma_multiply(0.3)),
        );
        painter.circle(marker, 3.0, ACCENT, egui::Stroke::new(1.0, BACKGROUND));
    });
}

fn breakpoint_gutter(
    ui: &mut egui::Ui,
    address: u16,
    enabled: Option<bool>,
    height: f32,
) -> egui::Response {
    let (_, rect) = ui.allocate_space(egui::vec2(14.0, height));
    let response = ui
        .interact(
            rect,
            egui::Id::new(("code_breakpoint", address)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    match enabled {
        Some(true) => {
            ui.painter()
                .circle_filled(rect.center(), 4.0, BREAKPOINT_RED);
        }
        Some(false) => {
            ui.painter().circle_stroke(
                rect.center(),
                4.0,
                egui::Stroke::new(1.0, BREAKPOINT_RED.gamma_multiply(0.65)),
            );
        }
        None if response.hovered() => {
            ui.painter().circle_stroke(
                rect.center(),
                4.0,
                egui::Stroke::new(1.0, BREAKPOINT_RED.gamma_multiply(0.45)),
            );
        }
        None => {}
    }
    response
}

fn labeled_value(
    ui: &mut egui::Ui,
    label: &str,
    value: &str,
    number: Option<u16>,
    color: Color32,
    editable: bool,
    action: &str,
) -> egui::Response {
    let description = match label {
        "PC" => Some("Program Counter"),
        "S" => Some("Stack Pointer"),
        "P" => Some("Status Flags"),
        "A" => Some("Accumulator"),
        "X" => Some("X Index Register"),
        "Y" => Some("Y Index Register"),
        _ => None,
    };
    let label_response = ui.label(
        RichText::new(label)
            .monospace()
            .size(15.0)
            .strong()
            .color(MUTED),
    );
    if let Some(description) = description {
        label_response.on_hover_text(description);
    }
    let hint = if editable {
        format!("Click to {action} {label}.")
    } else {
        format!("Pause execution to {action}.")
    };
    let mut tooltip = description.map_or_else(String::new, |text| format!("{text}\n"));
    if let Some(number) = number {
        tooltip.push_str(&numeric_tooltip(number, value.len() * 4));
        tooltip.push('\n');
    }
    tooltip.push_str(&hint);
    ui.add(
        egui::Label::new(RichText::new(value).monospace().size(23.0).color(color))
            .selectable(false)
            .sense(if editable {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            }),
    )
    .on_hover_text(tooltip)
}

fn numeric_tooltip(value: u16, bits: usize) -> String {
    let binary = (0..bits)
        .step_by(4)
        .rev()
        .map(|shift| format!("{:04b}", (value >> shift) & 0xf))
        .collect::<Vec<_>>()
        .join(" ");
    let ascii = match u8::try_from(value) {
        Ok(byte @ 0x20..=0x7e) => format!("'{}'", char::from(byte)),
        _ => "·".to_owned(),
    };
    format!("DEC {value}\nBIN {binary}\nASCII {ascii}")
}

fn step_name(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Cycle => "Cycle",
        StepKind::Instruction => "Instruction",
        StepKind::Scanline => "Scanline",
        StepKind::Frame => "Frame",
        StepKind::Hbl => "HBL",
        StepKind::Vbl => "VBL",
    }
}

fn status(state: ExecutionState) -> (&'static str, String, Color32) {
    match state {
        ExecutionState::Running => ("RUNNING", String::new(), ACCENT),
        ExecutionState::Stepping(kind) => (
            "STEPPING",
            format!("{} step in progress; Pause cancels", step_name(kind)),
            ACCENT,
        ),
        ExecutionState::Paused(reason) => match reason {
            StopReason::Breakpoint(_) => ("BREAKPOINT", String::new(), ACCENT),
            StopReason::User => ("PAUSED", String::new(), CHANGED),
            // Keep the detail row's height so repeated stepping doesn't move the buttons.
            StopReason::StepComplete(_) => ("PAUSED", String::new(), CHANGED),
            StopReason::CpuHalted => (
                "HALTED",
                "Reset the CPU to execute instructions".to_owned(),
                CHANGED,
            ),
            StopReason::Reset => ("PAUSED", "CPU reset requested".to_owned(), CHANGED),
            StopReason::PowerCycle => ("PAUSED", "Machine power-cycled".to_owned(), CHANGED),
        },
    }
}

struct AddressField {
    text: String,
    error: Option<String>,
}

impl AddressField {
    fn new(address: u16) -> Self {
        Self {
            text: format!("${address:04X}"),
            error: None,
        }
    }

    fn input(&mut self, ui: &mut egui::Ui, id: &'static str) -> bool {
        self.input_with_width(ui, id, 100.0)
    }

    fn input_with_width(&mut self, ui: &mut egui::Ui, id: &'static str, width: f32) -> bool {
        let response = self.widget(ui, id, width).on_hover_text(INPUT_FORMAT_HINT);
        response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
    }

    fn widget(&mut self, ui: &mut egui::Ui, id: &'static str, width: f32) -> egui::Response {
        let response = ui.add(
            egui::TextEdit::singleline(&mut self.text)
                .id_salt(id)
                .font(egui::TextStyle::Monospace)
                .desired_width(width)
                .hint_text("$HEX / decimal"),
        );
        if response.changed() {
            self.error = None;
        }
        response
    }

    fn parse(&mut self) -> Option<u16> {
        match parse_address(&self.text) {
            Ok(address) => {
                self.error = None;
                Some(address)
            }
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    fn parse_byte(&mut self) -> Option<u8> {
        let value = self.parse()?;
        match u8::try_from(value) {
            Ok(value) => Some(value),
            Err(_) => {
                self.error = Some("Expected a byte from 0 to 255 ($00-$FF).".to_owned());
                None
            }
        }
    }

    fn show_error(&self, ui: &mut egui::Ui) {
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValueTarget {
    Pc,
    Register(ByteRegister),
    BusAddress,
    BusData,
    Memory { space: MemorySpace, address: u16 },
}

struct ValueEditor {
    id: egui::Id,
    target: ValueTarget,
    field: AddressField,
    focus: bool,
    rendered: bool,
}

impl ValueEditor {
    fn new(id: egui::Id, target: ValueTarget, value: u16) -> Self {
        let text = if matches!(target, ValueTarget::Pc | ValueTarget::BusAddress) {
            format!("{value:04X}")
        } else {
            format!("{value:02X}")
        };
        Self {
            id,
            target,
            field: AddressField { text, error: None },
            focus: true,
            rendered: true,
        }
    }

    fn digits(&self) -> usize {
        if matches!(self.target, ValueTarget::Pc | ValueTarget::BusAddress) {
            4
        } else {
            2
        }
    }

    fn command(&mut self) -> Option<DebugCommand> {
        let value = match u16::from_str_radix(&self.field.text, 16) {
            Ok(value)
                if self.field.text.len() == self.digits()
                    && self.field.text.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
            {
                value
            }
            _ => {
                self.field.error = Some(format!(
                    "Enter exactly {} hexadecimal digits.",
                    self.digits()
                ));
                return None;
            }
        };
        let edit = match self.target {
            ValueTarget::Pc => Ok(DebugEdit::Pc(value)),
            ValueTarget::Register(register) => {
                u8::try_from(value).map(|value| DebugEdit::Register { register, value })
            }
            ValueTarget::BusAddress => Ok(DebugEdit::BusAddress(value)),
            ValueTarget::BusData => u8::try_from(value).map(DebugEdit::BusData),
            ValueTarget::Memory { space, address } => {
                u8::try_from(value).map(|value| DebugEdit::Poke {
                    space,
                    address,
                    value,
                })
            }
        };
        match edit {
            Ok(edit) => Some(DebugCommand::Edit(edit)),
            Err(error) => {
                self.field.error = Some(error.to_string());
                None
            }
        }
    }
}

fn cancel_editor(ctx: &egui::Context, editor: &mut Option<ValueEditor>) {
    if let Some(editor) = editor.take() {
        ctx.memory_mut(|memory| memory.surrender_focus(editor.id));
    }
}

fn edit_value(
    ui: &mut egui::Ui,
    response: &egui::Response,
    editor: &mut Option<ValueEditor>,
    (widget_id, target): (egui::Id, ValueTarget),
    value: u16,
    font: egui::FontId,
    paused: bool,
) -> Option<DebugCommand> {
    let id = widget_id.with("inline_hex");
    let active = editor
        .as_ref()
        .is_some_and(|editor| editor.id == id && editor.target == target);
    if !paused {
        if active {
            cancel_editor(ui.ctx(), editor);
        }
        return None;
    }
    if !active && response.clicked() {
        cancel_editor(ui.ctx(), editor);
        *editor = Some(ValueEditor::new(id, target, value));
    }
    let draft = editor
        .as_mut()
        .filter(|editor| editor.id == id && editor.target == target)?;
    draft.rendered = true;
    let digits = draft.digits();
    let text_width = ui
        .painter()
        .layout_no_wrap("0".repeat(digits), font.clone(), TEXT)
        .size()
        .x;
    let width = (text_width + 2.0).ceil();
    let rect =
        egui::Rect::from_min_size(response.rect.min, egui::vec2(width, response.rect.height()));
    let field = ui.place(
        rect,
        egui::TextEdit::singleline(&mut draft.field.text)
            .id(id)
            .font(font)
            .char_limit(digits)
            .margin(0)
            .desired_width(width)
            .min_size(rect.size()),
    );
    if field.changed() {
        draft.field.error = None;
    }
    let newly_focused = draft.focus;
    if newly_focused {
        field.request_focus();
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(draft.field.text.chars().count()),
            )));
        state.store(ui.ctx(), id);
        draft.focus = false;
    }
    if ui.input(|input| input.key_pressed(egui::Key::Escape)) || field.clicked_elsewhere() {
        cancel_editor(ui.ctx(), editor);
        return None;
    }
    // Enter also loses focus; submit before handling ordinary focus loss.
    if (field.has_focus() || field.lost_focus())
        && ui.input(|input| input.key_pressed(egui::Key::Enter))
    {
        if let Some(command) = draft.command() {
            cancel_editor(ui.ctx(), editor);
            return Some(command);
        }
        field.request_focus();
    } else if !newly_focused && field.lost_focus() {
        cancel_editor(ui.ctx(), editor);
        return None;
    }
    if let Some(error) = &draft.field.error {
        field.show_tooltip_text(error);
    } else {
        field.on_hover_text(format!(
            "{digits} hex digits. Enter to apply; click elsewhere or Escape to cancel."
        ));
    }
    None
}

#[derive(Default)]
struct CodeView {
    start: Option<u16>,
    visible_rows: usize,
}

impl CodeView {
    fn rows(&mut self, machine: &Apple2<'_>, current: u16, count: usize) -> Vec<CodeRow> {
        assert!(count > 0, "Code view must show at least one row");
        let start = self.start.unwrap_or(current);
        // Decode fresh, with one lookahead row for stepping just beyond the viewport.
        let mut rows = DebugController::code_rows(machine, start, count.max(self.visible_rows) + 1);
        let next_start = match rows.iter().position(|row| row.address == current) {
            Some(index) if index < count => start,
            Some(index) => rows[index.saturating_sub(3.min(count - 1))].address,
            None => current,
        };
        self.start = Some(next_start);
        self.visible_rows = count;
        if next_start == start {
            rows.truncate(count);
            rows
        } else {
            DebugController::code_rows(machine, next_start, count)
        }
    }
}

pub struct DebugUi {
    pub open: bool,
    pub command_error: Option<String>,
    memory_address: AddressField,
    memory_data: AddressField,
    breakpoint_field: AddressField,
    ram: MemoryInspector,
    rom: MemoryInspector,
    zero_page: MemoryInspector,
    stack: MemoryInspector,
    previous: Option<(u64, RegisterSnapshot)>,
    changed: [bool; 6],
    changed_flags: u8,
    editor: Option<ValueEditor>,
    code_view: CodeView,
    show_scanline_overlay: bool,
}

impl Default for DebugUi {
    fn default() -> Self {
        Self {
            open: false,
            command_error: None,
            memory_address: AddressField::new(0),
            memory_data: AddressField {
                text: "$00".to_owned(),
                error: None,
            },
            breakpoint_field: AddressField::new(0x800),
            ram: MemoryInspector::new(MemoryRegion::Ram),
            rom: MemoryInspector::new(MemoryRegion::Rom),
            zero_page: MemoryInspector::new(MemoryRegion::ZeroPage),
            stack: MemoryInspector::new(MemoryRegion::Stack),
            previous: None,
            changed: [false; 6],
            changed_flags: 0,
            editor: None,
            code_view: CodeView::default(),
            show_scanline_overlay: false,
        }
    }
}

impl DebugUi {
    pub fn display_overlay(&self, ui: &egui::Ui, machine: &Apple2<'_>, image: egui::Rect) {
        if !self.show_scanline_overlay {
            return;
        }
        let timing = machine.video().timing(machine.frame_cycle());
        if timing.in_vbl {
            return;
        }
        let [cycles, lines] = visible_video_ranges(machine.video());
        let y = image.top()
            + (f32::from(timing.scanline - lines.start) + 0.5) / lines.len() as f32
                * image.height();
        let painter = ui.painter().with_clip_rect(image.intersect(ui.clip_rect()));
        painter.hline(
            image.x_range(),
            y,
            egui::Stroke::new(1.0, ACCENT.gamma_multiply(0.65)),
        );
        if !timing.in_hbl {
            let x = image.left()
                + (f32::from(timing.cycle - cycles.start) + 0.5) / cycles.len() as f32
                    * image.width();
            painter.circle(
                egui::pos2(x, y),
                3.0,
                ACCENT,
                egui::Stroke::new(1.0, BACKGROUND),
            );
        }
    }

    pub fn any_open(&self) -> bool {
        self.open || self.ram.open || self.rom.open || self.zero_page.open || self.stack.open
    }

    fn observe(&mut self, snapshot: &DebugSnapshot) {
        let current = snapshot.registers;
        if let Some((cycles, previous)) = self.previous {
            if cycles == snapshot.total_cycles && previous == current {
                return;
            }
            self.changed = [
                previous.pc != current.pc,
                previous.s != current.s,
                previous.p != current.p,
                previous.a != current.a,
                previous.x != current.x,
                previous.y != current.y,
            ];
            self.changed_flags = previous.p ^ current.p;
        }
        self.previous = Some((snapshot.total_cycles, current));
    }

    pub fn panel(
        &mut self,
        ui: &mut egui::Ui,
        snapshot: &DebugSnapshot,
        machine: &Apple2<'_>,
    ) -> Vec<DebugCommand> {
        let mut commands = Vec::new();
        if !self.open {
            return commands;
        }
        self.observe(snapshot);
        egui::Panel::right("debugger")
            .default_size(350.0)
            .size_range(350.0..=540.0)
            .resizable(true)
            .frame(egui::Frame::new().fill(BACKGROUND).inner_margin(12))
            .show(ui, |ui| {
                style(ui);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("DEBUGGER")
                                .monospace()
                                .strong()
                                .size(18.0)
                                .color(HEADING),
                        );
                        ui.label(
                            RichText::new("MOS 6502  /  APPLE II+")
                                .monospace()
                                .small()
                                .color(MUTED),
                        );
                        ui.add_space(8.0);
                    });
                    ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                        let rows = [
                                    (
                                        "Cycles",
                                        snapshot.total_cycles.to_string(),
                                        "Total cycles since power-on; preserved across CPU resets.",
                                    ),
                                    (
                                        "Instructions",
                                        snapshot.total_instructions.to_string(),
                                        "Completed instructions since power-on; reset sequences are not counted.",
                                    ),
                                    (
                                        "Frames",
                                        snapshot.total_frames.to_string(),
                                        "Completed frames since power-on; preserved across CPU resets.",
                                    ),
                        ];
                        let font = egui::TextStyle::Small.resolve(ui.style());
                        let width = ui.fonts_mut(|fonts| {
                            let mut widths = [0.0_f32; 2];
                            for (label, value, _) in &rows {
                                for (column, text) in [*label, value.as_str()].into_iter().enumerate() {
                                    widths[column] = widths[column].max(
                                        fonts.layout_no_wrap(text.to_owned(), font.clone(), TEXT).size().x,
                                    );
                                }
                            }
                            widths[0] + 6.0 + widths[1]
                        });
                        ui.allocate_ui_with_layout(
                            egui::vec2(width, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                // Old cached columns must not overflow the narrower header after a reset.
                                egui::Grid::new(("debug_execution_totals", width.to_bits()))
                                    .num_columns(2)
                                    .min_col_width(0.0)
                                    .spacing(egui::vec2(6.0, 3.0))
                                    .show(ui, |ui| {
                                for (label, value, tooltip) in rows {
                                    ui.label(RichText::new(label).monospace().small().color(TEXT))
                                        .on_hover_text(tooltip);
                                    ui.label(RichText::new(value).monospace().small().color(TEXT))
                                        .on_hover_text(tooltip);
                                    ui.end_row();
                                }
                            });
                            },
                        );
                    });
                });
                let (label, detail, color) = status(snapshot.execution);
                ui.label(RichText::new(label).strong().color(color));
                ui.label(RichText::new(detail).small().color(MUTED));
                ui.add_space(5.0);
                let paused = matches!(snapshot.execution, ExecutionState::Paused(_));
                ui.horizontal_wrapped(|ui| {
                    let (icon, action) = if paused {
                        ("\u{25B6}", "Resume")
                    } else {
                        ("\u{23F8}", "Pause")
                    };
                    let button = egui::Button::new(
                        RichText::new(icon).size(18.0).color(BACKGROUND).strong(),
                    )
                    .fill(ACCENT)
                    .min_size(egui::vec2(32.0, 28.0));
                    if ui
                        .add(button)
                        .on_hover_text(format!("{action} (F5)"))
                        .clicked()
                    {
                        commands.push(if paused {
                            DebugCommand::Resume
                        } else {
                            DebugCommand::Pause
                        });
                    }
                    for (kind, shortcut) in [
                        (StepKind::Cycle, "F8"),
                        (StepKind::Instruction, "F10"),
                    ] {
                        if ui
                            .add_enabled(
                                paused,
                                egui::Button::new(format!("\u{23ED} {}", step_name(kind)))
                                    .min_size(egui::vec2(0.0, 28.0)),
                            )
                            .on_hover_text(format!(
                                "Step {} ({shortcut})",
                                step_name(kind).to_lowercase()
                            ))
                            .on_disabled_hover_text("Pause execution with F5 before stepping.")
                            .clicked()
                        {
                            commands.push(DebugCommand::Step(kind));
                        }
                    }
                });
                if let Some(error) = &self.command_error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.add_space(10.0);
                egui::ScrollArea::vertical()
                    .id_salt("debugger_sections")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.registers(ui, snapshot, &mut commands);
                        self.code(ui, snapshot, machine, &mut commands);
                        self.bus(ui, snapshot, &mut commands);
                        video_card(ui, machine, paused, &mut self.show_scanline_overlay, &mut commands);
                        self.memory(ui, machine, paused, &mut commands);
                        section(ui, "PC BREAKPOINTS", |ui| {
                            ui.horizontal(|ui| {
                                let submitted =
                                    self.breakpoint_field.input(ui, "debug_breakpoint_address");
                                if (ui.button("Add").clicked() || submitted)
                                    && let Some(address) = self.breakpoint_field.parse()
                                {
                                    commands.push(DebugCommand::AddBreakpoint(address));
                                }
                            });
                            self.breakpoint_field.show_error(ui);
                            for &(address, enabled) in &snapshot.breakpoints {
                                ui.push_id(address, |ui| {
                                    ui.horizontal(|ui| {
                                        let mut checked = enabled;
                                        if ui
                                            .checkbox(&mut checked, format!("{address:04X}"))
                                            .changed()
                                        {
                                            commands.push(DebugCommand::EnableBreakpoint {
                                                address,
                                                enabled: checked,
                                            });
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui.small_button("Remove").clicked() {
                                                    commands.push(DebugCommand::RemoveBreakpoint(
                                                        address,
                                                    ));
                                                }
                                            },
                                        );
                                    });
                                });
                            }
                        });
                    });
            });
        commands
    }

    fn registers(
        &mut self,
        ui: &mut egui::Ui,
        snapshot: &DebugSnapshot,
        commands: &mut Vec<DebugCommand>,
    ) {
        section(ui, "REGISTERS", |ui| {
            let paused = matches!(snapshot.execution, ExecutionState::Paused(_));
            let r = snapshot.registers;
            let values = [
                ("PC", r.pc, ValueTarget::Pc),
                ("S", u16::from(r.s), ValueTarget::Register(ByteRegister::S)),
                ("P", u16::from(r.p), ValueTarget::Register(ByteRegister::P)),
                ("A", u16::from(r.a), ValueTarget::Register(ByteRegister::A)),
                ("X", u16::from(r.x), ValueTarget::Register(ByteRegister::X)),
                ("Y", u16::from(r.y), ValueTarget::Register(ByteRegister::Y)),
            ];
            for row in 0..2 {
                ui.columns(3, |columns| {
                    for (column, ui) in columns.iter_mut().enumerate() {
                        let index = row * 3 + column;
                        let (label, value, target) = values[index];
                        let text = if target == ValueTarget::Pc {
                            format!("{value:04X}")
                        } else {
                            format!("{value:02X}")
                        };
                        let response = labeled_value(
                            ui,
                            label,
                            &text,
                            Some(value),
                            if self.changed[index] { CHANGED } else { TEXT },
                            paused,
                            "edit",
                        );
                        commands.extend(edit_value(
                            ui,
                            &response,
                            &mut self.editor,
                            (egui::Id::new(("debug_value", label)), target),
                            value,
                            egui::FontId::monospace(23.0),
                            paused,
                        ));
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                for (bit, flag, name, description) in [
                    (7, StatusFlag::N, "N", "Negative flag"),
                    (6, StatusFlag::V, "V", "Overflow flag"),
                    (5, StatusFlag::E, "E", "Unused / extension bit"),
                    (4, StatusFlag::B, "B", "Break flag"),
                    (3, StatusFlag::D, "D", "Decimal mode flag"),
                    (2, StatusFlag::I, "I", "Interrupt disable flag"),
                    (1, StatusFlag::Z, "Z", "Zero flag"),
                    (0, StatusFlag::C, "C", "Carry flag"),
                ] {
                    let set = r.p & (1 << bit) != 0;
                    let color = if self.changed_flags & (1 << bit) != 0 {
                        CHANGED
                    } else if set {
                        ACCENT
                    } else {
                        MUTED
                    };
                    let response = ui
                        .add(
                            egui::Label::new(
                                RichText::new(format!(" {name} "))
                                    .monospace()
                                    .strong()
                                    .color(color)
                                    .background_color(if set { SELECTED } else { FIELD }),
                            )
                            .selectable(false)
                            .sense(if paused {
                                egui::Sense::click()
                            } else {
                                egui::Sense::hover()
                            }),
                        )
                        .on_hover_ui(|ui| {
                            ui.add(
                                egui::Label::new(format!(
                                    "{description} ({name})\nBit {bit}: {}\n{}",
                                    if set { "Set (1)" } else { "Clear (0)" },
                                    if paused {
                                        "Click to toggle"
                                    } else {
                                        "Pause to toggle"
                                    },
                                ))
                                .selectable(false),
                            );
                        });
                    if paused && response.clicked() {
                        commands.push(DebugCommand::Edit(DebugEdit::StatusFlag {
                            flag,
                            active: !set,
                        }));
                    }
                }
            });
            let state = match snapshot.cpu_state {
                CpuState::Run => "RUN",
                CpuState::Reset => "RESET",
                CpuState::Halt => "HALT",
            };
            let phase = if snapshot.instruction_boundary {
                "cycle 0".to_owned()
            } else {
                let cycle = snapshot.half_cycle.div_ceil(2);
                if !snapshot.half_cycle.is_multiple_of(2)
                    && !snapshot.bus.rdy
                    && snapshot.bus.reading
                {
                    format!("cycle {cycle} (waiting for RDY)")
                } else {
                    format!("cycle {cycle}")
                }
            };
            ui.label(
                RichText::new(format!("CPU {state}  |  {phase}"))
                    .small()
                    .color(MUTED),
            )
            .on_hover_text(
                "Cycle within the current instruction or reset sequence.\nA read cycle can wait for RDY before completing.",
            );
        });
    }

    fn code(
        &mut self,
        ui: &mut egui::Ui,
        snapshot: &DebugSnapshot,
        machine: &Apple2<'_>,
        commands: &mut Vec<DebugCommand>,
    ) {
        section(ui, "CODE", |ui| {
            let kind = match snapshot.preview_kind {
                PreviewKind::Next => "Next",
                PreviewKind::Current => "Current",
                PreviewKind::Fetching => "Fetching",
                PreviewKind::Reset => "Reset",
                PreviewKind::Halted => "Halted",
            };
            if let Some(address) = snapshot.instruction_address {
                let byte_size = ui
                    .painter()
                    .layout_no_wrap("00".to_owned(), egui::FontId::monospace(15.0), TEXT)
                    .size();
                let row_height = byte_size.y.max(ui.spacing().interact_size.y);
                let spacing = 3.0;
                let row_pitch = row_height + spacing;
                let width = ui.available_width();
                egui::Resize::default()
                    .id(egui::Id::new("debug_code_resize"))
                    .resizable([false, true])
                    .default_size([width, DEFAULT_CODE_ROWS as f32 * row_pitch - spacing])
                    .min_size([width, MIN_CODE_ROWS as f32 * row_pitch - spacing])
                    .max_size([width, MAX_CODE_ROWS as f32 * row_pitch - spacing])
                    .with_stroke(false)
                    .show(ui, |ui| {
                        ui.set_min_width(width);
                        let count = (((ui.available_height() + spacing) / row_pitch).floor()
                            as usize)
                            .clamp(MIN_CODE_ROWS, MAX_CODE_ROWS);
                        let rows = self.code_view.rows(machine, address, count);
                        let highlighted_row = rows.iter().position(|row| row.address == address);
                        egui::Grid::new("debug_code")
                            .num_columns(4)
                            .min_col_width(0.0)
                            .spacing(egui::vec2(10.0, spacing))
                            .with_row_color(move |row, _| {
                                (Some(row) == highlighted_row).then_some(SELECTED)
                            })
                            .show(ui, |ui| {
                                for row in &rows {
                                    let highlighted = row.address == address;
                                    let enabled = snapshot
                                        .breakpoints
                                        .iter()
                                        .find(|(address, _)| *address == row.address)
                                        .map(|(_, enabled)| *enabled);
                                    let action = match enabled {
                                        None => "add",
                                        Some(false) => "enable",
                                        Some(true) => "remove",
                                    };
                                    let gutter =
                                        breakpoint_gutter(ui, row.address, enabled, row_height)
                                            .on_hover_text(format!(
                                                "{} at {:04X}. Click to {action}.",
                                                match enabled {
                                                    None => "No breakpoint",
                                                    Some(false) => "Disabled breakpoint",
                                                    Some(true) => "Enabled breakpoint",
                                                },
                                                row.address,
                                            ));
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("{:04X}:", row.address))
                                                .monospace()
                                                .size(15.0)
                                                .color(if highlighted { ACCENT } else { MUTED }),
                                        )
                                        .selectable(true),
                                    )
                                    .on_hover_text(
                                        if highlighted {
                                            format!("{kind} instruction")
                                        } else {
                                            "Memory-mapped bytes".to_owned()
                                        },
                                    );
                                    ui.horizontal(|ui| {
                                        for offset in 0..3 {
                                            let Some(&byte) = row.bytes.get(offset) else {
                                                ui.allocate_space(byte_size);
                                                continue;
                                            };
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(byte_text(byte))
                                                        .monospace()
                                                        .size(15.0)
                                                        .color(if byte.is_some() {
                                                            TEXT
                                                        } else {
                                                            MUTED
                                                        }),
                                                )
                                                .selectable(true),
                                            )
                                            .on_hover_text(format!(
                                                "Memory-mapped {:04X}",
                                                row.address.wrapping_add(offset as u16)
                                            ));
                                        }
                                    });
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(
                                                row.disassembly.as_deref().unwrap_or("??"),
                                            )
                                            .monospace()
                                            .size(15.0)
                                            .color(
                                                if row.disassembly.is_some() {
                                                    TEXT
                                                } else {
                                                    MUTED
                                                },
                                            ),
                                        )
                                        .selectable(true),
                                    );
                                    if gutter.clicked() {
                                        commands.push(match enabled {
                                            None => DebugCommand::AddBreakpoint(row.address),
                                            Some(false) => DebugCommand::EnableBreakpoint {
                                                address: row.address,
                                                enabled: true,
                                            },
                                            Some(true) => {
                                                DebugCommand::RemoveBreakpoint(row.address)
                                            }
                                        });
                                    }
                                    ui.end_row();
                                }
                            });
                    });
            } else {
                self.code_view = CodeView::default();
                ui.label(RichText::new(format!("{kind}: no instruction fetched.")).color(MUTED));
            }
        });
    }

    fn bus(
        &mut self,
        ui: &mut egui::Ui,
        snapshot: &DebugSnapshot,
        commands: &mut Vec<DebugCommand>,
    ) {
        section(ui, "BUS / SIGNALS", |ui| {
            let paused = matches!(snapshot.execution, ExecutionState::Paused(_));
            let bus = snapshot.bus;
            ui.columns(3, |columns| {
                let response = labeled_value(
                    &mut columns[0],
                    "ADDRESS",
                    &format!("{:04X}", bus.address),
                    Some(bus.address),
                    TEXT,
                    paused,
                    "edit",
                );
                commands.extend(edit_value(
                    &mut columns[0],
                    &response,
                    &mut self.editor,
                    (
                        egui::Id::new(("debug_value", "ADDRESS")),
                        ValueTarget::BusAddress,
                    ),
                    bus.address,
                    egui::FontId::monospace(23.0),
                    paused,
                ));
                let response = labeled_value(
                    &mut columns[1],
                    "DATA",
                    &format!("{:02X}", bus.data),
                    Some(u16::from(bus.data)),
                    TEXT,
                    paused,
                    "edit",
                );
                commands.extend(edit_value(
                    &mut columns[1],
                    &response,
                    &mut self.editor,
                    (egui::Id::new(("debug_value", "DATA")), ValueTarget::BusData),
                    u16::from(bus.data),
                    egui::FontId::monospace(23.0),
                    paused,
                ));
                if labeled_value(
                    &mut columns[2],
                    "R/W",
                    if bus.reading { "READ" } else { "WRITE" },
                    None,
                    ACCENT,
                    paused,
                    "toggle",
                )
                .clicked()
                {
                    commands.push(DebugCommand::Edit(DebugEdit::BusRead(!bus.reading)));
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                for (name, signal, active, description) in [
                    (
                        "SYNC",
                        BusSignal::Sync,
                        bus.sync,
                        "Active during opcode fetch.",
                    ),
                    (
                        "RDY",
                        BusSignal::Rdy,
                        bus.rdy,
                        "Ready; inactive stalls CPU reads.",
                    ),
                    (
                        "IRQ",
                        BusSignal::Irq,
                        bus.irq,
                        "Maskable interrupt request.",
                    ),
                    (
                        "NMI",
                        BusSignal::Nmi,
                        bus.nmi,
                        "Non-maskable interrupt request.",
                    ),
                    ("RES", BusSignal::Res, bus.res, "CPU reset request."),
                    (
                        "SO",
                        BusSignal::So,
                        bus.so,
                        "Sets overflow (V) on active edge.",
                    ),
                ] {
                    let response = egui::Frame::new()
                        .fill(if active { SELECTED } else { FIELD })
                        .stroke(egui::Stroke::new(1.0, if active { ACCENT } else { BORDER }))
                        .corner_radius(2)
                        .inner_margin(egui::Margin::symmetric(4, 2))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(name)
                                        .monospace()
                                        .size(12.0)
                                        .strong()
                                        .color(if active { ACCENT } else { MUTED }),
                                )
                                .selectable(false)
                                .sense(if paused {
                                    egui::Sense::click()
                                } else {
                                    egui::Sense::hover()
                                }),
                            )
                        })
                        .inner
                        .on_hover_text(format!(
                            "{description}\n{}\n{}",
                            if active { "Active" } else { "Inactive" },
                            if paused {
                                "Click to toggle"
                            } else {
                                "Pause to toggle"
                            },
                        ));
                    if paused && response.clicked() {
                        commands.push(DebugCommand::Edit(DebugEdit::BusSignal {
                            signal,
                            active: !active,
                        }));
                    }
                }
            });
        });
    }

    fn memory(
        &mut self,
        ui: &mut egui::Ui,
        machine: &Apple2<'_>,
        paused: bool,
        commands: &mut Vec<DebugCommand>,
    ) {
        section(ui, "MEMORY", |ui| {
            for row in [
                [("RAM", &mut self.ram), ("ROM", &mut self.rom)],
                [
                    ("Zero Page", &mut self.zero_page),
                    ("Stack", &mut self.stack),
                ],
            ] {
                ui.columns(2, |columns| {
                    for (ui, (name, inspector)) in columns.iter_mut().zip(row) {
                        if inspector.button(ui, name).clicked() {
                            inspector.open = true;
                        }
                    }
                });
            }
            let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
            let focused = ui.memory(|memory| memory.focused());
            let mut peek_submitted = false;
            let mut poke_submitted = false;
            ui.columns(2, |columns| {
                columns[0].label(RichText::new("Address").small().color(MUTED));
                let width = columns[0].available_width();
                let address = self
                    .memory_address
                    .widget(&mut columns[0], "debug_memory_address", width)
                    .on_hover_text(INPUT_FORMAT_HINT);
                peek_submitted = enter && focused == Some(address.id);
                columns[1].label(RichText::new("Data").small().color(MUTED));
                let width = columns[1].available_width();
                let data = self
                    .memory_data
                    .widget(&mut columns[1], "debug_memory_data", width);
                poke_submitted = enter && focused == Some(data.id);
                let tooltip = match parse_address(&self.memory_data.text) {
                    Ok(value) if value <= u16::from(u8::MAX) => {
                        format!("{}\n{INPUT_FORMAT_HINT}", numeric_tooltip(value, 8))
                    }
                    _ => self
                        .memory_data
                        .error
                        .clone()
                        .unwrap_or_else(|| INPUT_FORMAT_HINT.to_owned()),
                };
                data.on_hover_text(tooltip);
            });
            ui.horizontal(|ui| {
                if (ui
                    .button("Peek")
                    .on_hover_text("Read Address into Data without I/O side effects.")
                    .clicked()
                    || peek_submitted)
                    && let Some(address) = self.memory_address.parse()
                {
                    match DebugController::read_memory(machine, MemorySpace::Mapped, address, 1)[0]
                    {
                        Some(value) => {
                            self.memory_data.text = format!("${value:02X}");
                            self.memory_data.error = None;
                        }
                        None => {
                            self.memory_data.text = "??".to_owned();
                            self.memory_data.error =
                                Some(format!("Peek unavailable at ${address:04X}."));
                        }
                    }
                    ui.ctx().request_repaint();
                }
                if ui
                    .add_enabled(paused, egui::Button::new("Poke"))
                    .on_hover_text("Write Data to Address without I/O side effects.")
                    .on_disabled_hover_text("Pause execution to edit memory.")
                    .clicked()
                    || (paused && poke_submitted)
                {
                    let address = self.memory_address.parse();
                    let value = self.memory_data.parse_byte();
                    if let (Some(address), Some(value)) = (address, value) {
                        commands.push(DebugCommand::Edit(DebugEdit::Poke {
                            space: MemorySpace::Mapped,
                            address,
                            value,
                        }));
                    }
                }
            });
            self.memory_address.show_error(ui);
            self.memory_data.show_error(ui);
        });
    }

    pub fn inspectors(
        &mut self,
        ctx: &egui::Context,
        machine: &Apple2<'_>,
        paused: bool,
    ) -> Vec<DebugCommand> {
        let mut commands = Vec::new();
        for inspector in [
            &mut self.ram,
            &mut self.rom,
            &mut self.zero_page,
            &mut self.stack,
        ] {
            commands.extend(inspector.show(ctx, machine, paused, &mut self.editor));
        }
        if let Some(editor) = &mut self.editor {
            if !paused || !editor.rendered {
                cancel_editor(ctx, &mut self.editor);
            } else {
                editor.rendered = false;
            }
        }
        commands
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum RamView {
    #[default]
    Linear,
    TextLores,
    Hires,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum MemoryRegion {
    Ram,
    Rom,
    ZeroPage,
    Stack,
}

impl MemoryRegion {
    fn bounds(self) -> (u32, u32) {
        match self {
            Self::Ram => (0, 0xc000),
            Self::Rom => (0xd000, 0x10000),
            Self::ZeroPage => (0, 0x100),
            Self::Stack => (0x100, 0x200),
        }
    }

    fn space(self) -> MemorySpace {
        if self == Self::Rom {
            MemorySpace::Rom
        } else {
            MemorySpace::Ram
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Ram => "Motherboard RAM",
            Self::Rom => "Motherboard ROM",
            Self::ZeroPage => "Zero Page",
            Self::Stack => "Stack",
        }
    }
}

struct MemoryInspector {
    open: bool,
    was_open: bool,
    region: MemoryRegion,
    address: AddressField,
    selected: u16,
    jump_row: Option<usize>,
    reveal_selected: bool,
    view: RamView,
    page2: bool,
}

impl MemoryInspector {
    fn new(region: MemoryRegion) -> Self {
        let base = if region == MemoryRegion::Stack {
            region.bounds().1 - 1
        } else {
            region.bounds().0
        } as u16;
        Self {
            open: false,
            was_open: false,
            region,
            address: AddressField::new(base),
            selected: base,
            jump_row: None,
            reveal_selected: false,
            view: RamView::Linear,
            page2: false,
        }
    }

    fn bounds(&self) -> (u32, u32) {
        self.region.bounds()
    }

    fn focus_id(&self) -> egui::Id {
        egui::Id::new(("memory_grid_focus", self.region))
    }

    fn button(&self, ui: &mut egui::Ui, name: &str) -> egui::Response {
        let (start, end) = self.bounds();
        ui.add_sized(
            [ui.available_width(), 24.0],
            egui::Button::new(RichText::new(name).monospace()).selected(self.open),
        )
        .on_hover_text(format!(
            "Inspect {} ({start:04X}-{:04X})",
            self.region.title(),
            end - 1,
        ))
    }

    fn dimensions(&self) -> (usize, usize) {
        if self.region == MemoryRegion::Stack {
            return (1, 256);
        }
        match self.view {
            RamView::Linear => {
                let (start, end) = self.bounds();
                (16, ((end - start) / 16) as usize)
            }
            RamView::TextLores => (40, 24),
            RamView::Hires => (40, 192),
        }
    }

    fn row_address(&self, row: usize) -> u16 {
        if self.region == MemoryRegion::Stack {
            return 0x1ff - row as u16;
        }
        let offset = match self.view {
            RamView::Linear => return (self.bounds().0 + row as u32 * 16) as u16,
            RamView::TextLores => (row & 7) * 0x80 + (row >> 3) * 0x28,
            RamView::Hires => (row & 7) * 0x400 + ((row >> 3) & 7) * 0x80 + (row >> 6) * 0x28,
        };
        let base = match (self.view, self.page2) {
            (RamView::TextLores, false) => 0x0400,
            (RamView::TextLores, true) => 0x0800,
            (RamView::Hires, false) => 0x2000,
            (RamView::Hires, true) => 0x4000,
            (RamView::Linear, _) => unreachable!(),
        };
        base + offset as u16
    }

    fn row_for_address(&self, address: u16) -> Option<usize> {
        let (columns, rows) = self.dimensions();
        if self.view == RamView::Linear {
            let (start, end) = self.bounds();
            return (start..end).contains(&u32::from(address)).then(|| {
                if self.region == MemoryRegion::Stack {
                    (end - 1 - u32::from(address)) as usize
                } else {
                    ((u32::from(address) - start) / 16) as usize
                }
            });
        }
        (0..rows).find(|&row| {
            let start = self.row_address(row);
            (start..start + columns as u16).contains(&address)
        })
    }

    fn move_selection(&mut self, key: egui::Key) {
        let (columns, rows) = self.dimensions();
        let row = self
            .row_for_address(self.selected)
            .expect("Selection must belong to the current memory layout");
        let column = usize::from(self.selected - self.row_address(row));
        let index = row * columns + column;
        let next = match key {
            egui::Key::ArrowLeft => index.saturating_sub(1),
            egui::Key::ArrowRight => (index + 1).min(columns * rows - 1),
            egui::Key::ArrowUp => row.saturating_sub(1) * columns + column,
            egui::Key::ArrowDown => (row + 1).min(rows - 1) * columns + column,
            _ => return,
        };
        self.selected = self.row_address(next / columns) + (next % columns) as u16;
        self.address.text = format!("${:04X}", self.selected);
        self.address.error = None;
        self.reveal_selected = true;
        if next / columns == 0 {
            self.jump_row = Some(0);
        }
    }

    fn cell_tooltip(
        &self,
        row: usize,
        column: usize,
        address: u16,
        byte: Option<u8>,
        paused: bool,
    ) -> String {
        let position = match self.view {
            RamView::Linear => format!("Address {address:04X}"),
            RamView::TextLores => format!(
                "RAM {address:04X}\nColumn {column}, text row {row}\nLores pixels ({column}, {}) and ({column}, {})",
                row * 2,
                row * 2 + 1,
            ),
            RamView::Hires => format!(
                "RAM {address:04X}\nByte column {column}, scanline {row}\nPixels {}-{}, y {row}",
                column * 7,
                column * 7 + 6,
            ),
        };
        let details = byte.map_or_else(String::new, |byte| {
            format!("{}\n", numeric_tooltip(u16::from(byte), 8))
        });
        format!(
            "{position}\n{details}{}",
            if paused {
                "Click or press Enter to edit."
            } else {
                "Pause execution to edit bytes."
            }
        )
    }

    fn jump(&mut self, address: u16) {
        let (start, end) = self.bounds();
        if !(start..end).contains(&u32::from(address)) {
            self.address.error = Some(format!(
                "Address must be between ${start:04X} and ${:04X}.",
                end - 1
            ));
            return;
        }
        // Screen holes and addresses outside the selected page remain accessible in Linear.
        if self.row_for_address(address).is_none() {
            self.view = RamView::Linear;
        }
        self.selected = address;
        self.address.text = format!("${address:04X}");
        self.address.error = None;
        self.jump_row = self.row_for_address(address);
        self.reveal_selected = false;
    }

    fn show(
        &mut self,
        ctx: &egui::Context,
        machine: &Apple2<'_>,
        paused: bool,
        editor: &mut Option<ValueEditor>,
    ) -> Vec<DebugCommand> {
        if !self.open {
            self.was_open = false;
            return Vec::new();
        }
        let title = self.region.title();
        let mut open = self.open;
        let mut commands = Vec::new();
        egui::Window::new(RichText::new(title).color(HEADING))
            .open(&mut open)
            .default_size([
                if self.region == MemoryRegion::Stack {
                    240.0
                } else {
                    520.0
                },
                if matches!(self.region, MemoryRegion::ZeroPage | MemoryRegion::Stack) {
                    470.0
                } else {
                    380.0
                },
            ])
            .min_width(if self.region == MemoryRegion::Stack {
                220.0
            } else {
                360.0
            })
            .default_pos(match self.region {
                MemoryRegion::Ram => [35.0, 70.0],
                MemoryRegion::Rom => [80.0, 115.0],
                MemoryRegion::ZeroPage => [125.0, 160.0],
                MemoryRegion::Stack => [170.0, 205.0],
            })
            .frame(
                egui::Frame::window(&ctx.style_of(egui::Theme::Dark))
                    .fill(BACKGROUND)
                    .corner_radius(2)
                    .stroke(egui::Stroke::new(1.0, BORDER)),
            )
            .show(ctx, |ui| {
                style(ui);
                let (start, end) = self.bounds();
                if self.region == MemoryRegion::Ram {
                    let previous = (self.view, self.page2);
                    ui.horizontal_wrapped(|ui| {
                        for (view, label) in [
                            (RamView::Linear, "Linear"),
                            (RamView::TextLores, "Text/Lores"),
                            (RamView::Hires, "Hires"),
                        ] {
                            ui.selectable_value(&mut self.view, view, label)
                                .on_hover_text("Inspect RAM in this layout without changing the video mode.");
                        }
                        if self.view != RamView::Linear {
                            ui.separator();
                            ui.selectable_value(&mut self.page2, false, "Page 1");
                            ui.selectable_value(&mut self.page2, true, "Page 2");
                        }
                    });
                    if previous != (self.view, self.page2) {
                        self.selected = self.row_address(0);
                        self.address.text = format!("${:04X}", self.selected);
                        self.address.error = None;
                        self.jump_row = Some(0);
                        self.reveal_selected = false;
                    }
                }
                let video_view = self.view != RamView::Linear;
                let (columns, row_count) = self.dimensions();
                let range = if video_view {
                    let base = u32::from(self.row_address(0));
                    format!("{base:04X}-{:04X}  |  {columns} x {row_count} bytes", base + if self.view == RamView::Hires { 0x1fff } else { 0x3ff })
                } else if self.region == MemoryRegion::Stack {
                    format!("{:04X}-{start:04X}", end - 1)
                } else {
                    format!("{start:04X}-{:04X}", end - 1)
                };
                ui.label(
                    RichText::new(range)
                        .monospace()
                        .small()
                        .color(ACCENT),
                );
                if matches!(self.region, MemoryRegion::Ram | MemoryRegion::Rom) {
                    ui.label(
                        RichText::new(
                            "Physical motherboard storage, independent of CPU memory overlays.",
                        )
                        .small()
                        .color(MUTED),
                    );
                }
                ui.horizontal_wrapped(|ui| {
                    let submitted = self.address.input(ui, "memory_goto");
                    if (ui.button("Go")
                        .on_hover_text("Go to an address; switches to Linear if outside the selected screen grid.")
                        .clicked() || submitted)
                        && let Some(address) = self.address.parse()
                    {
                        self.jump(address);
                    }
                    if self.region == MemoryRegion::Stack
                        && ui.button("Go to S").clicked()
                    {
                        self.jump(0x100 + u16::from(machine.cpu().registers().s()));
                    }
                });
                self.address.show_error(ui);
                ui.label(RichText::new("Arrows select; Enter or click edits (paused).")
                    .small().color(MUTED));
                ui.separator();
                self.grid(ui, machine, paused, editor, &mut commands);
            });
        self.open = open;
        self.was_open = open;
        commands
    }

    fn grid(
        &mut self,
        ui: &mut egui::Ui,
        machine: &Apple2<'_>,
        paused: bool,
        editor: &mut Option<ValueEditor>,
        commands: &mut Vec<DebugCommand>,
    ) {
        let focus = ui.interact(
            ui.available_rect_before_wrap(),
            self.focus_id(),
            egui::Sense::click(),
        );
        if (self.open && !self.was_open) || focus.clicked() {
            focus.request_focus();
        }
        let mut begin_edit = false;
        if focus.has_focus() {
            cancel_editor(ui.ctx(), editor);
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    focus.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                )
            });
            for key in [
                egui::Key::ArrowLeft,
                egui::Key::ArrowRight,
                egui::Key::ArrowUp,
                egui::Key::ArrowDown,
            ] {
                if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key)) {
                    ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
                    self.move_selection(key);
                }
            }
            // Consume the opening Enter so the new field cannot submit on that same press.
            begin_edit = paused
                && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        }
        let row_height = ui
            .text_style_height(&egui::TextStyle::Monospace)
            .max(ui.spacing().interact_size.y);
        let mut scroll = egui::ScrollArea::both()
            .id_salt(("memory_grid", self.view, self.page2))
            .auto_shrink([false, false]);
        if let Some(row) = self.jump_row.take() {
            let display_row = if row == 0 { 0 } else { row + 1 };
            scroll = scroll.vertical_scroll_offset(
                display_row as f32 * (row_height + ui.spacing().item_spacing.y),
            );
        }
        let video_view = self.view != RamView::Linear;
        let stack_view = self.region == MemoryRegion::Stack;
        let (columns, row_count) = self.dimensions();
        let stack_address = 0x100 + u16::from(machine.cpu().registers().s());
        let mut selection_visible = false;
        let row_pitch = row_height + ui.spacing().item_spacing.y;
        scroll.show_rows(ui, row_height, row_count + 1, |ui, rows| {
            let content_top = ui.max_rect().top() - rows.start as f32 * row_pitch;
            for display_row in rows {
                if display_row == 0 {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(
                            RichText::new(if video_view { "ROW ADDR" } else { "ADDR" })
                                .monospace()
                                .color(MUTED),
                        );
                        if stack_view {
                            ui.label(RichText::new("BYTE").monospace().color(MUTED));
                        } else {
                            for column in 0..columns {
                                let label = if video_view {
                                    format!("{column:02}")
                                } else {
                                    format!("{column:02X}")
                                };
                                ui.add(
                                    egui::Label::new(RichText::new(label).monospace().color(MUTED))
                                        .selectable(false),
                                )
                                .on_hover_text(if video_view {
                                    format!("Screen byte column {column} (decimal)")
                                } else {
                                    format!("Byte offset {column:02X} (hex)")
                                });
                            }
                        }
                    });
                    continue;
                }
                let row = display_row - 1;
                let address = self.row_address(row);
                let bytes = DebugController::read_memory(
                    machine,
                    self.region.space(),
                    address,
                    columns as u32,
                );
                let selected = self.selected >= address
                    && u32::from(self.selected) < u32::from(address) + columns as u32;
                let at_stack_pointer = stack_view && address == stack_address;
                let background = at_stack_pointer.then(|| ui.painter().add(egui::Shape::Noop));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let row_label = if video_view {
                        format!("{row:03} {address:04X}")
                    } else {
                        format!("{address:04X}")
                    };
                    let row_response = ui
                        .add(
                            egui::Label::new(RichText::new(row_label).monospace().color(
                                if selected || at_stack_pointer {
                                    ACCENT
                                } else {
                                    MUTED
                                },
                            ))
                            .selectable(false)
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text(if video_view {
                            "Screen row / RAM address"
                        } else {
                            "Address"
                        });
                    if row_response.clicked() {
                        focus.request_focus();
                    }
                    for (offset, &byte) in bytes.iter().enumerate() {
                        let byte_address = address.wrapping_add(offset as u16);
                        let mut text = RichText::new(byte_text(byte)).monospace().color(
                            if self.selected == byte_address {
                                ACCENT
                            } else {
                                TEXT
                            },
                        );
                        if at_stack_pointer {
                            text = text.color(ACCENT);
                        }
                        let response = ui
                            .add(egui::Label::new(text).selectable(false).sense(
                                if byte.is_some() {
                                    egui::Sense::click()
                                } else {
                                    egui::Sense::hover()
                                },
                            ))
                            .on_hover_text(self.cell_tooltip(
                                row,
                                offset,
                                byte_address,
                                byte,
                                paused,
                            ));
                        if response.clicked() && byte.is_some() {
                            self.selected = byte_address;
                            if !paused {
                                focus.request_focus();
                            }
                        }
                        if self.selected == byte_address {
                            selection_visible = true;
                            if self.reveal_selected {
                                response.scroll_to_me(None);
                            }
                        }
                        if let Some(byte) = byte {
                            let widget_id =
                                egui::Id::new(("debug_memory", self.region, byte_address));
                            let target = ValueTarget::Memory {
                                space: self.region.space(),
                                address: byte_address,
                            };
                            if begin_edit && self.selected == byte_address {
                                *editor = Some(ValueEditor::new(
                                    widget_id.with("inline_hex"),
                                    target,
                                    u16::from(byte),
                                ));
                            }
                            let was_editing = editor
                                .as_ref()
                                .is_some_and(|editor| editor.id == widget_id.with("inline_hex"));
                            commands.extend(edit_value(
                                ui,
                                &response,
                                editor,
                                (widget_id, target),
                                u16::from(byte),
                                egui::TextStyle::Monospace.resolve(ui.style()),
                                paused,
                            ));
                            if was_editing
                                && editor.is_none()
                                && ui.input(|input| {
                                    input.key_pressed(egui::Key::Enter)
                                        || input.key_pressed(egui::Key::Escape)
                                })
                            {
                                focus.request_focus();
                            }
                        }
                    }
                    if stack_view {
                        if let Some(background) = background {
                            ui.painter().set(
                                background,
                                egui::Shape::rect_filled(ui.min_rect(), 0, SELECTED),
                            );
                            ui.label(RichText::new("<- S").monospace().color(TEXT));
                        }
                    } else if !video_view {
                        let ascii: String = bytes
                            .iter()
                            .map(|byte| match byte {
                                Some(byte @ 0x20..=0x7e) => char::from(*byte),
                                Some(_) => '.',
                                None => '?',
                            })
                            .collect();
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("|{ascii}|")).monospace().color(MUTED),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend),
                        );
                    }
                });
            }
            if self.reveal_selected {
                if selection_visible {
                    self.reveal_selected = false;
                } else {
                    let row = self
                        .row_for_address(self.selected)
                        .expect("Selection must belong to the current memory layout");
                    let top = content_top + (row + 1) as f32 * row_pitch;
                    // Reveal an unrendered row without changing the horizontal scroll position.
                    ui.scroll_to_rect(
                        egui::Rect::from_min_size(
                            egui::pos2(ui.clip_rect().center().x, top),
                            egui::vec2(1.0, row_height),
                        ),
                        None,
                    );
                    ui.ctx().request_repaint();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine() -> Box<Apple2<'static>> {
        Box::new(Apple2::new([0xea; 0x3000], [0; 0x800]))
    }

    fn step_instruction(machine: &mut Apple2<'_>) {
        loop {
            machine.step_cycle();
            if machine.cpu().is_instruction_boundary()
                || machine.cpu().state() == grok_6502::State::Halt
            {
                break;
            }
        }
    }

    fn draw(
        ctx: &egui::Context,
        view: &mut DebugUi,
        debugger: &DebugController,
        machine: &Apple2<'_>,
        events: Vec<egui::Event>,
    ) -> (Vec<DebugCommand>, egui::FullOutput) {
        let mut commands = Vec::new();
        let snapshot = debugger.snapshot(machine);
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 1400.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                let emitted = view.panel(ui, &snapshot, machine);
                if !emitted.is_empty() {
                    commands = emitted;
                }
                egui::CentralPanel::default().show(ui, |_| {});
                commands.extend(view.inspectors(ctx, machine, debugger.is_paused()));
            },
        );
        (commands, output)
    }

    fn draw_main_display(
        ctx: &egui::Context,
        view: &DebugUi,
        display: &crate::video::Display,
        machine: &Apple2<'_>,
        size: egui::Vec2,
    ) -> (egui::Rect, egui::FullOutput) {
        let mut image = egui::Rect::NOTHING;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    image = display.draw(ui);
                    view.display_overlay(ui, machine, image);
                });
            },
        );
        (image, output)
    }

    fn click(
        ctx: &egui::Context,
        view: &mut DebugUi,
        debugger: &DebugController,
        machine: &Apple2<'_>,
        label: &str,
    ) -> Vec<DebugCommand> {
        draw(ctx, view, debugger, machine, Vec::new());
        let (_, output) = draw(ctx, view, debugger, machine, Vec::new());
        let position = text_position(&output, label);
        click_at(ctx, view, debugger, machine, position)
    }

    fn click_at(
        ctx: &egui::Context,
        view: &mut DebugUi,
        debugger: &DebugController,
        machine: &Apple2<'_>,
        position: egui::Pos2,
    ) -> Vec<DebugCommand> {
        draw(
            ctx,
            view,
            debugger,
            machine,
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        )
        .0
    }

    fn text_position(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        text_bounds(output, label).center()
    }

    fn widget_rect(output: &egui::FullOutput, label: &str) -> egui::Rect {
        let text = text_bounds(output, label);
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.rect.contains_rect(text) => Some(rect.rect),
                _ => None,
            })
            .min_by(|a, b| a.area().total_cmp(&b.area()))
            .expect("Missing widget frame")
    }

    fn press_key(
        ctx: &egui::Context,
        view: &mut DebugUi,
        debugger: &DebugController,
        machine: &Apple2<'_>,
        key: egui::Key,
    ) -> Vec<DebugCommand> {
        let events = [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .collect();
        draw(ctx, view, debugger, machine, events).0
    }

    fn text_bounds(output: &egui::FullOutput, label: &str) -> egui::Rect {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    // Galleys can share a paragraph origin; use the actual painted bounds.
                    Some(text.galley.mesh_bounds.translate(text.pos.to_vec2()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing debugger control: {label}"))
    }

    fn hover(
        ctx: &egui::Context,
        view: &mut DebugUi,
        debugger: &DebugController,
        machine: &Apple2<'_>,
        label: &str,
    ) -> egui::FullOutput {
        draw(ctx, view, debugger, machine, Vec::new());
        let (_, output) = draw(ctx, view, debugger, machine, Vec::new());
        hover_at(ctx, view, debugger, machine, text_position(&output, label))
    }

    fn hover_at(
        ctx: &egui::Context,
        view: &mut DebugUi,
        debugger: &DebugController,
        machine: &Apple2<'_>,
        position: egui::Pos2,
    ) -> egui::FullOutput {
        ctx.all_styles_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.tooltip_grace_time = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        draw(
            ctx,
            view,
            debugger,
            machine,
            vec![egui::Event::PointerMoved(position)],
        );
        // Let egui's post-click tooltip suppression expire.
        for _ in 0..8 {
            draw(ctx, view, debugger, machine, Vec::new());
        }
        draw(ctx, view, debugger, machine, Vec::new()).1
    }

    fn contains_text(output: &egui::FullOutput, expected: &str) -> bool {
        output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().contains(expected))
        })
    }

    #[test]
    fn arrow_selection_follows_display_order_and_clamps_to_view_bounds() {
        use egui::Key::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp};
        for (region, layout, page2, start, key, expected) in [
            (
                MemoryRegion::Ram,
                RamView::Linear,
                false,
                0x000f,
                ArrowRight,
                0x0010,
            ),
            (
                MemoryRegion::Ram,
                RamView::Linear,
                false,
                0x0010,
                ArrowLeft,
                0x000f,
            ),
            (
                MemoryRegion::Ram,
                RamView::Linear,
                false,
                0x0005,
                ArrowUp,
                0x0005,
            ),
            (
                MemoryRegion::Ram,
                RamView::Linear,
                false,
                0xbff7,
                ArrowDown,
                0xbff7,
            ),
            (
                MemoryRegion::Rom,
                RamView::Linear,
                false,
                0xd000,
                ArrowLeft,
                0xd000,
            ),
            (
                MemoryRegion::Rom,
                RamView::Linear,
                false,
                0xffff,
                ArrowRight,
                0xffff,
            ),
            (
                MemoryRegion::ZeroPage,
                RamView::Linear,
                false,
                0x00ff,
                ArrowDown,
                0x00ff,
            ),
            (
                MemoryRegion::Stack,
                RamView::Linear,
                false,
                0x01ff,
                ArrowDown,
                0x01fe,
            ),
            (
                MemoryRegion::Stack,
                RamView::Linear,
                false,
                0x0100,
                ArrowDown,
                0x0100,
            ),
            (
                MemoryRegion::Stack,
                RamView::Linear,
                false,
                0x01ff,
                ArrowUp,
                0x01ff,
            ),
            (
                MemoryRegion::Ram,
                RamView::TextLores,
                false,
                0x0785,
                ArrowDown,
                0x042d,
            ),
            (
                MemoryRegion::Ram,
                RamView::TextLores,
                true,
                0x0b85,
                ArrowDown,
                0x082d,
            ),
            (
                MemoryRegion::Ram,
                RamView::Hires,
                false,
                0x3f85,
                ArrowDown,
                0x202d,
            ),
            (
                MemoryRegion::Ram,
                RamView::Hires,
                true,
                0x5f85,
                ArrowDown,
                0x402d,
            ),
            (
                MemoryRegion::Ram,
                RamView::Hires,
                false,
                0x3ff7,
                ArrowRight,
                0x3ff7,
            ),
        ] {
            let mut inspector = MemoryInspector::new(region);
            inspector.view = layout;
            inspector.page2 = page2;
            inspector.jump(start);
            inspector.move_selection(key);
            assert_eq!(
                inspector.selected, expected,
                "{region:?}, {layout:?}, {key:?}"
            );
            assert_eq!(inspector.view, layout);
        }
    }

    #[test]
    fn memory_keyboard_enter_opens_then_submits_and_returns_to_navigation() {
        let mut machine = machine();
        machine.load_ram_direct(0, &[0xa7, 0xb6]).unwrap();
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let ctx = egui::Context::default();
        let mut view = DebugUi::default();
        view.ram.open = true;
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        assert!(press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter).is_empty());
        assert_eq!(
            view.editor.as_ref().unwrap().target,
            ValueTarget::Memory {
                space: MemorySpace::Ram,
                address: 0
            }
        );
        draw(
            &ctx,
            &mut view,
            &debugger,
            &machine,
            vec![egui::Event::Text("7F".to_owned())],
        );
        assert!(press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowLeft).is_empty());
        assert_eq!(view.ram.selected, 0);
        assert_eq!(view.editor.as_ref().unwrap().field.text, "7F");
        assert_eq!(
            press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter),
            vec![DebugCommand::Edit(DebugEdit::Poke {
                space: MemorySpace::Ram,
                address: 0,
                value: 0x7f
            })]
        );
        assert!(view.editor.is_none());
        assert_eq!(
            ctx.memory(|memory| memory.focused()),
            Some(view.ram.focus_id())
        );
        press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowRight);
        assert_eq!(view.ram.selected, 1);
        assert!(press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter).is_empty());
        assert!(view.editor.is_some());
        assert!(press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Escape).is_empty());
        assert_eq!(view.ram.selected, 1);
        assert!(view.editor.is_none());
        press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowRight);
        assert_eq!(view.ram.selected, 2);
        debugger
            .command(&mut machine, DebugCommand::Resume)
            .unwrap();
        assert!(press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter).is_empty());
        assert!(view.editor.is_none());
        assert_eq!(machine.ram().peek(0), Some(0xa7));
        assert_eq!(machine.frame_cycle(), 0);
    }

    #[test]
    fn memory_navigation_only_uses_the_focused_inspector_not_address_fields() {
        let machine = machine();
        let debugger = DebugController::default();
        let ctx = egui::Context::default();
        let mut view = DebugUi::default();
        view.ram.open = true;
        view.zero_page.open = true;
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowRight);
        assert_eq!(view.zero_page.selected, 1);
        assert_eq!(view.ram.selected, 0);
        click(&ctx, &mut view, &debugger, &machine, "0000");
        press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowDown);
        assert_eq!(view.ram.selected, 0x10);
        assert_eq!(view.zero_page.selected, 1);
        click(&ctx, &mut view, &debugger, &machine, "$0010");
        press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowLeft);
        assert_eq!(view.ram.selected, 0x10);
        assert!(press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter).is_empty());
        assert!(view.editor.is_none());
    }

    #[test]
    fn focused_memory_navigation_does_not_send_keys_to_the_emulator() {
        let mut machine = machine();
        machine.input(b'A', false, false);
        let debugger = DebugController::default();
        let ctx = egui::Context::default();
        let mut view = DebugUi::default();
        view.ram.open = true;
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let events = [egui::Key::ArrowRight, egui::Key::Enter, egui::Key::F5]
            .into_iter()
            .map(|key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .chain(std::iter::once(egui::Event::Text("Q".to_owned())))
            .collect();
        let mut requests = crate::input::HostRequests::default();
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 1400.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                requests = crate::input::handle_input(&mut machine, &ctx, false);
                egui::CentralPanel::default().show(ui, |_| {});
                assert!(view.inspectors(&ctx, &machine, false).is_empty());
            },
        );
        assert!(requests.toggle_pause);
        assert_eq!(view.ram.selected, 1);
        assert_eq!(machine.peek(0xc000), Some(0xc1));
        assert_eq!(machine.frame_cycle(), 0);
    }

    #[test]
    fn memory_keyboard_scrolling_only_moves_when_selection_leaves_the_viewport() {
        let machine = machine();
        let debugger = DebugController::default();
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
        let mut view = DebugUi::default();
        view.ram.open = true;
        let visible_rows = |output: &egui::FullOutput| -> Vec<usize> {
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text().len() == 4 => {
                        let bounds = text.galley.mesh_bounds.translate(text.pos.to_vec2());
                        u16::from_str_radix(text.galley.text(), 16)
                            .ok()
                            .filter(|_| shape.clip_rect.contains_rect(bounds))
                            .map(|address| usize::from(address) / 16)
                    }
                    _ => None,
                })
                .collect()
        };
        let settle = |view: &mut DebugUi| {
            draw(&ctx, view, &debugger, &machine, Vec::new());
            draw(&ctx, view, &debugger, &machine, Vec::new()).1
        };
        let initial = settle(&mut view);
        let top = text_bounds(&initial, "0000").top();
        let pitch = text_bounds(&initial, "0010").top() - top;
        let last = *visible_rows(&initial).iter().max().unwrap();
        assert!(last > 2);
        press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowDown);
        let output = settle(&mut view);
        assert!(
            (text_bounds(&output, "0000").top() - top).abs() < 1.0,
            "Moving within the viewport must not scroll"
        );
        for _ in 1..last {
            press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowDown);
        }
        let before = settle(&mut view);
        assert!((text_bounds(&before, "0000").top() - top).abs() < 1.0);
        let anchor = text_bounds(&before, "0010").top();
        press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowDown);
        assert_eq!(usize::from(view.ram.selected) / 16, last + 1);
        let after = settle(&mut view);
        let distance = anchor - text_bounds(&after, "0010").top();
        assert!(
            distance > 0.0 && distance <= pitch + 1.0,
            "Crossing the bottom must scroll at most one row, not jump to the top: {distance}"
        );
        assert!(visible_rows(&after).contains(&(last + 1)));
        for _ in 0..2 {
            press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowDown);
        }
        let output = settle(&mut view);
        let first = *visible_rows(&output).iter().min().unwrap();
        assert!(first > 0);
        for _ in first..usize::from(view.ram.selected) / 16 {
            press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowUp);
        }
        let before = settle(&mut view);
        let anchor_label = format!("{:04X}", (first + 1) * 16);
        let anchor = text_bounds(&before, &anchor_label).top();
        press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowUp);
        let after = settle(&mut view);
        let distance = text_bounds(&after, &anchor_label).top() - anchor;
        assert!(
            distance > 0.0 && distance <= pitch + 1.0,
            "Crossing the top must scroll at most one row: {distance}"
        );
        assert!(visible_rows(&after).contains(&(first - 1)));
        view.ram.jump(0x10);
        settle(&mut view);
        press_key(&ctx, &mut view, &debugger, &machine, egui::Key::ArrowUp);
        let at_top = settle(&mut view);
        assert_eq!(view.ram.selected, 0);
        for label in ["ADDR", "00", "0F", "0000"] {
            assert!(
                (text_bounds(&at_top, label).top() - text_bounds(&initial, label).top()).abs()
                    < 1.0,
                "Reaching the first row must restore the header and initial scroll position: {label}"
            );
        }
    }

    #[test]
    fn memory_keyboard_navigation_reveals_selection_vertically_and_horizontally() {
        let mut machine = machine();
        let bytes: Vec<_> = (0x80..=0xa7).collect();
        machine.load_ram_direct(0x400, &bytes).unwrap();
        let debugger = DebugController::default();
        for video in [false, true] {
            let ctx = egui::Context::default();
            let mut view = DebugUi::default();
            view.ram.open = true;
            if video {
                view.ram.view = RamView::TextLores;
                view.ram.jump(0x400);
            }
            draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            for _ in 0..if video { 39 } else { 20 } {
                press_key(
                    &ctx,
                    &mut view,
                    &debugger,
                    &machine,
                    if video {
                        egui::Key::ArrowRight
                    } else {
                        egui::Key::ArrowDown
                    },
                );
            }
            for _ in 0..12 {
                draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            }
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            let (expected, label) = if video {
                (0x427, "A7")
            } else {
                (0x140, "0140")
            };
            assert_eq!(view.ram.selected, expected);
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text)
                    if text.galley.text() == label
                        && shape.clip_rect.contains_rect(text.galley.mesh_bounds.translate(text.pos.to_vec2())))
            }), "Selected cell must be fully visible: video={video}");
        }
    }

    #[test]
    fn register_editors_submit_values_that_apply_only_after_dispatch() {
        let mut machine = machine();
        machine
            .load_ram_direct(0x800, &[0xa9, 0x11, 0xa2, 0x22, 0xa0, 0x33])
            .unwrap();
        machine.reset_at(Some(0x800));
        for _ in 0..4 {
            step_instruction(&mut machine);
        }
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        for (text, target, value, edit) in [
            ("0806", ValueTarget::Pc, "ABCD", DebugEdit::Pc(0xabcd)),
            (
                "FD",
                ValueTarget::Register(ByteRegister::S),
                "FF",
                DebugEdit::Register {
                    register: ByteRegister::S,
                    value: 0xff,
                },
            ),
            (
                "24",
                ValueTarget::Register(ByteRegister::P),
                "00",
                DebugEdit::Register {
                    register: ByteRegister::P,
                    value: 0,
                },
            ),
            (
                "11",
                ValueTarget::Register(ByteRegister::A),
                "42",
                DebugEdit::Register {
                    register: ByteRegister::A,
                    value: 0x42,
                },
            ),
            (
                "22",
                ValueTarget::Register(ByteRegister::X),
                "80",
                DebugEdit::Register {
                    register: ByteRegister::X,
                    value: 0x80,
                },
            ),
            (
                "33",
                ValueTarget::Register(ByteRegister::Y),
                "80",
                DebugEdit::Register {
                    register: ByteRegister::Y,
                    value: 0x80,
                },
            ),
        ] {
            let before = debugger.snapshot(&machine).registers;
            assert!(click(&ctx, &mut view, &debugger, &machine, text).is_empty());
            assert_eq!(view.editor.as_ref().unwrap().target, target);
            view.editor.as_mut().unwrap().field.text = value.to_owned();
            let commands = press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter);
            assert_eq!(commands, vec![DebugCommand::Edit(edit)]);
            assert!(view.editor.is_none());
            assert_eq!(debugger.snapshot(&machine).registers, before);
            debugger.command(&mut machine, commands[0]).unwrap();
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            assert!(contains_text(&output, value));
            assert_ne!(debugger.snapshot(&machine).registers, before);
        }
    }

    #[test]
    fn edit_validation_rejects_overflow_and_escape_discards_drafts() {
        let mut machine = machine();
        machine.load_ram_direct(0, &[0xa7]).unwrap();
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let ctx = egui::Context::default();
        let mut view = DebugUi::default();
        view.ram.open = true;
        click(&ctx, &mut view, &debugger, &machine, "A7");
        for invalid in ["", "F", "100", "-1", "+F", "GZ"] {
            view.editor.as_mut().unwrap().field.text = invalid.to_owned();
            assert!(press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter).is_empty());
            assert!(view.editor.as_ref().unwrap().field.error.is_some());
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            assert!(contains_text(
                &output,
                "Enter exactly 2 hexadecimal digits."
            ));
        }
        assert!(press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Escape).is_empty());
        assert!(view.editor.is_none());
        let mut editor = ValueEditor::new(egui::Id::new("word_validation"), ValueTarget::Pc, 0);
        editor.field.text = "10000".to_owned();
        assert!(editor.command().is_none());
        editor.field.text = "FFFF".to_owned();
        assert_eq!(
            editor.command(),
            Some(DebugCommand::Edit(DebugEdit::Pc(0xffff)))
        );
        click(&ctx, &mut view, &debugger, &machine, "A7");
        view.editor.as_mut().unwrap().field.text = "22".to_owned();
        debugger
            .command(&mut machine, DebugCommand::Resume)
            .unwrap();
        assert!(press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter).is_empty());
        assert!(view.editor.is_none());
        assert_eq!(machine.ram().peek(0), Some(0xa7));
    }

    #[test]
    fn inline_hex_fields_fit_their_digit_count() {
        let mut machine = machine();
        machine.load_ram_direct(0, &[0xa7]).unwrap();
        machine.load_ram_direct(0x800, &[0xa9, 0x41]).unwrap();
        machine.reset_at(Some(0x800));
        for _ in 0..2 {
            step_instruction(&mut machine);
        }
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        for (hex, target, replacement) in [
            ("FD", ValueTarget::Register(ByteRegister::S), "00"),
            ("0802", ValueTarget::Pc, "0000"),
            (
                "A7",
                ValueTarget::Memory {
                    space: MemorySpace::Ram,
                    address: 0,
                },
                "00",
            ),
        ] {
            let ctx = egui::Context::default();
            let mut view = DebugUi::default();
            if matches!(target, ValueTarget::Memory { .. }) {
                view.ram.open = true;
            } else {
                view.open = true;
            }
            draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            let original = text_bounds(&output, hex);
            click(&ctx, &mut view, &debugger, &machine, hex);
            draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            let editor = view.editor.as_ref().unwrap();
            assert_eq!(editor.target, target);
            let id = editor.id;
            assert_eq!(
                ctx.memory(|memory| memory.focused()),
                Some(id),
                "Inline field must receive focus: {target:?}"
            );
            let field = ctx
                .read_response(id)
                .expect("Inline text field must be present");
            assert!(
                field.rect.width() <= original.width() + 6.0,
                "{target:?} field is wider than its hex digits: {:?}, {original:?}",
                field.rect
            );
            draw(
                &ctx,
                &mut view,
                &debugger,
                &machine,
                vec![egui::Event::Text(replacement.to_owned())],
            );
            assert_eq!(view.editor.as_ref().unwrap().field.text, replacement);
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            let field = ctx.read_response(id).unwrap();
            assert!(field.rect.width() <= original.width() + 6.0);
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text)
                    if text.galley.text() == replacement
                        && field.rect.contains_rect(text.galley.mesh_bounds.translate(text.pos.to_vec2()))
                        && shape.clip_rect.contains_rect(text.galley.mesh_bounds.translate(text.pos.to_vec2())))
            }), "Inline text must fit without clipping: {target:?}");
        }
    }

    #[test]
    fn inline_edit_preserves_memory_layout_and_cancels_on_outside_click() {
        let mut machine = machine();
        let bytes: Vec<_> = (0x80..=0x8f).collect();
        machine.load_ram_direct(0, &bytes).unwrap();
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let ctx = egui::Context::default();
        let mut view = DebugUi::default();
        view.ram.open = true;
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let (_, before) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let last_byte = text_bounds(&before, "8F");
        let ascii = text_bounds(&before, "|................|");
        click(&ctx, &mut view, &debugger, &machine, "87");
        let (_, output) = draw(
            &ctx,
            &mut view,
            &debugger,
            &machine,
            vec![egui::Event::Text("ab".to_owned())],
        );
        assert_eq!(view.editor.as_ref().unwrap().field.text, "ab");
        assert!((text_bounds(&output, "8F").left() - last_byte.left()).abs() < 1.0);
        assert!((text_bounds(&output, "|................|").left() - ascii.left()).abs() < 1.0);
        assert!(!contains_text(&output, "Apply"));
        assert!(
            ctx.memory(|memory| memory.area_rect(egui::Id::new("debug_value_editor")))
                .is_none()
        );
        assert!(click(&ctx, &mut view, &debugger, &machine, "0000").is_empty());
        assert!(view.editor.is_none());
        assert_eq!(machine.ram().peek(7), Some(0x87));
    }

    #[test]
    fn inline_edit_switches_cells_without_applying_the_previous_draft() {
        let mut machine = machine();
        machine.load_ram_direct(0, &[0xa7, 0xb6]).unwrap();
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let ctx = egui::Context::default();
        let mut view = DebugUi::default();
        view.ram.open = true;
        for (from, to, address, value) in [("A7", "B6", 1, 0xb6), ("B6", "A7", 0, 0xa7)] {
            click(&ctx, &mut view, &debugger, &machine, from);
            view.editor.as_mut().unwrap().field.text = "FF".to_owned();
            assert!(click(&ctx, &mut view, &debugger, &machine, to).is_empty());
            draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            assert_eq!(
                view.editor.as_ref().unwrap().target,
                ValueTarget::Memory {
                    space: MemorySpace::Ram,
                    address
                }
            );
            assert_eq!(
                press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter),
                vec![DebugCommand::Edit(DebugEdit::Poke {
                    space: MemorySpace::Ram,
                    address,
                    value
                })]
            );
            assert!(view.editor.is_none());
        }
        assert_eq!(machine.ram().peek(0), Some(0xa7));
        assert_eq!(machine.ram().peek(1), Some(0xb6));
    }

    #[test]
    fn inline_edit_is_discarded_when_its_cell_or_window_is_hidden() {
        let mut machine = machine();
        machine.load_ram_direct(0, &[0xa7]).unwrap();
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let ctx = egui::Context::default();
        let mut view = DebugUi::default();
        view.ram.open = true;
        for close_window in [false, true] {
            view.ram.jump(0);
            click(&ctx, &mut view, &debugger, &machine, "A7");
            view.editor.as_mut().unwrap().field.text = "FF".to_owned();
            if close_window {
                view.ram.open = false;
            } else {
                view.ram.jump(0x2000);
            }
            assert!(
                draw(&ctx, &mut view, &debugger, &machine, Vec::new())
                    .0
                    .is_empty()
            );
            assert!(view.editor.is_none());
            assert!(press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter).is_empty());
        }
        assert_eq!(machine.ram().peek(0), Some(0xa7));
    }

    #[test]
    fn numeric_editor_accepts_typed_values_and_enter_submits_once() {
        let mut machine = machine();
        machine.load_ram_direct(0, &[0xa7]).unwrap();
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let ctx = egui::Context::default();
        let mut view = DebugUi::default();
        view.ram.open = true;
        click(&ctx, &mut view, &debugger, &machine, "A7");
        draw(
            &ctx,
            &mut view,
            &debugger,
            &machine,
            vec![egui::Event::Text("7F0".to_owned())],
        );
        assert_eq!(view.editor.as_ref().unwrap().field.text, "7F");
        let (commands, _) = draw(
            &ctx,
            &mut view,
            &debugger,
            &machine,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_eq!(
            commands,
            vec![DebugCommand::Edit(DebugEdit::Poke {
                space: MemorySpace::Ram,
                address: 0,
                value: 0x7f
            })]
        );
        assert!(view.editor.is_none());
        assert!(
            draw(&ctx, &mut view, &debugger, &machine, Vec::new())
                .0
                .is_empty()
        );
        view.ram.open = false;
        view.open = true;
        click(&ctx, &mut view, &debugger, &machine, "0000");
        draw(
            &ctx,
            &mut view,
            &debugger,
            &machine,
            vec![egui::Event::Text("cafe0".to_owned())],
        );
        assert_eq!(view.editor.as_ref().unwrap().field.text, "cafe");
        assert_eq!(
            press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter),
            vec![DebugCommand::Edit(DebugEdit::Pc(0xcafe))]
        );
        assert!(view.editor.is_none());
    }

    #[test]
    fn flags_and_bus_controls_emit_edits_only_when_paused() {
        let mut machine = machine();
        machine.reset();
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let mut debugger = DebugController::default();
        for label in [" C ", " I ", "RDY", "IRQ", "WRITE"] {
            assert!(click(&ctx, &mut view, &debugger, &machine, label).is_empty());
        }
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        for (label, edit) in [
            (
                " C ",
                DebugEdit::StatusFlag {
                    flag: StatusFlag::C,
                    active: true,
                },
            ),
            (
                " I ",
                DebugEdit::StatusFlag {
                    flag: StatusFlag::I,
                    active: false,
                },
            ),
            (
                "RDY",
                DebugEdit::BusSignal {
                    signal: BusSignal::Rdy,
                    active: false,
                },
            ),
            (
                "IRQ",
                DebugEdit::BusSignal {
                    signal: BusSignal::Irq,
                    active: true,
                },
            ),
            ("WRITE", DebugEdit::BusRead(true)),
        ] {
            assert_eq!(
                click(&ctx, &mut view, &debugger, &machine, label),
                vec![DebugCommand::Edit(edit)]
            );
        }
        // A unique address/data pair makes the value controls unambiguous in the panel.
        machine.reset_at(Some(0x800));
        for _ in 0..7 {
            machine.step_cycle();
        }
        let snapshot = debugger.snapshot(&machine);
        for (label, target, initial, text, edit) in [
            (
                format!("{:04X}", snapshot.bus.address),
                ValueTarget::BusAddress,
                snapshot.bus.address,
                "1234",
                DebugEdit::BusAddress(0x1234),
            ),
            (
                format!("{:02X}", snapshot.bus.data),
                ValueTarget::BusData,
                u16::from(snapshot.bus.data),
                "56",
                DebugEdit::BusData(0x56),
            ),
        ] {
            click(&ctx, &mut view, &debugger, &machine, &label);
            let editor = view.editor.as_ref().unwrap();
            assert_eq!(editor.target, target);
            assert_eq!(
                u16::from_str_radix(&editor.field.text, 16).unwrap(),
                initial
            );
            draw(
                &ctx,
                &mut view,
                &debugger,
                &machine,
                vec![egui::Event::Text(text.to_owned())],
            );
            assert_eq!(
                press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter),
                vec![DebugCommand::Edit(edit)]
            );
        }
    }

    #[test]
    fn mapped_poke_validates_drafts_and_applies_only_after_dispatch() {
        let mut machine = machine();
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let mut debugger = DebugController::default();
        assert!(click(&ctx, &mut view, &debugger, &machine, "Poke").is_empty());
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        assert_eq!(
            click(&ctx, &mut view, &debugger, &machine, "Poke"),
            vec![DebugCommand::Edit(DebugEdit::Poke {
                space: MemorySpace::Mapped,
                address: 0,
                value: 0,
            })]
        );
        view.memory_address.text = "$0020".to_owned();
        click(&ctx, &mut view, &debugger, &machine, "Peek");
        assert_eq!(view.memory_data.text, "$00");
        view.memory_data.text = "$A5".to_owned();
        let commands = click(&ctx, &mut view, &debugger, &machine, "Poke");
        assert_eq!(
            commands,
            vec![DebugCommand::Edit(DebugEdit::Poke {
                space: MemorySpace::Mapped,
                address: 0x20,
                value: 0xa5
            }),]
        );
        assert_eq!(machine.peek(0x20), Some(0));
        debugger.command(&mut machine, commands[0]).unwrap();
        assert_eq!(machine.peek(0x20), Some(0xa5));
        click(&ctx, &mut view, &debugger, &machine, "Peek");
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        assert_eq!(view.memory_data.text, "$A5");
        assert!(contains_text(&output, "$A5"));
        view.memory_data.text = "$100".to_owned();
        assert!(click(&ctx, &mut view, &debugger, &machine, "Poke").is_empty());
        assert!(view.memory_data.error.is_some());
        view.memory_data.text = "255".to_owned();
        view.memory_address.text = "$10000".to_owned();
        assert!(click(&ctx, &mut view, &debugger, &machine, "Poke").is_empty());
        assert!(view.memory_address.error.is_some());
        machine.input(b'A', false, false);
        view.memory_address.text = "$C010".to_owned();
        view.memory_data.text = "$00".to_owned();
        let commands = click(&ctx, &mut view, &debugger, &machine, "Poke");
        let error = debugger.command(&mut machine, commands[0]).unwrap_err();
        assert_eq!(error, crate::debugger::DebugError::PokeUnsupported(0xc010));
        view.command_error = Some(error.to_string());
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        assert!(contains_text(&output, "$C010"));
        assert!(contains_text(&output, "no changes were made"));
        assert_eq!(machine.peek(0xc000), Some(0xc1));
        assert_eq!(machine.peek(0x20), Some(0xa5));
        assert_eq!(machine.frame_cycle(), 0);
    }

    #[test]
    fn memory_field_enter_shortcuts_keep_peek_and_poke_separate() {
        let mut machine = machine();
        machine.load_ram_direct(0x20, &[0x7f]).unwrap();
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        click(&ctx, &mut view, &debugger, &machine, "$0000");
        view.memory_address.text = "$0020".to_owned();
        assert!(press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter).is_empty());
        assert_eq!(view.memory_data.text, "$7F");
        click(&ctx, &mut view, &debugger, &machine, "$7F");
        view.memory_data.text = "$A5".to_owned();
        let commands = press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter);
        assert_eq!(
            commands,
            vec![DebugCommand::Edit(DebugEdit::Poke {
                space: MemorySpace::Mapped,
                address: 0x20,
                value: 0xa5,
            })]
        );
        assert_eq!(view.memory_data.text, "$A5");
        assert_eq!(machine.peek(0x20), Some(0x7f));
        debugger.command(&mut machine, commands[0]).unwrap();
        assert_eq!(machine.peek(0x20), Some(0xa5));
        assert_eq!(machine.frame_cycle(), 0);
    }

    #[test]
    fn memory_byte_editors_keep_physical_ram_and_rom_targets_distinct() {
        let mut machine = machine();
        machine.load_ram_direct(0, &[0xa7]).unwrap();
        machine.load_ram_direct(0x100, &[0xb6]).unwrap();
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        for (region, address, byte, decimal, binary) in [
            (MemoryRegion::Ram, 0, "A7", 167, "1010 0111"),
            (MemoryRegion::Rom, 0xd000, "EA", 234, "1110 1010"),
            (MemoryRegion::ZeroPage, 0, "A7", 167, "1010 0111"),
            (MemoryRegion::Stack, 0x100, "B6", 182, "1011 0110"),
        ] {
            let ctx = egui::Context::default();
            let mut view = DebugUi::default();
            let inspector = match region {
                MemoryRegion::Ram => &mut view.ram,
                MemoryRegion::Rom => &mut view.rom,
                MemoryRegion::ZeroPage => &mut view.zero_page,
                MemoryRegion::Stack => &mut view.stack,
            };
            inspector.open = true;
            inspector.jump(address);
            let space = region.space();
            debugger
                .command(&mut machine, DebugCommand::Resume)
                .unwrap();
            let output = hover(&ctx, &mut view, &debugger, &machine, byte);
            assert!(contains_text(
                &output,
                &format!("DEC {decimal}\nBIN {binary}\nASCII ·")
            ));
            assert!(contains_text(&output, "Pause execution to edit bytes."));
            assert!(click(&ctx, &mut view, &debugger, &machine, byte).is_empty());
            assert!(view.editor.is_none());
            debugger.command(&mut machine, DebugCommand::Pause).unwrap();
            assert!(click(&ctx, &mut view, &debugger, &machine, byte).is_empty());
            assert_eq!(
                view.editor.as_ref().unwrap().target,
                ValueTarget::Memory { space, address }
            );
            view.editor.as_mut().unwrap().field.text = "55".to_owned();
            assert_eq!(
                press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Enter),
                vec![DebugCommand::Edit(DebugEdit::Poke {
                    space,
                    address,
                    value: 0x55
                }),]
            );
            assert_eq!(machine.ram().peek(0), Some(0xa7));
            assert_eq!(machine.ram().peek(0x100), Some(0xb6));
            assert_eq!(machine.rom().peek(0xd000), Some(0xea));
        }
    }

    #[test]
    fn page_inspectors_open_independently_and_show_only_their_page() {
        let mut machine = machine();
        machine.input(b'A', false, false);
        let debugger = DebugController::default();
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        assert!(click(&ctx, &mut view, &debugger, &machine, "Zero Page").is_empty());
        assert!(view.zero_page.open && !view.stack.open);
        assert!(click(&ctx, &mut view, &debugger, &machine, "Stack").is_empty());
        assert!(view.zero_page.open && view.stack.open);
        assert!(!view.ram.open && !view.rom.open);
        view.open = false;
        assert!(view.any_open());
        for (zero_page, first, last, last_address, outside) in [
            (true, "0000", "00F0", 0xff, "0100"),
            (false, "01FF", "0100", 0x100, "0200"),
        ] {
            view.zero_page.open = zero_page;
            view.stack.open = !zero_page;
            assert!(view.any_open());
            draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            text_bounds(&output, first);
            assert!(!contains_text(&output, outside));
            if zero_page {
                view.zero_page.jump(last_address);
            } else {
                view.stack.jump(last_address);
            }
            draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            text_bounds(&output, last);
            assert!(!contains_text(&output, outside));
            assert!(!contains_text(&output, "Text/Lores"));
        }
        view.stack.open = false;
        assert!(!view.any_open());
        assert_eq!(machine.frame_cycle(), 0);
        assert_eq!(machine.peek(0xc000), Some(0xc1));
    }

    #[test]
    fn stack_view_shows_one_byte_per_row_in_descending_address_order() {
        let mut machine = machine();
        machine
            .load_ram_direct(0x1f8, &[0xa7, 0xa6, 0xa5, 0xa4, 0xa3, 0xa2, 0xa1, 0xa0])
            .unwrap();
        machine.reset();
        step_instruction(&mut machine);
        let cycles = machine.frame_cycle();
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        let mut view = DebugUi::default();
        view.stack.open = true;
        let debugger = DebugController::default();
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let address_column = text_bounds(&output, "ADDR");
        let byte_column = text_bounds(&output, "BYTE");
        let window_id = ctx
            .layer_id_at(address_column.center())
            .expect("Stack window must have a layer")
            .id;
        let window = ctx
            .memory(|memory| memory.area_rect(window_id))
            .expect("Stack window must be open");
        assert!(
            window.width() <= 270.0,
            "Stack window is too wide: {window:?}"
        );
        for label in ["$01FF", "Go", "Go to S", "ADDR", "BYTE", "<- S"] {
            assert!(
                window.contains_rect(text_bounds(&output, label)),
                "Stack control overflows: {label}"
            );
        }
        let mut previous_bottom = address_column.bottom();
        for row in 0..8 {
            let address = text_bounds(&output, &format!("{:04X}", 0x1ff - row));
            let byte = text_bounds(&output, &format!("{:02X}", 0xa0 + row));
            assert!(address.top() > previous_bottom);
            assert!((address.left() - address_column.left()).abs() < 1.5);
            assert!(
                (byte.left() - byte_column.left()).abs() < 3.0,
                "Byte and header columns differ: {byte:?}, {byte_column:?}"
            );
            assert!((address.center().y - byte.center().y).abs() < 3.0);
            previous_bottom = address.bottom();
        }
        let marker = text_bounds(&output, "<- S");
        let address = text_bounds(&output, "01FD");
        let byte = text_bounds(&output, "A2");
        assert!(marker.left() > byte.right());
        let highlight = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.fill == SELECTED && rect.rect.contains_rect(address) =>
                {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("S row must have a background highlight");
        assert!(highlight.contains_rect(address));
        assert!(highlight.contains_rect(byte));
        assert!(!highlight.intersects(marker));
        assert!(!highlight.contains_rect(text_bounds(&output, "01FE")));
        assert!(!contains_text(&output, "S FD"));
        assert!(!contains_text(&output, "NEXT PUSH"));
        assert!(!contains_text(&output, "NEXT PULL"));
        assert!(!contains_text(&output, "Next push"));
        assert!(!contains_text(&output, "Next pull"));
        assert!(!contains_text(&output, "Go to PC"));
        assert!(!output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().starts_with('|'))
        }));
        assert_eq!(machine.frame_cycle(), cycles);
    }

    #[test]
    fn stack_highlight_tracks_s_without_marking_adjacent_bytes() {
        let mut machine = machine();
        machine
            .load_ram_direct(0x800, &[0xa2, 0xff, 0x9a, 0xa9, 0xa7, 0x48, 0x68])
            .unwrap();
        machine.load_ram_direct(0x100, &[0xb6]).unwrap();
        machine.load_ram_direct(0x1ff, &[0xa7]).unwrap();
        machine.reset_at(Some(0x800));
        for _ in 0..3 {
            step_instruction(&mut machine);
        }
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        let mut view = DebugUi::default();
        view.stack.open = true;
        let debugger = DebugController::default();
        for (instructions, s, pointer) in [(0, 0xff_u8, true), (2, 0xfe, false), (1, 0xff, true)] {
            for _ in 0..instructions {
                step_instruction(&mut machine);
            }
            let cycles = machine.frame_cycle();
            view.stack.jump(0x1ff);
            draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            assert_eq!(machine.cpu().registers().s(), s);
            let marker = text_bounds(&output, "<- S");
            let address = text_bounds(&output, &format!("01{s:02X}"));
            let highlight = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == SELECTED && rect.rect.contains_rect(address) =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("S row must have a background highlight");
            assert!(highlight.contains_rect(address));
            assert!(!highlight.intersects(marker));
            assert_eq!(highlight.contains_rect(text_bounds(&output, "A7")), pointer);
            assert_eq!(
                highlight.contains_rect(text_bounds(&output, "01FF")),
                pointer
            );
            assert_eq!(
                highlight.contains_rect(text_bounds(&output, "01FE")),
                !pointer
            );
            let format = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "A7" => {
                        Some(&text.galley.job.sections[0].format)
                    }
                    _ => None,
                })
                .expect("Stack byte 01FF must be visible");
            assert_eq!(format.underline.width, 0.0);
            let output = hover(&ctx, &mut view, &debugger, &machine, "A7");
            assert!(contains_text(&output, "Address 01FF"));
            for removed in ["Next push", "Next pull", "NEXT PUSH", "NEXT PULL"] {
                assert!(!contains_text(&output, removed));
            }
            assert_eq!(machine.frame_cycle(), cycles);
        }
        view.stack.jump(0x100);
        let output = hover(&ctx, &mut view, &debugger, &machine, "B6");
        assert!(contains_text(
            &output,
            "Address 0100\nDEC 182\nBIN 1011 0110\nASCII ·\nPause execution to edit bytes."
        ));
        assert!(!contains_text(&output, "Next pull"));
        assert_eq!(machine.ram().peek(0x100), Some(0xb6));
        assert!(click(&ctx, &mut view, &debugger, &machine, "Go to S").is_empty());
        assert_eq!(view.stack.selected, 0x1ff);
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        text_bounds(&output, "01FF");
    }

    #[test]
    fn linear_memory_windows_fit_ascii_without_excess_right_padding() {
        let machine = machine();
        let debugger = DebugController::default();
        for region in [MemoryRegion::Ram, MemoryRegion::Rom, MemoryRegion::ZeroPage] {
            let ctx = egui::Context::default();
            let mut view = DebugUi::default();
            let inspector = match region {
                MemoryRegion::Ram => &mut view.ram,
                MemoryRegion::Rom => &mut view.rom,
                MemoryRegion::ZeroPage => &mut view.zero_page,
                MemoryRegion::Stack => &mut view.stack,
            };
            inspector.open = true;
            draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            let header = text_bounds(&output, "ADDR");
            assert!(!contains_text(&output, "Go to PC"));
            let layer = ctx
                .layer_id_at(header.center())
                .expect("Memory window must have a layer");
            let window = ctx
                .memory(|memory| memory.area_rect(layer.id))
                .expect("Memory window must be open");
            let ascii = text_bounds(&output, "|................|");
            assert!(
                window.contains_rect(ascii),
                "{} clips ASCII: {window:?}, {ascii:?}",
                region.title()
            );
            let gap = window.right() - ascii.right();
            assert!(
                gap <= 32.0,
                "{} has excess right padding: {gap}; window {window:?}, ASCII {ascii:?}",
                region.title()
            );
            assert!(
                output.shapes.iter().any(|shape| {
                    matches!(&shape.shape, egui::Shape::Text(text)
                    if text.galley.text() == "|................|"
                        && shape.clip_rect.contains_rect(ascii))
                }),
                "{} clips the ASCII column inside its scroll area",
                region.title()
            );
        }
    }

    #[test]
    fn editable_memory_cells_keep_sixteen_bytes_and_ascii_aligned() {
        let mut machine = machine();
        let bytes: Vec<_> = (0x80..=0x8f).collect();
        machine.load_ram_direct(0, &bytes).unwrap();
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let ctx = egui::Context::default();
        let mut view = DebugUi::default();
        view.ram.open = true;
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let address = text_bounds(&output, "0000");
        let mut right = address.right();
        for (column, byte) in bytes.into_iter().enumerate() {
            let bounds = text_bounds(&output, &format!("{byte:02X}"));
            let header = text_bounds(&output, &format!("{column:02X}"));
            assert!(header.bottom() < bounds.top());
            assert!((header.center().x - bounds.center().x).abs() < 1.5);
            assert!(bounds.left() > right);
            assert!((bounds.top() - address.top()).abs() < 1.0);
            right = bounds.right();
        }
        let ascii = text_bounds(&output, "|................|");
        assert!(ascii.left() > right);
        assert!(
            (ascii.center().y - address.center().y).abs() < 2.0,
            "ASCII and address are on different rows: {ascii:?}, {address:?}"
        );
        assert!(
            ascii.right() < 720.0,
            "Memory row overflowed its window: {ascii:?}"
        );
    }

    #[test]
    fn panel_emits_commands_without_advancing_the_machine_and_disables_running_steps() {
        let mut machine = machine();
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let mut debugger = DebugController::default();
        for label in [
            "\u{23ED} Cycle",
            "\u{23ED} Instruction",
            "\u{23ED} Line",
            "\u{23ED} Frame",
            "\u{23ED} HBL",
            "\u{23ED} VBL",
        ] {
            assert!(click(&ctx, &mut view, &debugger, &machine, label).is_empty());
        }
        assert_eq!(
            click(&ctx, &mut view, &debugger, &machine, "\u{23F8}"),
            vec![DebugCommand::Pause]
        );
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        for (label, command) in [
            ("\u{23ED} Cycle", DebugCommand::Step(StepKind::Cycle)),
            (
                "\u{23ED} Instruction",
                DebugCommand::Step(StepKind::Instruction),
            ),
            ("\u{23ED} Line", DebugCommand::Step(StepKind::Scanline)),
            ("\u{23ED} Frame", DebugCommand::Step(StepKind::Frame)),
            ("\u{23ED} HBL", DebugCommand::Step(StepKind::Hbl)),
            ("\u{23ED} VBL", DebugCommand::Step(StepKind::Vbl)),
            ("\u{25B6}", DebugCommand::Resume),
        ] {
            assert_eq!(
                click(&ctx, &mut view, &debugger, &machine, label),
                vec![command]
            );
        }
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Scanline))
            .unwrap();
        for label in [
            "\u{23ED} Line",
            "\u{23ED} Frame",
            "\u{23ED} HBL",
            "\u{23ED} VBL",
        ] {
            assert!(click(&ctx, &mut view, &debugger, &machine, label).is_empty());
        }
        assert_eq!(machine.frame_cycle(), 0);
    }

    #[test]
    fn routine_execution_states_hide_messages_without_moving_the_controls() {
        let mut machine = machine();
        machine
            .load_ram_direct(0x800, &[0xea, 0x4c, 0x00, 0x08])
            .unwrap();
        machine.reset_at(Some(0x800));
        let mut debugger = DebugController::default();
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        assert!(contains_text(&output, "RUNNING"));
        assert!(!contains_text(&output, "Real-time emulation"));
        let button_y = text_position(&output, "\u{23ED} Cycle").y;
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        assert!(contains_text(&output, "PAUSED"));
        assert!(!contains_text(&output, "Paused by user"));
        assert!((text_position(&output, "\u{23ED} Cycle").y - button_y).abs() < 0.1);
        for kind in [StepKind::Cycle, StepKind::Instruction, StepKind::Frame] {
            debugger
                .command(&mut machine, DebugCommand::Step(kind))
                .unwrap();
            debugger.advance(&mut machine);
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            assert!(contains_text(&output, "PAUSED"));
            assert!(!contains_text(&output, "step complete"));
            assert!((text_position(&output, "\u{23ED} Cycle").y - button_y).abs() < 0.1);
        }
        debugger
            .command(&mut machine, DebugCommand::AddBreakpoint(0x800))
            .unwrap();
        debugger
            .command(&mut machine, DebugCommand::Resume)
            .unwrap();
        assert_eq!(
            debugger.advance(&mut machine).stopped,
            Some(StopReason::Breakpoint(0x800))
        );
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        assert!(contains_text(&output, "BREAKPOINT"));
        assert!(!contains_text(&output, "Stopped before instruction"));
        assert!((text_position(&output, "\u{23ED} Cycle").y - button_y).abs() < 0.1);
    }

    #[test]
    fn breakpoint_and_peek_fields_report_invalid_addresses_without_wrapping() {
        let machine = machine();
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let debugger = DebugController::default();
        view.breakpoint_field.text = "$10000".to_owned();
        assert!(click(&ctx, &mut view, &debugger, &machine, "Add").is_empty());
        assert!(view.breakpoint_field.error.is_some());
        view.breakpoint_field.text = "$BEEF".to_owned();
        assert_eq!(
            click(&ctx, &mut view, &debugger, &machine, "Add"),
            vec![DebugCommand::AddBreakpoint(0xbeef)]
        );
        view.memory_address.text = "-1".to_owned();
        assert!(click(&ctx, &mut view, &debugger, &machine, "Peek").is_empty());
        assert!(view.memory_address.error.is_some());
        assert_eq!(view.memory_data.text, "$00");
    }

    #[test]
    fn peek_numeric_details_are_hover_only_and_unavailable_bytes_have_no_conversions() {
        for (value, hex, expected) in [
            (Some(0x1f), "1F", Some("DEC 31\nBIN 0001 1111\nASCII ·")),
            (Some(0x20), "20", Some("DEC 32\nBIN 0010 0000\nASCII ' '")),
            (Some(0x3f), "3F", Some("DEC 63\nBIN 0011 1111\nASCII '?'")),
            (Some(0x7e), "7E", Some("DEC 126\nBIN 0111 1110\nASCII '~'")),
            (Some(0x7f), "7F", Some("DEC 127\nBIN 0111 1111\nASCII ·")),
            (Some(0xff), "FF", Some("DEC 255\nBIN 1111 1111\nASCII ·")),
            (None, "??", None),
        ] {
            let mut machine = machine();
            let address = if let Some(value) = value {
                machine.load_ram_direct(0x20, &[value]).unwrap();
                0x20
            } else {
                0xc010
            };
            machine.input(b'A', false, false);
            let ctx = egui::Context::default();
            let mut view = DebugUi {
                open: true,
                memory_address: AddressField::new(address),
                ..Default::default()
            };
            view.memory_data.text = "$A5".to_owned();
            let debugger = DebugController::default();
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            for label in ["DEC ", "BIN ", "ASCII "] {
                assert!(!contains_text(&output, label));
            }
            assert!(click(&ctx, &mut view, &debugger, &machine, "Peek").is_empty());
            let data = if value.is_some() {
                format!("${hex}")
            } else {
                hex.to_owned()
            };
            assert_eq!(view.memory_data.text, data);
            let output = hover(&ctx, &mut view, &debugger, &machine, &data);
            if let Some(expected) = expected {
                assert!(contains_text(&output, expected));
            } else {
                for label in ["DEC ", "BIN ", "ASCII "] {
                    assert!(!contains_text(&output, label));
                }
                assert!(contains_text(&output, "Peek unavailable"));
            }
            assert_eq!(machine.frame_cycle(), 0);
            assert_eq!(machine.peek(0xc000), Some(0xc1));
        }
    }

    #[test]
    fn bus_value_tooltips_show_numeric_details_without_losing_edit_guidance() {
        let mut machine = machine();
        machine.load_ram_direct(0x800, &[0xea, 0xff]).unwrap();
        machine.reset_at(Some(0x800));
        for _ in 0..2 {
            step_instruction(&mut machine);
        }
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let mut debugger = DebugController::default();
        assert_eq!(debugger.snapshot(&machine).bus.data, 0xff);
        for paused in [false, true] {
            if paused {
                debugger.command(&mut machine, DebugCommand::Pause).unwrap();
            }
            for (label, hex, expected) in [
                (
                    "ADDRESS",
                    "0801",
                    "DEC 2049\nBIN 0000 1000 0000 0001\nASCII ·",
                ),
                ("DATA", "FF", "DEC 255\nBIN 1111 1111\nASCII ·"),
            ] {
                draw(&ctx, &mut view, &debugger, &machine, Vec::new());
                let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
                let header = text_bounds(&output, label);
                let position = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == hex => {
                            let bounds = text.galley.mesh_bounds.translate(text.pos.to_vec2());
                            (bounds.top() > header.bottom()
                                && (header.left()..=header.right()).contains(&bounds.center().x))
                            .then_some(bounds.center())
                        }
                        _ => None,
                    })
                    .expect("Bus value must be visible");
                let output = hover_at(&ctx, &mut view, &debugger, &machine, position);
                assert!(contains_text(&output, expected));
                let hint = if paused {
                    format!("Click to edit {label}.")
                } else {
                    "Pause execution to edit.".to_owned()
                };
                assert!(contains_text(&output, &hint));
            }
        }
    }

    #[test]
    fn memory_card_is_compact_and_keeps_data_until_peek() {
        let mut machine = machine();
        machine.load_ram_direct(0x20, &[0xa5]).unwrap();
        machine.input(b'A', false, false);
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            memory_address: AddressField::new(0x20),
            memory_data: AddressField {
                text: "$A5".to_owned(),
                error: None,
            },
            ..Default::default()
        };
        let render = |view: &mut DebugUi| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(286.0, 360.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    style(ui);
                    view.memory(ui, &machine, true, &mut Vec::new());
                },
            )
        };
        render(&mut view);
        let output = render(&mut view);
        let input = widget_rect(&output, "$0020");
        let data = widget_rect(&output, "$A5");
        let peek = widget_rect(&output, "Peek");
        let poke = widget_rect(&output, "Poke");
        assert!(input.right() <= data.left());
        assert!((input.top() - data.top()).abs() < 1.0);
        assert!(text_bounds(&output, "Address").bottom() < input.top());
        assert!(text_bounds(&output, "Data").bottom() < data.top());
        assert!(peek.top() >= input.bottom());
        assert!(peek.right() <= poke.left());
        assert!((peek.top() - poke.top()).abs() < 1.0);
        assert!(data.right() <= 286.0);
        for text in [
            "RAM",
            "ROM",
            "Zero Page",
            "Stack",
            "Address",
            "Data",
            "$0020",
            "$A5",
            "Peek",
            "Poke",
        ] {
            assert!(
                contains_text(&output, text),
                "Missing memory readout: {text}"
            );
        }
        assert!(!contains_text(&output, "DEC "));
        assert!(!contains_text(&output, "BIN "));
        assert!(!contains_text(&output, "ASCII "));
        assert!(!contains_text(&output, "Memory-mapped peek"));
        assert!(!contains_text(&output, "Read"));
        let card = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == SURFACE => Some(rect.rect),
                _ => None,
            })
            .expect("Missing memory card");
        assert!(
            card.height() <= 190.0,
            "Memory card is too tall: {}",
            card.height()
        );
        view.memory_address = AddressField::new(0xc010);
        let output = render(&mut view);
        assert_eq!(view.memory_data.text, "$A5");
        assert!(contains_text(&output, "$A5"));
        assert!(!contains_text(&output, "??"));
        assert!(!contains_text(&output, "DEC "));
        assert!(!contains_text(&output, "BIN "));
        assert_eq!(machine.peek(0xc000), Some(0xc1));
        assert_eq!(machine.frame_cycle(), 0);
    }

    #[test]
    fn memory_button_labels_fit_inside_the_actual_buttons() {
        let ctx = egui::Context::default();
        let inspectors = [
            ("RAM", MemoryInspector::new(MemoryRegion::Ram)),
            ("ROM", MemoryInspector::new(MemoryRegion::Rom)),
            ("Zero Page", MemoryInspector::new(MemoryRegion::ZeroPage)),
            ("Stack", MemoryInspector::new(MemoryRegion::Stack)),
        ];
        let mut buttons = [egui::Rect::NOTHING; 4];
        let mut render = || {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(266.0, 110.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    style(ui);
                    for (row, pair) in inspectors.chunks_exact(2).enumerate() {
                        ui.columns(2, |columns| {
                            for (column, (name, inspector)) in pair.iter().enumerate() {
                                buttons[row * 2 + column] =
                                    inspector.button(&mut columns[column], name).rect;
                            }
                        });
                    }
                },
            )
        };
        render();
        let output = render();
        for ((name, _), button) in inspectors.iter().zip(buttons) {
            assert!(button.contains_rect(text_bounds(&output, name)));
            assert!((button.width() - buttons[0].width()).abs() < 1.0);
            assert!(button.height() <= 26.0);
        }
        for pair in buttons.chunks_exact(2) {
            assert!((pair[0].top() - pair[1].top()).abs() < 1.0);
        }
        assert!(buttons[2].top() > buttons[0].bottom());
    }

    #[test]
    fn video_ram_layouts_follow_screen_order_on_both_pages_and_exclude_holes() {
        use std::collections::BTreeSet;

        for (view, rows, base, page_size, anchors) in [
            (
                RamView::TextLores,
                24,
                0x0400_u16,
                0x0400,
                vec![
                    (0, 0x0400),
                    (1, 0x0480),
                    (7, 0x0780),
                    (8, 0x0428),
                    (15, 0x07a8),
                    (16, 0x0450),
                    (23, 0x07d0),
                ],
            ),
            (
                RamView::Hires,
                192,
                0x2000,
                0x2000,
                vec![
                    (0, 0x2000),
                    (1, 0x2400),
                    (7, 0x3c00),
                    (8, 0x2080),
                    (63, 0x3f80),
                    (64, 0x2028),
                    (127, 0x3fa8),
                    (128, 0x2050),
                    (191, 0x3fd0),
                ],
            ),
        ] {
            for page2 in [false, true] {
                let mut inspector = MemoryInspector::new(MemoryRegion::Ram);
                inspector.view = view;
                inspector.page2 = page2;
                assert_eq!(inspector.dimensions(), (40, rows));
                let page_offset = if page2 { page_size } else { 0 };
                for &(row, address) in &anchors {
                    assert_eq!(inspector.row_address(row), address + page_offset);
                    for column in 0..40 {
                        assert_eq!(
                            inspector.row_for_address(address + page_offset + column),
                            Some(row)
                        );
                    }
                }
                let mut addresses = BTreeSet::new();
                for row in 0..rows {
                    for column in 0..40 {
                        let address = inspector.row_address(row) + column;
                        assert!(
                            (base + page_offset..base + page_offset + page_size).contains(&address)
                        );
                        assert!(
                            addresses.insert(address),
                            "Duplicate screen address {address:04X}"
                        );
                    }
                }
                assert_eq!(addresses.len(), 40 * rows);
                let hole = base + page_offset + 0x78;
                assert!(!addresses.contains(&hole));
                assert_eq!(inspector.row_for_address(hole), None);
            }
        }
    }

    #[test]
    fn video_navigation_preserves_visible_rows_and_falls_back_to_linear_for_other_addresses() {
        let mut inspector = MemoryInspector::new(MemoryRegion::Ram);
        inspector.view = RamView::TextLores;
        inspector.jump(0x07f7);
        assert_eq!(inspector.view, RamView::TextLores);
        assert_eq!(inspector.jump_row, Some(23));
        inspector.jump(0xc000);
        assert!(inspector.address.error.is_some());
        assert_eq!(inspector.selected, 0x07f7);
        assert_eq!(inspector.view, RamView::TextLores);
        inspector.jump(0x0478);
        assert_eq!(inspector.view, RamView::Linear);
        assert_eq!(inspector.jump_row, Some(0x47));
        inspector.view = RamView::Hires;
        inspector.page2 = true;
        inspector.jump(0x5ff7);
        assert_eq!(inspector.view, RamView::Hires);
        assert_eq!(inspector.jump_row, Some(191));
        inspector.jump(0x1fd);
        assert_eq!(inspector.view, RamView::Linear);
        assert_eq!(inspector.jump_row, Some(0x1f));
    }

    #[test]
    fn ram_view_and_page_controls_edit_the_correct_physical_memory_without_changing_video() {
        let mut machine = machine();
        for (address, value) in [
            (0x400, 0xa7),
            (0x800, 0xb8),
            (0x2000, 0xc9),
            (0x4000, 0xda),
            (0x202f, 0xf1),
        ] {
            machine.load_ram_direct(address, &[value]).unwrap();
        }
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let ctx = egui::Context::default();
        let mut view = DebugUi::default();
        view.ram.open = true;
        let original_frame = machine.render_frame().video.to_vec();
        for (mode, page, address, byte) in [
            ("Text/Lores", "Page 1", 0x400, "A7"),
            ("Text/Lores", "Page 2", 0x800, "B8"),
            ("Hires", "Page 2", 0x4000, "DA"),
            ("Hires", "Page 1", 0x2000, "C9"),
        ] {
            assert!(click(&ctx, &mut view, &debugger, &machine, mode).is_empty());
            assert!(click(&ctx, &mut view, &debugger, &machine, page).is_empty());
            assert!(click(&ctx, &mut view, &debugger, &machine, byte).is_empty());
            let editor = view.editor.as_ref().unwrap();
            assert_eq!(
                editor.target,
                ValueTarget::Memory {
                    space: MemorySpace::Ram,
                    address
                }
            );
            assert_eq!(editor.field.text, byte);
            press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Escape);
        }
        view.ram.jump(0x202f);
        let output = hover(&ctx, &mut view, &debugger, &machine, "F1");
        assert!(
            contains_text(&output, "RAM 202F"),
            "Cell bounds: {:?}; tooltips: {:?}",
            text_bounds(&output, "F1"),
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if text.galley.text().contains("RAM ")
                            || text.galley.text().contains("Pixels ") =>
                        Some(text.galley.text()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
        );
        assert!(contains_text(&output, "Byte column 7, scanline 64"));
        assert!(contains_text(&output, "Pixels 49-55, y 64"));
        assert!(click(&ctx, &mut view, &debugger, &machine, "F1").is_empty());
        assert_eq!(
            view.editor.as_ref().unwrap().target,
            ValueTarget::Memory {
                space: MemorySpace::Ram,
                address: 0x202f
            }
        );
        press_key(&ctx, &mut view, &debugger, &machine, egui::Key::Escape);
        assert_eq!(machine.frame_cycle(), 0);
        assert_eq!(machine.render_frame().video, original_frame);
        click(&ctx, &mut view, &debugger, &machine, "Linear");
        assert_eq!(view.ram.view, RamView::Linear);
        view.ram.open = false;
        view.rom.open = true;
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        assert!(!contains_text(&output, "Text/Lores"));
        assert!(!contains_text(&output, "Page 1"));
    }

    #[test]
    fn video_grids_keep_forty_byte_cells_aligned_and_can_scroll_to_the_last_screen_row() {
        let mut machine = machine();
        let bytes: Vec<_> = (0x80..=0xa7).collect();
        for (view, base, last) in [
            (RamView::TextLores, 0x800, 0x0bf7),
            (RamView::Hires, 0x4000, 0x5ff7),
        ] {
            machine.load_ram_direct(base, &bytes).unwrap();
            let mut inspector = MemoryInspector::new(MemoryRegion::Ram);
            inspector.view = view;
            inspector.page2 = true;
            let ctx = egui::Context::default();
            let render = |inspector: &mut MemoryInspector| {
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1100.0, 240.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        style(ui);
                        inspector.grid(ui, &machine, true, &mut None, &mut Vec::new());
                    },
                )
            };
            render(&mut inspector);
            let output = render(&mut inspector);
            let row = text_bounds(&output, &format!("000 {base:04X}"));
            let mut previous_right = row.right();
            for (column, &byte) in bytes.iter().enumerate() {
                let bounds = text_bounds(&output, &format!("{byte:02X}"));
                let header = text_bounds(&output, &format!("{column:02}"));
                assert!(header.bottom() < bounds.top());
                assert!(
                    (header.center().x - bounds.center().x).abs() < 1.5,
                    "Column {column} header is misaligned: {header:?}, {bounds:?}"
                );
                assert!(bounds.left() > previous_right);
                assert!((bounds.center().y - row.center().y).abs() < 2.0);
                assert!(bounds.right() < 1100.0);
                previous_right = bounds.right();
            }
            inspector.jump(last);
            render(&mut inspector);
            let output = render(&mut inspector);
            let (_, rows) = inspector.dimensions();
            let last_label = format!("{:03} {:04X}", rows - 1, inspector.row_address(rows - 1));
            let bounds = text_bounds(&output, &last_label);
            assert!((0.0..240.0).contains(&bounds.center().y));
        }
    }

    #[test]
    fn memory_inspectors_restrict_jumps_to_their_physical_ranges() {
        let mut ram = MemoryInspector::new(MemoryRegion::Ram);
        ram.jump(0xbfff);
        assert_eq!(ram.jump_row, Some(3071));
        ram.jump(0xc000);
        assert!(ram.address.error.is_some());
        assert_eq!(ram.selected, 0xbfff);
        let mut rom = MemoryInspector::new(MemoryRegion::Rom);
        rom.jump(0xffff);
        assert_eq!(rom.jump_row, Some(767));
        rom.jump(0xcfff);
        assert!(rom.address.error.is_some());
        assert_eq!(rom.selected, 0xffff);
        for (region, start, end) in [
            (MemoryRegion::ZeroPage, 0_u16, 0x100),
            (MemoryRegion::Stack, 0x100, 0x200),
        ] {
            let mut inspector = MemoryInspector::new(region);
            inspector.jump(end - 1);
            assert_eq!(
                inspector.jump_row,
                Some(if region == MemoryRegion::Stack { 0 } else { 15 })
            );
            inspector.jump(end);
            assert!(inspector.address.error.is_some());
            assert_eq!(inspector.selected, end - 1);
            inspector.jump(start.wrapping_sub(1));
            assert!(inspector.address.error.is_some());
            assert_eq!(inspector.selected, end - 1);
            inspector.jump(start);
            assert!(inspector.address.error.is_none());
            assert_eq!(
                inspector.jump_row,
                Some(if region == MemoryRegion::Stack {
                    255
                } else {
                    0
                })
            );
        }
    }

    #[test]
    fn register_highlights_persist_across_paused_repaints() {
        let mut machine = machine();
        machine.load_ram_direct(0x800, &[0xa9, 0x42]).unwrap();
        machine.reset_at(Some(0x800));
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        debugger.advance(&mut machine);
        let mut view = DebugUi::default();
        view.observe(&debugger.snapshot(&machine));
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Instruction))
            .unwrap();
        debugger.advance(&mut machine);
        view.observe(&debugger.snapshot(&machine));
        assert!(view.changed[0]);
        assert!(view.changed[3]);
        assert!(!view.changed[4]);
        let changes = view.changed;
        view.observe(&debugger.snapshot(&machine));
        assert_eq!(view.changed, changes);
    }

    #[test]
    fn inspectors_open_from_panel_and_show_physical_bytes_without_advancing() {
        let mut machine = machine();
        machine.load_ram_direct(0, &[0x41, 0x42]).unwrap();
        machine.input(b'B', false, false);
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let debugger = DebugController::default();
        assert!(click(&ctx, &mut view, &debugger, &machine, "RAM").is_empty());
        assert!(click(&ctx, &mut view, &debugger, &machine, "ROM").is_empty());
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        for expected in [
            "Motherboard RAM",
            "Motherboard ROM",
            "0000",
            "41",
            "42",
            "D000",
            "EA",
        ] {
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().starts_with(expected))
            }), "Missing memory inspector content: {expected}");
        }
        assert!(view.ram.open && view.rom.open);
        assert_eq!(machine.frame_cycle(), 0);
        assert_eq!(machine.peek(0xc000), Some(0xc2));
    }

    #[test]
    fn register_tooltips_show_full_names_and_preserve_edit_guidance() {
        let mut machine = machine();
        machine
            .load_ram_direct(0x800, &[0xa9, 0x11, 0xa2, 0x22, 0xa0, 0x33])
            .unwrap();
        machine.reset_at(Some(0x800));
        for _ in 0..4 {
            step_instruction(&mut machine);
        }
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let mut debugger = DebugController::default();
        for paused in [false, true] {
            if paused {
                debugger.command(&mut machine, DebugCommand::Pause).unwrap();
            }
            for (label, description) in [
                ("PC", "Program Counter"),
                ("S", "Stack Pointer"),
                ("P", "Status Flags"),
                ("A", "Accumulator"),
                ("X", "X Index Register"),
                ("Y", "Y Index Register"),
            ] {
                let output = hover(&ctx, &mut view, &debugger, &machine, label);
                assert!(contains_text(&output, description));
            }
            for (hex, decimal, binary, ascii) in [
                ("0806", 2054, "0000 1000 0000 0110", "·"),
                ("FD", 253, "1111 1101", "·"),
                ("24", 36, "0010 0100", "'$'"),
                ("11", 17, "0001 0001", "·"),
                ("22", 34, "0010 0010", "'\"'"),
                ("33", 51, "0011 0011", "'3'"),
            ] {
                let output = hover(&ctx, &mut view, &debugger, &machine, hex);
                assert!(contains_text(
                    &output,
                    &format!("DEC {decimal}\nBIN {binary}\nASCII {ascii}")
                ));
            }
            let pc = format!("{:04X}", debugger.snapshot(&machine).registers.pc);
            let output = hover(&ctx, &mut view, &debugger, &machine, &pc);
            assert!(contains_text(&output, "Program Counter"));
            assert!(contains_text(
                &output,
                if paused {
                    "Click to edit PC."
                } else {
                    "Pause execution to edit."
                }
            ));
        }
    }

    #[test]
    fn flag_tooltips_show_full_names_for_both_clear_and_set_flags() {
        let mut machine = machine();
        machine.reset();
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let mut debugger = DebugController::default();
        let output = hover(&ctx, &mut view, &debugger, &machine, " N ");
        assert!(contains_text(&output, "Pause to toggle"));
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        for (label, name, value) in [
            (" N ", "Negative flag (N)", "Bit 7: Clear (0)"),
            (" I ", "Interrupt disable flag (I)", "Bit 2: Set (1)"),
        ] {
            let output = hover(&ctx, &mut view, &debugger, &machine, label);
            assert_eq!(
                output.platform_output.cursor_icon,
                egui::CursorIcon::Default
            );
            assert!(
                contains_text(&output, name),
                "Missing tooltip: {name}; rendered tooltip text: {:?}",
                output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(text)
                            if text.galley.text().contains("flag")
                                || text.galley.text().contains("Bit ") =>
                            Some(text.galley.text()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            );
            assert!(contains_text(&output, value), "Missing flag value: {value}");
            assert!(contains_text(&output, "Click to toggle"));
        }
    }

    #[test]
    fn bus_values_have_separate_labeled_columns_and_signals_fit_below_them() {
        let machine = machine();
        let mut snapshot = DebugController::default().snapshot(&machine);
        let ctx = egui::Context::default();
        let mut view = DebugUi::default();
        for (address, data, reading, address_text, data_text, operation) in [
            (0x0123, 0x0a, true, "0123", "0A", "READ"),
            (0xabcd, 0xf0, false, "ABCD", "F0", "WRITE"),
        ] {
            snapshot.bus.address = address;
            snapshot.bus.data = data;
            snapshot.bus.reading = reading;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(286.0, 220.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    style(ui);
                    view.bus(ui, &snapshot, &mut Vec::new());
                },
            );
            let address = text_bounds(&output, address_text);
            let data = text_bounds(&output, data_text);
            let mode = text_bounds(&output, operation);
            assert!(address.top() > text_bounds(&output, "ADDRESS").bottom());
            assert!(data.top() > text_bounds(&output, "DATA").bottom());
            assert!(mode.top() > text_bounds(&output, "R/W").bottom());
            assert!(address.right() < data.left());
            assert!(data.right() < mode.left());
            assert!(mode.right() <= 286.0);
            for signal in ["SYNC", "RDY", "IRQ", "NMI", "RES", "SO"] {
                let bounds = text_bounds(&output, signal);
                assert!(bounds.top() > mode.bottom());
                assert!(bounds.right() <= 286.0);
            }
        }
    }

    #[test]
    fn bus_signal_tooltips_show_description_state_and_toggle_hint() {
        let mut machine = machine();
        machine.reset();
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let mut debugger = DebugController::default();
        let output = hover(&ctx, &mut view, &debugger, &machine, "RDY");
        assert!(contains_text(
            &output,
            "Ready; inactive stalls CPU reads.\nActive\nPause to toggle"
        ));
        let output = hover(&ctx, &mut view, &debugger, &machine, "WRITE");
        assert!(contains_text(&output, "Pause execution to toggle."));
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let output = hover(&ctx, &mut view, &debugger, &machine, "WRITE");
        assert!(contains_text(&output, "Click to toggle R/W."));
        assert!(!contains_text(&output, "Click to edit"));
        for (signal, expected, description) in [
            ("SYNC", "Inactive", "Active during opcode fetch."),
            ("RDY", "Active", "Ready; inactive stalls CPU reads."),
            ("IRQ", "Inactive", "Maskable interrupt request."),
            ("NMI", "Inactive", "Non-maskable interrupt request."),
            ("RES", "Inactive", "CPU reset request."),
            ("SO", "Inactive", "Sets overflow (V) on active edge."),
        ] {
            let output = hover(&ctx, &mut view, &debugger, &machine, signal);
            assert!(contains_text(
                &output,
                &format!("{description}\n{expected}\nClick to toggle")
            ));
        }
    }

    #[test]
    fn phase_display_uses_cycles_and_identifies_pending_read_cycles() {
        let machine = machine();
        let debugger = DebugController::default();
        let mut snapshot = debugger.snapshot(&machine);
        snapshot.bus.reading = true;
        let mut view = DebugUi::default();
        let ctx = egui::Context::default();
        for (half_cycle, rdy, expected) in [
            (0, true, "CPU RUN  |  cycle 0"),
            (2, true, "CPU RUN  |  cycle 1"),
            (4, true, "CPU RUN  |  cycle 2"),
            (1, false, "CPU RUN  |  cycle 1 (waiting for RDY)"),
        ] {
            snapshot.half_cycle = half_cycle;
            snapshot.instruction_boundary = half_cycle == 0;
            snapshot.bus.rdy = rdy;
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                view.registers(ui, &snapshot, &mut Vec::new());
            });
            assert!(contains_text(&output, expected));
            assert!(!contains_text(&output, "half-cycle"));
        }
    }

    #[test]
    fn video_overlay_toggle_is_default_off_and_works_while_running_or_paused() {
        let mut machine = machine();
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let mut debugger = DebugController::default();
        assert!(!view.show_scanline_overlay);
        for paused in [false, true] {
            if paused {
                debugger.command(&mut machine, DebugCommand::Pause).unwrap();
            }
            let before = debugger.snapshot(&machine);
            let frame_cycle = machine.frame_cycle();
            assert!(click(&ctx, &mut view, &debugger, &machine, "Overlay").is_empty());
            assert!(view.show_scanline_overlay);
            view.open = false;
            draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            assert!(view.show_scanline_overlay);
            view.open = true;
            assert!(click(&ctx, &mut view, &debugger, &machine, "Overlay").is_empty());
            assert!(!view.show_scanline_overlay);
            assert_eq!(machine.frame_cycle(), frame_cycle);
            let after = debugger.snapshot(&machine);
            assert_eq!(after.registers, before.registers);
            assert_eq!(after.bus, before.bus);
            assert_eq!(after.execution, before.execution);
        }
    }

    #[test]
    fn main_display_overlay_tracks_visible_raster_and_letterboxing_in_both_aspects() {
        for aspect in [
            crate::gui::ScreenAspect::Square,
            crate::gui::ScreenAspect::FourThree,
        ] {
            for size in [egui::vec2(1000.0, 400.0), egui::vec2(500.0, 900.0)] {
                let mut machine = machine();
                let ctx = egui::Context::default();
                let mut display = crate::video::Display::new(&ctx);
                display.set_aspect(aspect);
                let mut view = DebugUi::default();
                let (_, output) = draw_main_display(&ctx, &view, &display, &machine, size);
                assert!(!output.shapes.iter().any(|shape| matches!(
                    &shape.shape,
                    egui::Shape::Circle(_) | egui::Shape::LineSegment { .. }
                )));
                view.show_scanline_overlay = true;
                for (line, cycle, show_line, show_dot) in [
                    (0, 24, false, false),
                    (6, 0, true, false),
                    (6, 23, true, false),
                    (6, 24, true, true),
                    (6, 63, true, true),
                    (6, 64, true, false),
                    (197, 63, true, true),
                    (198, 24, false, false),
                ] {
                    while machine.frame_cycle() != line * 65 + cycle {
                        machine.step_cycle();
                    }
                    let frame_cycle = machine.frame_cycle();
                    let (image, output) = draw_main_display(&ctx, &view, &display, &machine, size);
                    let painted_image = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Rect(rect) if rect.brush.is_some() => Some(rect.rect),
                            _ => None,
                        })
                        .expect("Main display must paint the existing image texture");
                    assert!(
                        image.min.distance(painted_image.min) < 0.01
                            && image.max.distance(painted_image.max) < 0.01,
                        "Overlay bounds must match the painted image, not its letterbox: {image:?}, {painted_image:?}"
                    );
                    let expected_aspect = match aspect {
                        crate::gui::ScreenAspect::Square => 280.0 / 192.0,
                        crate::gui::ScreenAspect::FourThree => 4.0 / 3.0,
                    };
                    assert!((image.width() / image.height() - expected_aspect).abs() < 0.0001);
                    let guide = output.shapes.iter().find_map(|shape| match &shape.shape {
                        egui::Shape::LineSegment { points, stroke }
                            if stroke.color == ACCENT.gamma_multiply(0.65) =>
                        {
                            Some((points, shape.clip_rect))
                        }
                        _ => None,
                    });
                    let dot = output.shapes.iter().find_map(|shape| match &shape.shape {
                        egui::Shape::Circle(circle) if circle.fill == ACCENT => {
                            Some((circle.center, shape.clip_rect))
                        }
                        _ => None,
                    });
                    assert_eq!(guide.is_some(), show_line, "Line at ({line}, {cycle})");
                    assert_eq!(dot.is_some(), show_dot, "Dot at ({line}, {cycle})");
                    if let Some((points, clip)) = guide {
                        let y = image.top() + (f32::from(line - 6) + 0.5) / 192.0 * image.height();
                        assert!(points[0].distance(egui::pos2(image.left(), y)) < 0.01);
                        assert!(points[1].distance(egui::pos2(image.right(), y)) < 0.01);
                        assert_eq!(clip, image);
                    }
                    if let Some((center, clip)) = dot {
                        let expected = image.min
                            + egui::vec2(
                                (f32::from(cycle - 24) + 0.5) / 40.0 * image.width(),
                                (f32::from(line - 6) + 0.5) / 192.0 * image.height(),
                            );
                        assert!(center.distance(expected) < 0.01);
                        assert_eq!(clip, image);
                    }
                    assert!(
                        output.textures_delta.set.is_empty(),
                        "Painting the overlay must not upload or mutate the framebuffer texture"
                    );
                    assert_eq!(machine.frame_cycle(), frame_cycle);
                }
            }
        }
    }

    #[test]
    fn main_display_overlay_does_not_change_saved_screenshot_pixels() {
        let ctx = egui::Context::default();
        let mut machine = machine();
        for _ in 0..6 * 65 + 24 {
            machine.step_cycle();
        }
        let mut display = crate::video::Display::new(&ctx);
        display.update(&vec![0x123456; 280 * 192]);
        let view = DebugUi {
            show_scanline_overlay: true,
            ..Default::default()
        };
        let (_, output) =
            draw_main_display(&ctx, &view, &display, &machine, egui::vec2(800.0, 600.0));
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Circle(circle) if circle.fill == ACCENT
        )));
        let path = std::env::temp_dir().join(format!(
            "grok-scanline-overlay-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        display.save_png(&path);
        let screenshot = image::open(&path).unwrap().to_rgba8();
        std::fs::remove_file(path).unwrap();
        assert_eq!(screenshot.dimensions(), (280 * 3, 192 * 3));
        assert!(
            screenshot
                .pixels()
                .all(|pixel| pixel.0 == [0x12, 0x34, 0x56, 0xff])
        );
    }

    #[test]
    fn video_timing_map_tracks_blanking_edges_and_frame_wrap_without_mutating_the_machine() {
        let ctx = egui::Context::default();
        let mut machine = machine();
        let debugger = DebugController::default();
        let mut elapsed = 0;
        for (target, line, cycle, hbl, vbl) in [
            (0_u32, 0_u16, 0_u16, true, true),
            (23, 0, 23, true, true),
            (24, 0, 24, false, true),
            (64, 0, 64, true, true),
            (65, 1, 0, true, true),
            (6 * 65 + 23, 6, 23, true, false),
            (6 * 65 + 24, 6, 24, false, false),
            (6 * 65 + 63, 6, 63, false, false),
            (6 * 65 + 64, 6, 64, true, false),
            (197 * 65 + 63, 197, 63, false, false),
            (198 * 65, 198, 0, true, true),
            (
                u32::from(settings::CYCLES_PER_FRAME) - 1,
                261,
                64,
                true,
                true,
            ),
            (u32::from(settings::CYCLES_PER_FRAME), 0, 0, true, true),
        ] {
            while elapsed < target {
                machine.step_cycle();
                elapsed += 1;
            }
            let before = debugger.snapshot(&machine);
            let frame_cycle = machine.frame_cycle();
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                style(ui);
                ui.set_width(320.0);
                video_card(ui, &machine, false, &mut false, &mut Vec::new());
            });
            let scanline_value = format!("{line:03} / 261");
            let cycle_value = format!("{cycle:02} / 64");
            let scanline_rect = text_bounds(&output, "Scanline");
            let cycle_rect = text_bounds(&output, "Cycle");
            let scanline_value_rect = text_bounds(&output, &scanline_value);
            let cycle_value_rect = text_bounds(&output, &cycle_value);
            let vbl_rect = text_bounds(&output, if vbl { " VBL ON " } else { " VBL OFF " });
            let hbl_rect = text_bounds(&output, if hbl { " HBL ON " } else { " HBL OFF " });
            let overlay = text_bounds(&output, "Overlay");
            assert!(
                overlay.right() <= 320.0 && overlay.height() <= 20.0,
                "The overlay toggle must fit even when blanking badges widen to OFF: {overlay:?}"
            );
            assert!(cycle_rect.top() > scanline_rect.bottom());
            for (top, bottom) in [
                (scanline_rect, cycle_rect),
                (scanline_value_rect, cycle_value_rect),
                (vbl_rect, hbl_rect),
            ] {
                assert!(
                    (top.left() - bottom.left()).abs() <= 1.5,
                    "Timing labels, values, and flags must align in columns: {top:?}, {bottom:?}"
                );
            }
            for (label, value, flag) in [
                (scanline_rect, scanline_value_rect, vbl_rect),
                (cycle_rect, cycle_value_rect, hbl_rect),
            ] {
                assert!(label.right() < value.left() && value.right() < flag.left());
                assert!(
                    (value.center().y - flag.center().y).abs() <= 1.5,
                    "Each blanking flag must share the correct counter row: {value:?}, {flag:?}"
                );
            }
            assert!(contains_text(
                &output,
                if hbl { "HBL ON" } else { "HBL OFF" }
            ));
            assert!(contains_text(
                &output,
                if vbl { "VBL ON" } else { "VBL OFF" }
            ));

            let plot = ctx
                .read_response(egui::Id::new("debug_video_timing_map"))
                .expect("Timing map must be present")
                .rect
                .shrink(4.0);
            assert!(
                output.shapes.iter().any(|shape| matches!(
                    &shape.shape, egui::Shape::Rect(rect)
                        if rect.fill == VIDEO_BLANKING && rect.rect == plot
                )),
                "Timing map must shade blanking"
            );
            let visible = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == FIELD && plot.contains_rect(rect.rect) =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("Timing map must show the visible raster");
            for (actual, expected) in [
                ((visible.left() - plot.left()) / plot.width(), 24.0 / 65.0),
                ((visible.right() - plot.left()) / plot.width(), 64.0 / 65.0),
                ((visible.top() - plot.top()) / plot.height(), 6.0 / 262.0),
                (
                    (visible.bottom() - plot.top()) / plot.height(),
                    198.0 / 262.0,
                ),
            ] {
                assert!(
                    (actual - expected).abs() < 0.0001,
                    "Blanking boundaries must use the actual counter proportions: {actual} != {expected}"
                );
            }
            let marker = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Circle(circle) if circle.fill == ACCENT => Some(circle.center),
                    _ => None,
                })
                .expect("Timing map must show the current machine cycle");
            let expected = plot.min
                + egui::vec2(
                    (f32::from(cycle) + 0.5) / 65.0 * plot.width(),
                    (f32::from(line) + 0.5) / 262.0 * plot.height(),
                );
            assert!(
                marker.distance(expected) < 0.01,
                "Marker must follow raw counters at cycle {target}: {marker:?} != {expected:?}"
            );
            assert_eq!(visible.contains(marker), !hbl && !vbl);
            assert_eq!(machine.frame_cycle(), frame_cycle);
            let after = debugger.snapshot(&machine);
            assert_eq!(after.registers, before.registers);
            assert_eq!(after.bus, before.bus);
        }
    }

    #[test]
    fn video_card_follows_mode_switches_mixed_output_and_fetch_addresses() {
        for (switches, configured, graphics, page, first_fetch) in [
            (
                &[0xc051_u16, 0xc052, 0xc054][..],
                "TEXT",
                "TEXT",
                "1",
                0x0400_u16,
            ),
            (
                &[0xc050, 0xc056, 0xc053, 0xc055][..],
                "LORES + MIXED",
                "LORES",
                "2",
                0x0800,
            ),
            (
                &[0xc050, 0xc057, 0xc052, 0xc055][..],
                "HIRES",
                "HIRES",
                "2",
                0x4000,
            ),
            (
                &[0xc050, 0xc057, 0xc053, 0xc054][..],
                "HIRES + MIXED",
                "HIRES",
                "1",
                0x2000,
            ),
            (
                &[0xc051, 0xc057, 0xc053, 0xc055][..],
                "TEXT + MIXED",
                "TEXT",
                "2",
                0x4000,
            ),
        ] {
            let mut machine = machine();
            let mut program = Vec::new();
            for address in switches {
                let [lo, hi] = address.to_le_bytes();
                program.extend([0xad, lo, hi]);
            }
            let [lo, hi] = (0x0800 + u16::try_from(program.len()).unwrap()).to_le_bytes();
            program.extend([0x4c, lo, hi]);
            machine.load_ram_direct(0x0800, &program).unwrap();
            machine.reset_at(Some(0x0800));
            step_instruction(&mut machine);
            for _ in switches {
                step_instruction(&mut machine);
            }
            let ctx = egui::Context::default();
            for (line, cycle, blank, bottom_text) in [
                (6, 23, true, false),
                (6, 24, false, false),
                (6, 25, false, false),
                (6, 64, true, false),
                (165, 63, false, false),
                (166, 24, false, true),
                (197, 63, false, true),
                (198, 24, true, false),
            ] {
                let frame_cycle = line * 65 + cycle;
                while machine.frame_cycle() < frame_cycle {
                    machine.step_cycle();
                }
                let fetch = machine.video().read_addr(frame_cycle);
                if line == 6 && cycle == 24 {
                    assert_eq!(fetch, first_fetch);
                }
                let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    style(ui);
                    ui.set_width(320.0);
                    video_card(ui, &machine, false, &mut false, &mut Vec::new());
                });
                let labels = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) => Some(text.galley.text()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                let expected_output = if blank {
                    "BLANK"
                } else if bottom_text && machine.video().modes().mixed {
                    "TEXT"
                } else {
                    graphics
                };
                for (heading, value) in [
                    ("MODE", configured),
                    ("PAGE", page),
                    ("OUTPUT", expected_output),
                    ("FETCH", &format!("{fetch:04X}")),
                ] {
                    assert!(
                        labels.windows(2).any(|pair| pair == [heading, value]),
                        "{heading} must show {value} for {configured}, page {page}, position ({line}, {cycle}): {labels:?}"
                    );
                }
                let mode_rect = text_bounds(&output, configured);
                let button = widget_rect(&output, "\u{23ED} Line");
                assert!(
                    mode_rect.right() < button.left(),
                    "Long configured modes must not collide with the step buttons: {mode_rect:?}, {button:?}"
                );
                assert!(button.right() <= 320.0);
                assert!(mode_rect.height() <= 20.0, "Configured modes must not wrap");
                assert!(mode_rect.top() > text_bounds(&output, "MODE").bottom());
                assert!(mode_rect.right() < text_bounds(&output, "OUTPUT").left());
                assert_eq!(machine.frame_cycle(), frame_cycle);
            }
        }
    }

    #[test]
    fn video_card_fits_narrow_layouts_and_remains_read_only() {
        let mut machine = machine();
        for width in [320.0, 342.0, 472.0] {
            let ctx = egui::Context::default();
            let mut bounds = egui::Rect::NOTHING;
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                style(ui);
                ui.set_width(width);
                bounds = ui.max_rect();
                video_card(ui, &machine, false, &mut false, &mut Vec::new());
            });
            for label in [
                "VIDEO",
                "MODE",
                "PAGE",
                "TEXT",
                "1",
                "OUTPUT",
                "BLANK",
                "FETCH",
                &format!("{:04X}", machine.video().read_addr(machine.frame_cycle())),
                "Scanline",
                "000 / 261",
                "Cycle",
                "00 / 64",
                " HBL ON ",
                " VBL ON ",
                "Overlay",
                "\u{23ED} Line",
                "\u{23ED} Frame",
                "\u{23ED} HBL",
                "\u{23ED} VBL",
            ] {
                let text = text_bounds(&output, label);
                assert!(
                    text.left() >= bounds.left() && text.right() <= bounds.right(),
                    "{label} must fit a {width}-point card: {text:?}, {bounds:?}"
                );
            }
            let map = ctx
                .read_response(egui::Id::new("debug_video_timing_map"))
                .expect("Timing map must be present");
            assert!(map.rect.right() <= bounds.right());
            assert!(map.rect.height() <= 120.0);
            let line = widget_rect(&output, "\u{23ED} Line");
            let frame = widget_rect(&output, "\u{23ED} Frame");
            let hbl = widget_rect(&output, "\u{23ED} HBL");
            let vbl = widget_rect(&output, "\u{23ED} VBL");
            for (button, label) in [
                (line, "\u{23ED} Line"),
                (frame, "\u{23ED} Frame"),
                (hbl, "\u{23ED} HBL"),
                (vbl, "\u{23ED} VBL"),
            ] {
                assert!(button.width() <= 64.1);
                assert!(
                    button.contains_rect(text_bounds(&output, label)),
                    "Compact step buttons must contain their full icon and label"
                );
            }
            let mode = text_bounds(&output, "MODE");
            let page = text_bounds(&output, "PAGE");
            let output_label = text_bounds(&output, "OUTPUT");
            let fetch_label = text_bounds(&output, "FETCH");
            let fetch = text_bounds(
                &output,
                &format!("{:04X}", machine.video().read_addr(machine.frame_cycle())),
            );
            assert!((mode.top() - output_label.top()).abs() < 0.1);
            assert!((page.top() - fetch_label.top()).abs() < 0.1);
            assert!(output_label.left() > text_bounds(&output, "TEXT").right());
            assert!(fetch_label.left() > text_bounds(&output, "1").right());
            assert!(line.left() > output_label.right().max(fetch.right()));
            assert!((line.top() - frame.top()).abs() < 0.1);
            assert!((hbl.top() - vbl.top()).abs() < 0.1);
            assert!((line.left() - hbl.left()).abs() < 0.1);
            assert!((frame.left() - vbl.left()).abs() < 0.1);
            assert!(frame.left() > line.right());
            assert!(
                (frame.right() - bounds.right() + 11.0).abs() <= 1.0,
                "Buttons must use the right edge of the card: {frame:?}, {bounds:?}"
            );
            assert!(line.top() > text_bounds(&output, "VIDEO").bottom());
            assert!(
                (line.top() - mode.top()).abs() < 4.0,
                "The 2x2 step controls must stay beside the readouts, never below them"
            );
            assert!(hbl.top() > frame.bottom());
            assert!(
                vbl.bottom().max(fetch.bottom()) - line.top() <= 76.0,
                "Readouts and 2x2 step buttons must fit a header no taller than 76 points"
            );
            assert!(vbl.bottom() < text_bounds(&output, "Scanline").top());
            let card = widget_rect(&output, "VIDEO");
            assert!(
                card.bottom() - map.rect.bottom() <= 12.0,
                "The raster map must end the card without a separate button footer"
            );
        }

        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let mut debugger = DebugController::default();
        for paused in [false, true] {
            if paused {
                debugger.command(&mut machine, DebugCommand::Pause).unwrap();
            }
            let before = debugger.snapshot(&machine);
            let frame_cycle = machine.frame_cycle();
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            assert!(
                text_bounds(&output, "VIDEO").top()
                    > text_bounds(&output, "BUS / SIGNALS").bottom()
            );
            let fetch = format!("{:04X}", machine.video().read_addr(machine.frame_cycle()));
            for label in [
                "TEXT", "1", "BLANK", &fetch, " HBL ON ", " VBL ON ", "VISIBLE",
            ] {
                assert!(click(&ctx, &mut view, &debugger, &machine, label).is_empty());
            }
            assert_eq!(machine.frame_cycle(), frame_cycle);
            let after = debugger.snapshot(&machine);
            assert_eq!(after.registers, before.registers);
            assert_eq!(after.bus, before.bus);
            assert_eq!(after.execution, before.execution);
        }
    }

    #[test]
    fn execution_counters_are_in_the_header_instead_of_a_timing_section() {
        let mut machine = machine();
        machine
            .load_ram_direct(0x800, &[0xea, 0x4c, 0x00, 0x08])
            .unwrap();
        machine.reset_at(Some(0x800));
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Frame))
            .unwrap();
        assert!(debugger.advance(&mut machine).frame_complete);
        debugger
            .command(&mut machine, DebugCommand::Step(StepKind::Cycle))
            .unwrap();
        assert_eq!(debugger.advance(&mut machine).cycles, 1);
        let snapshot = debugger.snapshot(&machine);
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let heading = text_bounds(&output, "DEBUGGER");
        let total = text_bounds(&output, &snapshot.total_cycles.to_string());
        let instructions = text_bounds(&output, &snapshot.total_instructions.to_string());
        let frames = text_bounds(&output, &snapshot.total_frames.to_string());
        let registers = text_bounds(&output, "REGISTERS");
        assert!(total.left() > heading.right());
        assert!(instructions.left() > heading.right());
        assert!(frames.left() > heading.right());
        assert!(total.top() <= heading.bottom());
        assert!(instructions.bottom() < registers.top());
        assert!(frames.bottom() < registers.top());
        assert!((total.left() - instructions.left()).abs() < 1.0);
        assert!((total.left() - frames.left()).abs() < 1.0);
        let right_edge = ctx.input(|input| input.content_rect().right()) - 12.0;
        let counters_right = total.right().max(instructions.right()).max(frames.right());
        assert!(
            (counters_right - right_edge).abs() < 2.0,
            "Execution counters must stay at the top right: {counters_right}, right edge {right_edge}"
        );
        for (label, value) in [
            ("Cycles", total),
            ("Instructions", instructions),
            ("Frames", frames),
        ] {
            let label = text_bounds(&output, label);
            assert!(label.left() > heading.right());
            assert!(label.right() < value.left());
            assert!((label.center().y - value.center().y).abs() < 1.0);
        }
        assert!(text_bounds(&output, "VIDEO").top() > frames.bottom());
        assert!(!output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "TIMING")
        }));
    }

    #[test]
    fn video_controls_stay_beside_readouts_at_the_minimum_sidebar_width() {
        let mut machine = machine();
        machine
            .load_ram_direct(
                0x800,
                &[
                    0xad, 0x50, 0xc0, 0xad, 0x57, 0xc0, 0xad, 0x53, 0xc0, 0x4c, 0x09, 0x08,
                ],
            )
            .unwrap();
        machine.reset_at(Some(0x800));
        for _ in 0..4 {
            step_instruction(&mut machine);
        }
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let panel_rect = || {
            egui::containers::panel::PanelState::load(&ctx, egui::Id::new("debugger"))
                .expect("Debugger panel must be open")
                .outer_rect
        };
        for _ in 0..3 {
            draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        }
        for (offset, expected) in [(-60.0, 410.0), (240.0, 350.0)] {
            let start = panel_rect().left_center();
            let end = start + egui::vec2(offset, 0.0);
            draw(
                &ctx,
                &mut view,
                &debugger,
                &machine,
                vec![
                    egui::Event::PointerMoved(start),
                    egui::Event::PointerButton {
                        pos: start,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            draw(
                &ctx,
                &mut view,
                &debugger,
                &machine,
                vec![egui::Event::PointerMoved(end)],
            );
            draw(
                &ctx,
                &mut view,
                &debugger,
                &machine,
                vec![egui::Event::PointerButton {
                    pos: end,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            for _ in 0..3 {
                draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            }
            assert!(
                (panel_rect().width() - expected).abs() <= 1.0,
                "Sidebar resizing must honor the new minimum: {:?}",
                panel_rect()
            );
        }
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let mode = text_bounds(&output, "HIRES + MIXED");
        let output_label = text_bounds(&output, "OUTPUT");
        let line = widget_rect(&output, "\u{23ED} Line");
        let frame = widget_rect(&output, "\u{23ED} Frame");
        let hbl = widget_rect(&output, "\u{23ED} HBL");
        let vbl = widget_rect(&output, "\u{23ED} VBL");
        assert!(mode.height() <= 20.0);
        assert!(mode.right() < output_label.left());
        assert!(output_label.right() < line.left());
        assert!((line.top() - text_bounds(&output, "MODE").top()).abs() < 4.0);
        assert!((line.top() - frame.top()).abs() < 0.1);
        assert!((hbl.top() - vbl.top()).abs() < 0.1);
        assert!(frame.right() < panel_rect().right());
        for label in [
            "HIRES + MIXED",
            "OUTPUT",
            "BLANK",
            "FETCH",
            "\u{23ED} Line",
            "\u{23ED} Frame",
            "\u{23ED} HBL",
            "\u{23ED} VBL",
        ] {
            let text = text_bounds(&output, label);
            assert!(
                output.shapes.iter().any(|shape| {
                    matches!(&shape.shape, egui::Shape::Text(painted)
                    if painted.galley.text() == label && shape.clip_rect.contains_rect(text))
                }),
                "Video header must remain unclipped at the minimum sidebar width: {label}"
            );
        }
    }

    #[test]
    fn debugger_panel_width_stays_fixed_across_power_cycles() {
        for height in [900.0, 1080.0] {
            for paused in [false, true] {
                let ctx = egui::Context::default();
                let mut view = DebugUi {
                    open: true,
                    ..Default::default()
                };
                let mut emulator = machine();
                emulator
                    .load_ram_direct(0x800, &[0x4c, 0x00, 0x08])
                    .unwrap();
                emulator.reset_at(Some(0x800));
                let mut debugger = DebugController::default();
                debugger.advance(&mut emulator);
                if paused {
                    debugger
                        .command(&mut emulator, DebugCommand::Pause)
                        .unwrap();
                }
                let panel_rect = || {
                    egui::containers::panel::PanelState::load(&ctx, egui::Id::new("debugger"))
                        .expect("Debugger panel must be open")
                        .outer_rect
                };
                let render = |view: &mut DebugUi,
                              debugger: &DebugController,
                              emulator: &Apple2<'_>,
                              events: Vec<egui::Event>| {
                    let snapshot = debugger.snapshot(emulator);
                    let _ = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1200.0, height),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            assert!(view.panel(ui, &snapshot, emulator).is_empty());
                            egui::CentralPanel::default().show(ui, |_| {});
                            assert!(
                                view.inspectors(&ctx, emulator, debugger.is_paused())
                                    .is_empty()
                            );
                        },
                    );
                    panel_rect().width()
                };
                for _ in 0..3 {
                    render(&mut view, &debugger, &emulator, Vec::new());
                }
                let mut width = render(&mut view, &debugger, &emulator, Vec::new());
                for cycle in 0..6 {
                    if cycle == 3 {
                        let start = panel_rect().left_center();
                        let end = start - egui::vec2(60.0, 0.0);
                        render(
                            &mut view,
                            &debugger,
                            &emulator,
                            vec![
                                egui::Event::PointerMoved(start),
                                egui::Event::PointerButton {
                                    pos: start,
                                    button: egui::PointerButton::Primary,
                                    pressed: true,
                                    modifiers: egui::Modifiers::NONE,
                                },
                            ],
                        );
                        render(
                            &mut view,
                            &debugger,
                            &emulator,
                            vec![egui::Event::PointerMoved(end)],
                        );
                        render(
                            &mut view,
                            &debugger,
                            &emulator,
                            vec![egui::Event::PointerButton {
                                pos: end,
                                button: egui::PointerButton::Primary,
                                pressed: false,
                                modifiers: egui::Modifiers::NONE,
                            }],
                        );
                        for _ in 0..3 {
                            render(&mut view, &debugger, &emulator, Vec::new());
                        }
                        let resized = panel_rect().width();
                        assert!(
                            (resized - width - 60.0).abs() <= 1.0,
                            "Manual panel resizing must still work: {width} -> {resized}"
                        );
                        width = resized;
                    }
                    emulator = machine();
                    emulator.reset();
                    debugger.power_cycled();
                    for _ in 0..3 {
                        render(&mut view, &debugger, &emulator, Vec::new());
                    }
                    let reset_width = render(&mut view, &debugger, &emulator, Vec::new());
                    assert!(
                        (reset_width - width).abs() <= 1.0,
                        "Reset changed panel width: {width} -> {reset_width}, cycle {cycle}, height {height}, paused={paused}"
                    );
                    if paused {
                        debugger
                            .command(&mut emulator, DebugCommand::Step(StepKind::Instruction))
                            .unwrap();
                    }
                    debugger.advance(&mut emulator);
                    for _ in 0..3 {
                        render(&mut view, &debugger, &emulator, Vec::new());
                    }
                    let ready_width = render(&mut view, &debugger, &emulator, Vec::new());
                    assert!(
                        (ready_width - width).abs() <= 1.0,
                        "Restoring code changed panel width: {width} -> {ready_width}, cycle {cycle}, height {height}, paused={paused}"
                    );
                }
            }
        }
    }

    #[test]
    fn code_breakpoint_gutter_reflects_state_and_dispatches_toggle_commands() {
        for (enabled, expected) in [
            (None, DebugCommand::AddBreakpoint(0)),
            (Some(true), DebugCommand::RemoveBreakpoint(0)),
            (
                Some(false),
                DebugCommand::EnableBreakpoint {
                    address: 0,
                    enabled: true,
                },
            ),
        ] {
            let mut machine = machine();
            machine.load_ram_direct(0, &[0xea; 32]).unwrap();
            let mut debugger = DebugController::default();
            if let Some(enabled) = enabled {
                debugger
                    .command(&mut machine, DebugCommand::AddBreakpoint(0))
                    .unwrap();
                debugger
                    .command(
                        &mut machine,
                        DebugCommand::EnableBreakpoint {
                            address: 0,
                            enabled,
                        },
                    )
                    .unwrap();
            }
            let ctx = egui::Context::default();
            let mut view = DebugUi {
                open: true,
                ..Default::default()
            };
            draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
            let gutter = ctx
                .read_response(egui::Id::new(("code_breakpoint", 0_u16)))
                .expect("Code breakpoint gutter must be interactive");
            let marker = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle) if gutter.rect.contains(circle.center) => Some(circle),
                _ => None,
            });
            match enabled {
                Some(true) => assert_eq!(marker.unwrap().fill, BREAKPOINT_RED),
                Some(false) => {
                    let marker = marker.unwrap();
                    assert_eq!(marker.fill, Color32::TRANSPARENT);
                    assert_eq!(marker.stroke.color, BREAKPOINT_RED.gamma_multiply(0.65));
                }
                None => assert!(marker.is_none()),
            }
            let before = debugger.snapshot(&machine);
            let commands = click_at(&ctx, &mut view, &debugger, &machine, gutter.rect.center());
            assert_eq!(commands, vec![expected]);
            assert_eq!(view.code_view.start, Some(0));
            debugger.command(&mut machine, commands[0]).unwrap();
            let after = debugger.snapshot(&machine);
            assert_eq!(after.registers, before.registers);
            assert_eq!(after.bus, before.bus);
            assert_eq!(machine.frame_cycle(), 0);
            if enabled == Some(true) {
                assert!(after.breakpoints.is_empty());
            } else {
                assert_eq!(after.breakpoints, [(0, true)]);
                let result = debugger.advance(&mut machine);
                assert_eq!(result.cycles, 0);
                assert_eq!(result.stopped, Some(StopReason::Breakpoint(0)));
            }
        }
    }

    #[test]
    fn code_text_can_be_selected_and_copied_without_toggling_breakpoints() {
        for (label, expected_text, address, enabled) in [
            ("0003:", "0003", 3, None),
            ("NOP", "NOP", 0, Some(false)),
            ("EA", "EA", 0, Some(true)),
        ] {
            let mut machine = machine();
            machine.load_ram_direct(0, &[0xea; 32]).unwrap();
            let mut debugger = DebugController::default();
            if let Some(enabled) = enabled {
                debugger
                    .command(&mut machine, DebugCommand::AddBreakpoint(address))
                    .unwrap();
                debugger
                    .command(
                        &mut machine,
                        DebugCommand::EnableBreakpoint { address, enabled },
                    )
                    .unwrap();
            }
            let ctx = egui::Context::default();
            let mut view = DebugUi {
                open: true,
                ..Default::default()
            };
            let before = debugger.snapshot(&machine);
            assert!(click(&ctx, &mut view, &debugger, &machine, label).is_empty());
            assert!(click(&ctx, &mut view, &debugger, &machine, label).is_empty());
            let (commands, output) = draw(
                &ctx,
                &mut view,
                &debugger,
                &machine,
                vec![egui::Event::Copy],
            );
            assert!(commands.is_empty());
            assert!(output.platform_output.commands.iter().any(|command| {
                matches!(command, egui::OutputCommand::CopyText(text) if text.contains(expected_text))
            }), "Selected code text must be copied to the clipboard: {label}");
            let after = debugger.snapshot(&machine);
            assert_eq!(after.registers, before.registers);
            assert_eq!(after.bus, before.bus);
            assert_eq!(after.breakpoints, before.breakpoints);
            assert_eq!(view.code_view.start, Some(0));
            assert_eq!(machine.frame_cycle(), 0);
        }
    }

    #[test]
    fn code_view_keeps_visible_rows_and_slides_with_known_context() {
        let mut machine = machine();
        machine.load_ram_direct(0x800, &[0xea; 32]).unwrap();
        let mut view = CodeView::default();
        let initial = view.rows(&machine, 0x800, 6);
        for current in [0x801, 0x804, 0x802] {
            assert_eq!(view.rows(&machine, current, 6), initial);
            assert_eq!(view.start, Some(0x800));
        }
        let rows = view.rows(&machine, 0x806, 6);
        assert_eq!(rows[0].address, 0x803);
        assert_eq!(rows[3].address, 0x806);
        assert_eq!(view.rows(&machine, 0x804, 6)[0].address, 0x803);
        assert_eq!(view.rows(&machine, 0x2000, 6)[0].address, 0x2000);
        let mut wrapped = CodeView::default();
        let rows = wrapped.rows(&machine, 0xfffc, 8);
        assert_eq!(wrapped.rows(&machine, 1, 8), rows);
        assert_eq!(wrapped.start, Some(0xfffc));
    }

    #[test]
    fn code_view_refreshes_bytes_and_reanchors_when_execution_enters_an_operand() {
        let mut machine = machine();
        machine.load_ram_direct(0x800, &[0xea; 32]).unwrap();
        machine.input(b'A', false, false);
        let mut view = CodeView::default();
        assert_eq!(
            view.rows(&machine, 0x800, 6)[0].disassembly.as_deref(),
            Some("NOP")
        );
        machine.load_ram_direct(0x800, &[0xa9, 0x42]).unwrap();
        assert_eq!(
            view.rows(&machine, 0x800, 6)[0].disassembly.as_deref(),
            Some("LDA #$42")
        );
        machine.ram_mut().poke(0x801, 0x33).unwrap();
        assert_eq!(
            view.rows(&machine, 0x800, 6)[0].disassembly.as_deref(),
            Some("LDA #$33")
        );
        machine.load_ram_direct(0x800, &[0xad, 0xea, 0xea]).unwrap();
        let rows = view.rows(&machine, 0x801, 6);
        assert_eq!(rows[0].address, 0x801);
        assert_eq!(rows[0].disassembly.as_deref(), Some("NOP"));
        let rows = view.rows(&machine, 0xc010, 6);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].address, 0xc010);
        assert!(rows[0].disassembly.is_none());
        assert_eq!(machine.peek(0xc000), Some(0xc1));
        assert_eq!(machine.frame_cycle(), 0);
    }

    #[test]
    fn code_view_keeps_the_active_instruction_visible_when_row_count_changes() {
        let mut machine = machine();
        machine.load_ram_direct(0x800, &[0xea; 64]).unwrap();
        let mut view = CodeView::default();
        view.rows(&machine, 0x800, 12);
        assert_eq!(view.rows(&machine, 0x80a, 12)[0].address, 0x800);
        let rows = view.rows(&machine, 0x80a, 4);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].address, 0x807);
        assert_eq!(rows[3].address, 0x80a);
        let rows = view.rows(&machine, 0x80a, 20);
        assert_eq!(rows.len(), 20);
        assert_eq!(rows[0].address, 0x807);
        assert_eq!(rows[3].address, 0x80a);
    }

    #[test]
    fn code_highlight_tracks_instructions_without_jumping_and_area_resizes() {
        let mut machine = machine();
        machine.load_ram_direct(0x800, &[0xea; 64]).unwrap();
        machine.reset_at(Some(0x800));
        step_instruction(&mut machine);
        let mut debugger = DebugController::default();
        debugger.command(&mut machine, DebugCommand::Pause).unwrap();
        let ctx = egui::Context::default();
        let mut view = DebugUi {
            open: true,
            ..Default::default()
        };
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let (_, initial) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        assert_eq!(view.code_view.visible_rows, 12);
        let first = text_bounds(&initial, "0800:");
        debugger
            .command(&mut machine, DebugCommand::Edit(DebugEdit::Pc(0x804)))
            .unwrap();
        machine.step_cycle();
        assert_eq!(machine.cpu().registers().pc(), 0x805);
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        assert_eq!(view.code_view.start, Some(0x800));
        assert!((text_bounds(&output, "0800:").top() - first.top()).abs() < 1.0);
        let active = text_bounds(&output, "0804:");
        let next = text_bounds(&output, "0805:");
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(rect)
                if rect.fill == SELECTED && rect.rect.contains_rect(active) && !rect.rect.contains_rect(next))
        }));
        step_instruction(&mut machine);
        debugger
            .command(&mut machine, DebugCommand::Edit(DebugEdit::Pc(0x80a)))
            .unwrap();
        draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let (_, output) = draw(&ctx, &mut view, &debugger, &machine, Vec::new());
        let pitch = text_bounds(&output, "0801:").top() - text_bounds(&output, "0800:").top();
        let cycles = machine.frame_cycle();
        let drag = |view: &mut DebugUi, delta: f32| {
            let handle = ctx
                .read_response(egui::Id::new("debug_code_resize").with("__resize_corner"))
                .expect("Code resize handle must exist");
            let start = handle.rect.center();
            let end = start + egui::vec2(0.0, delta);
            draw(
                &ctx,
                view,
                &debugger,
                &machine,
                vec![
                    egui::Event::PointerMoved(start),
                    egui::Event::PointerButton {
                        pos: start,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            draw(
                &ctx,
                view,
                &debugger,
                &machine,
                vec![egui::Event::PointerMoved(end)],
            );
            draw(
                &ctx,
                view,
                &debugger,
                &machine,
                vec![egui::Event::PointerButton {
                    pos: end,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            draw(&ctx, view, &debugger, &machine, Vec::new());
            draw(&ctx, view, &debugger, &machine, Vec::new()).1
        };
        drag(&mut view, pitch * 6.0);
        let expanded = view.code_view.visible_rows;
        assert!(expanded > 12);
        let output = drag(&mut view, -pitch * 10.0);
        assert!(view.code_view.visible_rows < expanded);
        assert!(view.code_view.visible_rows >= MIN_CODE_ROWS);
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text)
                if text.galley.text() == "080A:"
                    && shape.clip_rect.contains_rect(text.galley.mesh_bounds.translate(text.pos.to_vec2())))
        }), "Resizing must keep the active instruction fully visible");
        assert_eq!(machine.frame_cycle(), cycles);
    }

    #[test]
    fn code_view_shows_more_forward_rows_and_highlights_only_the_active_instruction() {
        let mut machine = machine();
        let program = [
            0xad, 0x34, 0x12, 0xa9, 0x42, 0xea, 0x4c, 0x00, 0x08, 0x20, 0x10, 0x30, 0xa2, 0x11,
            0x60, 0xd0, 0xfc, 0x00,
        ];
        machine.load_ram_direct(0x800, &program).unwrap();
        machine.reset_at(Some(0x800));
        for _ in 0..7 {
            machine.step_cycle();
        }
        let snapshot = DebugController::default().snapshot(&machine);
        let mut view = DebugUi::default();
        let ctx = egui::Context::default();
        let render = |ctx: &egui::Context,
                      view: &mut DebugUi,
                      snapshot: &DebugSnapshot,
                      machine: &Apple2<'_>| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(286.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    style(ui);
                    view.code(ui, snapshot, machine, &mut Vec::new());
                },
            )
        };
        render(&ctx, &mut view, &snapshot, &machine);
        let output = render(&ctx, &mut view, &snapshot, &machine);
        assert_eq!(view.code_view.visible_rows, 12);
        let bytes: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text)
                    if text.galley.text().len() == 2
                        && text
                            .galley
                            .text()
                            .bytes()
                            .all(|byte| byte.is_ascii_hexdigit()) =>
                {
                    assert!(
                        text.galley
                            .job
                            .sections
                            .iter()
                            .all(|section| { section.format.underline == egui::Stroke::NONE })
                    );
                    Some(text.galley.text())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            bytes,
            [
                "AD", "34", "12", "A9", "42", "EA", "4C", "00", "08", "20", "10", "30", "A2", "11",
                "60", "D0", "FC", "00", "00", "00", "00",
            ]
        );
        assert!(contains_text(&output, "CODE"));
        let mut previous_bottom = 0.0;
        for address in [
            "0800:", "0803:", "0805:", "0806:", "0809:", "080C:", "080E:", "080F:", "0811:",
            "0812:", "0813:", "0814:",
        ] {
            let bounds = text_bounds(&output, address);
            assert!(bounds.top() >= previous_bottom);
            previous_bottom = bounds.bottom();
        }
        let mnemonic_left = text_bounds(&output, "LDA $1234").left();
        for text in [
            "LDA $1234",
            "LDA #$42",
            "NOP",
            "JMP $0800",
            "JSR $3010",
            "LDX #$11",
            "RTS",
            "BNE $080D",
            "BRK",
        ] {
            let bounds = text_bounds(&output, text);
            assert!((bounds.left() - mnemonic_left).abs() < 2.0);
            assert!(bounds.height() <= 20.0);
            assert!(
                bounds.right() <= 286.0,
                "Disassembly overflows its panel: {text}, {bounds:?}"
            );
        }
        assert!(!contains_text(&output, "--"));
        machine.load_ram_direct(0x800, &[0xea; 32]).unwrap();
        let nop_snapshot = DebugController::default().snapshot(&machine);
        let nop_ctx = egui::Context::default();
        render(&nop_ctx, &mut view, &nop_snapshot, &machine);
        let nop_output = render(&nop_ctx, &mut view, &nop_snapshot, &machine);
        assert!(
            (text_bounds(&nop_output, "NOP").left() - mnemonic_left).abs() < 2.0,
            "The mnemonic column must stay fixed even when every instruction is one byte"
        );
        let highlights: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == SELECTED => Some(rect.rect),
                _ => None,
            })
            .collect();
        assert_eq!(highlights.len(), 1);
        assert!(highlights[0].contains(text_position(&output, "0800:")));
        assert!(highlights[0].contains(text_position(&output, "LDA $1234")));
        assert!(!highlights[0].contains(text_position(&output, "0803:")));
        assert!(!contains_text(&output, "Copy"));
    }

    #[test]
    fn playback_icons_are_supported_by_the_bundled_fonts() {
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.fonts_mut(|fonts| {
                let font = egui::FontId::proportional(18.0);
                let fallback =
                    fonts.layout_no_wrap("\u{10FFFF}".to_owned(), font.clone(), Color32::WHITE);
                let fallback_uv: Vec<_> = fallback.rows[0]
                    .visuals
                    .mesh
                    .vertices
                    .iter()
                    .map(|vertex| vertex.uv)
                    .collect();
                assert!(!fallback_uv.is_empty());
                for icon in ['\u{25B6}', '\u{23F8}', '\u{23ED}'] {
                    let galley =
                        fonts.layout_no_wrap(icon.to_string(), font.clone(), Color32::WHITE);
                    let uv: Vec<_> = galley.rows[0]
                        .visuals
                        .mesh
                        .vertices
                        .iter()
                        .map(|vertex| vertex.uv)
                        .collect();
                    assert!(!uv.is_empty());
                    assert_ne!(uv, fallback_uv, "Unsupported debugger icon: {icon}");
                }
            });
        });
    }
}
