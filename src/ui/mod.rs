use crate::media::encoder::{CancelHandle, EncoderKind};
use crate::media::tools::{MediaTools, discover_tools};
use crate::media::{CrushEvent, CrushOutcome, crush_video};
use crate::win32::shell_pkg;
use std::path::PathBuf;
use std::time::Duration;
use windows_pickers::OpenFilePicker;
use windows_reactor::*;

const AUTO_CLOSE_SECONDS: u8 = 4;

#[derive(Clone)]
pub enum Message {
    Crush(CrushEvent),
    CancelCrush,
    CountdownTick,
    PauseAutoClose,
    CloseWindow,
    ToggleContextMenu,
    ContextMenuUpdated {
        registered: bool,
        notice: (InfoBarSeverity, String, String),
    },
    PickVideo,
    VideoPicked(Result<Option<PathBuf>, String>),
    BackToSetup,
}

enum Mode {
    Setup(SetupState),
    Crush(CrushState),
}

struct SetupState {
    context_menu_registered: bool,
    context_menu_busy: bool,
    tools: Option<MediaTools>,
    notice: Option<(InfoBarSeverity, String, String)>,
}

struct CrushState {
    file_name: String,
    original_mb: Option<f64>,
    duration_secs: f64,
    encoder: Option<EncoderKind>,
    status_text: String,
    percent: f64,
    out_time_secs: f64,
    speed: String,
    indeterminate: bool,
    cancel_handle: CancelHandle,
    cancelling: bool,
    outcome: Option<CrushOutcome>,
    error: Option<String>,
    countdown_secs: Option<u8>,
    countdown_paused: bool,
    countdown_timer: Option<ComponentTimer>,
    launched_from_setup: bool,
}

pub struct ClipPressApp {
    mode: Mode,
}

impl ClipPressApp {
    fn new_setup() -> Self {
        Self {
            mode: Mode::Setup(SetupState {
                context_menu_registered: shell_pkg::is_registered(),
                context_menu_busy: false,
                tools: discover_tools(),
                notice: None,
            }),
        }
    }

    fn start_crush(
        path: PathBuf,
        launched_from_setup: bool,
        context: &ComponentContext<Self>,
    ) -> Mode {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("video")
            .to_string();
        let cancel_handle = CancelHandle::new();
        let worker_cancel = cancel_handle.clone();
        let completion = context.completion();

        std::thread::spawn(move || {
            crush_video(&path, &worker_cancel, |event| {
                let _ = completion.clone().complete(Message::Crush(event));
            });
        });

        Mode::Crush(CrushState {
            file_name,
            original_mb: None,
            duration_secs: 0.0,
            encoder: None,
            status_text: "Starting...".to_string(),
            percent: 0.0,
            out_time_secs: 0.0,
            speed: String::new(),
            indeterminate: true,
            cancel_handle,
            cancelling: false,
            outcome: None,
            error: None,
            countdown_secs: None,
            countdown_paused: false,
            countdown_timer: None,
            launched_from_setup,
        })
    }
}

impl Component for ClipPressApp {
    type Input = Option<PathBuf>;
    type Message = Message;

