//! Terminal window context.

use std::error::Error;
use std::fs::File;
use std::io::Write;
use std::mem;
#[cfg(not(windows))]
use std::os::unix::io::{AsRawFd, RawFd};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use glutin::config::Config as GlutinConfig;
use glutin::display::GetGlDisplay;
#[cfg(all(feature = "x11", not(any(target_os = "macos", windows))))]
use glutin::platform::x11::X11GlConfigExt;
use log::info;
use serde_json as json;
use log::error;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, Event as WinitEvent, Modifiers, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::raw_window_handle::HasDisplayHandle;
use winit::window::{CursorIcon, WindowId};

use alacritty_terminal::event::{Event as TerminalEvent, Notify, OnResize};
use alacritty_terminal::event_loop::{EventLoop as PtyEventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Direction;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Term, TermMode};
#[cfg(not(windows))]
use alacritty_terminal::tty::foreground_process_path;
use alacritty_terminal::tty::{self, Options as PtyOptions};

use crate::cli::{ParsedOptions, WindowOptions};
use crate::clipboard::Clipboard;
use crate::config::UiConfig;
use crate::display::window::Window;
use crate::display::{Display, InactivePane, SizeInfo, TabBarView};
use crate::event::{
    ActionContext, Event, EventProxy, EventType, InlineSearchState, Mouse, SearchState,
    TouchPurpose,
};
#[cfg(unix)]
use crate::logging::LOG_TARGET_IPC_CONFIG;
use crate::message_bar::MessageBuffer;
use crate::panes::{Divider, Layout, PaneAction, PaneId, PaneRect, TabBarGeometry, TabBarHover};
use crate::renderer::rects::RenderRect;
use crate::scheduler::Scheduler;
use crate::{input, renderer};

const PANE_RESIZE_STEP: f32 = 0.03;

const DOUBLE_CLICK_INTERVAL: std::time::Duration = std::time::Duration::from_millis(400);

struct TabState {
    layout: Layout,
    zoomed: bool,
    active_pane: PaneId,
}

struct Pane {
    id: PaneId,
    terminal: Arc<FairMutex<Term<EventProxy>>>,
    notifier: Notifier,
    #[cfg(not(windows))]
    master_fd: RawFd,
    #[cfg(not(windows))]
    shell_pid: u32,
    search_state: SearchState,
    inline_search_state: InlineSearchState,
    size_info: SizeInfo,
    title: Option<String>,
}

impl Pane {
    fn spawn(
        id: PaneId,
        size_info: SizeInfo,
        config: &UiConfig,
        pty_config: &PtyOptions,
        proxy: EventLoopProxy<Event>,
        window_id: WindowId,
    ) -> Result<Self, Box<dyn Error>> {
        let event_proxy = EventProxy::new(proxy, window_id, id);

        let terminal = Term::new(config.term_options(), &size_info, event_proxy.clone());
        let terminal = Arc::new(FairMutex::new(terminal));

        let pty = tty::new(pty_config, size_info.into(), window_id.into())?;

        #[cfg(not(windows))]
        let master_fd = pty.file().as_raw_fd();
        #[cfg(not(windows))]
        let shell_pid = pty.child().id();

        let event_loop = PtyEventLoop::new(
            Arc::clone(&terminal),
            event_proxy.clone(),
            pty,
            pty_config.drain_on_exit,
            config.debug.ref_test,
        )?;

        let loop_tx = event_loop.channel();
        let _io_thread = event_loop.spawn();

        if config.cursor.style().blinking {
            event_proxy.send_event(TerminalEvent::CursorBlinkingChange.into());
        }

        Ok(Self {
            id,
            terminal,
            notifier: Notifier(loop_tx),
            #[cfg(not(windows))]
            master_fd,
            #[cfg(not(windows))]
            shell_pid,
            search_state: Default::default(),
            inline_search_state: Default::default(),
            size_info,
            title: None,
        })
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        let _ = self.notifier.0.send(Msg::Shutdown);
    }
}

/// Event context for one individual Alacritty window.
pub struct WindowContext {
    pub message_buffer: MessageBuffer,
    pub display: Display,
    pub dirty: bool,
    event_queue: Vec<WinitEvent<Event>>,
    panes: Vec<Pane>,
    active: usize,
    layout: Layout,
    zoomed: bool,
    tabs: Vec<TabState>,
    current_tab: usize,
    tab_bar_height: f32,
    tab_bar_left: f32,
    tab_hover: Option<TabBarHover>,
    in_tab_bar: bool,
    last_tab_bar_click: Option<Instant>,
    tab_drag: bool,
    next_pane_id: PaneId,
    pane_rects: Vec<(PaneId, PaneRect)>,
    dividers: Vec<Divider>,
    pane_request: Option<PaneAction>,
    window_focused: bool,
    cursor_window_position: PhysicalPosition<f64>,
    divider_drag: Option<Divider>,
    hovered_divider: bool,
    swallow_release: bool,
    proxy: EventLoopProxy<Event>,
    cursor_blink_timed_out: bool,
    prev_bell_cmd: Option<Instant>,
    modifiers: Modifiers,
    mouse: Mouse,
    touch: TouchPurpose,
    occluded: bool,
    preserve_title: bool,
    window_config: ParsedOptions,
    config: Rc<UiConfig>,
}

impl WindowContext {
    /// Create initial window context that does bootstrapping the graphics API we're going to use.
    pub fn initial(
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        config: Rc<UiConfig>,
        mut options: WindowOptions,
    ) -> Result<Self, Box<dyn Error>> {
        let raw_display_handle = event_loop.display_handle().unwrap().as_raw();

        let mut identity = config.window.identity.clone();
        options.window_identity.override_identity_config(&mut identity);

        // Windows has different order of GL platform initialization compared to any other platform;
        // it requires the window first.
        #[cfg(windows)]
        let window = Window::new(event_loop, &config, &identity, &mut options)?;
        #[cfg(windows)]
        let raw_window_handle = Some(window.raw_window_handle());

        #[cfg(not(windows))]
        let raw_window_handle = None;

        let gl_display = renderer::platform::create_gl_display(
            raw_display_handle,
            raw_window_handle,
            config.debug.prefer_egl,
        )?;
        let gl_config = renderer::platform::pick_gl_config(&gl_display, raw_window_handle)?;

        #[cfg(not(windows))]
        let window = Window::new(
            event_loop,
            &config,
            &identity,
            &mut options,
            #[cfg(all(feature = "x11", not(any(target_os = "macos", windows))))]
            gl_config.x11_visual(),
        )?;

        // Create context.
        let gl_context =
            renderer::platform::create_gl_context(&gl_display, &gl_config, raw_window_handle)?;

        let display = Display::new(window, gl_context, &config, false)?;

        Self::new(display, config, options, proxy)
    }

