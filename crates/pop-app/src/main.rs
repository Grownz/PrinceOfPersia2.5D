// release builds have no console window; errors go to pop.log next to the exe
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Prince of Persia remake: title -> game (procedural 3D rooms, original sprites) -> title.
//! Keys: arrows + Shift = kid, Esc = pause menu / title menu, P = pause, Ctrl+A = restart, Ctrl+G = save, Ctrl+L = load (title, demo and in a level; level-start save only), M = mute,
//! - / = = volume, F11 = borderless fullscreen, F3 = debug text, controller supported (docs/controls.md)
//! (with it on: Ctrl+arrows = neighbouring room, Ctrl+PageUp/PageDown = level, sequence viewer keys).
//! POP_LEVEL / POP_ROOM skip the title; POP_CUTSCENE=<level>|end|timeout|intro plays that cutscene at once (then quits
//! back into the normal flow); POP_SOUND=original uses the game's own sounds; POP_DATA = game data folder;
//! POP_PERF=1 logs the average frame time (vsync off) and room rebuilds every 300 frames. F9 / POP_FPS=1 frame-time overlay,
//! POP_BENCH=<frames> benchmark run (POP_RES, POP_FX: perf.rs, docs/enhanced_perf.md).
//! POP_RENDER / POP_CHARS / POP_TILES / POP_COLUMNS / POP_OBJECTS override settings.json "render_mode" / "character_style" / "tile_textures" / "column_style" / "object_style"; F5 toggles classic / enhanced rendering
//! (plus rt_experimental in a `--features solari` build started in that mode, docs/r3_solari.md),
//! F6 sprite / voxel characters,
//! F7 (debug text on, or POP_DEBUG_CAM=1) a closer, turned camera on the kid (POP_CAM_ANGLE="degrees[,distance[,height]]").
//! POP_CAMERA=smooth|flip overrides settings.json "camera_scroll" (camera.rs). POP_SET="start=ROOM:TILE,door=N,upside=1,guard=TILE"
//! (with POP_LEVEL; "gate=N" sets every gate's opening, "exit=1" opens every exit door so "up" in front of it climbs the stairs) changes the first world for screenshots (`debug_set`). POP_MENU = main, settings (video, audio, graphics, downloads), controls, hof, name
//! or attract opens a menu page or a hall-of-fame screen at once (`flow::debug_menu`).
mod atlas;
mod audio;
mod camera;
mod controls_art;
mod cutscene;
mod enhanced;
mod floor;
mod flow;
mod fx;
mod getdata;
mod hof;
mod items;
mod kid;
mod menu;
mod menu_ui;
mod mood;
mod mixer;
mod music;
mod blood;
mod minimap;
mod mirror;
mod particles;
mod perf;
mod relief;
mod room;
mod sampler;
mod settings;
mod soundfont;
#[cfg(feature = "solari")]
mod solari;
mod synth;
mod tiles;
mod traces;
mod puffs;
mod update;
mod voxel;
mod wear;

use bevy::prelude::*;
use bevy::window::{MonitorSelection, PresentMode, PrimaryWindow, WindowMode};
use pop_core::{dat::Dat, level::*, sim};
use settings::Settings;
use std::path::PathBuf;

#[derive(Resource)]
struct Game {
    world: sim::World,
    /// index = level number (0 = demo level)
    levels: Vec<Level>,
    level: usize,
    /// 1-based
    room: usize,
    /// kid / guard at the start of the last logic tick, for interpolation (kid.rs `lerps`)
    kid_prev: kid::Snap,
    guard_prev: kid::Snap,
    kid_respawn: bool,
    /// HUD message ("LEVEL N", "GAME SAVED"): (logic ticks left, text)
    banner: (u32, String),
    /// debug text and debug keys (F3)
    debug: bool,
    /// bumped on every World rebuild (audio resets on it)
    gen: u32,
}

static DATA: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The game data folder found at startup (`find_data`).
pub fn data_dir() -> String {
    DATA.get().cloned().unwrap_or_else(|| "Original_data".into())
}

/// Files that must be present for a folder to count as the game data.
/// (TITLE.DAT and the sound DATs are optional: the app falls back to a text title / synthesized sound.)
const REQUIRED: [&str; 11] = [
    "LEVELS.DAT", "PRINCE.EXE", "KID.DAT", "PRINCE.DAT", "GUARD.DAT", "GUARD1.DAT", "GUARD2.DAT", "FAT.DAT", "SKEL.DAT", "VIZIER.DAT", "SHADOW.DAT",
];

/// The 15 levels of LEVELS.DAT (resources 2000..=2014), or what is wrong with the file.
fn load_levels(dir: &str) -> Result<Vec<Level>, String> {
    let dat = Dat::open(format!("{dir}/LEVELS.DAT")).map_err(|e| format!("LEVELS.DAT cannot be opened ({e})"))?;
    (2000..=2014).map(|id| dat.get(id).and_then(Level::parse).ok_or_else(|| format!("LEVELS.DAT has no valid level {}", id - 2000))).collect()
}

fn missing_files(d: &std::path::Path) -> Vec<&'static str> {
    REQUIRED.iter().copied().filter(|f| !d.join(f).is_file()).collect()
}

/// Where to look for the user's own game files, in order: POP_DATA, Original_data next to the exe, Original_data in the
/// current folder, settings.json "data_path".
fn data_candidates(set: &Settings) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::env::var("POP_DATA").ok().map(PathBuf::from).into_iter().collect();
    v.push(flow::exe_dir().join("Original_data"));
    v.push("Original_data".into());
    v.extend(set.data_path.as_ref().map(PathBuf::from));
    v
}

fn find_data(candidates: &[PathBuf]) -> Option<&PathBuf> {
    candidates.iter().find(|d| missing_files(d).is_empty())
}

/// Where the Mac version's disk image is searched (docs/mac.md): POP_MAC_IMG (the image or its folder), then a folder
/// Original_data_mac next to the exe and in the current folder; the image is found by its content (an HFS volume with the
/// "Prince of Persia" application), whatever its file name.
fn mac_candidates() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::env::var("POP_MAC_IMG").ok().map(PathBuf::from).into_iter().collect();
    v.push(flow::exe_dir().join("Original_data_mac"));
    v.push("Original_data_mac".into());
    v
}

