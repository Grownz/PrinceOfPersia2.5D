//! Game flow (M6): title and attract loop (docs/cutscenes.md 2), cutscenes (cutscene.rs), pause, HUD, save/load.
use crate::audio::{AudioState, Sfx, Sounds};
use crate::cutscene::{Cut, Then};
use crate::hof::Hof;
use crate::kid::{self, KidAssets};
use crate::menu::Action;
use crate::menu_ui::MenuUi;
use crate::Game;
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use pop_core::cutscene::{End, Scene};
use pop_core::sim::{Exit, Progress};
use pop_core::{dat::Dat, image};
use std::collections::HashMap;

#[derive(States, Clone, Copy, Default, Eq, PartialEq, Hash, Debug)]
pub enum Screen {
    /// the title and attract loop, and the ending pages
    #[default]
    Title,
    Playing,
    Paused,
    /// a cutscene in the princess chamber (cutscene.rs); then Playing, Title or the ending pages
    Cutscene,
}

/// One picture of the title/story screens (320x200, TITLE.DAT).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Pic {
    Black,
    /// 51 plain, 1: + 52 "presents", 2: + 53 "a game by", 3: + 54 logo + 55 copyright
    Title(u8),
    /// story frame 41 + text page 42 / 43 / 44 / 45
    Page(u16),
    /// the intro cutscene (pv_scene) runs here
    Intro,
    /// hall of fame: frame 41 + logo 54, the entries drawn as text over it (show_hof 0000:33F8)
    Hof,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fx {
    Cut,
    FadeIn,
    FadeOut,
    /// transition_ltr: the new picture replaces the old one in columns from the left
    Wipe,
}

/// Phase length in 1/60 s units, or until no sound plays.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Len {
    Units(u32),
    Quiet,
    /// until the hall-of-fame name is entered
    Name,
}

type Phase = (Pic, Fx, Len, Option<u8>);

/// fade_in_2 / fade_out_2: 64 steps of 2 units (INFERRED, docs/cutscenes.md 1.5)
const FADE2: u32 = 128;
/// transition_ltr: machine speed in the original (UNVERIFIED); 160 steps over 0.5 s as the doc suggests
const WIPE: u32 = 30;

/// show_title (0000:181D, docs/cutscenes.md 2): (picture, effect, length, sound started with the phase). There is no idle
/// timer: the loop ends in the demo, and the demo ends back on the title. After the credits the hall of fame shows for 240
/// units when it has entries (0000:1B7C `cmp [409Ch], 0`); `Flow::skipped` picks that tail or the credits' own.
const ATTRACT: [Phase; 20] = [
    (Pic::Title(0), Fx::FadeIn, Len::Units(FADE2), None),
    (Pic::Title(0), Fx::Cut, Len::Units(130), Some(54)),
    (Pic::Title(1), Fx::Cut, Len::Units(205), None),
    (Pic::Title(0), Fx::Cut, Len::Units(65), None),
    (Pic::Title(2), Fx::Cut, Len::Units(270), None),
    (Pic::Title(0), Fx::Cut, Len::Units(235), None),
    (Pic::Title(3), Fx::Cut, Len::Quiet, None),
    (Pic::Page(42), Fx::Wipe, Len::Units(600), Some(55)),
    (Pic::Page(42), Fx::FadeOut, Len::Units(FADE2), None),
    (Pic::Black, Fx::Cut, Len::Quiet, None), // load_intro waits until sound 55 has ended
    (Pic::Intro, Fx::Cut, Len::Units(0), None),
    (Pic::Page(43), Fx::FadeIn, Len::Units(FADE2), None),
    (Pic::Page(43), Fx::Cut, Len::Quiet, None), // sound 52 from the intro scene
    (Pic::Title(3), Fx::Wipe, Len::Units(120), None),
    (Pic::Page(45), Fx::Wipe, Len::Units(360), None),
    (Pic::Hof, Fx::Wipe, Len::Units(240), None),
    (Pic::Hof, Fx::Cut, Len::Quiet, None),
    (Pic::Hof, Fx::FadeOut, Len::Units(FADE2), None),
    (Pic::Page(45), Fx::Cut, Len::Quiet, None),
    (Pic::Page(45), Fx::FadeOut, Len::Units(FADE2), None),
];

/// end_sequence after the animation (0000:2F2F): music 56, page 44 for 900 units, the title, then the hall of fame with the
/// name entry when the time qualifies (0000:3008..31C2: insert, input, write PRINCE.HOF, pop_wait 120, back to the title),
/// wait for the music (or a key).
const ENDING: [Phase; 8] = [
    (Pic::Page(44), Fx::FadeIn, Len::Units(FADE2), Some(56)),
    (Pic::Page(44), Fx::Cut, Len::Units(900), None),
    (Pic::Title(0), Fx::Wipe, Len::Units(240), None),
    (Pic::Hof, Fx::Wipe, Len::Name, None),
    (Pic::Hof, Fx::Cut, Len::Units(120), None),
    (Pic::Title(0), Fx::Wipe, Len::Units(WIPE), None),
    (Pic::Title(0), Fx::Cut, Len::Quiet, None),
    (Pic::Title(0), Fx::FadeOut, Len::Units(FADE2), None),
];
/// the name-entry phase of ENDING
const ENDING_HOF: usize = 3;