    fn create(input: &Self::Input, context: &ComponentContext<Self>) -> Self {
        match input {
            Some(path) => Self {
                mode: Self::start_crush(path.clone(), false, context),
            },
            None => Self::new_setup(),
        }
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        match message {
            Message::CloseWindow => {
                if let Mode::Crush(state) = &mut self.mode {
                    state.cancel_handle.cancel();
                    state.countdown_timer = None;
                }
                let _ = context.close_window();
            }
            Message::ToggleContextMenu => {
                if let Mode::Setup(state) = &mut self.mode {
                    if state.context_menu_busy {
                        return;
                    }
                    state.context_menu_busy = true;
                    let unregistering = state.context_menu_registered;
                    let completion = context.completion();

                    std::thread::spawn(move || {
                        let (registered, notice) = if unregistering {
                            match shell_pkg::unregister() {
                                Ok(()) => (
                                    false,
                                    (
                                        InfoBarSeverity::Informational,
                                        "Context menu removed".to_string(),
                                        "ClipPress was unregistered from the Windows 11 right-click menu."
                                            .to_string(),
                                    ),
                                ),
                                Err(err) => (
                                    shell_pkg::is_registered(),
                                    (
                                        InfoBarSeverity::Error,
                                        "Shell package update failed".to_string(),
                                        err,
                                    ),
                                ),
                            }
                        } else {
                            match shell_pkg::register() {
                                Ok(()) => (
                                    true,
                                    (
                                        InfoBarSeverity::Success,
                                        "Context menu registered".to_string(),
                                        "Right-click any video file in File Explorer and choose Crush for Discord (ClipPress)."
                                            .to_string(),
                                    ),
                                ),
                                Err(err) => (
                                    shell_pkg::is_registered(),
                                    (
                                        InfoBarSeverity::Error,
                                        "Shell package update failed".to_string(),
                                        err,
                                    ),
                                ),
                            }
                        };

                        let _ =
                            completion.complete(Message::ContextMenuUpdated { registered, notice });
                    });
                }
            }
            Message::ContextMenuUpdated { registered, notice } => {
                if let Mode::Setup(state) = &mut self.mode {
                    state.context_menu_busy = false;
                    state.context_menu_registered = registered;
                    state.notice = Some(notice);
                }
            }
            Message::PickVideo => {
                let staged = OpenFilePicker::new()
                    .title("Pick a video to crush")
                    .commit_label("Crush")
                    .filter_extensions(
                        "Video files",
                        ["mp4", "mkv", "mov", "webm", "avi", "wmv", "m4v", "flv"],
                    )
                    .filter_all()
                    .request(context, |result| {
                        Message::VideoPicked(result.map_err(|err| err.to_string()))
                    });
                if !staged && let Mode::Setup(state) = &mut self.mode {
                    state.notice = Some((
                        InfoBarSeverity::Error,
                        "Picker unavailable".to_string(),
                        "Could not open the Windows file picker.".to_string(),
                    ));
                }
            }
            Message::VideoPicked(result) => match result {
                Ok(Some(path)) => {
                    self.mode = Self::start_crush(path, true, context);
                }
                Ok(None) => {}
                Err(err) => {
                    if let Mode::Setup(state) = &mut self.mode {
                        state.notice =
                            Some((InfoBarSeverity::Error, "File picker error".to_string(), err));
                    }
                }
            },
            Message::BackToSetup => {
                if let Mode::Crush(state) = &mut self.mode {
                    state.cancel_handle.cancel();
                    state.countdown_timer = None;
                }
                *self = Self::new_setup();
            }
            Message::CancelCrush => {
                if let Mode::Crush(state) = &mut self.mode {
                    state.cancelling = true;
                    state.status_text = "Cancelling...".to_string();
                    state.cancel_handle.cancel();
                }
            }
            Message::PauseAutoClose => {
                if let Mode::Crush(state) = &mut self.mode {
                    state.countdown_paused = true;
                    state.countdown_timer = None;
                }
            }
            Message::CountdownTick => {
                if let Mode::Crush(state) = &mut self.mode {
                    if state.countdown_paused {
                        state.countdown_timer = None;
                        return;
                    }
                    match state.countdown_secs {
                        Some(secs) if secs > 1 => {
                            state.countdown_secs = Some(secs - 1);
                            state.countdown_timer = Some(
                                context.set_timeout(Duration::from_secs(1), Message::CountdownTick),
                            );
                        }
                        Some(_) => {
                            state.countdown_timer = None;
                            let _ = context.close_window();
                        }
                        None => {}
                    }
                }
            }
            Message::Crush(event) => {
                if let Mode::Crush(state) = &mut self.mode {
                    match event {
                        CrushEvent::Metadata {
                            file_name,
                            original_mb,
                            duration_secs,
                        } => {
                            state.file_name = file_name;
                            state.original_mb = Some(original_mb);
                            state.duration_secs = duration_secs;
                        }
                        CrushEvent::EncoderSelected(encoder) => {
                            state.encoder = Some(encoder);
                        }
                        CrushEvent::Status(text) => {
                            state.status_text = text;
                        }
                        CrushEvent::Progress(snap) => {
                            state.indeterminate = false;
                            state.percent = snap.percent;
                            state.out_time_secs = snap.out_time_secs;
                            state.speed = snap.speed;
                        }
                        CrushEvent::Finished(outcome) => {
                            state.indeterminate = false;
                            state.percent = 100.0;
                            state.outcome = Some(outcome);
                            if !state.launched_from_setup {
                                state.countdown_secs = Some(AUTO_CLOSE_SECONDS);
                                state.countdown_timer =
                                    Some(context.set_timeout(
                                        Duration::from_secs(1),
                                        Message::CountdownTick,
                                    ));
                            }
                        }
                        CrushEvent::Cancelled => {
                            state.countdown_timer = None;
                            if state.launched_from_setup {
                                *self = Self::new_setup();
                            } else {
                                let _ = context.close_window();
                            }
                        }
                        CrushEvent::Error(err) => {
                            state.indeterminate = false;
                            state.error = Some(err);
                            state.countdown_timer = None;
                        }
                    }
                }
            }
        }
    }

