// StandUp for Mac. The break rules are in engine.rs, text in i18n.rs, and the Mac system calls in platform.rs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod i18n;
mod platform;
mod storage;

use engine::{Engine, Event, Phase};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use storage::{DayStats, FactDeck, History, PhotoPool, Settings};
use tauri::image::Image;
use chrono::{Local, TimeZone};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

const MIN_PASSCODE: usize = 4;
const PRESENTING_END_DELAY_MS: i64 = 10_000;
/// Pause choices for a game or a meeting, in minutes; "Custom..." takes any length.
const PAUSE_MINUTES: [i64; 5] = [5, 10, 15, 30, 60];
const MAX_PAUSE_MINUTES: i64 = 480;
const START_SOUND: &[u8] = include_bytes!("../../../art/sounds/break-start.wav");
const END_SOUND: &[u8] = include_bytes!("../../../art/sounds/break-end.wav");
const LONG_START_SOUND: &[u8] = include_bytes!("../../../art/sounds/long-break-start.wav");
const LONG_END_SOUND: &[u8] = include_bytes!("../../../art/sounds/long-break-end.wav");

struct Core {
    engine: Engine,
    settings: Settings,
    settings_path: PathBuf,
    history: History,
    photos: PhotoPool,
    /// The health sentences under the break picture, dealt shuffled.
    facts: FactDeck,
    start_sound: PathBuf,
    end_sound: PathBuf,
    long_start_sound: PathBuf,
    long_end_sound: PathBuf,
    started: bool,
    presenting_seen: i64,
    overlays_up: bool,
    overlay_count: usize,
}

impl Core {
    fn lang(&self) -> &str {
        i18n::valid(&self.settings.language)
    }
}

type Shared = Arc<Mutex<Core>>;

struct TrayItems {
    pause: Submenu<Wry>,
    pause_choices: Vec<MenuItem<Wry>>,
    pause_custom: MenuItem<Wry>,
    resume: MenuItem<Wry>,
    settings: MenuItem<Wry>,
    history: MenuItem<Wry>,
    exit: MenuItem<Wry>,
}

/// Latest answer from the slide-show watcher thread.
static SLIDE_SHOW: AtomicBool = AtomicBool::new(false);

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

// ---- the background clock ----

