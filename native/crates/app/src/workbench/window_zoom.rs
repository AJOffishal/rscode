//! windowActions.ts `BaseZoomAction` and platform/window/electron-browser/window.ts `applyZoom`: View: Zoom In,
//! Zoom Out and Reset Zoom scale the whole window, as Chromium's page zoom does. Each window, an editor window too,
//! has its level; with `window.zoomPerWindow` off, the commands write `window.zoomLevel` and zoom the workbench's
//! windows together. Another workbench follows through its own settings. Ctrl+wheel (Cmd on macOS) runs Zoom In and
//! Zoom Out too, which upstream does not have (port/notes.md "Window zoom with the wheel").

use std::time::{Duration, Instant};

use config::configuration::Overrides;
use gpui::{Context, DispatchPhase, IntoElement, Modifiers, Pixels, Point, ScrollDelta, ScrollEvent, Styled as _, Window, canvas, point, px};
use serde_json::{Value, json};

use super::Workbench;
use super::editor_options::MOUSE_WHEEL_ZOOM;
use super::layout::Part;
use crate::commands::Outcome;
use crate::windows_state::{MAX_ZOOM_LEVEL, MIN_ZOOM_LEVEL, zoom_level_to_factor};

/// titlebarPart.ts `preventZoom` (titlebarpart.css `.counter-zoom`): zoomed out, the title bar stays as large as the
/// window's own buttons. A title bar length times this is that length in the window's zoomed pixels.
pub(super) fn title_bar_counter_zoom(window: &Window) -> f32 {
    (1. / window.zoom_factor()).max(1.)
}

/// `px` for the title bar's lengths (`title_bar_counter_zoom`).
pub(super) fn counter_zoomed(window: &Window) -> impl Fn(f32) -> Pixels + Copy + use<> {
    let zoom = title_bar_counter_zoom(window);
    move |length| px(length * zoom)
}

/// window.ts `applyZoom` on one window. macOS's buttons stay in the middle of the title bar (electron-browser
/// titlebarPart.ts `layout`, window.ts `getMacOSWindowControlsPosition`).
pub(super) fn apply_zoom(level: f64, window: &mut Window) {
    let factor = zoom_level_to_factor(level);
    window.set_zoom_factor(factor);
    #[cfg(target_os = "macos")]
    {
        let offset = px((((35. * factor.max(1.)).round() - 14.) / 2.).floor());
        window.set_traffic_light_position(gpui::point(offset, offset));
    }
}

/// The distance a trackpad scrolls for one zoom level, that of `EditorZoom::wheel`.
const TRACKPAD_PIXELS_PER_LEVEL: f32 = 200.;

/// The lines GPUI gives a mouse notch: a constant of its Linux platform. macOS gives more of them the faster the wheel
/// turns, so there is no such number.
#[cfg(not(target_os = "windows"))]
fn lines_per_notch() -> Option<f32> {
    if cfg!(target_os = "macos") { None } else { Some(3.) }
}

/// The lines GPUI gives a mouse notch: those of the system's mouse settings.
#[cfg(target_os = "windows")]
fn lines_per_notch() -> Option<f32> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWHEELSCROLLLINES, SystemParametersInfoW};
    let mut lines = 3u32;
    // The tests turn the wheel by the default, whatever this computer is set to.
    if !cfg!(test) {
        // SAFETY: the action writes one UINT into `lines`.
        unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, (&raw mut lines).cast(), 0) };
    }
    Some(lines.max(1) as f32)
}

/// The wheel's way to its next zoom level: a mouse notch is a level, the small deltas of a trackpad or a
/// high-resolution wheel add up to one.
#[derive(Default)]
pub(super) struct WheelZoom {
    /// When a trackpad scrolled last, and whether that gesture zooms.
    gesture: Option<(Instant, bool)>,
    pending: f32,
}

impl WheelZoom {
    /// Whether a wheel event zooms, with the zoom modifier held or not. mouseHandler.ts `_setupMouseWheelZoomListener`:
    /// a trackpad's events up to 50ms apart are one gesture, which zooms when it began with the modifier, so Ctrl
    /// pressed while a scroll still glides does not zoom.
    fn takes(&mut self, delta: ScrollDelta, zoom_modifier: bool, now: Instant) -> bool {
        if !delta.precise() {
            return zoom_modifier && delta.pixel_delta(px(1.)).y != px(0.);
        }
        let zooms = match self.gesture {
            Some((last, zooms)) if now.duration_since(last) <= Duration::from_millis(50) => zooms,
            _ => {
                self.pending = 0.;
                zoom_modifier
            }
        };
        self.gesture = Some((now, zooms));
        zooms
    }