#[derive(Resource, Default)]
pub struct Flow {
    ending: bool,
    phase: usize,
    /// units into the phase
    t: f32,
    entered: bool,
    /// the picture before this phase (wipes)
    prev: Option<Pic>,
    pics: HashMap<Pic, Vec<u8>>,
    /// canvas pixels per DOS pixel of `pics` and `screen` (`title_pics`; 0 before setup = 1)
    k: usize,
    screen: Handle<Image>,
    drawn: Option<(Option<Pic>, Pic, u32)>,
    /// the hall of fame has entries (the attract loop shows it)
    has_hof: bool,
    /// ending: the slot of the new hall-of-fame entry
    hof_new: Option<usize>,
    /// the name of `hof_new` is being typed
    typing: bool,
    /// the action that waits for its second press (`confirmed`) and the time of the first
    confirm: Option<(&'static str, f64)>,
}

/// Seconds the second press of a guarded action may take.
const CONFIRM_SECS: f64 = 2.0;

/// Two-press guard for actions that throw the level's unsaved progress away: true on the second press of `what` within
/// `CONFIRM_SECS` (`now` in real seconds, the world is frozen in the menu), otherwise it arms the guard and returns false.
fn confirmed(confirm: &mut Option<(&'static str, f64)>, now: f64, what: &'static str) -> bool {
    if confirm.is_some_and(|(w, t)| w == what && now - t <= CONFIRM_SECS) {
        *confirm = None;
        return true;
    }
    *confirm = Some((what, now));
    false
}

impl Flow {
    /// The title menu may open (the attract loop, not the ending pages).
    pub fn menu_allowed(&self) -> bool {
        !self.ending
    }

    /// The hall-of-fame name is being typed (letter keys must not mute or skip).
    pub fn typing(&self) -> bool {
        self.typing
    }

    /// Phases left out: the hall of fame without entries (attract) or without a new entry (ending); with entries the
    /// attract loop uses the hall-of-fame tail instead of the credits' own.
    fn skipped(&self, i: usize) -> bool {
        let (pic, fx, ..) = self.slides()[i];
        if self.ending {
            pic == Pic::Hof && self.hof_new.is_none()
        } else {
            (pic == Pic::Hof && !self.has_hof) || (pic == Pic::Page(45) && fx != Fx::Wipe && self.has_hof)
        }
    }

    fn slides(&self) -> &'static [Phase] {
        if self.ending { &ENDING } else { &ATTRACT }
    }

    fn cur(&self) -> Phase {
        self.slides()[self.phase.min(self.slides().len() - 1)]
    }

    /// Brightness of the title/story screens (0 = black), for cutscene::render's fade layer.
    pub fn fade(&self) -> f32 {
        let (pic, fx, ..) = self.cur();
        match fx {
            _ if pic == Pic::Black || pic == Pic::Intro => 0.0,
            Fx::FadeIn => (self.t / FADE2 as f32).min(1.0),
            Fx::FadeOut => 1.0 - (self.t / FADE2 as f32).min(1.0),
            _ => 1.0,
        }
    }

    /// At the start of the attract loop or the ending pages (nothing shown yet).
    pub fn fresh(&self) -> bool {
        self.phase == 0 && !self.entered
    }

    /// Start the attract loop (false) or the ending pages from the beginning.
    fn restart(&mut self, ending: bool) {
        (self.ending, self.phase, self.t, self.entered, self.prev, self.drawn) = (ending, 0, 0.0, false, None, None);
        if !ending {
            (self.hof_new, self.typing) = (None, false);
        }
    }

    /// The next phase that is not skipped; true when the slides are over.
    fn advance(&mut self) -> bool {
        self.prev = Some(self.cur().0).filter(|&p| p != Pic::Intro).or(self.prev);
        (self.t, self.entered) = (0.0, false);
        loop {
            self.phase += 1;
            if self.phase >= self.slides().len() || !self.skipped(self.phase) {
                return self.phase >= self.slides().len();
            }
        }
    }
}

fn to_title(f: &mut Flow, next: &mut NextState<Screen>) {
    f.restart(false);
    next.set(Screen::Title);
}

#[derive(Component, PartialEq)]
pub enum Overlay {
    Title,
    Hud,
}

#[derive(Component)]
pub enum Label {
    Hint,
    Centre,
}

/// (row, time column) of the hall of fame drawn over the title picture
#[derive(Component)]
pub struct HofCell(usize, bool);

/// (guard, index) of one hit-point marker
#[derive(Component)]
pub struct Heart(bool, u8);

/// Hit-point marker images (draw_kid_hp 0000:1115, draw_guard_hp 1184, VERIFIED in PRINCE.EXE): the kid's chtab 2 images 217
/// empty / 216 full (KID.DAT 618 / 617), the guard's chtab 5 image 0 (751 of the guard-type file, in the guard's palette). His
/// empty slots blit that image with blitter 9 (black), so they are not seen. DOS: 6 x 5 triangles; Mac: 8 x 7.5 flasks (16 x 15 2x art).
const KID_HP: [u8; 2] = [217, 216];
const GUARD_HP: u8 = 0;
/// Window px per DOS px of the markers; slot i is `max(7, width + 1)` DOS px from the screen edge (the original's 7 px pitch;
/// the Mac's 8 px flasks get 9 so they do not overlap)
const HP_PX: f32 = 3.0;
type MarkerCache = HashMap<(u8, u8, bool, u8), Option<(Handle<Image>, Vec2)>>;

/// The marker image (kind 255 = KID.DAT, else the guard type; `kid::decoded`) and its size in DOS px; None if it is missing.
fn marker(a: &KidAssets, imgs: &mut Assets<Image>, cache: &mut MarkerCache, key: (u8, u8, bool, u8)) -> Option<(Handle<Image>, Vec2)> {
    cache
        .entry(key)
        .or_insert_with(|| {
            let (im, pal) = kid::decoded(a, key.0, key.1, key.2, key.3, true)?;
            if im.width * im.height <= 1 {
                return None; // SKEL.DAT's 751 is a 1 x 1 blank (the skeleton shows no hit points)
            }
            let rgba = im.pixels.iter().flat_map(|&p| {
                let [r, g, b] = pal.get(p as usize).copied().unwrap_or([255, 0, 255]);
                [r, g, b, if p == 0 { 0 } else { 255 }]
            });
            let mut img = Image::new(Extent3d { width: im.width as u32, height: im.height as u32, depth_or_array_layers: 1 }, TextureDimension::D2, rgba.collect(), TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default());
            img.sampler = ImageSampler::nearest();
            let (w, h) = im.dos_size();
            Some((imgs.add(img), Vec2::new(w, h)))
        })
        .clone()
}

const CENTRED: usize = usize::MAX; // layer x: centre the visible pixels on the picture
/// The title and story pictures, RGBA, 320x200 times `k`: the scale of the title picture 51 (2 for the Mac art at its own
/// 640x400, `image::decode_native`; layer positions stay in DOS px). Title pictures (palette 50) are opaque; pages (frame 41 + a
/// 1-bpp text page in colour 15, palette 40) keep colour 0 transparent so the chamber set shows through. Positions VERIFIED (docs 2).
fn title_pics(dir: &str) -> Option<(usize, HashMap<Pic, Vec<u8>>)> {
    let dat = Dat::open(format!("{dir}/TITLE.DAT")).ok()?;
    let k = dat.get(51).and_then(image::decode_native).map_or(1, |im| im.scale);
    let (cw, ch) = (320 * k, 200 * k);
    // layers: (palette, image, x, y); each image uses its own palette (the original keeps 40 and 50 in VGA rows 11 / 12)
    let compose = |layers: &[(u16, u16, usize, usize)], opaque: bool| -> Option<Vec<u8>> {
        let [r, g, b] = image::palette(dat.get(layers[0].0)?)?.first().copied().unwrap_or([0; 3]);
        let mut px = vec![if opaque { [r, g, b, 255] } else { [0; 4] }; cw * ch];
        for &(pal_id, id, x0, y0) in layers {
            let pal = image::palette(dat.get(pal_id)?)?;
            let im = image::decode_native(dat.get(id)?)?;
            let n = (k / im.scale).max(1); // a 1x layer on a 2x canvas: pixels repeated
            let x0 = if x0 == CENTRED {
                // centre the visible pixels (bounding box over all lines) on the screen centre, 160 DOS px
                let col = |x: usize| (0..im.height).any(|y| im.pixels[y * im.width + x] != 0);
                let (l, r) = ((0..im.width).find(|&x| col(x)).unwrap_or(0), (0..im.width).rfind(|&x| col(x)).unwrap_or(0));
                (160 * k).saturating_sub((l + r + 1) * n / 2)
            } else {
                x0 * k
            };
            let y0 = y0 * k;
            for y in 0..(im.height * n).min(ch.saturating_sub(y0)) {
                for x in 0..(im.width * n).min(cw.saturating_sub(x0)) {
                    let p = im.pixels[y / n * im.width + x / n];
                    if p != 0 {
                        // colour 0 is transparent; 1-bpp text pages draw in colour 15
                        let [r, g, b] = pal.get(if im.bpp == 1 { 15 } else { p as usize }).copied().unwrap_or([255, 0, 255]);
                        px[(y0 + y) * cw + x0 + x] = [r, g, b, 255];
                    }
                }
            }
        }
        Some(px.concat())
    };
    let mut m = HashMap::new();
    // DOS 51 is the whole screen with its frame; the Mac's (docs/mac.md) is only the picture, centred at the top of frame 41
    let w51 = image::image_sizes(&dat, 51, 1)[0].1 as usize;
    let mac = w51 < 320;
    let bg: Vec<(u16, u16, usize, usize)> = if mac { vec![(40, 41, 0, 0), (50, 51, (320 - w51) / 2, 0)] } else { vec![(50, 51, 0, 0)] };
    let title = |extra: &[(u16, u16, usize, usize)]| compose(&[&bg[..], extra].concat(), true);
    // the Mac's overlays are drawn at other widths than the DOS ones: centre them instead of using the DOS x
    let cx = |dos: usize| if mac { CENTRED } else { dos };
    m.insert(Pic::Title(0), title(&[])?);
    m.insert(Pic::Title(1), title(&[(50, 52, cx(96), 106)])?);
    m.insert(Pic::Title(2), title(&[(50, 53, cx(96), 122)])?);
    m.insert(Pic::Title(3), title(&[(50, 54, cx(24), 107), (50, 55, cx(48), 184)])?);
    for (page, y) in [(42, 25), (43, 25), (44, 25), (45, 26)] {
        m.insert(Pic::Page(page), compose(&[(40, 41, 0, 0), (40, page, 24, y)], false)?);
    }
    // show_title 0000:1B83: frame 41 and the logo 54 at (24, 24)
    m.insert(Pic::Hof, compose(&[(40, 41, 0, 0), (50, 54, 24, 24)], false)?);
    Some((k, m))
}

fn full_screen(o: Overlay) -> impl Bundle {
    (
        Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), flex_direction: FlexDirection::Column, justify_content: JustifyContent::Center, align_items: AlignItems::Center, row_gap: Val::Px(16.0), ..default() },
        BackgroundColor(Color::BLACK),
        Visibility::Hidden,
        o,
    )
}