fn spawn_clock(app: AppHandle) {
    thread::spawn(|| loop {
        SLIDE_SHOW.store(platform::powerpoint_slide_show_running(), Ordering::Relaxed);
        thread::sleep(Duration::from_secs(2));
    });

    thread::spawn(move || {
        let mut was_locked = false;
        let mut count: u64 = 0;
        let mut last_status = String::new();
        let mut last_lock_check: i64 = 0;
        let mut fast = false;
        loop {
            // 4 ticks a second while a break is on screen (the countdown, keeping it in front),
            // once a second the rest of the time, so StandUp wakes the Mac as little as it can.
            thread::sleep(Duration::from_millis(if fast { 250 } else { 1000 }));
            count += 1;
            let shared = app.state::<Shared>();
            let now = now_ms();
            let mut core = shared.lock().expect("core lock");
            if !core.started {
                continue;
            }

            if now - last_lock_check >= 900 {   // about once a second, allowing for tick jitter
                last_lock_check = now;
                let locked = platform::screen_is_locked();
                if locked && !was_locked {
                    core.engine.lock(now);
                } else if !locked && was_locked {
                    core.engine.unlock(now);
                }
                was_locked = locked;
            }

            if SLIDE_SHOW.load(Ordering::Relaxed) {
                core.presenting_seen = now;
                core.engine.set_presenting(true, now);
            } else if core.engine.is_presenting() && now - core.presenting_seen >= PRESENTING_END_DELAY_MS {
                core.engine.set_presenting(false, now);
            }

            let idle_seconds = platform::idle_seconds();
            let away = idle_seconds >= core.settings.idle_minutes * 60.0;
            core.engine.set_idle_since(away, now, now - (idle_seconds * 1000.0) as i64);

            core.engine.tick(now);
            let mut sounds = Vec::new();
            for event in core.engine.take_events() {
                match event {
                    // Long breaks have their own chimes, so you can tell them apart without looking.
                    Event::BreakStarted { long } => {
                        sounds.push(if long { core.long_start_sound.clone() } else { core.start_sound.clone() })
                    }
                    Event::BreakCompleted { at, seconds, long } => {
                        core.history.record(at, "break", seconds);
                        sounds.push(if long { core.long_end_sound.clone() } else { core.end_sound.clone() });
                    }
                    Event::Snoozed { at, seconds } => core.history.record(at, "snooze", seconds),
                }
            }

            let on_break = core.engine.phase == Phase::Break;
            let (overlays_up, overlay_count) = (core.overlays_up, core.overlay_count);
            let keep_active = on_break && count % 4 == 0;
            fast = on_break;

            let lang = core.lang().to_string();
            let tooltip = tooltip_text(&core);
            let working = core.engine.phase == Phase::Working;
            let user_paused = core.engine.is_user_paused();
            drop(core);

            for sound in sounds {
                platform::play_sound(&sound);
            }

            // Asking for the monitors waits on the main thread, so the lock must already be released.
            let needs_sync = on_break != overlays_up
                || (on_break && count % 8 == 0 && app.available_monitors().map_or(false, |m| m.len() != overlay_count));

            if needs_sync {
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || sync_overlays(&handle));
            } else if keep_active {
                let _ = app.run_on_main_thread(platform::activate);
            }

            // The state shows only as the icon's hover tip, not in the menu.
            let line = format!("{lang}|{tooltip}|{working}|{user_paused}");
            if line != last_status {
                last_status = line;
                let items = app.state::<TrayItems>();
                // Pausing is for while you work; once paused, you can pick a new length or resume.
                let _ = items.pause.set_enabled(working || user_paused);
                let _ = items.resume.set_enabled(user_paused);
                if let Some(tray) = app.tray_by_id("standup") {
                    let _ = tray.set_tooltip(Some(tooltip));
                }
            }
        }
    });
}

/// The icon's hover tip: StandUp is active, never how long until the next break.
/// While breaks are paused or one is under way, it says that instead.
fn tooltip_text(core: &Core) -> String {
    let lang = core.lang();
    let engine = &core.engine;
    let state = match engine.phase {
        Phase::Break if engine.is_long_break => "tray.onLongBreak",
        Phase::Break => "tray.onBreak",
        Phase::Paused if engine.is_user_paused() => {
            let until = clock_time(lang, engine.paused_until());
            return format!("StandUp: {}", i18n::f(lang, "tray.pausedUntil", &[&until]));
        }
        Phase::Paused if engine.is_presenting() => "tray.pausedPresenting",
        Phase::Paused => "tray.pausedLocked",
        Phase::Working if engine.is_idle() => "tray.pausedIdle",
        Phase::Working => return i18n::t(lang, "tray.active"),
    };
    format!("StandUp: {}", i18n::t(lang, state))
}

/// A time of day as people write it in that language: 3:45 PM, or 15:45.
fn clock_time(lang: &str, ms: i64) -> String {
    match Local.timestamp_millis_opt(ms).single() {
        Some(time) if lang == "en" => time.format("%-I:%M %p").to_string(),
        Some(time) => time.format("%H:%M").to_string(),
        None => String::new(),
    }
}

/// "5 minutes" or "1 hour" in the menu's language.
fn pause_label(lang: &str, minutes: i64) -> String {
    if minutes < 60 {
        i18n::f(lang, "tray.pauseMinutes", &[&minutes.to_string()])
    } else {
        i18n::t(lang, "tray.pauseHour")
    }
}