/// The "Searched" lines of the missing-data window: every DOS folder and every Mac place tried (relative paths shown
/// against the current folder, which is what they mean).
fn searched(pc: &[PathBuf], mac: &[PathBuf]) -> Vec<String> {
    let abs = |p: &PathBuf| std::env::current_dir().map_or(p.clone(), |c| c.join(p));
    let dos = pc.iter().map(|p| match (p.is_dir(), missing_files(p)) {
        (true, m) => format!("  DOS: {} (missing files: {})", abs(p).display(), m.join(", ")),
        _ => format!("  DOS: {} (not found)", abs(p).display()),
    });
    let mac = mac.iter().map(|p| format!("  Mac: {} ({})", abs(p).display(), if p.exists() { "no usable disk image" } else { "not found" }));
    dos.chain(mac).collect()
}

/// Whether to use the Mac image, given which sources were found and the choice ("pc" / "mac"); None = both found and
/// nothing chosen (ask).
fn use_mac(pc: bool, mac: bool, pick: Option<&str>) -> Option<bool> {
    match (pc, mac, pick) {
        (true, true, None) => None,
        (true, true, Some(p)) => Some(p == "mac"),
        _ => Some(mac),
    }
}

/// Which sources were found at startup: bit 0 = PC (DOS) files, bit 1 = Mac disk image (for the Settings row).
static FOUND: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Whether the data source "pc" / "mac" was found at startup.
pub fn source_found(v: &str) -> bool {
    FOUND.load(std::sync::atomic::Ordering::Relaxed) & if v == "mac" { 2 } else { 1 } != 0
}

/// stderr plus, in release builds (no console), pop.log next to the exe.
fn report(msg: &str) {
    eprintln!("{msg}");
    if !cfg!(debug_assertions) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(flow::exe_dir().join("pop.log")) {
            let _ = writeln!(f, "{msg}");
        }
    }
}

/// Release builds: Bevy's log (warnings, errors, info) also goes to pop.log, truncated at each start.
fn log_file_layer(_: &mut App) -> Option<bevy::log::BoxedLayer> {
    if cfg!(debug_assertions) {
        return None;
    }
    let file = std::fs::OpenOptions::new().create(true).append(true).open(flow::exe_dir().join("pop.log")).ok()?;
    Some(Box::new(bevy::log::tracing_subscriber::fmt::layer().with_writer(std::sync::Mutex::new(file)).with_ansi(false)))
}

#[derive(Component)]
struct DebugText;