    /// Create additional context with the graphics platform other windows are using.
    pub fn additional(
        gl_config: &GlutinConfig,
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        config: Rc<UiConfig>,
        mut options: WindowOptions,
        config_overrides: ParsedOptions,
    ) -> Result<Self, Box<dyn Error>> {
        let gl_display = gl_config.display();

        let mut identity = config.window.identity.clone();
        options.window_identity.override_identity_config(&mut identity);

        // Check if new window will be opened as a tab.
        // This must be done before `Window::new()`, which unsets `window_tabbing_id`.
        #[cfg(target_os = "macos")]
        let tabbed = options.window_tabbing_id.is_some();
        #[cfg(not(target_os = "macos"))]
        let tabbed = false;

        let window = Window::new(
            event_loop,
            &config,
            &identity,
            &mut options,
            #[cfg(all(feature = "x11", not(any(target_os = "macos", windows))))]
            gl_config.x11_visual(),
        )?;

        // Create context.
        let raw_window_handle = window.raw_window_handle();
        let gl_context =
            renderer::platform::create_gl_context(&gl_display, gl_config, Some(raw_window_handle))?;

        let display = Display::new(window, gl_context, &config, tabbed)?;

        let mut window_context = Self::new(display, config, options, proxy)?;

        // Set the config overrides at startup.
        //
        // These are already applied to `config`, so no update is necessary.
        window_context.window_config = config_overrides;

        Ok(window_context)
    }

    /// Create a new terminal window context.
    fn new(
        display: Display,
        config: Rc<UiConfig>,
        options: WindowOptions,
        proxy: EventLoopProxy<Event>,
    ) -> Result<Self, Box<dyn Error>> {
        let mut pty_config = config.pty_config();
        options.terminal_options.override_pty_config(&mut pty_config);

        let preserve_title = options.window_identity.title.is_some();

        info!(
            "PTY dimensions: {:?} x {:?}",
            display.size_info.screen_lines(),
            display.size_info.columns()
        );

        let mut display = display;
        if config.window.padding_top(display.window.scale_factor as f32) > 0.
            || config.window.titlebar_tabs
        {
            display.pending_update.dirty = true;
        }

        let pane = Pane::spawn(
            0,
            display.size_info,
            &config,
            &pty_config,
            proxy.clone(),
            display.window.id(),
        )?;

        Ok(WindowContext {
            preserve_title,
            display,
            config,
            panes: vec![pane],
            active: 0,
            layout: Layout::new(0),
            zoomed: false,
            tabs: vec![TabState { layout: Layout::new(0), zoomed: false, active_pane: 0 }],
            current_tab: 0,
            tab_bar_height: 0.,
            tab_bar_left: 0.,
            tab_hover: None,
            in_tab_bar: false,
            last_tab_bar_click: None,
            tab_drag: false,
            next_pane_id: 1,
            pane_rects: Default::default(),
            dividers: Default::default(),
            pane_request: None,
            window_focused: true,
            cursor_window_position: Default::default(),
            divider_drag: None,
            hovered_divider: false,
            swallow_release: false,
            proxy,
            cursor_blink_timed_out: Default::default(),
            prev_bell_cmd: Default::default(),
            message_buffer: Default::default(),
            window_config: Default::default(),
            event_queue: Default::default(),
            modifiers: Default::default(),
            occluded: Default::default(),
            mouse: Default::default(),
            touch: Default::default(),
            dirty: Default::default(),
        })
    }

    /// Update the terminal window to the latest config.
    pub fn update_config(&mut self, new_config: Rc<UiConfig>) {
        let old_config = mem::replace(&mut self.config, new_config);

        // Apply ipc config if there are overrides.
        self.config = self.window_config.override_config_rc(self.config.clone());

        self.display.update_config(&self.config);
        for pane in &self.panes {
            pane.terminal.lock().set_options(self.config.term_options());
        }

        if old_config.panes != self.config.panes {
            self.display.pending_update.dirty = true;
        }

        // Reload cursor if its thickness has changed.
        if (old_config.cursor.thickness() - self.config.cursor.thickness()).abs() > f32::EPSILON {
            self.display.pending_update.set_cursor_dirty();
        }

        if old_config.font != self.config.font {
            let scale_factor = self.display.window.scale_factor as f32;
            // Do not update font size if it has been changed at runtime.
            if self.display.font_size == old_config.font.size().scale(scale_factor) {
                self.display.font_size = self.config.font.size().scale(scale_factor);
            }

            let font = self.config.font.clone().with_size(self.display.font_size);
            self.display.pending_update.set_font(font);
        }

        // Always reload the theme to account for auto-theme switching.
        self.display.window.set_theme(self.config.window.theme());

        // Update display if either padding options or resize increments were changed.
        let window_config = &old_config.window;
        if window_config.padding(1.) != self.config.window.padding(1.)
            || window_config.padding_top(1.) != self.config.window.padding_top(1.)
            || window_config.dynamic_padding != self.config.window.dynamic_padding
            || window_config.resize_increments != self.config.window.resize_increments
        {
            self.display.pending_update.dirty = true;
        }

        // Update title on config reload according to the following table.
        //
        // │cli │ dynamic_title │ current_title == old_config ││ set_title │
        // │ Y  │       _       │              _              ││     N     │
        // │ N  │       Y       │              Y              ││     Y     │
        // │ N  │       Y       │              N              ││     N     │
        // │ N  │       N       │              _              ││     Y     │
        if !self.preserve_title
            && (!self.config.window.dynamic_title
                || self.display.window.title() == old_config.window.identity.title)
        {
            self.display.window.set_title(self.config.window.identity.title.clone());
        }

        let opaque = self.config.window_opacity() >= 1.;

        // Disable shadows for transparent windows on macOS.
        #[cfg(target_os = "macos")]
        self.display.window.set_has_shadow(opaque);

        #[cfg(target_os = "macos")]
        self.display.window.set_option_as_alt(self.config.window.option_as_alt());

        // Change opacity and blur state.
        self.display.window.set_transparent(!opaque);
        self.display.window.set_blur(self.config.window.blur);

        // Update hint keys.
        self.display.hint_state.update_alphabet(self.config.hints.alphabet());

        // Update cursor blinking.
        let event = Event::new(TerminalEvent::CursorBlinkingChange.into(), None);
        self.event_queue.push(event.into());

        self.dirty = true;
    }