pub fn setup(mut cmds: Commands, mut imgs: ResMut<Assets<Image>>, mut f: ResMut<Flow>) {
    let font = |px: f32| TextFont::from_font_size(px);
    let gold = TextColor(Color::srgb(1.0, 0.85, 0.5));
    let (k, pics) = title_pics(&crate::data_dir()).map_or((1, None), |(k, m)| (k, Some(m)));
    f.k = k;
    let mut img = Image::new(Extent3d { width: 320 * k as u32, height: 200 * k as u32, depth_or_array_layers: 1 }, TextureDimension::D2, vec![0; 320 * 200 * 4 * k * k], TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default());
    img.sampler = ImageSampler::nearest();
    f.screen = imgs.add(img);
    let screen = f.screen.clone();
    cmds.spawn(full_screen(Overlay::Title)).with_children(|p| {
        if pics.is_some() {
            p.spawn((ImageNode::new(screen), Node { height: Val::Percent(85.0), aspect_ratio: Some(320.0 / 200.0), ..default() })).with_children(|p| {
                // hall-of-fame rows (ds:0DA6: y 84 + 14 i .. +12, x 72..248; name left, time right), in 320x200 percent
                for i in 0..crate::hof::MAX {
                    let top = (84 + 14 * i) as f32 / 2.0;
                    p.spawn(Node { position_type: PositionType::Absolute, top: Val::Percent(top), left: Val::Percent(72.0 / 3.2), width: Val::Percent(176.0 / 3.2), height: Val::Percent(6.0), justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::Center, ..default() }).with_children(|p| {
                        for time in [false, true] {
                            p.spawn((Text::new(""), TextFont::from_font_size(bevy::text::FontSize::VMin(3.4)), TextColor(Color::WHITE), HofCell(i, time)));
                        }
                    });
                }
            });
        } else {
            p.spawn((Text::new("PRINCE OF PERSIA"), font(64.0), gold.clone())); // TITLE.DAT missing: text title
        }
        p.spawn((Text::new(""), font(22.0), gold.clone(), Label::Hint));
    });
    f.pics = pics.unwrap_or_default();
    // HUD: kid hit points left, text in the middle, guard hit points right (the original's bottom line; the guard's slot 0 is
    // the rightmost); `overlay` sizes the slots and sets their images
    let hearts = |p: &mut ChildSpawnerCommands, guard: bool| {
        p.spawn(Node { flex_direction: if guard { FlexDirection::RowReverse } else { FlexDirection::Row }, align_items: AlignItems::Center, ..default() }).with_children(|p| {
            for i in 0..10 {
                p.spawn((Node::default(), ImageNode { color: Color::NONE, ..default() }, BorderColor::all(Color::NONE), BackgroundColor(Color::NONE), Heart(guard, i)));
            }
        });
    };
    cmds.spawn((
        Node { position_type: PositionType::Absolute, bottom: Val::Px(0.0), width: Val::Percent(100.0), height: Val::Px(28.0), padding: UiRect::horizontal(Val::Px(10.0)), justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::Center, ..default() },
        BackgroundColor(Color::BLACK),
        Visibility::Hidden,
        Overlay::Hud,
    ))
    .with_children(|p| {
        hearts(p, false);
        p.spawn((Text::new(""), font(18.0), TextColor(Color::WHITE), Label::Centre));
        hearts(p, true);
    });
}

/// Start a world from `p` with the "Level N" banner; when `entered` (a level change, new game or loaded game, never a
/// restart) the level's cutscene plays first (tbl_cutscenes, levels 2, 4, 6, 8, 9, 12).
fn begin(g: &mut Game, a: &KidAssets, cut: &mut Cut, next: &mut NextState<Screen>, p: Progress, banner: bool, entered: bool) {
    kid::start(g, a, p);
    if let Some(text) = level_banner(g.level).filter(|_| banner) {
        g.banner = (24, text);
    }
    let scene = entered && cut.start(a.data.clone(), Scene::Level(g.level), g.world.progress.rem_min, Then::Play);
    next.set(if scene { Screen::Cutscene } else { Screen::Playing });
}

/// "Level N" for 24 ticks (0000:C270, VERIFIED): levels 1..13 (level != 0 and < 14), level 13 shown as 12; the caller skips
/// it after the seamless 12 -> 13 ([59C8]).
fn level_banner(level: usize) -> Option<String> {
    (1..=13).contains(&level).then(|| format!("LEVEL {}", level.min(12)))
}

/// The folder of the running exe (PRINCE.SAV, settings.json, pop.log live there); the cwd if it is unknown.
pub fn exe_dir() -> std::path::PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())).unwrap_or_else(|| ".".into())
}