fn main() {
    // last run's log, read before it is truncated below (so an out-of-memory exit is seen exactly once); only with a settings.json,
    // i.e. not on the very first start. POP_FAKE_OOM=1 pretends it.
    let oom = std::env::var("POP_FAKE_OOM").is_ok_and(|v| v == "1") || (Settings::path().exists() && std::fs::read_to_string(flow::exe_dir().join("pop.log")).is_ok_and(|t| settings::log_has_oom(&t)));
    if !cfg!(debug_assertions) {
        let _ = std::fs::write(flow::exe_dir().join("pop.log"), "");
        std::panic::set_hook(Box::new(|info| report(&format!("panic: {info}"))));
    }
    let mut set = Settings::load();
    if oom {
        let lowered = set.lower_for_oom();
        if lowered {
            set.save();
        }
        return update::notice(settings::oom_message(lowered));
    }
    if set.external_terminal && !cfg!(debug_assertions) {
        flow::console(true);
    }
    // before any game data is touched: is there a newer release?
    if let Some(offer) = update::check(set.update_check) {
        return update::window(offer);
    }
    let candidates = data_candidates(&set);
    let pc = find_data(&candidates).cloned();
    let mac = mac_candidates().iter().find_map(|p| pop_core::mac::find_image(p));
    FOUND.store(pc.is_some() as u8 | (mac.is_some() as u8) << 1, std::sync::atomic::Ordering::Relaxed);
    // both found: POP_DATA_SOURCE, then the remembered choice, else ask once
    let pick = std::env::var("POP_DATA_SOURCE").ok().filter(|v| !v.is_empty()).or(set.data_source.clone());
    let Some(use_mac) = use_mac(pc.is_some(), mac.is_some(), pick.as_deref()) else {
        return choose_source(set, pc.unwrap_or_default(), mac.unwrap_or_default());
    };
    if let (true, Some(img)) = (use_mac, &mac) {
        match pop_core::mac::Mac::open(img) {
            Ok(m) => {
                let dir = img.to_string_lossy().into_owned();
                report(&format!("original data: Mac disk image {dir}"));
                pop_core::vfs::mount(&dir, m.files());
                DATA.get_or_init(|| dir);
            }
            Err(e) => report(&format!("cannot read the Mac disk image {}: {e}", img.display())),
        }
    }
    let Some(dir) = DATA.get().map(PathBuf::from).or(pc) else {
        let tried = searched(&candidates, &mac_candidates());
        let msg = format!(
            "Game data not found. This remake needs your own copy of Prince of Persia: the DOS files (a folder with {}) or the Macintosh disk image.\nPut them in a folder named Original_data (DOS) or Original_data_mac (Macintosh) next to the exe, set POP_DATA / POP_MAC_IMG, or set \"data_path\" in {}.\nSearched:\n{}",
            REQUIRED.join(", "), Settings::path().display(), tried.join("\n")
        );
        report(&msg);
        return missing_data(msg);
    };
    let dir = DATA.get_or_init(|| dir.to_string_lossy().into_owned()).clone();
    let levels = match load_levels(&dir) {
        Ok(l) => l,
        Err(e) => {
            // the files are there but unusable (partial copy, wrong version): the same window as for missing data, with the reason
            let msg = format!("The game data in {dir} cannot be used: {e}.\nCopy the original files again (or remove that folder to get the download offer).");
            report(&msg);
            return missing_data(msg);
        }
    };
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<usize>().ok());
    let level = env("POP_LEVEL").filter(|&l| l < levels.len()).unwrap_or(1);
    let assets = kid::KidAssets::load(&dir);
    let world = debug_set(&assets, &levels[level], level);
    let room = env("POP_ROOM").filter(|r| (1..=ROOMS).contains(r)).unwrap_or(world.kid.room as usize);
    let skip_title = env("POP_LEVEL").is_some() || env("POP_ROOM").is_some();
    let playing = || in_state(flow::Screen::Playing);

    let perf = std::env::var("POP_PERF").is_ok();
    let bench = perf::bench_frames().is_some();
    let (render_mode, char_style) = set.render();
    // POP_RES=WxH (windowed) or "full" (borderless fullscreen at the monitor's size), for benchmarks
    let res = std::env::var("POP_RES").ok();
    let window = Window {
        title: "Prince of Persia x64".into(),
        resolution: res.as_deref().and_then(perf::parse_res).unwrap_or((set.width.max(320), set.height.max(200))).into(),
        mode: if res.as_deref() == Some("full") || (res.is_none() && set.borderless()) { WindowMode::BorderlessFullscreen(MonitorSelection::Current) } else { WindowMode::Windowed },
        // POP_PERF / POP_BENCH measure the real frame cost, so they turn vsync off (Immediate where the surface has it)
        present_mode: if perf || bench || set.low_latency_present { PresentMode::AutoNoVsync } else { PresentMode::AutoVsync },
        // low_latency_present: one frame in flight instead of the default two (wgpu surface setting)
        desired_maximum_frame_latency: if set.low_latency_present { std::num::NonZeroU32::new(1) } else { None },
        resizable: true,
        ..default()
    };

    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin { primary_window: Some(window), ..default() }).set(bevy::log::LogPlugin { custom_layer: log_file_layer, ..default() }));
    // slabs of at most 64 MiB: growing one copies old+new at once, which ran integrated GPUs out of memory (issue #2); the Mac art
    // has ~100 MB of vertices (the default allows 512 MiB slabs). Draws are batched per slab, so check POP_PERF if this is raised.
    if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
        let mut s = render.world_mut().resource_mut::<bevy::render::mesh::allocator::MeshAllocatorSettings>();
        (s.max_slab_size, s.large_threshold) = (64 << 20, 32 << 20);
    } else {
        warn!("no render sub-app: mesh slab size left at the default");
    }
    // per-pass GPU times (wgpu timestamp queries; the device already has TIMESTAMP_QUERY when the adapter offers it)
    if perf::gpu_timing() {
        app.add_plugins(bevy::render::diagnostic::RenderDiagnosticsPlugin);
    }
    // R3 trial: Solari only when starting in rt_experimental (it moves every material to the deferred path)
    #[cfg(feature = "solari")]
    if render_mode == settings::RenderMode::Rt {
        app.add_plugins(solari::plugin);
    }
    app
        .insert_resource(set.key_map())
        .insert_resource(render_mode)
        .insert_resource(char_style)
        .insert_resource(set)
        .add_plugins((audio::plugin, enhanced::light_shadow_views_plugin))
        .insert_resource(ClearColor(BACKGROUND))
        .insert_resource(Time::<Fixed>::from_hz(sim::STEP_HZ))
        .insert_resource(Game { world, levels, level, room, kid_prev: kid::Snap::default(), guard_prev: kid::Snap::default(), kid_respawn: false, banner: (0, String::new()), debug: false, gen: 0 })
        .insert_resource(kid::Latch::default())
        .init_resource::<particles::Clash>()
        .init_resource::<particles::Swords>()
        .init_resource::<blood::Gore>()
        .init_resource::<minimap::Minimap>()
        .insert_resource(assets)
        .init_resource::<flow::Flow>()
        .init_resource::<menu_ui::MenuUi>()
        .insert_resource(hof::Hof::load())
        .init_resource::<camera::View>()
        .insert_state(if skip_title { flow::Screen::Playing } else { flow::Screen::Title })
        .insert_resource(cutscene::Cut::load(&dir))
        .add_plugins((fx::plugin, wear::plugin, mirror::plugin, traces::plugin, puffs::plugin))
        .add_systems(Startup, ((probe_gpu, setup, cutscene::setup, debug_cutscene).chain(), kid::setup, (flow::setup, menu_ui::setup, flow::debug_menu).chain(), minimap::setup)) // first room is built by room::rebuild_on_change
        .add_systems(OnEnter(flow::Screen::Title), audio::enter_title)
        .add_systems(OnEnter(flow::Screen::Cutscene), audio::enter_cutscene)
        .add_systems(OnEnter(flow::Screen::Paused), audio::pause)
        .add_systems(OnExit(flow::Screen::Paused), |mut l: ResMut<kid::Latch>| l.reset()) // latch_keys sleeps while paused: keys latched before it are stale
        .add_systems(OnExit(flow::Screen::Paused), audio::resume)
        .add_systems(
            FixedUpdate,
            (audio::before_step, |mut g: ResMut<Game>, a: Res<kid::KidAssets>, mut latch: ResMut<kid::Latch>, keys: Res<ButtonInput<KeyCode>>, map: Res<settings::KeyMap>, pads: Query<&Gamepad>, set: Res<settings::Settings>, p: Option<Res<room::Palette>>| {
                // the exit climb starts only in the doorway the tile set draws (docs/tiles.md 8.1)
                if let Some(area) = p.and_then(|p| p.exit_door_area(kid::palace(g.level))) {
                    g.world.exit_door_area = area;
                }
                kid::fixed_step(&mut g, &a, &mut latch, kid::pressed(&keys, &map, &pads), set.quick_input);
            }, audio::fixed, puffs::collect)
                .chain()
                .run_if(playing()),
        )
        .add_systems(FixedUpdate, (audio::drain, cutscene::fixed.run_if(in_state(flow::Screen::Cutscene))).chain().run_if(|s: Res<State<flow::Screen>>| matches!(s.get(), flow::Screen::Title | flow::Screen::Cutscene)))
        .add_systems(
            Update,
            (
                kid::latch_keys.run_if(not(in_state(flow::Screen::Paused))), // menu keys must not reach the kid after resume
                (menu_ui::input, menu_ui::mouse, flow::menu_action).chain(),
                audio::keys.run_if(|f: Res<flow::Flow>| !f.typing()),
                (flow::title, flow::name_entry).chain().run_if(in_state(flow::Screen::Title)),
                (cutscene::latch, flow::cutscene_end).run_if(in_state(flow::Screen::Cutscene)),
                (navigate, kid::keys, flow::playing).chain().run_if(playing()),
                room::rebuild_on_change,
                room::animate,
                kid::render,
                flash,
                (camera::follow, cutscene::render, debug_camera, camera::mirror).chain(),
                (flow::overlay, menu_ui::draw, controls_art::draw, controls_art::load, (minimap::toggle, minimap::track, minimap::interact, minimap::layout_ui).chain()),
                debug_text,
                fullscreen,
                char_style_key,
                (kid::live_look, cutscene::live_look, (room::palette_live, cutscene::chamber_live).chain()), // settings that apply live
                (enhanced::mode_key, enhanced::watchdog, enhanced::apply, (enhanced::sun_brightness, mood::atmosphere, fx::sync, wear::sync, floor::sync).chain(), room::flicker, enhanced::torch_shadows, enhanced::bubble_lights, particles::clash_sparks, particles::sparks, enhanced::drinking_lights, blood::spawn, blood::motion, traces::sync, puffs::update, mirror::sync, mirror::lights).chain(),
                perf_log.run_if(move || perf),
                (perf::overlay, perf::bench, perf::casters),
                screenshot_and_quit,
            )
                .chain(),
        )
        .run();
}