    /// Get reference to the window's configuration.
    #[cfg(unix)]
    pub fn config(&self) -> &UiConfig {
        &self.config
    }

    /// Clear the window config overrides.
    #[cfg(unix)]
    pub fn reset_window_config(&mut self, config: Rc<UiConfig>) {
        // Clear previous window errors.
        self.message_buffer.remove_target(LOG_TARGET_IPC_CONFIG);

        self.window_config.clear();

        // Reload current config to pull new IPC config.
        self.update_config(config);
    }

    /// Add new window config overrides.
    #[cfg(unix)]
    pub fn add_window_config(&mut self, config: Rc<UiConfig>, options: &ParsedOptions) {
        // Clear previous window errors.
        self.message_buffer.remove_target(LOG_TARGET_IPC_CONFIG);

        self.window_config.extend_from_slice(options);

        // Reload current config to pull new IPC config.
        self.update_config(config);
    }

    /// Draw the window.
    pub fn draw(&mut self, scheduler: &mut Scheduler) {
        self.display.window.requested_redraw = false;

        if self.occluded {
            return;
        }

        self.dirty = false;

        // Force the display to process any pending display update.
        self.display.process_renderer_update();

        // Request immediate re-draw if visual bell animation is not finished yet.
        if !self.display.visual_bell.completed() {
            // We can get an OS redraw which bypasses alacritty's frame throttling, thus
            // marking the window as dirty when we don't have frame yet.
            if self.display.window.has_frame {
                self.display.window.request_redraw();
            } else {
                self.dirty = true;
            }
        }

        let tab_bar = self.config.window.titlebar_tabs.then(|| {
            let active_id = self.panes[self.active].id;
            let titles = self
                .tabs
                .iter()
                .enumerate()
                .map(|(index, tab)| {
                    let pane_id = if index == self.current_tab { active_id } else { tab.active_pane };
                    self.panes
                        .iter()
                        .find(|pane| pane.id == pane_id)
                        .and_then(|pane| pane.title.clone())
                        .unwrap_or_else(|| self.config.window.identity.title.clone())
                })
                .collect();
            let zoomed = self
                .tabs
                .iter()
                .enumerate()
                .map(|(index, tab)| {
                    if index == self.current_tab {
                        self.zoomed && !self.layout.is_single()
                    } else {
                        tab.zoomed && !tab.layout.is_single()
                    }
                })
                .collect();
            TabBarView {
                zoomed,
                height: self.tab_bar_height,
                geometry: self.tab_bar_geometry(),
                titles,
                active: self.current_tab,
                hovered: self.tab_hover,
            }
        });

        let multi_pane = self.display.multi_pane;
        let active = self.active;
        let mut active_pane = None;
        let mut inactive_panes = Vec::new();
        for (index, pane) in self.panes.iter_mut().enumerate() {
            if index == active {
                let Pane { terminal, search_state, .. } = pane;
                active_pane = Some((terminal.lock(), search_state));
            } else if multi_pane && self.pane_rects.iter().any(|(id, _)| *id == pane.id) {
                let Pane { terminal, search_state, size_info, .. } = pane;
                inactive_panes.push(InactivePane {
                    terminal: terminal.lock(),
                    size_info: *size_info,
                    search_state,
                });
            }
        }

        let overlay_rects = if multi_pane {
            let color = self
                .config
                .panes
                .divider_color
                .unwrap_or(self.config.colors.primary.foreground);
            let alpha = if self.config.panes.divider_color.is_some() { 1. } else { 0.25 };
            self.dividers
                .iter()
                .map(|divider| {
                    let rect = divider.rect;
                    RenderRect::new(rect.x, rect.y, rect.width, rect.height, color, alpha)
                })
                .collect()
        } else {
            Vec::new()
        };

        let (terminal, search_state) = active_pane.expect("active pane");
        self.display.draw(
            terminal,
            scheduler,
            &self.message_buffer,
            &self.config,
            search_state,
            inactive_panes,
            overlay_rects,
            tab_bar,
        );
    }