pub fn save_path() -> std::path::PathBuf {
    exe_dir().join("PRINCE.SAV")
}

/// Ctrl+G (key 7, 0000:05EA) and the pause menu: messages from ds:0AA4 / ds:0AB0. The caller checks SAVE_LEVELS.
fn save_game(g: &Game) -> &'static str {
    match write_atomic(&save_path(), &g.world.progress.save_text(g.world.kid.hp_max)) {
        Ok(()) => "GAME SAVED",
        Err(_) => "UNABLE TO SAVE GAME",
    }
}

/// Write a file atomically: a temporary file next to it, flushed, then renamed over the old one (a crash or a full disk
/// mid-write keeps the previous file).
pub fn write_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    let r = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    let r = r.and_then(|()| std::fs::rename(&tmp, path));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp); // best effort: no stale temp file
    }
    r
}

/// Ctrl+L (key 0x0C, title/demo only, 0000:0507 -> 1E6F): load PRINCE.SAV.
fn load_game() -> Option<Progress> {
    Progress::from_save(&std::fs::read_to_string(save_path()).ok()?)
}

fn ctrl(k: &ButtonInput<KeyCode>) -> bool {
    k.pressed(KeyCode::ControlLeft) || k.pressed(KeyCode::ControlRight)
}

/// A key that starts the game (modifiers alone, the function keys and the sound keys that work in every state do not).
pub fn any_key(k: &ButtonInput<KeyCode>) -> bool {
    use KeyCode::*;
    k.get_just_pressed().any(|c| !matches!(c, ControlLeft | ControlRight | AltLeft | AltRight | ShiftLeft | ShiftRight | SuperLeft | SuperRight | F1 | F2 | F3 | F4 | F5 | F6 | F7 | F8 | F9 | F10 | F11 | F12 | KeyL | KeyM | Minus | Equal | NumpadAdd | NumpadSubtract))
        || (k.just_pressed(KeyL) && !ctrl(k))
}

/// Any controller button pressed this frame (starts the game / skips a cutscene like any key).
pub fn pad_any(pads: &Query<&Gamepad>) -> bool {
    pads.iter().any(|p| p.get_just_pressed().next().is_some())
}

/// The keys that skip the intro, the story pages, the cutscenes and the ending, or start the game from the title: Enter, Space and Esc on
/// the keyboard, B (East: Circle on a PlayStation pad) and Start (Options) on a controller. Any other key or button does nothing there.
pub fn skip_key(k: &ButtonInput<KeyCode>, pads: &Query<&Gamepad>) -> bool {
    skip_keyboard(k) || pads.iter().any(|p| p.just_pressed(GamepadButton::East) || p.just_pressed(GamepadButton::Start))
}

fn skip_keyboard(k: &ButtonInput<KeyCode>) -> bool {
    k.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space, KeyCode::Escape])
}

/// Longest frame delta the attract/title timers accept: a stall (window drag, alt-tab) must not skip phases.
const MAX_DT: f32 = 0.1;

fn clamp_dt(dt: f32) -> f32 {
    dt.clamp(0.0, MAX_DT)
}

/// Title / attract loop and ending pages: timers in 1/60 s units, sounds at phase starts, "until no sound" waits on the
/// deterministic `AudioState::busy`. Any key (or a controller button) during the attract loop starts the game at level 1,
/// Ctrl+L loads (process_key 0000:04E2); during the ending pages a key skips to the final fade.
#[allow(clippy::too_many_arguments)]
pub fn title(
    k: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    mut g: ResMut<Game>,
    a: Res<KidAssets>,
    mut f: ResMut<Flow>,
    mut cut: ResMut<Cut>,
    time: Res<Time>,
    mut next: ResMut<NextState<Screen>>,
    mut cmds: Commands,
    s: Res<Sounds>,
    mut audio: ResMut<AudioState>,
    playing: Query<(Entity, &Sfx)>,
    mut imgs: ResMut<Assets<Image>>,
    (ui, hof): (Res<MenuUi>, Res<Hof>),
) {
    f.has_hof = !hof.entries.is_empty();
    if ui.menu.is_some() || ui.consumed {
        draw_pic(&mut f, &mut imgs);
        return; // the title menu is open (or just took this key): the attract loop holds
    }
    let key = skip_key(&k, &pads);
    if !f.ending {
        let loaded = (ctrl(&k) && k.just_pressed(KeyCode::KeyL)).then(load_game).flatten();
        if let Some(p) = loaded {
            return begin(&mut g, &a, &mut cut, &mut next, p, true, true);
        } else if key {
            return begin(&mut g, &a, &mut cut, &mut next, Progress::new_game(1), true, true); // new game (0000:4893)
        }
    } else if key && !f.typing && f.phase + 1 < ENDING.len() {
        // a key skips to the name entry (when the time qualifies), else to the final fade
        let to = if f.phase < ENDING_HOF && f.hof_new.is_some() { ENDING_HOF } else { ENDING.len() - 1 };
        if to > f.phase {
            f.prev = Some(f.cur().0);
            (f.phase, f.t, f.entered) = (to, 0.0, true);
        }
        if to == ENDING.len() - 1 {
            crate::audio::stop_all(&mut cmds, &mut audio, &playing);
        }
    }
    if !f.entered {
        f.entered = true;
        let (pic, _, _, sound) = f.cur();
        if let Some(id) = sound {
            crate::audio::play(&mut cmds, &s, &mut audio, id, &playing);
        }
        if pic == Pic::Intro {
            // load_intro(0, pv_scene, 0); without PV.DAT the scene is skipped
            if cut.start(a.data.clone(), Scene::Intro, 60, Then::Attract) {
                return next.set(Screen::Cutscene);
            }
            f.advance();
            return;
        }
    }
    f.t += clamp_dt(time.delta_secs()) * 60.0;
    let done = match f.cur().2 {
        Len::Units(n) => f.t >= n as f32,
        Len::Quiet => audio.busy == 0,
        Len::Name => !f.typing,
    };
    if done && f.advance() {
        if f.ending {
            to_title(&mut f, &mut next);
        } else {
            begin(&mut g, &a, &mut cut, &mut next, Progress::new_game(0), false, true); // init_game(0): the demo
        }
    }
    draw_pic(&mut f, &mut imgs);
}

/// Compose the shown picture (the wipe reveals the new one in columns from the left) into the screen image.
fn draw_pic(f: &mut Flow, imgs: &mut Assets<Image>) -> Option<()> {
    let (pic, fx, ..) = f.cur();
    let cols = if fx == Fx::Wipe { ((f.t / WIPE as f32).min(1.0) * 320.0) as u32 } else { 320 };
    let key = (f.prev.filter(|_| cols < 320), pic, cols);
    if f.drawn == Some(key) {
        return Some(());
    }
    f.drawn = Some(key);
    // the wipe advances in DOS columns; the canvas has `k` pixels per DOS pixel
    let (k, cols) = (f.k.max(1), cols as usize * f.k.max(1));
    let (cw, ch) = (320 * k, 200 * k);
    let black = vec![0u8; cw * ch * 4];
    let new = f.pics.get(&pic).unwrap_or(&black);
    let old = f.prev.and_then(|p| f.pics.get(&p)).unwrap_or(&black);
    let mut out = new.clone();
    for y in 0..ch {
        let row = y * cw * 4;
        out[row + cols * 4..row + cw * 4].copy_from_slice(&old[row + cols * 4..row + cw * 4]);
    }
    imgs.get_mut(&f.screen)?.data = Some(out);
    Some(())
}