fn apply_tray_language(app: &AppHandle, lang: &str) {
    let items = app.state::<TrayItems>();
    let _ = items.pause.set_text(i18n::t(lang, "tray.pause"));
    for (item, minutes) in items.pause_choices.iter().zip(PAUSE_MINUTES) {
        let _ = item.set_text(pause_label(lang, minutes));
    }
    let _ = items.pause_custom.set_text(i18n::t(lang, "tray.pauseCustom"));
    let _ = items.resume.set_text(i18n::t(lang, "tray.resume"));
    let _ = items.settings.set_text(i18n::t(lang, "tray.settings"));
    let _ = items.history.set_text(i18n::t(lang, "tray.history"));
    let _ = items.exit.set_text(i18n::t(lang, "tray.exit"));
}

// ---- break screens ----

fn overlay_windows(app: &AppHandle) -> Vec<WebviewWindow> {
    app.webview_windows().into_iter().filter(|(label, _)| label.starts_with("overlay-")).map(|(_, w)| w).collect()
}

fn sync_overlays(app: &AppHandle) {
    let shared = app.state::<Shared>();
    let monitors = app.available_monitors().unwrap_or_default();
    let (on_break, up, count) = {
        let core = shared.lock().expect("core lock");
        (core.engine.phase == Phase::Break, core.overlays_up, core.overlay_count)
    };
    // Requests can queue up while the main thread is busy; only the first one has work to do.
    if on_break == up && (!on_break || count == monitors.len()) {
        return;
    }

    for window in overlay_windows(app) {
        let _ = window.destroy();
    }

    if !on_break {
        platform::exit_kiosk();
        let mut core = shared.lock().expect("core lock");
        core.overlays_up = false;
        core.overlay_count = 0;
        return;
    }

    let primary = app.primary_monitor().ok().flatten();
    platform::enter_kiosk();

    for (index, monitor) in monitors.iter().enumerate() {
        let is_primary = primary.as_ref().map_or(index == 0, |p| p.position() == monitor.position());
        let scale = monitor.scale_factor();
        let (x, y) = (monitor.position().x as f64 / scale, monitor.position().y as f64 / scale);
        let (width, height) = (monitor.size().width as f64 / scale, monitor.size().height as f64 / scale);

        let built = WebviewWindowBuilder::new(app, format!("overlay-{index}"), WebviewUrl::App("overlay.html".into()))
            .title("StandUp")
            .initialization_script(format!("window.STANDUP = {{ primary: {is_primary} }};").as_str())
            .decorations(false)
            .resizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible_on_all_workspaces(true)
            .position(x, y)
            .inner_size(width, height)
            .focused(is_primary)
            .build();

        if let Ok(window) = built {
            #[cfg(target_os = "macos")]
            {
                if let Ok(ns_window) = window.ns_window() {
                    platform::raise_window(ns_window);
                }
            }
            if is_primary {
                let _ = window.set_focus();
            }
        }
    }

    let mut core = shared.lock().expect("core lock");
    core.overlays_up = true;
    core.overlay_count = monitors.len();
}

#[derive(Serialize)]
struct BreakState {
    left_ms: i64,
    can_snooze: bool,
    restarted: bool,
    long: bool,
}

#[tauri::command]
fn break_state(shared: State<'_, Shared>) -> BreakState {
    let core = shared.lock().expect("core lock");
    let now = now_ms();
    BreakState {
        left_ms: (core.engine.deadline - now).max(0),
        can_snooze: core.engine.can_snooze(),
        restarted: now - core.engine.last_activity < 2000,
        long: core.engine.is_long_break,
    }
}

#[tauri::command]
fn activity(shared: State<'_, Shared>) {
    shared.lock().expect("core lock").engine.activity(now_ms());
}

#[tauri::command]
fn snooze(shared: State<'_, Shared>) {
    shared.lock().expect("core lock").engine.snooze(now_ms());
}

#[tauri::command]
fn lock_screen() {
    platform::lock_screen();
}