/// No game data: a window with the instructions, and the offer to download the files from the Internet Archive (`getdata`).
fn missing_data(msg: String) {
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin { primary_window: Some(Window { title: "Prince of Persia x64 - game data missing".into(), ..default() }), ..default() }).set(bevy::log::LogPlugin { custom_layer: log_file_layer, ..default() }))
        .insert_resource(DataMsg(msg))
        .add_systems(Startup, |mut cmds: Commands| {
            cmds.spawn(Camera2d);
            cmds.spawn((Text::new(""), TextFont::from_font_size(18.0), Node { margin: UiRect::all(Val::Px(24.0)), ..default() }));
            // screenshot hook: POP_DATA_FAKE = confirm_pc | confirm_mac | busy_mac | failed shows that state without a download
            use crate::soundfont::Status;
            match std::env::var("POP_DATA_FAKE").as_deref() {
                Ok("confirm_pc") => getdata::debug_set(getdata::PC, Some(Status::Confirm)),
                Ok("confirm_mac") => getdata::debug_set(getdata::MAC, Some(Status::Confirm)),
                Ok("busy_mac") => getdata::debug_set(getdata::MAC, Some(Status::Busy { phase: "downloading", done: 2_700_000, total: getdata::GAMES[getdata::MAC].bytes })),
                Ok("failed") => getdata::debug_set(getdata::PC, Some(Status::Failed("download failed (network?)".into()))),
                _ => {}
            }
        })
        .add_systems(Update, (data_ui, screenshot_and_quit))
        .run();
}

#[derive(Resource)]
struct DataMsg(String);

/// Both the DOS files and a Mac disk image were found and no choice is saved: a window like the missing-data one asks which
/// to use (1 / 2), saves it in settings.json ("data_source") and starts the app again.
fn choose_source(set: Settings, pc: PathBuf, mac: PathBuf) {
    let lines = [format!("1 = PC (DOS): {}", pc.display()), format!("2 = Macintosh: {}", mac.display())];
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin { primary_window: Some(Window { title: "Prince of Persia x64 - original data".into(), ..default() }), ..default() }).set(bevy::log::LogPlugin { custom_layer: log_file_layer, ..default() }))
        .insert_resource(set)
        .add_systems(Startup, move |mut cmds: Commands| {
            cmds.spawn(Camera2d);
            let text = |s: &str| (Text::new(s), TextFont::from_font_size(18.0));
            cmds.spawn(Node { flex_direction: FlexDirection::Column, margin: UiRect::all(Val::Px(24.0)), row_gap: Val::Px(8.0), align_items: AlignItems::FlexStart, ..default() }).with_children(|p| {
                p.spawn(text("Two copies of the original game were found. Click one or press 1 / 2:"));
                // the lines are buttons: a click picks like the key (choose_ui)
                for (pick, line) in ["pc", "mac"].into_iter().zip(&lines) {
                    p.spawn((ChoiceBtn(pick), BackgroundColor(Color::srgb(0.2, 0.2, 0.3)), Node { padding: UiRect::all(Val::Px(6.0)), ..default() })).with_child(text(line));
                }
                p.spawn(text("The choice is saved in settings.json; Settings > Graphics > Original data changes it later.\nEsc = quit."));
            });
        })
        .add_systems(Update, (choose_ui, screenshot_and_quit))
        .run();
}

/// A line of the choice window: "pc" / "mac".
#[derive(Component)]
struct ChoiceBtn(&'static str);

fn choose_ui(k: Res<ButtonInput<KeyCode>>, mb: Res<ButtonInput<MouseButton>>, win: Single<&Window>, hits: Query<(&ChoiceBtn, &ComputedNode, &UiGlobalTransform)>, mut set: ResMut<Settings>, mut exit: MessageWriter<AppExit>) {
    let pick = if k.any_just_pressed([KeyCode::Digit1, KeyCode::Numpad1]) {
        "pc"
    } else if k.any_just_pressed([KeyCode::Digit2, KeyCode::Numpad2]) {
        "mac"
    } else if let Some((b, ..)) = win.physical_cursor_position().filter(|_| mb.just_pressed(MouseButton::Left)).and_then(|c| hits.iter().find(|(_, cn, tf)| cn.contains_point(**tf, c))) {
        b.0
    } else {
        if k.just_pressed(KeyCode::Escape) {
            exit.write(AppExit::Success);
        }
        return;
    };
    set.data_source = Some(pick.into());
    set.save();
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).spawn();
    }
    exit.write(AppExit::Success);
}