/// The menus' game actions (menu_ui.rs reads the keys; pausing and resuming happen there).
#[allow(clippy::too_many_arguments)]
pub fn menu_action(mut ui: ResMut<MenuUi>, mut g: ResMut<Game>, a: Res<KidAssets>, mut cut: ResMut<Cut>, mut next: ResMut<NextState<Screen>>, mut exit: MessageWriter<AppExit>, mut f: ResMut<Flow>, time: Res<Time>) {
    let Some(act) = ui.action.take() else { return };
    // in a level the menu's Load and Quit game throw away what was played since the last save: they need a second go
    let guarded = ui.menu.as_ref().is_some_and(|m| m.ctx == crate::menu::Ctx::Pause) && !g.world.demo;
    let now = time.elapsed_secs_f64();
    match act {
        Action::Start => {
            ui.menu = None;
            begin(&mut g, &a, &mut cut, &mut next, Progress::new_game(1), true, true);
        }
        Action::Load => match load_game() {
            Some(_) if guarded && !confirmed(&mut f.confirm, now, "menu-load") => ui.note = "SELECT LOAD AGAIN TO LOAD".into(),
            Some(p) => {
                ui.menu = None;
                begin(&mut g, &a, &mut cut, &mut next, p, true, true);
            }
            None => ui.note = "NO SAVED GAME".into(),
        },
        Action::Save => ui.note = save_game(&g).into(),
        // both go through the world's exit, handled by `playing` before the next tick (fixed_step waits on a pending exit)
        Action::Restart | Action::QuitTitle => {
            if act == Action::Restart {
                g.world.restart_input(false, true);
            } else {
                g.world.exit.get_or_insert(Exit::Title);
            }
            ui.menu = None;
            next.set(Screen::Playing);
        }
        Action::Quit if guarded && !confirmed(&mut f.confirm, now, "quit") => ui.note = "SELECT QUIT AGAIN TO QUIT".into(),
        Action::Quit => {
            exit.write(AppExit::Success);
        }
        Action::Download(i) => crate::menu::dl_start(i),
        Action::Releases => {
            // the default browser; explorer.exe by its full path (a bare name is searched in the exe's folder first)
            let explorer = std::env::var_os("SystemRoot").map_or_else(|| std::path::PathBuf::from(r"C:\Windows"), std::path::PathBuf::from).join("explorer.exe");
            let _ = std::process::Command::new(explorer).arg(crate::update::RELEASES).spawn();
        }
        Action::Close | Action::Changed(_) | Action::Deleted(_) => {}
    }
}

/// Ending: type the hall-of-fame name (up to 24 characters, Backspace deletes), Enter / Esc or a controller's A / Start
/// confirms (an empty name becomes "PRINCE"); then PRINCE.HOF is written (0000:347B).
pub fn name_entry(mut typed: MessageReader<bevy::input::keyboard::KeyboardInput>, k: Res<ButtonInput<KeyCode>>, pads: Query<&Gamepad>, mut f: ResMut<Flow>, mut hof: ResMut<Hof>) {
    let typed: Vec<_> = typed.read().filter(|e| e.state.is_pressed()).cloned().collect(); // always drain: no stale keys later
    // input starts once the picture is in (the key that skipped to it must not type)
    let (true, Some(slot), Pic::Hof) = (f.typing, f.hof_new, f.cur().0) else { return };
    if f.t < WIPE as f32 {
        return;
    }
    let Some(e) = hof.entries.get_mut(slot) else {
        f.typing = false;
        return;
    };
    for ev in &typed {
        if ev.key_code == KeyCode::Backspace {
            e.name.pop();
        } else if let Some(t) = &ev.text {
            e.name = crate::hof::clip(&format!("{}{t}", e.name));
        }
    }
    let done = k.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Escape]) || pads.iter().any(|p| p.just_pressed(GamepadButton::South) || p.just_pressed(GamepadButton::Start));
    if done {
        if e.name.trim().is_empty() {
            e.name = crate::hof::DEFAULT_NAME.into();
        }
        hof.save();
        f.typing = false;
    }
}

/// Playing: save (Ctrl+G), the demo's keys, and the world's exit (restart, next level, title, the end).
#[allow(clippy::too_many_arguments)]
pub fn playing(k: Res<ButtonInput<KeyCode>>, pads: Query<&Gamepad>, mut g: ResMut<Game>, a: Res<KidAssets>, mut f: ResMut<Flow>, mut cut: ResMut<Cut>, mut next: ResMut<NextState<Screen>>, audio: Res<AudioState>, mut hof: ResMut<Hof>, time: Res<Time>) {
    if ctrl(&k) && k.just_pressed(KeyCode::KeyG) && g.world.exit.is_none() {
        // Ctrl+G: only on levels 3..13 (display time of the message UNVERIFIED)
        g.banner = (24, if pop_core::sim::SAVE_LEVELS.contains(&g.level) && !g.world.demo { save_game(&g).into() } else { "SAVING WORKS IN LEVELS 3-13".into() });
    } else if ctrl(&k) && k.just_pressed(KeyCode::KeyG) {
        g.banner = (24, "SAVING WORKS IN LEVELS 3-13".into()); // exit pending: no save, but say so
    }
    // Ctrl+L in a level loads the level-start save like the pause menu's Load; it throws the level's progress away, so it takes a second press
    if !g.world.demo && g.world.exit.is_none() && ctrl(&k) && k.just_pressed(KeyCode::KeyL) {
        match load_game() {
            Some(_) if !confirmed(&mut f.confirm, time.elapsed_secs_f64(), "load") => g.banner = (24, "CTRL+L AGAIN TO LOAD".into()),
            Some(p) => return begin(&mut g, &a, &mut cut, &mut next, p, true, true),
            None => g.banner = (24, "NO SAVED GAME".into()),
        }
    }
    if g.world.demo {
        // any key during the demo starts the game, Ctrl+L loads (edge_cases.md 4.4); the world itself only sees the arrows/Shift
        if ctrl(&k) && k.just_pressed(KeyCode::KeyL) {
            match load_game() {
                Some(p) => return begin(&mut g, &a, &mut cut, &mut next, p, true, true),
                None => g.banner = (24, "NO SAVED GAME".into()),
            }
        }
        if (any_key(&k) && !k.just_pressed(KeyCode::Escape) && !k.just_pressed(KeyCode::KeyP)) || (pad_any(&pads) && !pads.iter().any(|p| p.just_pressed(GamepadButton::Start))) {
            g.world.exit.get_or_insert(Exit::NewGame);
        }
    }
    let Some(e) = g.world.exit else { return };
    // play_level_2 (0000:4DA2): after the stairs the level ends only when no sound plays (the end-level music); the level-6
    // fall and the seamless 12 -> 13 stop the sounds first, so they do not wait
    if e == (Exit::NextLevel { seamless: false }) && g.level != 6 && audio.busy > 0 {
        return;
    }
    let expired = g.world.progress.rem_min == 0 && g.level != 0;
    let (rem_min, rem_tick) = (g.world.progress.rem_min, g.world.progress.rem_tick);
    let p = g.world.progress_after(e);
    match e {
        // expired (0000:31F4): the time-out scene 2A1B, then the title
        Exit::Title if expired => {
            kid::start(&mut g, &a, p);
            if cut.start(a.data.clone(), Scene::TimeOut, 0, Then::Title) {
                next.set(Screen::Cutscene);
            } else {
                to_title(&mut f, &mut next);
            }
        }
        Exit::Title => {
            kid::start(&mut g, &a, p);
            to_title(&mut f, &mut next);
        }
        // end_sequence (0000:2F2F): the ending scene 2960, then the ending pages
        Exit::End => {
            // the hall of fame gets the time left if it qualifies; the name is typed on the ending pages
            f.hof_new = hof.insert("", rem_min, rem_tick);
            f.typing = f.hof_new.is_some();
            kid::start(&mut g, &a, p);
            if cut.start(a.data.clone(), Scene::Ending, rem_min, Then::EndPages) {
                next.set(Screen::Cutscene);
            } else {
                f.restart(true);
                next.set(Screen::Title);
            }
        }
        // "Level N" also on a restart (edge_cases.md 3.3), but never the cutscene
        Exit::Restart => begin(&mut g, &a, &mut cut, &mut next, p, true, false),
        Exit::NextLevel { seamless } => begin(&mut g, &a, &mut cut, &mut next, p, !seamless, true),
        Exit::NewGame => begin(&mut g, &a, &mut cut, &mut next, p, true, true),
    }
}