#[tauri::command]
fn next_photo(shared: State<'_, Shared>) -> Option<PhotoView> {
    let mut core = shared.lock().expect("core lock");
    let lang = core.lang().to_string();
    // Long breaks get their own pictures of a dog exercising; short ones a funny picture.
    let picture = if core.engine.phase == Phase::Break && core.engine.is_long_break {
        core.photos.next_long()
    } else {
        core.photos.next(&lang)?
    };
    // Built-in pictures have no caption in them: the page draws it, in the chosen language.
    let caption = picture.caption_key.map(|key| i18n::t(&lang, &key));
    // A short health sentence under the picture: all of them before any repeats.
    let fact = i18n::t(&lang, &core.facts.next_key());
    Some(PhotoView { url: picture.url, caption, fact })
}

#[derive(Serialize)]
struct PhotoView {
    url: String,
    /// '|' splits it over two lines. None for your own pictures.
    caption: Option<String>,
    fact: String,
}

#[derive(Serialize)]
struct UiStrings {
    lang: String,
    strings: HashMap<String, String>,
}

#[tauri::command]
fn ui_strings(shared: State<'_, Shared>) -> UiStrings {
    let lang = shared.lock().expect("core lock").lang().to_string();
    UiStrings { strings: i18n::all(&lang), lang }
}

// ---- dialogs ----

fn open_dialog(app: &AppHandle, label: &str, page: &str, title_key: &str, width: f64, height: f64, script: &str) {
    if let Some(existing) = app.get_webview_window(label) {
        let _ = existing.set_focus();
        return;
    }
    let lang = app.state::<Shared>().lock().expect("core lock").lang().to_string();
    let built = WebviewWindowBuilder::new(app, label, WebviewUrl::App(page.into()))
        .title(i18n::t(&lang, title_key))
        .initialization_script(script)
        .inner_size(width, height)
        .resizable(false)
        .center()
        .build();
    if let Ok(window) = built {
        // Settings save as they change; the break timer takes them once the window closes,
        // so stepping through values can't start a break part-way.
        if label == "settings" || label == "advanced" {
            let handle = app.clone();
            window.on_window_event(move |event| {
                if matches!(event, tauri::WindowEvent::Destroyed) {
                    apply_settings(&handle);
                }
            });
        }
        platform::activate();
        let _ = window.set_focus();
    }
}

fn open_passcode(app: &AppHandle, mode: &str) {
    open_dialog(app, "passcode", "passcode.html", "passcode.title", 400.0, 320.0, &format!("window.STANDUP = {{ mode: '{mode}' }};"));
}

fn open_settings(app: &AppHandle) {
    open_dialog(app, "settings", "settings.html", "settings.title", 460.0, 580.0, "");
}

fn open_history(app: &AppHandle) {
    open_dialog(app, "history", "history.html", "history.title", 720.0, 520.0, "");
}

#[tauri::command]
fn open_advanced(app: AppHandle) {
    open_dialog(&app, "advanced", "advanced.html", "advanced.title", 460.0, 340.0, "");
}

fn begin(app: &AppHandle) {
    let shared = app.state::<Shared>();
    let mut core = shared.lock().expect("core lock");
    if core.started {
        return;
    }
    core.started = true;
    core.engine.start(now_ms());
    let autostart = core.settings.start_with_mac;
    drop(core);
    apply_autostart(app, autostart);
}

fn apply_autostart(app: &AppHandle, enabled: bool) {
    let launcher = app.autolaunch();
    let _ = if enabled { launcher.enable() } else { launcher.disable() };
}

/// From the Custom pause window: pause breaks for that many minutes, then close it.
#[tauri::command]
fn pause_custom(window: WebviewWindow, shared: State<'_, Shared>, minutes: i64) -> Result<(), String> {
    let mut core = shared.lock().expect("core lock");
    if !(1..=MAX_PAUSE_MINUTES).contains(&minutes) {
        return Err(i18n::t(core.lang(), "pause.invalid"));
    }
    core.engine.pause_breaks(minutes * 60_000, now_ms());
    // Remember the length, so it's filled in next time.
    core.settings.custom_pause_minutes = minutes;
    let path = core.settings_path.clone();
    let _ = core.settings.save(&path);
    drop(core);
    let _ = window.close();
    Ok(())
}