/// The missing-data window: D (PC, DOS) or M (Macintosh) asks, Enter confirms the licence sentence and downloads, Esc goes
/// back / cancels / quits. When the files are in place the app starts itself again (it then finds them like any copy).
fn data_ui(k: Res<ButtonInput<KeyCode>>, msg: Res<DataMsg>, mut text: Single<&mut Text>, mut exit: MessageWriter<AppExit>) {
    use getdata::{GAMES, MAC, PC};
    use soundfont::Status;
    let cur = (0..GAMES.len()).map(|i| (i, getdata::status(i))).find(|(_, s)| matches!(s, Status::Confirm | Status::Busy { .. }));
    if k.just_pressed(KeyCode::Escape) {
        match cur {
            Some((_, Status::Confirm)) => getdata::back(),
            Some((i, _)) => getdata::cancel(i),
            None => {
                exit.write(AppExit::Success);
            }
        }
    }
    // one source at a time: its question or download has to end first
    for (key, i) in [(KeyCode::KeyD, PC), (KeyCode::KeyM, MAC)] {
        if k.just_pressed(key) && cur.is_none() {
            getdata::ask(i);
        }
    }
    if let (true, Some((i, _))) = (k.just_pressed(KeyCode::Enter), &cur) {
        getdata::start(*i);
    }
    if getdata::finished() {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).spawn();
        }
        exit.write(AppExit::Success);
    }
    let failed = (0..GAMES.len()).find_map(|i| match getdata::status(i) {
        Status::Failed(e) => Some(e),
        _ => None,
    });
    let ask = format!("Press D to download the PC (DOS) version ({}) or M to download the Macintosh version ({}) from the Internet Archive, Esc to quit.", getdata::size_text(PC), getdata::size_text(MAC));
    text.0 = match (cur, failed) {
        (Some((i, Status::Confirm)), _) => format!("{}\n\nEnter = confirm and download the {} ({}) from {}, Esc = back.", getdata::LICENCE, getdata::short_name(i), getdata::size_text(i), GAMES[i].page),
        (Some((i, Status::Busy { phase, done, total })), _) => format!("{} {phase}... {} KB{}\n\nEsc = cancel.", getdata::short_name(i), done / 1000, if total > 0 { format!(" of {}", total / 1000) } else { String::new() }),
        (_, Some(e)) => format!("Download failed: {e}\n\n{}\n\nPress D (PC) or M (Macintosh) to try again, Esc to quit.", msg.0),
        _ => format!("{}\n\n{ask}", msg.0),
    };
}

/// F11: windowed <-> borderless fullscreen, remembered in settings.json.
fn fullscreen(k: Res<ButtonInput<KeyCode>>, mut win: Single<&mut Window, With<PrimaryWindow>>, mut set: ResMut<Settings>) {
    if !k.just_pressed(KeyCode::F11) {
        return;
    }
    let to_full = !matches!(win.mode, WindowMode::BorderlessFullscreen(_));
    win.mode = if to_full { WindowMode::BorderlessFullscreen(MonitorSelection::Current) } else { WindowMode::Windowed };
    set.window = if to_full { "borderless" } else { "windowed" }.into();
    set.save();
}

/// F6: sprite <-> voxel characters, remembered in settings.json.
fn char_style_key(k: Res<ButtonInput<KeyCode>>, mut style: ResMut<settings::CharacterStyle>, mut set: ResMut<Settings>) {
    use settings::CharacterStyle::*;
    if !k.just_pressed(KeyCode::F6) {
        return;
    }
    *style = if *style == Sprite { Voxel } else { Sprite };
    set.character_style = if *style == Voxel { "voxel" } else { "sprite" }.into();
    set.save();
    info!("character style: {}", set.character_style);
}

/// R1 capability probe: log the adapter and whether it could do ray queries. Nothing is requested from the device here
/// (asking for an unsupported feature would fail startup); the classic renderer runs whatever the answer.
fn probe_gpu(info: Option<Res<bevy::render::renderer::RenderAdapterInfo>>, adapter: Option<Res<bevy::render::renderer::RenderAdapter>>, mode: Res<settings::RenderMode>, mut set: ResMut<Settings>) {
    let Some(info) = info else {
        warn!("no render adapter info; renderer {:?}", *mode);
        return;
    };
    let rq = adapter.is_some_and(|a| a.features().contains(bevy::render::settings::WgpuFeatures::EXPERIMENTAL_RAY_QUERY));
    info!("GPU: {} ({:?}, {:?}, driver {} {}), ray queries: {}; renderer {:?}", info.name, info.backend, info.device_type, info.driver, info.driver_info, if rq { "exposed by the adapter (not enabled)" } else { "no" }, *mode);
    // POP_FORCE_INTEGRATED=1 pretends an integrated adapter (to test the light defaults)
    let ty = if std::env::var("POP_FORCE_INTEGRATED").is_ok_and(|v| v == "1") { "IntegratedGpu".into() } else { format!("{:?}", info.device_type) };
    if set.lighten_for_gpu(&ty, std::env::var("POP_RELIEF").is_ok_and(|v| v == "1")) {
        set.save();
        info!("first start on a {ty} adapter: shadows low, SSAO off, tile relief off (less GPU memory); raise them in Settings > Graphics");
    }
}