/// Cutscene over: on to the level, the title, the ending pages or back into the attract loop (a key in the intro starts
/// the game, as process_key does in the title).
pub fn cutscene_end(mut g: ResMut<Game>, a: Res<KidAssets>, mut f: ResMut<Flow>, mut cut: ResMut<Cut>, mut next: ResMut<NextState<Screen>>) {
    let Some(e) = cut.ended.take() else { return };
    debug!("cutscene {:?} {e:?} after {} frames", cut.scene, cut.cs.as_ref().map_or(0, |c| c.frames));
    cut.cs = None;
    match (cut.then, e) {
        (Then::Play, _) => next.set(Screen::Playing),
        (Then::Title, _) => to_title(&mut f, &mut next),
        (Then::EndPages, _) => {
            f.restart(true);
            next.set(Screen::Title);
        }
        (Then::Attract, End::Skipped) => begin(&mut g, &a, &mut cut, &mut next, Progress::new_game(1), true, true),
        (Then::Attract, End::Done) => {
            f.advance();
            next.set(Screen::Title);
        }
    }
}

/// Screenshot hook POP_MENU: `main` / `settings` / `controls` / `hof` open that menu page (the title menu, or the pause
/// menu when POP_LEVEL skips the title); `name` jumps to the ending's name entry with a 42:25 finish; `attract` to the
/// attract loop's hall-of-fame picture (needs entries in PRINCE.HOF).
pub fn debug_menu(mut ui: ResMut<MenuUi>, mut f: ResMut<Flow>, mut hof: ResMut<Hof>, state: Res<State<Screen>>, mut next: ResMut<NextState<Screen>>) {
    use crate::menu::{Ctx, Menu, Page};
    let Ok(v) = std::env::var("POP_MENU") else { return };
    match v.as_str() {
        "name" => {
            f.restart(true);
            f.hof_new = hof.insert("", 43, 300);
            f.typing = f.hof_new.is_some();
            (f.phase, f.entered, f.prev) = (ENDING_HOF, true, Some(Pic::Title(0)));
        }
        "attract" => {
            f.has_hof = !hof.entries.is_empty();
            let i = ATTRACT.iter().position(|p| p.0 == Pic::Hof).unwrap_or(0);
            (f.phase, f.entered, f.prev) = (i, true, Some(Pic::Page(45)));
        }
        page => {
            let pause = *state.get() == Screen::Playing;
            let mut m = Menu::new(if pause { Ctx::Pause } else { Ctx::Title }, pause, save_path().is_file());
            use crate::menu::Tab;
            m.page = match page {
                "settings" | "video" | "audio" | "graphics" | "downloads" => Page::Settings,
                "controls" | "controller" => Page::Controls,
                "hof" => Page::Hof,
                _ => Page::Main,
            };
            m.tab = match page {
                "audio" => Tab::Audio,
                "graphics" => Tab::Graphics,
                "downloads" => Tab::Downloads,
                "controls" => Tab::Keyboard,
                "controller" => Tab::Controller,
                _ => Tab::Video,
            };
            // POP_MENU_SEL = focused row, POP_MENU_OPEN = open its drop-down, POP_MENU_FAKE = made-up download states
            m.sel = std::env::var("POP_MENU_SEL").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
            m.keep_visible(); // the row is scrolled into view, as after a key press
            if std::env::var("POP_MENU_OPEN").is_ok() {
                m.open = Some(0);
            }
            if let Ok(fake) = std::env::var("POP_MENU_FAKE") {
                use crate::soundfont::{debug_set, Status};
                let (a, b) = match fake.split_once(':') {
                    Some(("downloading", pct)) => (Status::Busy { phase: "downloading", done: crate::soundfont::FONTS[0].bytes * pct.parse::<u64>().unwrap_or(0) / 100, total: crate::soundfont::FONTS[0].bytes }, Status::Installed),
                    _ => match fake.as_str() {
                        "confirm" => (Status::Confirm, Status::Failed("download failed (network?)".into())),
                        "delete" => (Status::Installed, Status::ConfirmDelete),
                        "unpack" => (Status::Absent, Status::Busy { phase: "unpacking", done: 0, total: 0 }),
                        _ => (Status::Installed, Status::Absent),
                    },
                };
                // the games rows show the same states (a busy download scaled to the image's size)
                let game = |st: &Status| match st {
                    Status::Busy { done, total, phase } if *total > 0 => Status::Busy { phase, done: crate::getdata::GAMES[1].bytes * done / total, total: crate::getdata::GAMES[1].bytes },
                    o => o.clone(),
                };
                (crate::getdata::debug_set(0, Some(game(&b))), crate::getdata::debug_set(1, Some(game(&a))));
                (debug_set(0, a), debug_set(1, b));
            }
            ui.menu = Some(m);
            if pause {
                next.set(Screen::Paused);
            } else {
                // over the title with the logo, not the first fade-in's black
                (f.phase, f.entered) = (ATTRACT.iter().position(|p| p.0 == Pic::Title(3)).unwrap_or(0), true);
            }
        }
    }
}