    /// The levels to zoom for `delta`, positive (up) to zoom in. GPUI divides scroll distances by `zoom_factor`, and a
    /// notch is a level at every zoom. Without `lines_per_notch` each event of a wheel is a notch.
    fn step(&mut self, delta: ScrollDelta, zoom_factor: f32, lines_per_notch: Option<f32>) -> i32 {
        let travel = match delta {
            ScrollDelta::Lines(lines) => lines_per_notch.map_or(lines.y.signum(), |notch| lines.y * zoom_factor / notch),
            ScrollDelta::Pages(pages) => pages.y,
            ScrollDelta::Pixels(pixels) => f32::from(pixels.y) * zoom_factor / TRACKPAD_PIXELS_PER_LEVEL,
        };
        if self.pending * travel < 0. {
            self.pending = 0.;
        }
        self.pending += travel;
        // A notch can come back from the zoom factor as a little less.
        let levels = (self.pending * 1.001).trunc();
        self.pending -= levels;
        levels as i32
    }
}

impl Workbench {
    /// Zooms the window with Ctrl+wheel (Cmd on macOS). The first child of a window's root: capture listeners run in
    /// paint order, so it takes the wheel before the lists and editors, which scroll in that phase too.
    pub(super) fn window_wheel_zoom(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let workbench = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    let zoom_modifier = event.modifiers == Modifiers::secondary_key(cx);
                    // A trackpad's plain scrolls count too: one may still glide when Ctrl goes down.
                    if phase != DispatchPhase::Capture || !(zoom_modifier || event.delta.precise()) {
                        return;
                    }
                    let _ = workbench.update(cx, |workbench, cx| {
                        if workbench.wheel_zoom.takes(event.delta, zoom_modifier, Instant::now()) && !workbench.wheel_belongs_to_content(event.position, window) {
                            cx.stop_propagation();
                            let levels = workbench.wheel_zoom.step(event.delta, window.zoom_factor(), lines_per_notch());
                            workbench.zoom_window_by_wheel(levels, window, cx);
                        }
                    });
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// Whether what is at `position` zooms by itself: a terminal with `terminal.integrated.mouseWheelZoom`, the
    /// editors with `editor.mouseWheelZoom`, and a page GPUI draws, whose own Ctrl+wheel PDF.js zooms by (rscode#1218).
    fn wheel_belongs_to_content(&self, position: Point<Pixels>, window: &Window) -> bool {
        // The panes under the pointer in the frame drawn last: a hover ends with a key press until the pointer moves.
        let id = window.window_handle().window_id();
        if self.terminal_view.pane_hitboxes.values().any(|(drawn_in, pane)| *drawn_in == id && pane.should_handle_scroll(window)) {
            return self.setting("terminal.integrated.mouseWheelZoom") == true;
        }
        if crate::webview::DRAWN_BY_GPUI && self.webview_shows_at(position) {
            return true;
        }
        self.active_editor_option(&MOUSE_WHEEL_ZOOM) && self.editor_part_at(position, window)
    }

    /// Whether `position` is over the editor part, which is all of an editor window.
    fn editor_part_at(&self, position: Point<Pixels>, window: &Window) -> bool {
        if self.auxiliary_part_of_window(window).is_some() || self.modal_group_open() {
            return true;
        }
        let Some(grid) = &self.part_grid.grid else { return false };
        let Some([left, top, width, height]) = grid.part_bounds(Part::Editor) else { return false };
        // The grid lies between the title bar and the status bar.
        let status_bar = if self.is_status_bar_visible() { self.status_bar_height() } else { 0. };
        let above = f32::from(window.viewport_size().height) - status_bar - grid.dimensions()[1];
        let (x, y) = (f32::from(position.x) - left, f32::from(position.y) - above - top);
        (0. ..width).contains(&x) && (0. ..height).contains(&y)
    }

    /// Runs Zoom In for each positive level and Zoom Out for each negative one.
    fn zoom_window_by_wheel(&mut self, levels: i32, window: &mut Window, cx: &mut Context<Self>) {
        let command = if levels > 0 { "workbench.action.zoomIn" } else { "workbench.action.zoomOut" };
        for _ in 0..levels.abs() {
            let outcome = self.execute_command(command, Vec::new(), window, cx);
            super::keyboard::report_failure(outcome, cx);
        }
    }

    /// Ctrl+wheel over a page that left it alone (webview/wheel_zoom.js) zooms the page's window: `data` has its id and
    /// how far the wheel turned, in `lines` or `pages` that no zoom changed. `window` is the main one, which gets every
    /// page's messages.
    pub(super) fn page_wheel_zoomed(&mut self, data: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let turned = |unit: &str| data[unit].as_f64().map(|y| point(0., y as f32));
        let Some(delta) = turned("lines").map(ScrollDelta::Lines).or_else(|| turned("pages").map(ScrollDelta::Pages)) else { return };
        let levels = self.wheel_zoom.step(delta, 1., lines_per_notch());
        let own = window.window_handle();
        let other = self.auxiliary_windows.handles().into_iter().find(|handle| *handle != own && data["window"] == handle.window_id().as_u64());
        let Some(other) = other else { return self.zoom_window_by_wheel(levels, window, cx) };
        let workbench = cx.entity();
        cx.defer(move |cx| {
            let _ = other.update(cx, |_, window, cx| workbench.update(cx, |workbench, cx| workbench.zoom_window_by_wheel(levels, window, cx)));
        });
    }

    pub(crate) fn register_window_zoom_commands(&mut self) {
        self.commands.register("workbench.action.zoomIn", |workbench, _, window, cx| workbench.zoom_step(1., window, cx));
        self.commands.register("workbench.action.zoomOut", |workbench, _, window, cx| workbench.zoom_step(-1., window, cx));
        self.commands.register("workbench.action.zoomReset", |workbench, _, window, cx| {
            let level = if workbench.zoom_per_window() { workbench.configured_zoom_level() } else { 0. };
            workbench.set_zoom_level(level, window, cx)
        });
    }

    /// `window.zoomPerWindow`, on unless the setting is exactly `false`.
    pub(super) fn zoom_per_window(&self) -> bool {
        self.settings.lock().unwrap().get_value(Some("window.zoomPerWindow"), &Overrides::default()) != Some(json!(false))
    }

    /// The `window.zoomLevel` setting: the level a window follows until it has one of its own.
    pub(crate) fn configured_zoom_level(&self) -> f64 {
        crate::windows_state::configured_zoom_level(&self.settings.lock().unwrap())
    }

    /// The level the main window shows: its own, else the setting.
    pub(crate) fn current_zoom_level(&self) -> f64 {
        self.zoom_level.unwrap_or_else(|| self.configured_zoom_level())
    }

    /// windowImpl.ts `getZoomLevel` of a window that loads: its own `level`, else the setting.
    pub(crate) fn restore_zoom_level(&mut self, level: Option<f64>, window: &mut Window) {
        self.zoom_level = level;
        apply_zoom(self.current_zoom_level(), window);
    }

    /// `getZoomLevel` of the window of `part`, the main window's without one.
    pub(super) fn part_zoom_level(&self, part: Option<u32>) -> f64 {
        part.and_then(|part| self.auxiliary_windows.zoom_level(part)).unwrap_or_else(|| self.current_zoom_level())
    }

    fn zoom_step(&mut self, delta: f64, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let level = self.part_zoom_level(self.auxiliary_part_of_window(window)) + delta;
        // `Math.round`: a half rounds up, also below zero.
        self.set_zoom_level((level + 0.5).floor(), window, cx)
    }

    /// `BaseZoomAction.setZoomLevel`: a level past a limit changes nothing (microsoft/vscode#48357), nor does a
    /// setting that cannot be written.
    fn set_zoom_level(&mut self, level: f64, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if !(MIN_ZOOM_LEVEL..=MAX_ZOOM_LEVEL).contains(&level) {
            return Outcome::done();
        }
        if !self.zoom_per_window() {
            let before = self.model_creation_options();
            let written = self.settings.lock().unwrap().update_value_derived("window.zoomLevel", Some(&json!(level as i64)));
            match written {
                Ok(change) if !change.is_empty() => self.configuration_changed(&change, before, cx),
                Ok(_) => {}
                Err(error) => return Outcome::error(error),
            }
            self.zoom_all_windows(level, cx);
            return Outcome::done();
        }
        match self.auxiliary_part_of_window(window) {
            Some(part) => self.auxiliary_windows.set_zoom_level(Some(part), level),
            None => self.set_main_zoom_level(level),
        }
        apply_zoom(level, window);
        cx.notify();
        Outcome::done()
    }

    /// window.ts `handleOnDidChangeZoomLevel`: only a level other than the setting is the window's own.
    fn set_main_zoom_level(&mut self, level: f64) {
        self.zoom_level = (level != self.configured_zoom_level()).then_some(level);
    }

    /// `applyZoom(level, ApplyZoomTarget.ALL_WINDOWS)`: the main window and its editor windows. Deferred, because
    /// this runs inside the update of one of them.
    fn zoom_all_windows(&mut self, level: f64, cx: &mut Context<Self>) {
        self.set_main_zoom_level(level);
        self.auxiliary_windows.set_zoom_level(None, level);
        let handles = self.auxiliary_windows.handles();
        cx.defer(move |cx| {
            for handle in handles {
                let _ = handle.update(cx, |_, window, _| apply_zoom(level, window));
            }
        });
        cx.notify();
    }

    /// window.ts `onDidChangeConfiguredWindowZoomLevel`.
    pub(super) fn apply_configured_zoom(&mut self, cx: &mut Context<Self>) {
        self.zoom_all_windows(self.configured_zoom_level(), cx);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use config::registry::Registry;
    use config::service::Settings;
    use gpui::{Modifiers, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px};
    use serde_json::json;

    use super::WheelZoom;
    use crate::host_sync::HostSync;
    use crate::languages::Languages;
    use crate::theme::load_theme;
    use crate::workbench::Workbench;

    fn workbench(cx: &mut TestAppContext) -> (gpui::Entity<Workbench>, &mut VisualTestContext) {
        workbench_with("default", "{}", None, cx)
    }

    /// A workbench with the user settings `user`, and a folder with `.vscode/settings.json` `folder`.
    fn workbench_with<'a>(name: &str, user: &str, folder: Option<&str>, cx: &'a mut TestAppContext) -> (gpui::Entity<Workbench>, &'a mut VisualTestContext) {
        let app_root = Path::new(env!("VSCODE_SRC")).to_path_buf();
        let themes = exthost::scan::scan_extension(&app_root.join("extensions/theme-defaults"), true).unwrap();
        let theme = load_theme(&[themes], "Dark Modern").unwrap();
        let dir = std::env::temp_dir().join(format!("rscode-window-zoom-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("User")).unwrap();
        std::fs::write(dir.join("User/settings.json"), user).unwrap();
        let workspace = folder.map(|settings| {
            std::fs::create_dir_all(dir.join("folder/.vscode")).unwrap();
            std::fs::write(dir.join("folder/.vscode/settings.json"), settings).unwrap();
            config::workspace::Workspace::folder(dir.join("folder"))
        });
        let settings = Arc::new(Mutex::new(Settings::load(Registry::with_extensions(&[]), dir.join("User"), workspace.clone())));
        let host = HostSync::new(std::sync::mpsc::channel().0);
        let (workbench, cx) = cx.add_window_view(|_, cx| Workbench::new(theme, app_root, workspace, Languages::new(&[]), settings, host, cx));
        cx.run_until_parked();
        (workbench, cx)
    }

    fn run(workbench: &gpui::Entity<Workbench>, id: &str, cx: &mut VisualTestContext) {
        workbench.update_in(cx, |workbench, window, cx| drop(workbench.execute_command(id, Vec::new(), window, cx)));
        cx.run_until_parked();
    }

    fn zoom(cx: &mut VisualTestContext, workbench: &gpui::Entity<Workbench>) -> (f64, f32) {
        let level = workbench.read_with(cx, |workbench, _| workbench.current_zoom_level());
        let factor = cx.update(|window, _| window.zoom_factor());
        (level, factor)
    }

    #[gpui::test]
    fn zoom_in_scales_the_window_and_reset_follows_the_setting(cx: &mut TestAppContext) {
        let (workbench, cx) = workbench(cx);
        assert_eq!(zoom(cx, &workbench), (0., 1.));

        run(&workbench, "workbench.action.zoomIn", cx);
        let (level, factor) = zoom(cx, &workbench);
        assert_eq!(level, 1.);
        assert!((factor - 1.2).abs() < 1e-5, "each level is 20% larger, got {factor}");

        run(&workbench, "workbench.action.zoomOut", cx);
        assert_eq!(zoom(cx, &workbench), (0., 1.));

        run(&workbench, "workbench.action.zoomIn", cx);
        run(&workbench, "workbench.action.zoomReset", cx);
        assert_eq!(zoom(cx, &workbench), (0., 1.), "Reset Zoom returns the window to the window.zoomLevel setting");
    }

    /// With `window.zoomPerWindow` off the setting is written where it is defined, so each step counts from the last.
    #[gpui::test]
    fn shared_zoom_steps_past_a_level_the_folder_sets(cx: &mut TestAppContext) {
        let (workbench, cx) = workbench_with("folder", r#"{ "window.zoomPerWindow": false }"#, Some(r#"{ "window.zoomLevel": 2 }"#), cx);
        run(&workbench, "workbench.action.zoomIn", cx);
        run(&workbench, "workbench.action.zoomIn", cx);
        let (level, factor) = zoom(cx, &workbench);
        assert_eq!((level, workbench.read_with(cx, |workbench, _| workbench.configured_zoom_level())), (4., 4.));
        assert!((factor - 1.2_f32.powi(4)).abs() < 1e-4, "got {factor}");
    }

    /// windowActions.ts awaits `updateValue` before `applyZoom`.
    #[gpui::test]
    fn a_setting_that_cannot_be_written_leaves_the_zoom(cx: &mut TestAppContext) {
        let (workbench, cx) = workbench_with("refused", r#"{ "window.zoomPerWindow": false, "#, None, cx);
        let outcome = workbench.update_in(cx, |workbench, window, cx| workbench.execute_command("workbench.action.zoomIn", Vec::new(), window, cx));
        cx.run_until_parked();
        assert!(matches!(outcome, crate::commands::Outcome::Ready(Err(_))), "the command fails, which warns the user");
        assert_eq!(zoom(cx, &workbench), (0., 1.));
    }

    /// titlebarPart.ts `preventZoom`: the bar grows with the window, and shrinks no further than the window's buttons.
    #[gpui::test]
    fn the_title_bar_keeps_its_size_while_the_window_is_zoomed_out(cx: &mut TestAppContext) {
        let (workbench, cx) = workbench(cx);
        let mut sizes = |command: &str| {
            run(&workbench, command, cx);
            run(&workbench, command, cx);
            let factor = zoom(cx, &workbench).1;
            let mut on_screen = |selector: &'static str| (f32::from(cx.debug_bounds(selector).unwrap().size.height) * factor * 10.).round() / 10.;
            let sizes = [on_screen("titlebar"), on_screen("command-center-center"), on_screen("workbench.action.togglePanel")];
            run(&workbench, "workbench.action.zoomReset", cx);
            sizes
        };
        assert_eq!(sizes("workbench.action.zoomOut"), [35., 24., 22.]);
        // To the half pixel layout snaps to.
        assert_eq!(sizes("workbench.action.zoomIn"), [50.5, 34.5, 31.5]);
    }

    #[test]
    fn a_wheel_notch_is_a_level_at_every_zoom_and_small_deltas_add_up() {
        let lines = |y: f32| ScrollDelta::Lines(point(0., y));
        let pixels = |y: f32| ScrollDelta::Pixels(point(px(0.), px(y)));
        let mut wheel = WheelZoom::default();
        // The system's lines a notch, in a window at 100% and zoomed to 4.3 and to 0.4.
        for (notch, factor) in [1., 3., 7.].into_iter().flat_map(|notch| [1., 4.3, 0.4].map(|factor| (notch, factor))) {
            let mut turn = |notches: f32| wheel.step(lines(notches * notch / factor), factor, Some(notch));
            assert_eq!([1., -1., -1., 2., 1.].map(&mut turn), [1, -1, -1, 2, 1], "{notch} lines a notch, at {factor}");
            assert_eq!([1. / 3.; 6].map(&mut turn), [0, 0, 1, 0, 0, 1], "a high-resolution wheel, {notch} lines a notch, at {factor}");
            assert_eq!([0.3, 0.3, 0.3, -0.3, -0.3, -0.3, -0.3].map(&mut turn), [0, 0, 0, 0, 0, 0, -1], "turning back starts over");
        }
        assert_eq!([0.1, 12., -5.].map(|y| wheel.step(lines(y), 1., None)), [1, 1, -1], "macOS's lines grow with the wheel's speed");
        assert_eq!(wheel.step(ScrollDelta::Pages(point(0., -1.)), 2., Some(3.)), -1);
        let mut trackpad = WheelZoom::default();
        assert_eq!([120., 80., 120.].map(|y| trackpad.step(pixels(y), 1., Some(3.))), [0, 1, 0]);
    }

    /// mouseHandler.ts: "we don't want to consider mouse wheel events where ctrl/cmd is pressed during the inertia phase".
    #[test]
    fn a_trackpad_gesture_zooms_when_it_began_with_ctrl() {
        let glide = ScrollDelta::Pixels(point(px(0.), px(150.)));
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut wheel = WheelZoom::default();
        assert_eq!([0, 40, 80].map(|ms| wheel.takes(glide, ms > 0, at(ms))), [false; 3], "Ctrl went down while the scroll glides");
        assert_eq!([200, 240, 280].map(|ms| wheel.takes(glide, ms == 200, at(ms))), [true; 3], "a zoom glides on without Ctrl");
        assert_eq!(wheel.step(glide, 1., Some(3.)), 0);
        assert!(wheel.takes(glide, true, at(400)));
        assert_eq!(wheel.step(glide, 1., Some(3.)), 0, "a new gesture starts over");
        let (notch, sideways) = (ScrollDelta::Lines(point(0., 3.)), ScrollDelta::Lines(point(3., 0.)));
        assert_eq!([wheel.takes(notch, true, at(410)), wheel.takes(notch, false, at(420)), wheel.takes(sideways, true, at(430))], [true, false, false]);
    }

    fn wheel(position: Point<Pixels>, lines: f32, modifiers: Modifiers, cx: &mut VisualTestContext) {
        cx.simulate_event(ScrollEvent { position, delta: ScrollDelta::Lines(point(0., lines)), modifiers, ..Default::default() });
        cx.run_until_parked();
    }

    /// Everywhere in the window: over the title bar, the side bar, an empty editor area and the status bar.
    #[gpui::test]
    fn ctrl_and_the_wheel_zoom_the_window(cx: &mut TestAppContext) {
        let (workbench, cx) = workbench(cx);
        let ctrl = cx.update(|_, cx| Modifiers::secondary_key(cx));
        let size = cx.update(|window, _| window.viewport_size());
        for position in [point(size.width * 0.5, px(10.)), point(px(120.), size.height * 0.5), size.center(), point(size.width * 0.5, size.height - px(5.))] {
            wheel(position, 3., ctrl, cx);
            assert_eq!(zoom(cx, &workbench).0, 1., "at {position:?}");
            wheel(position, -3., ctrl, cx);
            assert_eq!(zoom(cx, &workbench), (0., 1.), "at {position:?}");
        }
        for modifiers in [Modifiers::none(), Modifiers { shift: true, ..ctrl }, Modifiers { alt: true, ..ctrl }] {
            wheel(size.center(), 3., modifiers, cx);
            assert_eq!(zoom(cx, &workbench).0, 0., "with {modifiers:?}");
        }
    }

    /// `editor.mouseWheelZoom` keeps Ctrl+wheel over an editor for its font; the rest of the window still zooms.
    #[gpui::test]
    fn an_editor_with_mouse_wheel_zoom_keeps_the_wheel(cx: &mut TestAppContext) {
        let (workbench, cx) = workbench(cx);
        let file = std::env::temp_dir().join(format!("rscode-window-zoom-wheel-{}.txt", std::process::id()));
        std::fs::write(&file, "one\ntwo\n").unwrap();
        workbench.update_in(cx, |workbench, window, cx| workbench.open_file(file.clone(), true, window, cx));
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let ctrl = cx.update(|_, cx| Modifiers::secondary_key(cx));
        let id = workbench.read_with(cx, |workbench, _| workbench.editors.active().unwrap().model_id);
        let selector: &'static str = format!("text-area-{id}").leak();
        let font_level = |cx: &mut VisualTestContext| workbench.read_with(cx, |workbench, _| workbench.editor_zoom.level());

        let text = cx.debug_bounds(selector).unwrap().center();
        wheel(text, 3., ctrl, cx);
        assert_eq!((zoom(cx, &workbench).0, font_level(cx)), (1., 0.), "off, the default: the window zooms");
        run(&workbench, "workbench.action.zoomReset", cx);

        workbench.update(cx, |workbench, cx| {
            workbench.update_setting("editor.mouseWheelZoom", json!(true));
            cx.notify();
        });
        cx.run_until_parked();
        let text = cx.debug_bounds(selector).unwrap().center();
        wheel(text, 3., ctrl, cx);
        assert_eq!((zoom(cx, &workbench).0, font_level(cx)), (0., 1.), "on: the editor's font zooms");
        let title_bar = cx.debug_bounds("titlebar").unwrap().center();
        wheel(title_bar, 3., ctrl, cx);
        assert_eq!((zoom(cx, &workbench).0, font_level(cx)), (1., 1.), "the title bar is not an editor");
        std::fs::remove_file(file).unwrap();
    }

    /// Each window reads its own workspace's settings.
    #[gpui::test]
    fn a_folders_zoom_settings_leave_another_workbench_alone(cx: &mut TestAppContext) {
        let (other, other_cx) = workbench_with("other", "{}", None, cx);
        run(&other, "workbench.action.zoomIn", other_cx);
        let before = zoom(other_cx, &other);
        let (workbench, cx) = workbench_with("own", "{}", Some("{}"), &mut other_cx.cx);
        let folder = workbench.read_with(cx, |workbench, _| workbench.settings.lock().unwrap().workspace.as_ref().unwrap().folders[0].fs_path().to_path_buf());
        std::fs::write(folder.join(".vscode/settings.json"), r#"{ "window.zoomLevel": 3, "window.zoomPerWindow": false }"#).unwrap();
        workbench.update(cx, |workbench, cx| workbench.reload_changed_settings_files(cx));
        cx.run_until_parked();
        let (level, factor) = zoom(cx, &workbench);
        assert_eq!(level, 3.);
        assert!((factor - 1.2_f32.powi(3)).abs() < 1e-4, "got {factor}");
        let mut other_cx = VisualTestContext::from_window(other.read_with(cx, |other, _| other.auxiliary_windows.handles()[0]), cx);
        assert_eq!(zoom(&mut other_cx, &other), before);
    }

    #[gpui::test]
    fn the_default_shortcuts_zoom_the_window(cx: &mut TestAppContext) {
        let (workbench, cx) = workbench(cx);
        let no_user_keybindings = std::env::temp_dir().join("rscode-window-zoom-no-keybindings.json");
        workbench.update(cx, |workbench, _| workbench.load_keybindings(crate::keybindings::default_keybindings(&[]), no_user_keybindings));
        cx.simulate_keystrokes(&crate::keybindings::primary_keys("secondary-="));
        assert_eq!(zoom(cx, &workbench).0, 1.);
        cx.simulate_keystrokes(&crate::keybindings::primary_keys("secondary--"));
        assert_eq!(zoom(cx, &workbench), (0., 1.));
    }

    /// Platform input reaches a window through the callback GPUI's `reentrant_window` registers, which replaces the
    /// one `Window::new` registers: a zoomed window must still get pointer positions in its own pixels.
    #[gpui::test]
    fn a_zoomed_window_gets_pointer_positions_in_its_own_pixels(cx: &mut TestAppContext) {
        use std::cell::Cell;
        use std::rc::Rc;

        use gpui::{InteractiveElement as _, IntoElement, MouseButton, Point, Pixels, Render, Styled as _, div, point, px};

        struct Clicks(Rc<Cell<Option<Point<Pixels>>>>);
        impl Render for Clicks {
            fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                let clicked = self.0.clone();
                div().size_full().on_mouse_down(MouseButton::Left, move |event, _, _| clicked.set(Some(event.position)))
            }
        }

        let clicked = Rc::new(Cell::new(None));
        let (_, cx) = cx.add_window_view({
            let clicked = clicked.clone();
            |_, _| Clicks(clicked)
        });
        cx.update(|window, _| window.set_zoom_factor(2.0));
        cx.run_until_parked();

        cx.simulate_mouse_down(point(px(100.), px(60.)), MouseButton::Left, Default::default());

        assert_eq!(clicked.get(), Some(point(px(50.), px(30.))), "the platform's position, divided by the zoom factor");
    }
}