    /// Process events for this terminal window.
    pub fn handle_event(
        &mut self,
        #[cfg(target_os = "macos")] event_loop: &ActiveEventLoop,
        event_proxy: &EventLoopProxy<Event>,
        clipboard: &mut Clipboard,
        scheduler: &mut Scheduler,
        event: WinitEvent<Event>,
    ) {
        let is_redraw =
            matches!(event, WinitEvent::WindowEvent { event: WindowEvent::RedrawRequested, .. });

        match event {
            WinitEvent::AboutToWait
            | WinitEvent::WindowEvent { event: WindowEvent::RedrawRequested, .. } => {
                // Skip further event handling with no staged updates.
                if self.event_queue.is_empty() {
                    return;
                }

                // Continue to process all pending events.
            },
            event => {
                if let Some(event) = self.preprocess_event(event) {
                    self.event_queue.push(event);
                }
                return;
            },
        }

        let old_is_searching = self.panes[self.active].search_state.history_index.is_some();

        for event in mem::take(&mut self.event_queue) {
            let target = match &event {
                WinitEvent::UserEvent(user_event) => match user_event.payload() {
                    EventType::FocusPane(pane_id) => {
                        self.focus_pane(*pane_id);
                        continue;
                    },
                    EventType::PaneCommand(action) => {
                        self.apply_pane_action(*action);
                        continue;
                    },
                    EventType::Terminal(terminal_event) => {
                        let index = match user_event.pane_id() {
                            Some(pane_id) => match self.pane_index(pane_id) {
                                Some(index) => index,
                                None => continue,
                            },
                            None => self.active,
                        };

                        match terminal_event {
                            TerminalEvent::Title(title) => {
                                self.panes[index].title = Some(title.clone());
                                self.dirty |= self.config.window.titlebar_tabs;
                            },
                            TerminalEvent::ResetTitle => {
                                self.panes[index].title = None;
                                self.dirty |= self.config.window.titlebar_tabs;
                            },
                            _ => (),
                        }

                        if index != self.active
                            && matches!(
                                terminal_event,
                                TerminalEvent::Title(_)
                                    | TerminalEvent::ResetTitle
                                    | TerminalEvent::CursorBlinkingChange
                                    | TerminalEvent::MouseCursorDirty
                            )
                        {
                            continue;
                        }

                        index
                    },
                    _ => self.active,
                },
                WinitEvent::WindowEvent { event: WindowEvent::MouseWheel { .. }, .. } => {
                    match self.hovered_inactive_pane() {
                        Some((index, rect)) => {
                            let position = self.cursor_window_position;
                            let saved = (self.mouse.x, self.mouse.y);
                            self.mouse.x = (position.x as f32 - rect.x).max(0.) as usize;
                            self.mouse.y = (position.y as f32 - rect.y).max(0.) as usize;
                            self.process_event(
                                index,
                                #[cfg(target_os = "macos")]
                                event_loop,
                                event_proxy,
                                clipboard,
                                scheduler,
                                event,
                            );
                            (self.mouse.x, self.mouse.y) = saved;
                            self.dirty = true;
                            continue;
                        },
                        None => self.active,
                    }
                },
                _ => self.active,
            };

            self.process_event(
                target,
                #[cfg(target_os = "macos")]
                event_loop,
                event_proxy,
                clipboard,
                scheduler,
                event,
            );

            if let Some(action) = self.pane_request.take() {
                self.apply_pane_action(action);
            }
        }

        // Process DisplayUpdate events.
        if self.display.pending_update.dirty {
            self.submit_display_update(old_is_searching);
            self.dirty = true;
        }

        if self.dirty || self.mouse.hint_highlight_dirty {
            let terminal = self.panes[self.active].terminal.lock();
            self.dirty |= self.display.update_highlighted_hints(
                &terminal,
                &self.config,
                &self.mouse,
                self.modifiers.state(),
            );
            self.mouse.hint_highlight_dirty = false;
        }

        // Don't call `request_redraw` when event is `RedrawRequested` since the `dirty` flag
        // represents the current frame, but redraw is for the next frame.
        if self.dirty && self.display.window.has_frame && !self.occluded && !is_redraw {
            self.display.window.request_redraw();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn process_event(
        &mut self,
        index: usize,
        #[cfg(target_os = "macos")] event_loop: &ActiveEventLoop,
        event_proxy: &EventLoopProxy<Event>,
        clipboard: &mut Clipboard,
        scheduler: &mut Scheduler,
        event: WinitEvent<Event>,
    ) {
        let swapped = index != self.active;
        if swapped {
            mem::swap(&mut self.display.size_info, &mut self.panes[index].size_info);
        }

        {
            let pane = &mut self.panes[index];
            let terminal = Arc::clone(&pane.terminal);
            let mut terminal = terminal.lock();

            let context = ActionContext {
                cursor_blink_timed_out: &mut self.cursor_blink_timed_out,
                prev_bell_cmd: &mut self.prev_bell_cmd,
                message_buffer: &mut self.message_buffer,
                inline_search_state: &mut pane.inline_search_state,
                search_state: &mut pane.search_state,
                modifiers: &mut self.modifiers,
                notifier: &mut pane.notifier,
                display: &mut self.display,
                mouse: &mut self.mouse,
                touch: &mut self.touch,
                dirty: &mut self.dirty,
                occluded: &mut self.occluded,
                terminal: &mut terminal,
                #[cfg(not(windows))]
                master_fd: pane.master_fd,
                #[cfg(not(windows))]
                shell_pid: pane.shell_pid,
                preserve_title: self.preserve_title,
                config: &self.config,
                event_proxy,
                #[cfg(target_os = "macos")]
                event_loop,
                clipboard,
                scheduler,
                pane_request: &mut self.pane_request,
            };
            let mut processor = input::Processor::new(context);
            processor.handle_event(event);
        }

        if swapped {
            mem::swap(&mut self.display.size_info, &mut self.panes[index].size_info);
        }
    }

    fn preprocess_event(&mut self, event: WinitEvent<Event>) -> Option<WinitEvent<Event>> {
        let WinitEvent::WindowEvent { window_id, event: window_event } = event else {
            return Some(event);
        };

        let window_event = match window_event {
            WindowEvent::Focused(focused) => {
                self.window_focused = focused;
                WindowEvent::Focused(focused)
            },
            WindowEvent::CloseRequested => {
                if self.panes.len() > 1 {
                    let active_id = self.panes[self.active].id;
                    self.panes.retain(|pane| pane.id == active_id);
                    self.active = 0;
                    self.layout = Layout::new(active_id);
                    self.zoomed = false;
                    self.tabs = vec![TabState {
                        layout: Layout::new(active_id),
                        zoomed: false,
                        active_pane: active_id,
                    }];
                    self.current_tab = 0;
                    self.display.pending_update.dirty = true;
                }
                WindowEvent::CloseRequested
            },
            WindowEvent::CursorMoved { device_id, position } => {
                self.cursor_window_position = position;

                if let Some(divider) = &self.divider_drag {
                    let coordinate = if divider.is_vertical() { position.x } else { position.y };
                    self.layout.set_divider(divider, coordinate as f32);
                    self.display.pending_update.dirty = true;
                    let old_is_searching =
                        self.panes[self.active].search_state.history_index.is_some();
                    self.submit_display_update(old_is_searching);
                    self.dirty = true;
                    self.request_update();
                    return None;
                }

                if self.tab_drag {
                    let target = self.tab_bar_geometry().tab_index_at(position.x as f32);
                    if let Some(target) = target.filter(|&target| target != self.current_tab) {
                        self.move_tab(self.current_tab, target);
                        self.tab_hover = Some(TabBarHover::Tab(target));
                    }
                    return None;
                }

                let buttons_released = self.mouse.left_button_state == ElementState::Released
                    && self.mouse.right_button_state == ElementState::Released;
                if self.config.window.titlebar_tabs && buttons_released {
                    if (position.y as f32) < self.tab_bar_height {
                        let hover = self.tab_bar_geometry().hit(
                            position.x as f32,
                            position.y as f32,
                            self.display.size_info.cell_width(),
                        );
                        if hover != self.tab_hover || !self.in_tab_bar {
                            self.tab_hover = hover;
                            self.in_tab_bar = true;
                            self.display.window.set_mouse_cursor(CursorIcon::Default);
                            self.dirty = true;
                            self.request_update();
                        }
                        return None;
                    } else if self.in_tab_bar {
                        self.in_tab_bar = false;
                        self.tab_hover = None;
                        self.display.window.set_mouse_cursor(CursorIcon::Text);
                        self.dirty = true;
                        self.request_update();
                    }
                }

                let Some(rect) = self.display.pane_rect else {
                    return Some(WinitEvent::WindowEvent {
                        window_id,
                        event: WindowEvent::CursorMoved { device_id, position },
                    });
                };

                if buttons_released && self.display.multi_pane {
                    match self.divider_at(position).map(Divider::is_vertical) {
                        Some(vertical) => {
                            let icon = if vertical {
                                CursorIcon::EwResize
                            } else {
                                CursorIcon::NsResize
                            };
                            self.display.window.set_mouse_cursor(icon);
                            self.hovered_divider = true;
                            return None;
                        },
                        None if self.hovered_divider => {
                            self.hovered_divider = false;
                            self.display.window.set_mouse_cursor(CursorIcon::Text);
                        },
                        None => (),
                    }
                }

                let position =
                    PhysicalPosition::new(position.x - rect.x as f64, position.y - rect.y as f64);
                WindowEvent::CursorMoved { device_id, position }
            },
            WindowEvent::MouseInput { device_id, state, button } => {
                if state == ElementState::Pressed {
                    self.swallow_release = false;
                }

                if state == ElementState::Released && button == MouseButton::Left && self.tab_drag {
                    self.tab_drag = false;
                    self.swallow_release = false;
                    return None;
                }

                if state == ElementState::Pressed && self.in_tab_bar {
                    self.swallow_release = true;
                    if button == MouseButton::Left
                        && matches!(self.tab_hover, Some(TabBarHover::Tab(_)))
                    {
                        self.tab_drag = true;
                    }
                    let action = match (button, self.tab_hover) {
                        (MouseButton::Left, Some(TabBarHover::Tab(index)))
                            if index != self.current_tab =>
                        {
                            Some(PaneAction::SelectTab(index))
                        },
                        (MouseButton::Left, Some(TabBarHover::Close(index)))
                        | (MouseButton::Middle, Some(TabBarHover::Tab(index) | TabBarHover::Close(index))) => {
                            Some(PaneAction::CloseTab(index))
                        },
                        (MouseButton::Left, Some(TabBarHover::NewTab)) => Some(PaneAction::NewTab),
                        (MouseButton::Left, None) => {
                            let now = Instant::now();
                            let double = self
                                .last_tab_bar_click
                                .is_some_and(|last| now.duration_since(last) < DOUBLE_CLICK_INTERVAL);
                            if double {
                                self.last_tab_bar_click = None;
                                self.display.window.titlebar_double_click();
                            } else {
                                self.last_tab_bar_click = Some(now);
                                self.display.window.drag_window();
                            }
                            None
                        },
                        _ => None,
                    };
                    return action.map(|action| {
                        WinitEvent::UserEvent(Event::new(EventType::PaneCommand(action), window_id))
                    });
                }

                if state == ElementState::Released && self.swallow_release {
                    self.swallow_release = false;
                    if self.divider_drag.take().is_some() {
                        self.hovered_divider = false;
                        self.display.window.set_mouse_cursor(CursorIcon::Text);
                    }
                    return None;
                }

                if state == ElementState::Pressed && self.display.multi_pane {
                    let position = self.cursor_window_position;

                    if button == MouseButton::Left {
                        if let Some(divider) = self.divider_at(position).cloned() {
                            self.divider_drag = Some(divider);
                            self.swallow_release = true;
                            return None;
                        }
                    }

                    let clicked = self
                        .pane_rects
                        .iter()
                        .find(|(_, rect)| rect.contains(position.x as f32, position.y as f32))
                        .map(|(id, _)| *id);
                    if let Some(pane_id) = clicked.filter(|id| *id != self.panes[self.active].id)
                    {
                        self.swallow_release = true;
                        let event = Event::new(EventType::FocusPane(pane_id), window_id);
                        return Some(WinitEvent::UserEvent(event));
                    }
                }

                WindowEvent::MouseInput { device_id, state, button }
            },
            window_event => window_event,
        };

        Some(WinitEvent::WindowEvent { window_id, event: window_event })
    }

    fn hovered_inactive_pane(&self) -> Option<(usize, PaneRect)> {
        if !self.display.multi_pane {
            return None;
        }
        let position = self.cursor_window_position;
        let active_id = self.panes[self.active].id;
        let (pane_id, rect) = self
            .pane_rects
            .iter()
            .find(|(_, rect)| rect.contains(position.x as f32, position.y as f32))?;
        if *pane_id == active_id {
            return None;
        }
        Some((self.pane_index(*pane_id)?, *rect))
    }

    fn request_update(&mut self) {
        if self.display.window.has_frame {
            self.display.window.request_redraw();
        }
    }

    fn pane_index(&self, pane_id: PaneId) -> Option<usize> {
        self.panes.iter().position(|pane| pane.id == pane_id)
    }

    fn active_rect(&self) -> PaneRect {
        let active_id = self.panes[self.active].id;
        self.pane_rects
            .iter()
            .find(|(id, _)| *id == active_id)
            .map(|(_, rect)| *rect)
            .unwrap_or_default()
    }

    fn divider_at(&self, position: PhysicalPosition<f64>) -> Option<&Divider> {
        let grab = (3. * self.display.window.scale_factor) as f32;
        let (x, y) = (position.x as f32, position.y as f32);
        self.dividers.iter().find(|divider| {
            let rect = divider.rect;
            let hit = if divider.is_vertical() {
                PaneRect::new(rect.x - grab, rect.y, rect.width + 2. * grab, rect.height)
            } else {
                PaneRect::new(rect.x, rect.y - grab, rect.width, rect.height + 2. * grab)
            };
            hit.contains(x, y)
        })
    }

    fn set_terminal_focus(&self, index: usize, focused: bool) {
        let pane = &self.panes[index];
        let mut terminal = pane.terminal.lock();
        if terminal.is_focused == focused {
            return;
        }

        terminal.is_focused = focused;
        if terminal.mode().contains(TermMode::FOCUS_IN_OUT) {
            let chr = if focused { "I" } else { "O" };
            pane.notifier.notify(format!("\x1b[{chr}").into_bytes());
        }
    }

    fn tab_of(&self, pane_id: PaneId) -> Option<usize> {
        if self.layout.contains_pane(pane_id) {
            return Some(self.current_tab);
        }
        self.tabs
            .iter()
            .enumerate()
            .find(|(index, tab)| *index != self.current_tab && tab.layout.contains_pane(pane_id))
            .map(|(index, _)| index)
    }

    fn tab_bar_geometry(&self) -> TabBarGeometry {
        TabBarGeometry::new(
            self.display.window_width,
            self.tab_bar_height,
            self.tab_bar_left,
            self.tabs.len(),
            self.display.size_info.cell_width(),
        )
    }

    fn update_tab_bar_metrics(&mut self) {
        let scale_factor = self.display.window.scale_factor as f32;
        let cell_height = self.display.size_info.cell_height();
        let (titlebar_height, buttons_end) =
            self.display.window.titlebar_metrics().unwrap_or((0., 0.));
        let fullscreen = self.display.window.is_fullscreen();

        let min_height = (cell_height + 10. * scale_factor).round();
        self.tab_bar_height = titlebar_height.round().max(min_height);
        self.tab_bar_left = if fullscreen || buttons_end <= 0. {
            0.
        } else {
            (buttons_end + 14. * scale_factor).round()
        };
    }

    #[cfg(target_os = "macos")]
    fn confirm_close(&self, ids: &[PaneId], message: &str) -> bool {
        let running = ids
            .iter()
            .filter_map(|id| self.panes.iter().find(|pane| pane.id == *id))
            .find_map(running_process);
        match running {
            Some(process) => self.display.window.confirm_close(message, &process),
            None => true,
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn confirm_close(&self, _ids: &[PaneId], _message: &str) -> bool {
        true
    }

    fn move_tab(&mut self, from: usize, to: usize) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }

        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);

        let current = self.current_tab;
        self.current_tab = if current == from {
            to
        } else if from < current && to >= current {
            current - 1
        } else if from > current && to <= current {
            current + 1
        } else {
            current
        };

        self.display.pending_update.dirty = true;
        self.dirty = true;
        self.request_update();
    }

    fn switch_tab(&mut self, index: usize) {
        if index == self.current_tab || index >= self.tabs.len() {
            return;
        }

        let current = self.current_tab;
        let layout = self.tabs[index].layout.clone();
        self.tabs[current].layout = mem::replace(&mut self.layout, layout);
        self.tabs[current].zoomed = self.zoomed;
        self.tabs[current].active_pane = self.panes[self.active].id;

        self.current_tab = index;
        let zoomed = self.tabs[index].zoomed;
        let target = self.tabs[index].active_pane;
        self.activate_pane(target);
        self.zoomed = zoomed;
        self.tab_hover = None;

        self.display.pending_update.dirty = true;
        self.dirty = true;
    }

    fn focus_pane(&mut self, pane_id: PaneId) {
        match self.tab_of(pane_id) {
            Some(tab) if tab != self.current_tab => {
                self.tabs[tab].active_pane = pane_id;
                self.switch_tab(tab);
            },
            _ => self.activate_pane(pane_id),
        }
    }

    fn activate_pane(&mut self, pane_id: PaneId) {
        let Some(index) = self.pane_index(pane_id) else { return };
        if index == self.active {
            return;
        }

        self.zoomed = false;

        let old = self.active;
        self.panes[old].size_info = self.display.size_info;
        self.set_terminal_focus(old, false);

        self.active = index;
        self.display.size_info = self.panes[index].size_info;
        self.set_terminal_focus(index, self.window_focused);

        let size_info = self.display.size_info;
        self.display.damage_tracker.resize(size_info.screen_lines(), size_info.columns());
        self.display.damage_tracker.frame().mark_fully_damaged();
        self.display.request_renderer_resize();
        self.display.highlighted_hint = None;
        self.display.vi_highlighted_hint = None;
        self.display.cursor_hidden = false;

        if !self.preserve_title && self.config.window.dynamic_title {
            let title = self.panes[index]
                .title
                .clone()
                .unwrap_or_else(|| self.config.window.identity.title.clone());
            self.display.window.set_title(title);
        }

        self.display.pending_update.dirty = true;
        self.dirty = true;
    }

    fn apply_pane_action(&mut self, action: PaneAction) {
        let active_id = self.panes[self.active].id;

        match action {
            PaneAction::Split(direction) => {
                self.zoomed = false;

                let new_id = self.next_pane_id;
                self.next_pane_id += 1;
                self.layout.split(active_id, new_id, direction);
                self.update_layout();

                let Some(rect) =
                    self.pane_rects.iter().find(|(id, _)| *id == new_id).map(|(_, rect)| *rect)
                else {
                    self.layout.remove(new_id);
                    return;
                };
                let size_info = self.pane_size_info(rect);

                let mut pty_config = self.config.pty_config();
                if self.config.panes.split_inherit_working_directory {
                    self.inherit_working_directory(&mut pty_config);
                }

                let window_id = self.display.window.id();
                let pane = Pane::spawn(
                    new_id,
                    size_info,
                    &self.config,
                    &pty_config,
                    self.proxy.clone(),
                    window_id,
                );
                match pane {
                    Ok(pane) => {
                        pane.terminal.lock().is_focused = false;
                        self.panes.push(pane);
                        self.focus_pane(new_id);
                    },
                    Err(err) => {
                        error!("Could not create pane: {err}");
                        self.layout.remove(new_id);
                    },
                }
            },
            PaneAction::FocusNext | PaneAction::FocusPrevious => {
                let order = self.layout.order();
                if let Some(position) = order.iter().position(|id| *id == active_id) {
                    let len = order.len();
                    let next = match action {
                        PaneAction::FocusNext => (position + 1) % len,
                        _ => (position + len - 1) % len,
                    };
                    self.focus_pane(order[next]);
                }
            },
            PaneAction::Focus(direction) => {
                if let Some(pane_id) = Layout::neighbor(&self.pane_rects, active_id, direction) {
                    self.focus_pane(pane_id);
                }
            },
            PaneAction::Resize(direction) => {
                self.zoomed = false;
                self.layout.resize(active_id, direction, PANE_RESIZE_STEP);
            },
            PaneAction::Equalize => {
                self.zoomed = false;
                self.layout.equalize();
            },
            PaneAction::ToggleZoom => {
                if !self.layout.is_single() {
                    self.zoomed = !self.zoomed;
                }
            },
            PaneAction::NewTab => self.new_tab(),
            PaneAction::NextTab => {
                let next = (self.current_tab + 1) % self.tabs.len();
                self.switch_tab(next);
            },
            PaneAction::PreviousTab => {
                let len = self.tabs.len();
                self.switch_tab((self.current_tab + len - 1) % len);
            },
            PaneAction::SelectTab(index) => self.switch_tab(index),
            PaneAction::LastTab => self.switch_tab(self.tabs.len() - 1),
            PaneAction::ClosePane => {
                if self.confirm_close(&[active_id], "Close this pane?") {
                    self.display.window.hold = false;
                    self.panes[self.active].terminal.lock().exit();
                }
                return;
            },
            PaneAction::MoveTabLeft => {
                if let Some(target) = self.current_tab.checked_sub(1) {
                    self.move_tab(self.current_tab, target);
                }
            },
            PaneAction::MoveTabRight => {
                if self.current_tab + 1 < self.tabs.len() {
                    self.move_tab(self.current_tab, self.current_tab + 1);
                }
            },
            PaneAction::CloseTab(_) | PaneAction::CloseCurrentTab => {
                let index = match action {
                    PaneAction::CloseTab(index) => index,
                    _ => self.current_tab,
                };
                let ids = if index == self.current_tab {
                    self.layout.order()
                } else {
                    match self.tabs.get(index) {
                        Some(tab) => tab.layout.order(),
                        None => Vec::new(),
                    }
                };
                if !self.confirm_close(&ids, "Close this tab?") {
                    return;
                }
                for pane_id in ids {
                    if let Some(pane) = self.panes.iter().find(|pane| pane.id == pane_id) {
                        pane.terminal.lock().exit();
                    }
                }
            },
        }

        self.display.pending_update.dirty = true;
        self.dirty = true;
    }

    /// Close a pane after its shell exited.
    ///
    /// Returns `false` when this was the last pane and the window should be closed.
    pub fn close_pane(&mut self, pane_id: PaneId) -> bool {
        let Some(index) = self.pane_index(pane_id) else { return true };
        if self.panes.len() == 1 {
            return false;
        }

        match self.tab_of(pane_id) {
            Some(tab) if tab == self.current_tab && self.layout.is_single() => {
                let next = if tab + 1 < self.tabs.len() { tab + 1 } else { tab.saturating_sub(1) };
                self.switch_tab(next);
                self.tabs.remove(tab);
                if self.current_tab > tab {
                    self.current_tab -= 1;
                }
            },
            Some(tab) if tab == self.current_tab => {
                if index == self.active {
                    let order = self.layout.order();
                    let position = order.iter().position(|id| *id == pane_id).unwrap_or(0);
                    let next =
                        if position > 0 { order[position - 1] } else { order[position + 1] };
                    self.activate_pane(next);
                }
                self.layout.remove(pane_id);
                self.zoomed = false;
            },
            Some(tab) => {
                if self.tabs[tab].layout.is_single() {
                    self.tabs.remove(tab);
                    if self.current_tab > tab {
                        self.current_tab -= 1;
                    }
                } else {
                    let state = &mut self.tabs[tab];
                    state.layout.remove(pane_id);
                    state.zoomed = false;
                    if state.active_pane == pane_id {
                        state.active_pane = state.layout.order()[0];
                    }
                }
            },
            None => (),
        }

        let index = self.pane_index(pane_id).unwrap_or(index);
        self.panes.remove(index);
        if index < self.active {
            self.active -= 1;
        }

        self.display.pending_update.dirty = true;
        let old_is_searching = self.panes[self.active].search_state.history_index.is_some();
        self.submit_display_update(old_is_searching);
        self.dirty = true;
        self.request_update();

        true
    }

    fn inherit_working_directory(&self, pty_config: &mut alacritty_terminal::tty::Options) {
        #[cfg(not(windows))]
        {
            let active = &self.panes[self.active];
            if let Ok(path) = foreground_process_path(active.master_fd, active.shell_pid) {
                pty_config.working_directory = Some(path);
            }
        }

        #[cfg(windows)]
        let _ = pty_config;
    }

    fn new_tab(&mut self) {
        self.update_layout();
        let (width, height) = (self.display.window_width, self.display.window_height);
        let top = self.tab_bar_height.min(height / 2.);
        let size_info = self.pane_size_info(PaneRect::new(0., top, width, height - top));

        let mut pty_config = self.config.pty_config();
        if self.config.panes.tab_inherit_working_directory {
            self.inherit_working_directory(&mut pty_config);
        }

        let new_id = self.next_pane_id;
        self.next_pane_id += 1;
        let window_id = self.display.window.id();
        match Pane::spawn(new_id, size_info, &self.config, &pty_config, self.proxy.clone(), window_id)
        {
            Ok(pane) => {
                pane.terminal.lock().is_focused = false;
                self.panes.push(pane);
                self.tabs.push(TabState {
                    layout: Layout::new(new_id),
                    zoomed: false,
                    active_pane: new_id,
                });
                self.switch_tab(self.tabs.len() - 1);
            },
            Err(err) => error!("Could not create tab: {err}"),
        }
    }

    fn pane_size_info(&self, rect: PaneRect) -> SizeInfo {
        let size_info = &self.display.size_info;
        let padding = self.config.window.padding(self.display.window.scale_factor as f32);
        SizeInfo::new_pane(
            rect,
            self.display.window_height,
            size_info.cell_width(),
            size_info.cell_height(),
            padding.0,
            padding.1,
            self.config.window.dynamic_padding,
        )
    }

    fn update_layout(&mut self) {
        let (width, height) = match self.display.pending_update.dimensions() {
            Some(size) => (size.width as f32, size.height as f32),
            None => (self.display.window_width, self.display.window_height),
        };

        let scale_factor = self.display.window.scale_factor as f32;
        let divider = (self.config.panes.divider_width * scale_factor).round().max(0.);
        let size_info = &self.display.size_info;
        let padding = self.config.window.padding(scale_factor);
        let min_size = (
            2. * size_info.cell_width() + 2. * padding.0,
            size_info.cell_height() + 2. * padding.1,
        );

        let top = if self.config.window.titlebar_tabs {
            self.update_tab_bar_metrics();
            self.tab_bar_height.min(height / 2.)
        } else {
            self.config.window.padding_top(scale_factor).min(height / 2.)
        };
        let area = PaneRect::new(0., top, width, height - top);
        let result = self.layout.compute(area, divider, min_size);
        self.pane_rects = result.panes;
        self.dividers = result.dividers;

        let single = self.layout.is_single() || self.zoomed;
        self.display.multi_pane = !single;
        self.display.pane_rect = match (single, top > 0.) {
            (true, false) => None,
            (true, true) => Some(area),
            (false, _) => Some(self.active_rect()),
        };
    }

    fn resize_inactive_panes(&mut self) {
        let active_id = self.panes[self.active].id;
        for index in 0..self.panes.len() {
            let pane_id = self.panes[index].id;
            if pane_id == active_id {
                continue;
            }

            let Some(rect) =
                self.pane_rects.iter().find(|(id, _)| *id == pane_id).map(|(_, rect)| *rect)
            else {
                continue;
            };
            let new_size = self.pane_size_info(rect);

            let pane = &mut self.panes[index];
            if pane.size_info.screen_lines() != new_size.screen_lines()
                || pane.size_info.columns() != new_size.columns()
            {
                pane.notifier.on_resize(new_size.into());
                pane.terminal.lock().resize(new_size);
            }
            pane.size_info = new_size;
        }
    }

    /// ID of this terminal context.
    pub fn id(&self) -> WindowId {
        self.display.window.id()
    }

    /// Write the ref test results to the disk.
    pub fn write_ref_test_results(&self) {
        // Dump grid state.
        let mut grid = self.panes[self.active].terminal.lock().grid().clone();
        grid.initialize_all();
        grid.truncate();

        let serialized_grid = json::to_string(&grid).expect("serialize grid");

        let size_info = &self.display.size_info;
        let size = TermSize::new(size_info.columns(), size_info.screen_lines());
        let serialized_size = json::to_string(&size).expect("serialize size");

        let serialized_config = format!("{{\"history_size\":{}}}", grid.history_size());

        File::create("./grid.json")
            .and_then(|mut f| f.write_all(serialized_grid.as_bytes()))
            .expect("write grid.json");

        File::create("./size.json")
            .and_then(|mut f| f.write_all(serialized_size.as_bytes()))
            .expect("write size.json");

        File::create("./config.json")
            .and_then(|mut f| f.write_all(serialized_config.as_bytes()))
            .expect("write config.json");
    }

    /// Submit the pending changes to the `Display`.
    fn submit_display_update(&mut self, old_is_searching: bool) {
        self.update_layout();

        let pane = &mut self.panes[self.active];
        let terminal = Arc::clone(&pane.terminal);
        let mut terminal = terminal.lock();
        let search_state = &mut pane.search_state;

        // Compute cursor positions before resize.
        let num_lines = terminal.screen_lines();
        let cursor_at_bottom = terminal.grid().cursor.point.line + 1 == num_lines;
        let origin_at_bottom = if terminal.mode().contains(TermMode::VI) {
            terminal.vi_mode_cursor.point.line == num_lines - 1
        } else {
            search_state.direction == Direction::Left
        };

        self.display.handle_update(
            &mut terminal,
            &mut pane.notifier,
            &self.message_buffer,
            search_state,
            &self.config,
        );

        let new_is_searching = search_state.history_index.is_some();
        if !old_is_searching && new_is_searching {
            // Scroll on search start to make sure origin is visible with minimal viewport motion.
            let display_offset = terminal.grid().display_offset();
            if display_offset == 0 && cursor_at_bottom && !origin_at_bottom {
                terminal.scroll_display(Scroll::Delta(1));
            } else if display_offset != 0 && origin_at_bottom {
                terminal.scroll_display(Scroll::Delta(-1));
            }
        }
        drop(terminal);

        self.resize_inactive_panes();
    }
}

#[cfg(target_os = "macos")]
fn running_process(pane: &Pane) -> Option<String> {
    let group = unsafe { libc::tcgetpgrp(pane.master_fd) };
    if group <= 0 || group as u32 == pane.shell_pid {
        return None;
    }

    let mut buf = [0u8; 256];
    let len = unsafe { libc::proc_name(group, buf.as_mut_ptr().cast(), buf.len() as u32) };
    let name = match len {
        1.. => String::from_utf8_lossy(&buf[..len as usize]).into_owned(),
        _ => String::from("A process"),
    };
    Some(name)
}