/// Shows the overlay of the current screen and fills the HUD.
pub fn overlay(
    state: Res<State<Screen>>,
    g: Res<Game>,
    f: Res<Flow>,
    mut q: Query<(&Overlay, &mut Visibility, &mut BackgroundColor), Without<Heart>>,
    mut labels: Query<(&Label, &mut Text)>,
    mut hearts: Query<(&Heart, &mut Node, &mut ImageNode, &mut BackgroundColor, &mut BorderColor)>,
    (hof, time): (Res<Hof>, Res<Time>),
    mut cells: Query<(&HofCell, &mut Text, &mut TextColor), Without<Label>>,
    (a, mut imgs, mut cache): (Res<KidAssets>, ResMut<Assets<Image>>, Local<MarkerCache>),
) {
    let s = *state.get();
    // the hall of fame over its picture once the wipe is done; the entry being named in gold with a blinking cursor
    let show_hof = f.cur().0 == Pic::Hof && (f.cur().1 != Fx::Wipe || f.t >= WIPE as f32);
    let cursor = if time.elapsed_secs().fract() < 0.5 { "_" } else { " " };
    for (HofCell(i, is_time), mut t, mut c) in &mut cells {
        let e = hof.entries.get(*i).filter(|_| show_hof);
        let typing = f.typing && f.hof_new == Some(*i);
        let text = match e {
            Some(e) if *is_time => e.time_text(),
            Some(e) if typing => format!("{}{cursor}", e.name),
            Some(e) => e.name.clone(),
            None => String::new(),
        };
        if t.0 != text {
            t.0 = text;
        }
        c.set_if_neq(TextColor(if f.hof_new == Some(*i) { Color::srgb(1.0, 0.85, 0.5) } else { Color::WHITE }));
    }
    // title pictures are opaque; the story pages and the hall of fame are drawn over the chamber set, dimmed
    let dim = if matches!(f.cur().0, Pic::Page(_) | Pic::Hof) { Color::srgba(0.0, 0.0, 0.0, 0.45) } else { Color::BLACK };
    for (o, mut v, mut bg) in &mut q {
        if *o == Overlay::Title {
            bg.set_if_neq(BackgroundColor(dim));
        }
        let show = match o {
            Overlay::Title => s == Screen::Title && f.cur().0 != Pic::Intro,
            Overlay::Hud => matches!(s, Screen::Playing | Screen::Paused),
        };
        v.set_if_neq(if show { Visibility::Inherited } else { Visibility::Hidden });
    }
    let w = &g.world;
    for (l, mut t) in &mut labels {
        let text = match l {
            Label::Hint if f.cur().0 == Pic::Title(3) && !f.ending => "Press any key  -  Esc menu  -  Ctrl+L load saved game".into(),
            Label::Hint if f.typing && f.cur().0 == Pic::Hof => "Type your name  -  Enter".into(),
            Label::Hint => String::new(),
            Label::Centre if s == Screen::Paused => "PAUSED  (P: resume)".into(),
            Label::Centre if w.continue_text() => "Press Button to Continue".into(),
            Label::Centre if g.banner.0 > 0 => g.banner.1.clone(),
            Label::Centre if w.demo => "DEMO  -  press any key".into(),
            // shortcut: the original shows "N MINUTES LEFT" only at times (show_time 0000:C170); here it is always on
            Label::Centre if w.progress.rem_min > 0 && w.level_no < 14 => format!("{} MINUTES LEFT", w.progress.rem_min),
            Label::Centre => String::new(),
        };
        if t.0 != text {
            t.0 = text;
        }
    }
    // the guard's hit points only while he is in the shown room; none for the skeleton, the mouse, or the shadow except on level 12
    let guard = w.guard.as_ref().filter(|gd| gd.room as usize == g.room && !matches!(gd.charid, 4 | 24) && (gd.charid != 1 || w.level_no == 12));
    // one hit point: the first slot blinks, drawn empty while rem_tick bit 0 is clear (0000:1236; the kid's not on level 15)
    let blink = w.progress.rem_tick & 1 == 0;
    let palace = kid::palace(w.level_no);
    for (Heart(is_guard, i), mut n, mut img, mut bg, mut border) in &mut hearts {
        let (hp, max, c) = if *is_guard { guard.map_or((0, 0, Color::NONE), |gd| (gd.hp, gd.hp_max, Color::srgb(0.3, 0.6, 1.0))) } else { (w.kid.hp, w.kid.hp_max, Color::srgb(0.95, 0.15, 0.1)) };
        let i = *i as i32;
        let full = i < hp && !(hp == 1 && blink && (*is_guard || w.level_no != 15));
        let key = match guard.filter(|_| *is_guard) {
            Some(gd) => (w.guard_type.max(0) as u8, GUARD_HP, palace, gd.colour),
            None => (255, KID_HP[full as usize], false, 0),
        };
        let pic = marker(&a, &mut imgs, &mut cache, key);
        let mut want = n.clone();
        want.display = if i < max { Display::Flex } else { Display::None };
        let gap = |px: f32| if *is_guard { UiRect::left(Val::Px(px)) } else { UiRect::right(Val::Px(px)) };
        let tint = match &pic {
            Some((h, size)) => {
                (want.width, want.height, want.border, want.margin) = (Val::Px(size.x * HP_PX), Val::Px(size.y * HP_PX), UiRect::ZERO, gap((7f32.max(size.x + 1.0) - size.x) * HP_PX));
                if img.image != *h {
                    img.image = h.clone();
                }
                bg.set_if_neq(BackgroundColor(Color::NONE));
                border.set_if_neq(BorderColor::all(Color::NONE));
                if full || !*is_guard { Color::WHITE } else { Color::NONE }
            }
            None => {
                // fallback when the image is missing: the boxes, filled below hp
                (want.width, want.height, want.border, want.margin) = (Val::Px(12.0), Val::Px(16.0), UiRect::all(Val::Px(2.0)), gap(4.0));
                bg.set_if_neq(BackgroundColor(if full { c } else { Color::NONE }));
                border.set_if_neq(BorderColor::all(c));
                Color::NONE
            }
        };
        if img.color != tint {
            img.color = tint;
        }
        n.set_if_neq(want);
    }
}