/// The length to fill in on the Custom pause window: the one used last time.
#[tauri::command]
fn get_custom_pause(shared: State<'_, Shared>) -> i64 {
    shared.lock().expect("core lock").settings.custom_pause_minutes
}

#[tauri::command]
fn close_self(window: WebviewWindow) {
    let _ = window.close();
}

/// Checks the passcode, then does what it was asked for. Returns false if it was wrong.
#[tauri::command]
fn submit_passcode(app: AppHandle, window: WebviewWindow, shared: State<'_, Shared>, mode: String, passcode: String) -> bool {
    if !shared.lock().expect("core lock").settings.check_passcode(&passcode) {
        return false;
    }
    let _ = window.destroy();
    match mode.as_str() {
        "exit" => app.exit(0),
        "settings" => open_settings(&app),
        _ => {}
    }
    true
}

#[tauri::command]
fn set_passcode(app: AppHandle, window: WebviewWindow, shared: State<'_, Shared>, current: String, passcode: String) -> Result<(), String> {
    let mut core = shared.lock().expect("core lock");
    let lang = core.lang().to_string();
    if passcode.chars().count() < MIN_PASSCODE {
        return Err(i18n::f(&lang, "passcode.tooShort", &[&MIN_PASSCODE.to_string()]));
    }
    let first_time = !core.settings.has_passcode();
    if !first_time && !core.settings.check_passcode(&current) {
        return Err(i18n::t(&lang, "passcode.currentWrong"));
    }
    core.settings.set_passcode(&passcode);
    let path = core.settings_path.clone();
    core.settings.save(&path).map_err(|e| e.to_string())?;
    drop(core);

    if first_time {
        let _ = window.destroy();
        begin(&app);
    }
    Ok(())
}

#[derive(Serialize)]
struct SettingsView {
    work_minutes: f64,
    break_minutes: f64,
    long_every_minutes: f64,
    long_break_minutes: f64,
    snooze_minutes: f64,
    long_snooze_minutes: f64,
    start_with_mac: bool,
}

#[tauri::command]
fn get_settings(shared: State<'_, Shared>) -> SettingsView {
    let core = shared.lock().expect("core lock");
    let s = &core.settings;
    SettingsView {
        work_minutes: s.work_minutes,
        break_minutes: s.break_minutes,
        long_every_minutes: s.long_every_minutes,
        long_break_minutes: s.long_break_minutes,
        snooze_minutes: s.snooze_minutes,
        long_snooze_minutes: s.long_snooze_minutes,
        start_with_mac: s.start_with_mac,
    }
}

#[tauri::command]
fn save_settings(
    app: AppHandle,
    shared: State<'_, Shared>,
    work: f64,
    rest: f64,
    long_every: f64,
    long_rest: f64,
    snooze: f64,
    long_snooze: f64,
    autostart: bool,
) -> Result<(), String> {
    let valid = |value: f64, min: f64, max: f64| value.is_finite() && value >= min && value <= max;
    let mut core = shared.lock().expect("core lock");
    if !valid(work, 1.0, 480.0) || !valid(long_every, 1.0, 480.0) || !valid(rest, 0.5, 60.0) || !valid(long_rest, 0.5, 60.0) || !valid(snooze, 0.5, 60.0) || !valid(long_snooze, 0.5, 60.0) {
        return Err(i18n::t(core.lang(), "settings.invalid"));
    }
    let s = &mut core.settings;
    s.work_minutes = work;
    s.break_minutes = rest;
    s.long_every_minutes = long_every;
    s.long_break_minutes = long_rest;
    s.snooze_minutes = snooze;
    s.long_snooze_minutes = long_snooze;
    s.start_with_mac = autostart;
    let path = core.settings_path.clone();
    core.settings.save(&path).map_err(|e| e.to_string())?;
    drop(core);
    // The timer takes the new times when the window closes (see open_dialog).
    apply_autostart(&app, autostart);
    Ok(())
}