    fn view(&self, _input: &Self::Input, context: &mut ViewContext<Self>) -> View {
        match &self.mode {
            Mode::Setup(state) => self.view_setup(state, context),
            Mode::Crush(state) => self.view_crush(state, context),
        }
    }
}

impl ClipPressApp {
    fn view_setup(&self, state: &SetupState, context: &mut ViewContext<Self>) -> View {
        context.window_visuals(
            WindowVisuals::new()
                .backdrop(SystemBackdrop::Mica)
                .client_size(500.0, 520.0)
                .constraints(WindowConstraints {
                    min_width: Some(460.0),
                    min_height: Some(500.0),
                    ..Default::default()
                })
                .maximizable(false),
        );

        let reg_status = if state.context_menu_busy {
            "Updating Windows 11 shell package..."
        } else if state.context_menu_registered {
            "Registered for Windows 11 File Explorer"
        } else {
            "Not registered"
        };

        // Use distinct keys so switching from Accent to default secondary mounts a fresh native
        // WinUI 3 Button instead of calling SetStyle(None) on an Accent-styled instance.
        let reg_button = if state.context_menu_registered {
            keyed(
                "unregister-btn",
                Button::new()
                    .is_enabled(!state.context_menu_busy)
                    .on_click(context.message(Message::ToggleContextMenu))
                    .content("Unregister Right-Click Menu"),
            )
        } else {
            keyed(
                "register-btn",
                Button::new()
                    .style(ButtonStyle::Accent)
                    .is_enabled(!state.context_menu_busy)
                    .on_click(context.message(Message::ToggleContextMenu))
                    .content("Register Right-Click Menu"),
            )
        };

        let menu_card = Border::new()
            .background(ThemeBrush::CardBackground)
            .border_brush(ThemeBrush::CardStroke)
            .border_thickness(1.0)
            .corner_radius(8.0)
            .padding(14.0)
            .content(
                StackPanel::new().spacing(8.0).keyed_children([
                    keyed(
                        "menu-title",
                        TextBlock::new()
                            .text("Windows Explorer Integration")
                            .font_size(14.0),
                    ),
                    keyed(
                        "menu-status",
                        TextBlock::new().text(reg_status).font_size(12.0),
                    ),
                    reg_button,
                ]),
            );

        let (ffmpeg_status, has_ffmpeg) = match &state.tools {
            Some(tools) => (format!("Detected via {}", tools.source_label), true),
            None => (
                "FFmpeg / ffprobe not found on PATH or bin/".to_string(),
                false,
            ),
        };

        let test_card = Border::new()
            .background(ThemeBrush::CardBackground)
            .border_brush(ThemeBrush::CardStroke)
            .border_thickness(1.0)
            .corner_radius(8.0)
            .padding(14.0)
            .content(
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new().text("FFmpeg Media Engine").font_size(14.0),
                    TextBlock::new().text(ffmpeg_status).font_size(12.0),
                    Button::new()
                        .is_enabled(has_ffmpeg)
                        .on_click(context.message(Message::PickVideo))
                        .content("Pick a Video to Test..."),
                )),
            );

        let header = StackPanel::new().spacing(2.0).children((
            TextBlock::new().text("ClipPress").font_size(20.0),
            TextBlock::new()
                .text("Fast 20 MB video crusher for Discord")
                .font_size(12.0)
                .opacity(0.7),
        ));

        let mut children: Vec<View> = vec![header.into(), menu_card.into(), test_card.into()];

        if let Some((severity, title, message)) = &state.notice {
            children.push(
                InfoBar::new()
                    .severity(*severity)
                    .title(title)
                    .message(message)
                    .is_open(true)
                    .is_closable(false)
                    .into(),
            );
        }

        let content = Border::new()
            .padding(20.0)
            .content(StackPanel::new().spacing(12.0).children(children));

        context.window_frame("ClipPress", content)
    }

    fn view_crush(&self, state: &CrushState, context: &mut ViewContext<Self>) -> View {
        context.window_visuals(
            WindowVisuals::new()
                .backdrop(SystemBackdrop::Mica)
                .client_size(480.0, 300.0)
                .constraints(WindowConstraints {
                    min_width: Some(440.0),
                    min_height: Some(280.0),
                    ..Default::default()
                })
                .maximizable(false),
        );

        let subtitle = match state.original_mb {
            Some(mb) => format!("{mb:.1} MB"),
            None => "Inspecting file...".to_string(),
        };

        let mut header_items: Vec<View> = vec![
            TextBlock::new()
                .text(&state.file_name)
                .font_size(16.0)
                .into(),
            TextBlock::new().text(subtitle).font_size(12.0).into(),
        ];

        if let Some(encoder) = state.encoder {
            header_items.push(
                Border::new()
                    .background(ThemeBrush::CardBackground)
                    .border_brush(ThemeBrush::CardStroke)
                    .border_thickness(1.0)
                    .corner_radius(4.0)
                    .padding(4.0)
                    .content(TextBlock::new().text(encoder.badge()).font_size(11.0))
                    .into(),
            );
        }

        let header_row = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(10.0)
            .children(header_items);

        let mut children: Vec<View> = vec![header_row.into()];

        if let Some(error) = &state.error {
            children.push(
                InfoBar::new()
                    .severity(InfoBarSeverity::Error)
                    .title("Compression failed")
                    .message(error)
                    .is_open(true)
                    .is_closable(false)
                    .into(),
            );
            children.push(self.crush_footer_done(state, context));
        } else if let Some(outcome) = &state.outcome {
            let summary = match outcome {
                CrushOutcome::FastPath { size_mb } => {
                    format!("Already {size_mb:.1} MB (Copied as-is)")
                }
                CrushOutcome::Compressed {
                    original_mb,
                    final_mb,
                    encoder,
                } => format!(
                    "{original_mb:.1} MB -> {final_mb:.1} MB (Copied to clipboard, {})",
                    encoder.badge()
                ),
            };

            children.push(
                ProgressBar::new()
                    .minimum(0.0)
                    .maximum(100.0)
                    .value(100.0)
                    .into(),
            );
            children.push(
                InfoBar::new()
                    .severity(InfoBarSeverity::Success)
                    .title("Ready to paste in Discord")
                    .message(summary)
                    .is_open(true)
                    .is_closable(false)
                    .into(),
            );
            children.push(self.crush_footer_done(state, context));
        } else {
            let progress_bar = if state.indeterminate {
                ProgressBar::new().is_indeterminate(true)
            } else {
                ProgressBar::new()
                    .minimum(0.0)
                    .maximum(100.0)
                    .value(state.percent)
            };

            let detail = if state.indeterminate {
                state.status_text.clone()
            } else {
                let speed_part = if state.speed.is_empty() {
                    String::new()
                } else {
                    format!(" | {}", state.speed)
                };
                format!(
                    "{:.0}% | {} / {}{}",
                    state.percent,
                    format_time(state.out_time_secs),
                    format_time(state.duration_secs),
                    speed_part
                )
            };

            children.push(progress_bar.into());
            children.push(TextBlock::new().text(detail).font_size(12.0).into());
            children.push(
                Button::new()
                    .is_enabled(!state.cancelling)
                    .on_click(context.message(Message::CancelCrush))
                    .content(if state.cancelling {
                        "Cancelling..."
                    } else {
                        "Cancel"
                    })
                    .into(),
            );
        }

        let content = Border::new()
            .padding(20.0)
            .content(StackPanel::new().spacing(12.0).children(children));

        context.window_frame("ClipPress", content)
    }

    fn crush_footer_done(&self, state: &CrushState, context: &mut ViewContext<Self>) -> View {
        let mut buttons: Vec<View> = Vec::new();

        if let Some(secs) = state.countdown_secs
            && !state.countdown_paused
            && state.error.is_none()
        {
            buttons.push(
                Button::new()
                    .on_click(context.message(Message::PauseAutoClose))
                    .content(format!("Keep Open ({secs}s)"))
                    .into(),
            );
        }

        if state.launched_from_setup {
            buttons.push(
                Button::new()
                    .on_click(context.message(Message::BackToSetup))
                    .content("Back")
                    .into(),
            );
        }

        buttons.push(
            Button::new()
                .style(ButtonStyle::Accent)
                .on_click(context.message(Message::CloseWindow))
                .content("Close")
                .into(),
        );

        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children(buttons)
            .into()
    }
}

fn format_time(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let mins = total / 60;
    let rem = total % 60;
    format!("{mins:02}:{rem:02}")
}