/// F7 with the debug text on (or POP_DEBUG_CAM=1): a closer camera, turned 35 degrees around the kid, to inspect voxel depth.
fn debug_camera(k: Res<ButtonInput<KeyCode>>, g: Res<Game>, state: Res<State<flow::Screen>>, mut on: Local<Option<bool>>, kid: Query<&Transform, (With<kid::KidSprite>, Without<Camera3d>)>, mut cam: Query<&mut Transform, (With<Camera3d>, Without<crate::mirror::MirrorCam>)>) {
    let on = on.get_or_insert_with(|| std::env::var("POP_DEBUG_CAM").is_ok());
    *on ^= g.debug && k.just_pressed(KeyCode::F7);
    let (true, Ok(kt), flow::Screen::Playing | flow::Screen::Paused) = (*on, kid.single(), state.get()) else { return };
    let target = kt.translation.with_z(0.6) + Vec3::Y * 0.6;
    // POP_CAM_ANGLE="degrees[,distance]" (default 34 degrees, 4 units): preset views for screenshots
    let (deg, dist, up) = std::env::var("POP_CAM_ANGLE").ok().map_or((34.4, 4.0, None), |v| {
        let mut it = v.split(',').map(|x| x.trim().parse::<f32>().ok());
        (it.next().flatten().unwrap_or(34.4), it.next().flatten().unwrap_or(4.0), it.next().flatten())
    });
    for mut t in &mut cam {
        *t = Transform::from_translation(target + Quat::from_rotation_y(deg.to_radians()) * Vec3::new(0.0, up.unwrap_or(dist / 4.0), dist)).looking_at(target, Vec3::Y);
    }
}

/// POP_PERF=1: average frame time and room rebuilds per 300 frames.
fn perf_log(time: Res<Time<Real>>, mut acc: Local<(u32, f32, u32)>) {
    acc.0 += 1;
    acc.1 += time.delta_secs();
    if acc.0 == 300 {
        let rebuilds = room::REBUILDS.load(std::sync::atomic::Ordering::Relaxed);
        info!("perf: {:.3} ms/frame avg over 300 frames, {} room rebuilds", acc.1 / 300.0 * 1000.0, rebuilds - acc.2);
        *acc = (0, 0.0, rebuilds);
    }
}

fn setup(mut cmds: Commands, mut meshes: ResMut<Assets<Mesh>>, mut mats: ResMut<Assets<StandardMaterial>>, mut imgs: ResMut<Assets<Image>>, set: Res<Settings>) {
    let dir = set.tile_textures().then(data_dir);
    cmds.insert_resource(room::Palette::new(&mut meshes, &mut mats, &mut imgs, dir.as_deref(), set.voxel_columns(), set.voxel_objects(), set.tile_relief()));
    let centre = Vec3::new(5.0, 3.0, 0.0);
    cmds.spawn((
        Camera3d::default(),
        game_camera(16.0 / 9.0),
        enhanced::classic_ambient(),
    ));
    cmds.spawn((DirectionalLight { illuminance: enhanced::CLASSIC_SUN, ..default() }, Transform::from_xyz(-4.0, 9.0, 10.0).looking_at(centre, Vec3::Y)));
    cmds.spawn((
        Text::new(""),
        Node { position_type: PositionType::Absolute, left: Val::Px(8.0), top: Val::Px(8.0), ..default() },
        Visibility::Hidden,
        DebugText,
    ));
    // full-window flash tint, below the HUD and texts
    cmds.spawn((Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, GlobalZIndex(-1), BackgroundColor(Color::NONE), FlashOverlay));
}

/// The level view: the room is 10 wide and 3 * TILE_H tall; look at its centre with a slight downward tilt for depth.
/// The room (10 columns x 3 rows of TILE_H) fills about 80% of the window along its limiting axis, so the neighbouring rooms
/// show in the margins. Default perspective fov is 45 degrees; the slight view from above (1.2 over 13.5) is kept.
pub fn game_camera(aspect: f32) -> Transform {
    const FILL: f32 = 0.8;
    let visible_h = (3.0 * room::TILE_H / FILL).max(10.0 / (FILL * aspect.max(0.1)));
    let d = visible_h / (2.0 * (std::f32::consts::FRAC_PI_8).tan());
    Transform::from_xyz(5.0, 3.0 + 1.2 * d / 13.5, d).looking_at(Vec3::new(5.0, 3.0, 0.0), Vec3::Y)
}

/// POP_CUTSCENE=<level>|end|timeout|intro (debugging): start that scene right away (POP_REM_MIN sets the minutes left for the
/// hourglass and the level-12 branch, default 60). After it the normal flow goes on.
fn debug_cutscene(mut cut: ResMut<cutscene::Cut>, a: Res<kid::KidAssets>, mut next: ResMut<NextState<flow::Screen>>) {
    use pop_core::cutscene::Scene;
    let Ok(v) = std::env::var("POP_CUTSCENE") else { return };
    let rem = std::env::var("POP_REM_MIN").ok().and_then(|m| m.parse().ok()).unwrap_or(60);
    let (scene, then) = match v.as_str() {
        "end" => (Scene::Ending, cutscene::Then::EndPages),
        "timeout" => (Scene::TimeOut, cutscene::Then::Title),
        "intro" => (Scene::Intro, cutscene::Then::Title),
        l => (Scene::Level(l.parse().unwrap_or(2)), cutscene::Then::Play),
    };
    if cut.start(a.data.clone(), scene, rem, then) {
        next.set(flow::Screen::Cutscene);
    }
}