/// Hands the saved settings to the break timer.
fn apply_settings(app: &AppHandle) {
    let shared = app.state::<Shared>();
    let mut core = shared.lock().expect("core lock");
    let config = core.settings.engine_config();
    core.engine.apply_config(config, now_ms());
}

#[derive(Serialize)]
struct LanguageOption {
    code: String,
    name: String,
}

#[derive(Serialize)]
struct AdvancedView {
    idle_minutes: f64,
    max_snoozes: u32,
    language: String,
    languages: Vec<LanguageOption>,
    built_in_pictures: usize,
    your_pictures: usize,
}

#[tauri::command]
fn get_advanced(shared: State<'_, Shared>) -> AdvancedView {
    let core = shared.lock().expect("core lock");
    AdvancedView {
        idle_minutes: core.settings.idle_minutes,
        max_snoozes: core.settings.max_snoozes,
        language: core.lang().to_string(),
        languages: i18n::LANGUAGES.iter().map(|code| LanguageOption { code: code.to_string(), name: i18n::t(code, "lang.name") }).collect(),
        built_in_pictures: core.photos.built_in_count(),
        your_pictures: core.photos.user_files().len(),
    }
}

/// Saves the advanced settings. A new language is applied everywhere at once.
#[tauri::command]
fn save_advanced(app: AppHandle, shared: State<'_, Shared>, idle: f64, snoozes: u32, language: String) -> Result<(), String> {
    let mut core = shared.lock().expect("core lock");
    if !idle.is_finite() || !(1.0..=60.0).contains(&idle) {
        return Err(i18n::t(core.lang(), "advanced.invalidIdle"));
    }
    let language = i18n::valid(&language).to_string();
    let changed = language != core.lang();
    core.settings.idle_minutes = idle;
    core.settings.max_snoozes = snoozes.min(10);
    core.settings.language = language.clone();
    let path = core.settings_path.clone();
    core.settings.save(&path).map_err(|e| e.to_string())?;
    drop(core);

    if changed {
        apply_tray_language(&app, &language);
        for (label, key) in [("settings", "settings.title"), ("advanced", "advanced.title"), ("history", "history.title")] {
            if let Some(window) = app.get_webview_window(label) {
                let _ = window.set_title(&i18n::t(&language, key));
                let _ = window.eval("location.reload()");
            }
        }
    }
    Ok(())
}

#[tauri::command]
fn add_picture(shared: State<'_, Shared>, name: String, data: String) -> Result<(), String> {
    shared.lock().expect("core lock").photos.add(&name, &data)
}

#[tauri::command]
fn open_pictures_folder(shared: State<'_, Shared>) {
    let dir = shared.lock().expect("core lock").photos.dir().to_path_buf();
    platform::open_folder(&dir);
}

#[tauri::command]
fn history_days(shared: State<'_, Shared>) -> Vec<DayStats> {
    shared.lock().expect("core lock").history.all()
}

// ---- start-up ----

fn build_core(app: &AppHandle) -> Result<Core, Box<dyn std::error::Error>> {
    let dir = app.path().app_data_dir()?;
    fs::create_dir_all(&dir)?;
    let settings_path = dir.join("settings.json");
    let settings = Settings::load(&settings_path);
    let start_sound = dir.join("break-start.wav");
    let end_sound = dir.join("break-end.wav");
    fs::write(&start_sound, START_SOUND)?;
    fs::write(&end_sound, END_SOUND)?;
    let long_start_sound = dir.join("long-break-start.wav");
    let long_end_sound = dir.join("long-break-end.wav");
    fs::write(&long_start_sound, LONG_START_SOUND)?;
    fs::write(&long_end_sound, LONG_END_SOUND)?;
    Ok(Core {
        engine: Engine::new(settings.engine_config()),
        history: History::load(dir.join("history.csv")),
        photos: PhotoPool::new(dir.join("photos")),
        facts: FactDeck::default(),
        settings,
        settings_path,
        start_sound,
        end_sound,
        long_start_sound,
        long_end_sound,
        started: false,
        presenting_seen: 0,
        overlays_up: false,
        overlay_count: 0,
    })
}