#[cfg(test)]
mod tests {
    /// The hit-point marker ids (skips without the data): DOS KID.DAT 617 full / 618 empty and 751 of the guard, fat guard,
    /// vizier and shadow files are 6 x 5 triangles (the skeleton's 751 is blank: no marker); the Mac's are 16 x 15 flasks at 2x (8 x 7.5 DOS px).
    #[test]
    fn hit_point_markers_are_the_original_images() {
        use super::{marker, GUARD_HP, KID_HP};
        let check = |a: &crate::kid::KidAssets, size: bevy::math::Vec2| {
            let (mut imgs, mut cache) = (bevy::asset::Assets::default(), Default::default());
            for key in [(255, KID_HP[0], false, 0), (255, KID_HP[1], false, 0), (0, GUARD_HP, false, 0), (0, GUARD_HP, true, 3), (1, GUARD_HP, false, 0), (3, GUARD_HP, true, 0), (4, GUARD_HP, false, 0)] {
                assert_eq!(marker(a, &mut imgs, &mut cache, key).map(|m| m.1), Some(size), "{key:?}");
            }
            assert!(marker(a, &mut imgs, &mut cache, (2, GUARD_HP, false, 0)).is_none(), "skeleton");
            let full = crate::kid::decoded(a, 255, KID_HP[1], false, 0, false).unwrap();
            full.0.pixels
        };
        let dir = std::env::var("POP_DATA").unwrap_or_else(|_| format!("{}/../../Original_data", env!("CARGO_MANIFEST_DIR")));
        if std::path::Path::new(&format!("{dir}/PRINCE.EXE")).exists() {
            // the kid's full triangle points right: 2, 4, 6, 4, 2 pixels per row
            let px = check(&crate::kid::KidAssets::load(&dir), bevy::math::Vec2::new(6.0, 5.0));
            let widths: Vec<usize> = px.chunks(6).map(|r| r.iter().filter(|&&p| p != 0).count()).collect();
            assert_eq!(widths, [2, 4, 6, 4, 2]);
        } else {
            eprintln!("skipping DOS: no Original_data");
        }
        let Some(img) = std::env::var("POP_MAC_IMG").ok().and_then(|p| pop_core::mac::find_image(std::path::Path::new(&p))) else { return eprintln!("skipping: no Mac image") };
        let dir = img.to_string_lossy().into_owned();
        pop_core::vfs::mount(&dir, pop_core::mac::Mac::open(&img).unwrap().files());
        check(&crate::kid::KidAssets::load(&dir), bevy::math::Vec2::new(8.0, 7.5));
    }

    #[test]
    fn a_guarded_action_needs_a_second_press_within_two_seconds() {
        let mut c = None;
        assert!(!super::confirmed(&mut c, 10.0, "load"), "the first press only arms it");
        assert!(super::confirmed(&mut c, 11.5, "load"), "the second within 2 s goes");
        assert!(!super::confirmed(&mut c, 11.6, "load"), "and it is spent");
        assert!(!super::confirmed(&mut c, 20.0, "load") && !super::confirmed(&mut c, 22.5, "load"), "too late: armed again");
        assert!(!super::confirmed(&mut c, 30.0, "load") && !super::confirmed(&mut c, 30.5, "quit"), "another action does not confirm it");
    }

    #[test]
    fn the_keys_that_work_in_every_state_do_not_start_the_game_from_the_demo() {
        use bevy::prelude::*;
        for (key, starts) in [(KeyCode::F11, false), (KeyCode::F5, false), (KeyCode::KeyM, false), (KeyCode::Minus, false), (KeyCode::ShiftLeft, false), (KeyCode::ControlLeft, false), (KeyCode::KeyA, true), (KeyCode::Space, true), (KeyCode::ArrowUp, true)] {
            let mut k = ButtonInput::<KeyCode>::default();
            k.press(key);
            assert_eq!(super::any_key(&k), starts, "{key:?}");
        }
    }

    #[test]
    fn only_enter_space_and_esc_skip() {
        use bevy::prelude::*;
        for (key, skips) in [(KeyCode::Enter, true), (KeyCode::NumpadEnter, true), (KeyCode::Space, true), (KeyCode::Escape, true), (KeyCode::KeyA, false), (KeyCode::ShiftLeft, false), (KeyCode::ArrowUp, false), (KeyCode::KeyL, false)] {
            let mut k = ButtonInput::<KeyCode>::default();
            k.press(key);
            assert_eq!(super::skip_keyboard(&k), skips, "{key:?}");
        }
    }

    #[test]
    fn level_banner_c270() {
        let b = |l| super::level_banner(l);
        assert_eq!((b(0), b(14), b(15)), (None, None, None));
        assert_eq!((b(1).unwrap(), b(12).unwrap()), ("LEVEL 1".to_string(), "LEVEL 12".to_string()));
        assert_eq!(b(13).unwrap(), "LEVEL 12", "level 13 is shown as 12");
    }

    /// show_title timers (docs/cutscenes.md 2), counted from the start of music 54: "presents" at 130..335, "a game by" at
    /// 400..670, the logo from 905 until the music ends; one intro scene; no idle timer anywhere.
    #[test]
    fn attract_timers_follow_show_title() {
        use super::*;
        let mut t = 0;
        let mut shown = vec![];
        for &(pic, _, len, sound) in &ATTRACT[1..7] {
            if sound == Some(54) {
                t = 0;
            }
            shown.push((pic, t));
            if let Len::Units(n) = len {
                t += n;
            }
        }
        assert_eq!(shown, [(Pic::Title(0), 0), (Pic::Title(1), 130), (Pic::Title(0), 335), (Pic::Title(2), 400), (Pic::Title(0), 670), (Pic::Title(3), 905)]);
        assert_eq!(ATTRACT.iter().filter(|p| p.0 == Pic::Intro).count(), 1);
        assert_eq!((clamp_dt(5.0), clamp_dt(0.016), clamp_dt(-1.0)), (MAX_DT, 0.016, 0.0));
        assert_eq!(ATTRACT.iter().filter(|p| p.2 == Len::Quiet).count(), 5, "logo, before the intro, page 43, before the demo (hall of fame or credits)");
        assert_eq!(ENDING[0].3, Some(56));
        assert_eq!(ENDING[ENDING_HOF].2, Len::Name);
    }

    /// The hall of fame shows in the attract loop only with entries (0000:1B7C) and in the ending only with a new entry.
    #[test]
    fn hall_of_fame_phases_are_skipped_without_entries() {
        use super::*;
        let run = |ending: bool, has_hof: bool, hof_new: Option<usize>| {
            let mut f = Flow { has_hof, hof_new, ..default() };
            f.restart(ending);
            f.hof_new = hof_new;
            let mut pics = vec![f.cur().0];
            while !f.advance() {
                pics.push(f.cur().0);
            }
            pics
        };
        let count = |v: &[Pic], p: Pic| v.iter().filter(|&&x| x == p).count();
        let (with, without) = (run(false, true, None), run(false, false, None));
        assert_eq!((count(&with, Pic::Hof), count(&without, Pic::Hof)), (3, 0));
        assert_eq!((count(&with, Pic::Page(45)), count(&without, Pic::Page(45))), (1, 3));
        assert_eq!(count(&run(true, true, None), Pic::Hof), 0);
        assert_eq!(count(&run(true, false, Some(2)), Pic::Hof), 2);
    }
}

/// Windows: opens (`on`) or closes the console window of the log. The release exe has none (a GUI program); curl, tar and the
/// other helpers never open one (`soundfont::cmd`). Closing the window with its X button ends the game.
pub fn console(on: bool) {
    #[cfg(windows)]
    {
        extern "system" {
            fn AllocConsole() -> i32;
            fn FreeConsole() -> i32;
        }
        // SAFETY: plain kernel32 calls without arguments; a failure (already / not attached) is harmless
        unsafe {
            if on {
                AllocConsole();
            } else {
                FreeConsole();
            }
        }
    }
    #[cfg(not(windows))]
    let _ = on;
}