/// The first world; test hook POP_SET="start=ROOM:TILE,door=N,upside=1" (screenshots of states that take long to reach):
/// another start position, leveldoor_open = N (level 8: the mouse comes at 150 while the kid is in room 16), upside-down on.
fn debug_set(a: &kid::KidAssets, level: &Level, n: usize) -> sim::World {
    let set = std::env::var("POP_SET").unwrap_or_default();
    let val = |k: &str| set.split(',').find_map(|kv| kv.trim().strip_prefix(k)?.strip_prefix('=').map(str::to_owned));
    let mut l = level.clone();
    if let Some((r, t)) = val("start").as_deref().and_then(|v| v.split_once(':')).and_then(|(r, t)| Some((r.parse().ok()?, t.parse().ok()?))) {
        (l.start_room, l.start_tile) = (r, t);
    }
    // guard=TILE: the only guard stands on that tile of the start room, facing left, skill 3 or `skill=N` (sword-fight screenshots)
    if let Some(t) = val("guard").and_then(|v| v.parse::<u8>().ok()) {
        l.guards = vec![pop_core::level::Guard { room: l.start_room, tile: t, dir: 255, skill: val("skill").and_then(|v| v.parse().ok()).unwrap_or(3), colour: 0 }];
        l.start_dir = 0;
    }
    // guard or rows=DIGITS: the start room is plain floor in those rows (default 1), nothing else in it
    if val("guard").is_some() || val("rows").is_some() {
        let rows = val("rows").unwrap_or_else(|| "1".into());
        for i in 0..30 {
            l.set_tile(l.start_room as usize, i, if rows.contains(char::from(b'0' + (i / 10) as u8)) { pop_core::level::Tile::Floor } else { pop_core::level::Tile::Empty });
        }
    }
    // loose=TILE: that tile of the start room is a loose floor (after rows=)
    if let Some(t) = val("loose").and_then(|v| v.parse::<usize>().ok()) {
        l.set_tile(l.start_room as usize, t, pop_core::level::Tile::LooseFloor);
    }
    let mut w = sim::World::new(a.data.clone(), l, n);
    kid::minutes_hook(&mut w);
    w.kid.have_sword |= val("guard").is_some(); // the fight hook: the kid can draw his sword at once
    // kidhp=N / guardhp=N: hit points of the fighters (a guard with 1 dies from the first hit); N/MAX: N of MAX (empty HUD slots)
    let hp = |k: &str| val(k).and_then(|v| { let (n, m) = v.split_once('/').unwrap_or((&v, &v)); Some((n.parse::<i32>().ok()?, m.parse::<i32>().ok()?)) });
    if let Some(n) = hp("kidhp") {
        (w.kid.hp, w.kid.hp_max) = n;
    }
    if let (Some(n), Some(gd)) = (hp("guardhp"), w.guard.as_mut()) {
        (gd.hp, gd.hp_max) = n;
    }
    w.leveldoor_open = val("door").and_then(|v| v.parse().ok()).unwrap_or(w.leveldoor_open);
    // exit=1: every exit door stands open and the level counts as started elsewhere, so "up" in front of it climbs the stairs
    // (a start in the door's room: its closing at the level start, start_level_door, is cancelled)
    if val("exit").as_deref() == Some("1") {
        w.leveldoor_open = 1;
        w.level.start_room = 0;
        let l = &w.level;
        w.trobs.retain(|t| l.tile_at(t.room as usize, t.tilepos as usize).kind != pop_core::level::Tile::ExitLeft);
        for (room, idx) in (1..=ROOMS).flat_map(|r| (0..30).map(move |i| (r, i))) {
            if w.level.tile_at(room, idx).kind == pop_core::level::Tile::ExitLeft {
                w.level.set_modifier(room, idx, 43);
            }
        }
    }
    w.upside |= val("upside").as_deref() == Some("1");
    // gate=N: every gate stands at opening N (0 closed .. 188 open), for screenshots of the half-open states
    if let Some(m) = val("gate").and_then(|v| v.parse::<u8>().ok()) {
        for (room, idx) in (1..=ROOMS).flat_map(|r| (0..30).map(move |i| (r, i))) {
            if w.level.tile_at(room, idx).kind == pop_core::level::Tile::Gate {
                w.level.set_modifier(room, idx, m);
            }
        }
    }
    w
}

#[derive(Component)]
struct FlashOverlay;

fn navigate(keys: Res<ButtonInput<KeyCode>>, mut g: ResMut<Game>, mut text: Query<&mut Visibility, With<DebugText>>) {
    if keys.just_pressed(KeyCode::F3) {
        g.debug = !g.debug;
        for mut v in &mut text {
            *v = if g.debug { Visibility::Inherited } else { Visibility::Hidden };
        }
    }
    if !g.debug {
        return;
    }
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    for (key, dir) in [(KeyCode::ArrowLeft, 0), (KeyCode::ArrowRight, 1), (KeyCode::ArrowUp, 2), (KeyCode::ArrowDown, 3)] {
        if ctrl && keys.just_pressed(key) {
            let to = g.levels[g.level].links[g.room - 1][dir] as usize;
            if (1..=ROOMS).contains(&to) {
                g.room = to;
            }
        }
    }
    // Ctrl+PageUp/PageDown: plain PageUp is the kid's up+right (it shares keypad 9's scancode), Ctrl mutes the kid's keys
    let step = ctrl as i32 * (keys.just_pressed(KeyCode::PageUp) as i32 - keys.just_pressed(KeyCode::PageDown) as i32);
    if step != 0 {
        g.level = (g.level as i32 + step).rem_euclid(g.levels.len() as i32) as usize;
        g.kid_respawn = true;
    }
}

const BACKGROUND: Color = Color::srgb(0.02, 0.02, 0.04);
/// EGA colours (ds:2BBA, 6-bit RGB, read by 0C83:198F); flash() sets VGA palette entry 0 (the black background) to one of them.
/// 2, 4, 12, 14 and 15 are the ones used (docs/edge_cases.md 3.6). VERIFIED against the exe (test below).
const EGA: [[u8; 3]; 16] = [
    [0, 0, 0], [0, 0, 42], [0, 42, 0], [0, 42, 42], [42, 0, 0], [42, 0, 42], [42, 21, 0], [42, 42, 42],
    [21, 21, 21], [21, 21, 63], [21, 63, 21], [21, 63, 63], [63, 21, 21], [63, 21, 63], [63, 63, 21], [63, 63, 63],
];

/// Screen flash (flash_if_hurt / remove_flash_if_hurt) for `flash.1` logic frames. The original recolours palette entry 0 (the
/// black that shows through open areas); the opaque 3D room hides most of that, so the clear colour changes and a translucent
/// overlay of the same colour (alpha FLASH_ALPHA) covers the whole view.
fn flash(g: Res<Game>, mut clear: ResMut<ClearColor>, mut overlay: Query<&mut BackgroundColor, With<FlashOverlay>>) {
    let (c, frames) = g.world.flash;
    let (want, tint) = if frames > 0 {
        let [r, gr, b] = EGA[c as usize & 15].map(|v| (v as u32 * 255 / 63) as u8);
        (Color::srgb_u8(r, gr, b), Color::srgba_u8(r, gr, b, (FLASH_ALPHA * 255.0) as u8))
    } else {
        (BACKGROUND, Color::NONE)
    };
    if clear.0 != want {
        clear.0 = want;
    }
    for mut bg in &mut overlay {
        if bg.0 != tint {
            bg.0 = tint;
        }
    }
}