fn build_tray(app: &AppHandle, lang: &str) -> tauri::Result<()> {
    let pause_choices = PAUSE_MINUTES
        .iter()
        .map(|m| MenuItem::with_id(app, format!("pause-{m}"), pause_label(lang, *m), true, None::<&str>))
        .collect::<tauri::Result<Vec<_>>>()?;
    let pause_custom = MenuItem::with_id(app, "pause-custom", i18n::t(lang, "tray.pauseCustom"), true, None::<&str>)?;
    let mut choice_refs: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = pause_choices.iter().map(|i| i as &dyn tauri::menu::IsMenuItem<Wry>).collect();
    choice_refs.push(&pause_custom);
    let pause = Submenu::with_id_and_items(app, "pause", i18n::t(lang, "tray.pause"), true, &choice_refs)?;
    let resume = MenuItem::with_id(app, "resume", i18n::t(lang, "tray.resume"), false, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", i18n::t(lang, "tray.settings"), true, None::<&str>)?;
    let history = MenuItem::with_id(app, "history", i18n::t(lang, "tray.history"), true, None::<&str>)?;
    let exit = MenuItem::with_id(app, "exit", i18n::t(lang, "tray.exit"), true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&pause, &resume, &settings, &history, &separator, &exit])?;

    TrayIconBuilder::with_id("standup")
        .icon(Image::from_bytes(include_bytes!("../icons/tray.png"))?)
        .icon_as_template(true)
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "pause-custom" => open_dialog(app, "pause", "pause.html", "tray.pause", 360.0, 190.0, ""),
            "resume" => {
                let shared = app.state::<Shared>();
                shared.lock().expect("core lock").engine.resume_breaks(now_ms());
            }
            id if id.starts_with("pause-") => {
                if let Ok(minutes) = id["pause-".len()..].parse::<i64>() {
                    let shared = app.state::<Shared>();
                    shared.lock().expect("core lock").engine.pause_breaks(minutes * 60_000, now_ms());
                }
            }
            "settings" => open_passcode(app, "settings"),
            "history" => open_history(app),
            "exit" => open_passcode(app, "exit"),
            _ => {}
        })
        .build(app)?;

    app.manage(TrayItems { pause, pause_choices, pause_custom, resume, settings, history, exit });
    Ok(())
}

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .menu(|handle| Menu::new(handle))
        .invoke_handler(tauri::generate_handler![
            break_state,
            activity,
            snooze,
            lock_screen,
            next_photo,
            ui_strings,
            close_self,
            pause_custom,
            get_custom_pause,
            submit_passcode,
            set_passcode,
            get_settings,
            save_settings,
            open_advanced,
            get_advanced,
            save_advanced,
            add_picture,
            open_pictures_folder,
            history_days
        ])
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let handle = app.handle().clone();
            let core = build_core(&handle)?;
            let needs_passcode = !core.settings.has_passcode();
            let lang = core.lang().to_string();
            app.manage::<Shared>(Arc::new(Mutex::new(core)));
            build_tray(&handle, &lang)?;
            spawn_clock(handle.clone());

            if needs_passcode {
                open_passcode(&handle, "setup");
            } else {
                begin(&handle);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the first-run passcode window without choosing one quits, as Cancel does.
            if let WindowEvent::CloseRequested { .. } = event {
                let app = window.app_handle();
                let started = app.state::<Shared>().lock().expect("core lock").started;
                if window.label() == "passcode" && !started {
                    app.exit(0);
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while starting StandUp");

    app.run(|_handle, event| {
        // A tray app must stay alive when its last window closes.
        if let RunEvent::ExitRequested { api, code, .. } = event {
            if code.is_none() {
                api.prevent_exit();
            }
        }
    });
}