const FLASH_ALPHA: f32 = 0.4;

fn debug_text(g: Res<Game>, mut q: Query<&mut Text, With<DebugText>>) {
    if !g.debug {
        return;
    }
    let l = &g.world.level;
    let [left, right, up, down] = l.links[g.room - 1];
    for mut t in &mut q {
        t.0 = format!(
            "level {}  room {}  (L{} R{} U{} D{})  start room {} tile {}\ntick {}  kid: seq {} frame {} action {} x {} y {} room {} row {} fall {} hp {}/{} sword {}{}\narrows+Shift kid  Ctrl+arrows room  Ctrl+PgUp/PgDn level  , . sequence viewer  Space restart  F flip  C control  F3 text  F5 classic/enhanced  F6 sprite/voxel  F7 camera",
            g.level, g.room, left, right, up, down, l.start_room, l.start_tile, g.world.tick, g.world.kid.seq, g.world.kid.frame, g.world.kid.action, g.world.kid.x, g.world.kid.y, g.world.kid.room, g.world.kid.row, g.world.kid.fall_y, g.world.kid.hp, g.world.kid.hp_max, g.world.kid.sword,
            g.world.guard.as_ref().map_or(String::new(), |gd| format!("   guard: seq {} frame {} x {} hp {}/{} sword {} skill {} see {}", gd.seq, gd.frame, gd.x, gd.hp, gd.hp_max, gd.sword, gd.skill, g.world.shared.can_see))
        );
        let w = &g.world;
        t.0 += &format!("
time {}:{:03}  death {}  flash {:?}  text timer {}", w.progress.rem_min, w.progress.rem_tick, w.death_count, w.flash, w.text_timer);
    }
}

/// Test hook (shaders compile asynchronously, so wait a few hundred frames): with `POP_SHOT=file.png` (and optionally `POP_ROOM`, `POP_LEVEL`, `POP_SHOT_FRAME`) save a screenshot after a few frames and quit.
/// `POP_SHOT_TICK=n` instead waits for logic tick n (the world ticks in real time, so frames do not map to ticks; use with POP_SCRIPT).
fn screenshot_and_quit(mut cmds: Commands, mut st: Local<(u32, Option<u32>)>, mut exit: MessageWriter<AppExit>, g: Option<Res<Game>>) {
    // shortcut: fixed frame count, depends on how fast shaders compile; upgrade to waiting for pipelines if flaky
    let Ok(path) = std::env::var("POP_SHOT") else { return };
    st.0 += 1;
    let frame = st.0;
    let due = match (std::env::var("POP_SHOT_TICK").ok().and_then(|v| v.parse::<u64>().ok()), g) {
        (Some(t), Some(g)) => g.world.tick >= t,
        _ => frame == std::env::var("POP_SHOT_FRAME").ok().and_then(|v| v.parse().ok()).unwrap_or(400),
    };
    match st.1 {
        None if due => {
            st.1 = Some(frame);
            cmds.spawn(bevy::render::view::screenshot::Screenshot::primary_window())
                .observe(bevy::render::view::screenshot::save_to_disk(path));
        }
        Some(at) if frame == at + 60 => {
            exit.write(AppExit::Success);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    /// A folder whose LEVELS.DAT is cut off (or missing) is reported, not a panic.
    #[test]
    fn unusable_levels_dat_is_an_error_not_a_panic() {
        let dir = std::env::temp_dir().join(format!("pop_levels_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_string_lossy().into_owned();
        assert!(super::load_levels(&d).is_err(), "no file");
        std::fs::write(dir.join("LEVELS.DAT"), [0u8; 6]).unwrap();
        assert!(super::load_levels(&d).is_err(), "a stub");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The first candidate holding the required files wins; incomplete folders are skipped.
    #[test]
    fn data_source_choice() {
        use super::use_mac;
        assert_eq!((use_mac(true, false, Some("mac")), use_mac(false, true, Some("pc")), use_mac(false, false, None)), (Some(false), Some(true), Some(false)));
        assert_eq!((use_mac(true, true, None), use_mac(true, true, Some("mac")), use_mac(true, true, Some("pc"))), (None, Some(true), Some(false)));
    }

    #[test]
    fn searched_lists_dos_and_mac_places() {
        let s = super::searched(&["Original_data".into()], &["Original_data_mac".into()]).join("\n");
        assert!(s.contains("DOS: ") && s.contains("Original_data (not found)") && s.contains("Mac: ") && s.contains("Original_data_mac (not found)"));
        assert!(!s.contains("not a folder"));
    }

    #[test]
    fn find_data_picks_first_complete_folder() {
        let base = std::env::temp_dir().join(format!("pop_find_data_{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("LEVELS.DAT"), "").unwrap(); // incomplete
        for f in super::REQUIRED {
            std::fs::write(b.join(f), "").unwrap();
        }
        let c = [base.join("missing"), a.clone(), b.clone()];
        assert_eq!(super::find_data(&c), Some(&b));
        assert_eq!(super::find_data(&c[..2]), None);
        // partial install: only the files the app opens at startup are required, and the missing ones are named
        let m = super::missing_files(&a);
        assert!(m.contains(&"KID.DAT") && m.contains(&"GUARD2.DAT") && !m.contains(&"LEVELS.DAT"));
        assert!(!super::REQUIRED.contains(&"TITLE.DAT") && super::missing_files(&b).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// ds:2BBA = file offset 0x1E47A (ds + 112832): 16 RGB triples, equal to the table above.
    #[test]
    fn ega_table_matches_ds_2bba() {
        let Ok(exe) = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Original_data/PRINCE.EXE")) else { return };
        let t: Vec<[u8; 3]> = exe[0x2BBA + 112832..][..48].chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
        assert_eq!(t, super::EGA);
    }
}
