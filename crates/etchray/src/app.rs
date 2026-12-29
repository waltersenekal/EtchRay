//! Application shell: state, menus, file handling, shortcuts and dialogs.

use crate::tips::Tip;
use crate::camera::{CameraAction, CameraSettings, CameraUi};
use crate::canvas::{Canvas, CanvasAction, Tool};
use crate::commands::Command;
use crate::device::Device;
use crate::farm::{FarmDialog, FARM_KEY};
use crate::dialogs::{BarcodeDialog, CircularArrayDialog, GridArrayDialog, MaterialTest, MaterialTestLibrary, MaterialTestOld, NestDialog, OffsetDialog, Outcome, Preview, PreviewAction, TestAction, TextDialog, TraceDialog};
use crate::laser::{DeviceStore, Laser, LaserAction, LaserSettings};
use crate::panels::{migrate_operations, migrate_presets, normalize_library, CutsTab, LaserTab, Material, MaterialEditor, MaterialNameAction, OldPreset};
use crate::units::Units;
use er_doc::edit::{self, Side};
use er_doc::{Document, History, LayerMode, Shape, ShapeKind, TextStyle, CUT_LAYER_COUNT, PROJECT_EXTENSION};
use er_geom::ops::BooleanOp;
use er_geom::{Affine, Point, Vec2};
use er_io::fonts::FontLibrary;
use er_job::OriginCorner;
use eframe::egui::{self, Color32, Key};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Single-machine settings from before the device list (read once to migrate).
const LASER_KEY: &str = "laser_settings";
const DEVICES_KEY: &str = "devices";
const REMOTE_KEY: &str = "remote";
const FARM_SETTINGS_KEY: &str = FARM_KEY;
const MCP_KEY: &str = "mcp_server";
/// Pre-material-library saved presets (a flat list), read once to migrate.
const LIBRARY_KEY: &str = "cut_library";
/// The first material-library format (one material with a list of operations), migrated once.
const MATERIAL_LIBRARY_OLD_KEY: &str = "material_library";
const MATERIAL_LIBRARY_KEY: &str = "material_library_v2";
const MATERIAL_TEST_LIBRARY_KEY: &str = "material_test_library";
const CAMERA_KEY: &str = "camera";
const VIEW_KEY: &str = "view";

/// Colour of the design area, independent of the window theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BoardTheme {
    #[default]
    MatchTheme,
    Light,
    Dark,
}

/// Window colour scheme. `Original` keeps egui's own palette, the EtchRay schemes use the brand
/// colours, and `Custom` lets the user choose the background, panel and accent colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ColorScheme {
    #[default]
    Original,
    EtchRayDark,
    EtchRayLight,
    Custom,
}

impl ColorScheme {
    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::EtchRayDark => "EtchRay Dark",
            Self::EtchRayLight => "EtchRay Light",
            Self::Custom => "Custom",
        }
    }
}

/// The corner of the bed that positions on screen are counted from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ZeroCorner {
    /// The selected machine's origin.
    #[default]
    Machine,
    BottomLeft,
    TopLeft,
}

impl ZeroCorner {
    /// The corner to use; `machine` is the selected machine's origin, if there is one.
    pub fn corner(self, machine: Option<OriginCorner>) -> OriginCorner {
        match self {
            ZeroCorner::Machine => machine.unwrap_or(OriginCorner::BottomLeft),
            ZeroCorner::BottomLeft => OriginCorner::BottomLeft,
            ZeroCorner::TopLeft => OriginCorner::TopLeft,
        }
    }
}

/// Editor preferences, remembered between runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewPrefs {
    pub board: BoardTheme,
    /// Window colour scheme.
    pub scheme: ColorScheme,
    /// Custom scheme colours, RGB.
    pub custom_bg: [u8; 3],
    pub custom_panel: [u8; 3],
    pub custom_accent: [u8; 3],
    /// Snap moving shapes into line with other shapes, the bed and guides.
    pub smart_guides: bool,
    /// File > Open Recent, newest first.
    pub recent: Vec<PathBuf>,
    /// Draw images as the laser will burn them.
    pub burn_preview: bool,
    /// The folder shown in the Art tab.
    pub art_folder: Option<PathBuf>,
    pub units: Units,
    pub snap_to_grid: bool,
    pub snap_to_objects: bool,
    pub grid_mm: f64,
    pub show_rulers: bool,
    /// Where X and Y are counted from on screen.
    pub zero_corner: ZeroCorner,
    /// Old Y-up setting from before `zero_corner`; read once to migrate.
    #[serde(default, rename = "y_up", skip_serializing)]
    legacy_y_up: Option<bool>,
    /// Save the fonts used by text shapes inside the project file so it can be edited elsewhere.
    pub embed_fonts: bool,
    /// Selection point used by the edit bar (0..9, row-major from the top-left; 4 = centre).
    pub anchor: usize,
    /// Check GitHub for a newer release when EtchRay starts.
    pub check_for_updates: bool,
    /// Preview: show rapid moves between cuts.
    pub preview_show_travel: bool,
    pub allow_move: bool,
    pub allow_size: bool,
    pub allow_rotate: bool,
    pub allow_shear: bool,
    /// Material whose recipes are applied when a layer's mode changes (index into the library).
    pub layer_material: usize,
    /// Keep the system awake while a laser job or motion is active, so USB serial is not dropped.
    #[serde(default)]
    pub keep_awake: bool,
}

impl ViewPrefs {
    /// Moves the old `y_up` preference into `zero_corner`. An explicit top-left choice stays
    /// top-left; the old default (Y up from bottom-left) becomes Machine origin so positions
    /// follow the selected machine's origin corner.
    fn migrate(&mut self) {
        if let Some(y_up) = self.legacy_y_up.take()
            && !y_up
        {
            self.zero_corner = ZeroCorner::TopLeft;
        }
    }
}

impl Default for ViewPrefs {
    fn default() -> Self {
        Self {
            board: BoardTheme::MatchTheme,
            scheme: ColorScheme::Original,
            custom_bg: [0x0a, 0x11, 0x28],
            custom_panel: [0x0e, 0x17, 0x31],
            custom_accent: [0x2f, 0xc4, 0xff],
            smart_guides: true,
            recent: Vec::new(),
            burn_preview: false,
            art_folder: None,
            units: Units::Millimetres,
            snap_to_grid: false,
            snap_to_objects: true,
            grid_mm: 10.0,
            show_rulers: true,
            zero_corner: ZeroCorner::Machine,
            legacy_y_up: None,
            embed_fonts: false,
            anchor: 4,
            check_for_updates: true,
            preview_show_travel: true,
            allow_move: true,
            allow_size: true,
            allow_rotate: true,
            allow_shear: true,
            layer_material: 0,
            keep_awake: false,
        }
    }
}

/// The JSON file written by Export settings: the view preferences plus the saved material tests.
#[derive(Serialize)]
struct SettingsExport<'a> {
    version: u32,
    settings: &'a ViewPrefs,
    material_tests: &'a MaterialTestLibrary,
}

/// A settings file. Older files are plain [`ViewPrefs`] JSON with no material tests.
#[derive(Deserialize)]
struct SettingsImport {
    settings: ViewPrefs,
    #[serde(default)]
    material_tests: Option<MaterialTestLibrary>,
}

/// The result of a startup or manual update check, shown in a popup.
#[derive(Clone)]
enum UpdateDialog {
    Available(crate::update::LatestRelease),
    Installing { release: crate::update::LatestRelease, stage: String },
    Installed { version: String, staged: bool },
    AppImageReady {
        version: String,
        old_path: PathBuf,
        new_path: PathBuf,
        links: Vec<crate::update::AppImageLink>,
        remove_old: bool,
        update_links: bool,
        error: Option<String>,
    },
    InstallFailed { version: String, page: String, error: String },
    UpToDate,
    Ahead { latest: String },
    Failed(String),
}

/// An update already installed or staged and waiting for EtchRay to restart.
#[derive(Clone)]
struct PendingUpdate {
    version: String,
    /// Where to launch the new version from on restart. `None` means the Windows update helper,
    /// which is already waiting for this process to exit, will start it.
    restart: Option<PathBuf>,
}

/// Tabs in the Settings window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SettingsTab {
    #[default]
    General,
    Appearance,
    Backup,
    Remote,
    Farm,
    Mcp,
}

impl SettingsTab {
    const ALL: [Self; 6] = [Self::General, Self::Appearance, Self::Backup, Self::Remote, Self::Farm, Self::Mcp];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Backup => "Backup",
            Self::Remote => "Remote",
            Self::Farm => "Farm",
            Self::Mcp => "MCP",
        }
    }
}

/// The one tool window open at a time (the preview has its own slot).
pub(crate) enum Dialog {
    Text(TextDialog),
    GridArray(GridArrayDialog),
    CircularArray(CircularArrayDialog),
    Offset(OffsetDialog),
    MaterialTest(MaterialTest),
    MaterialTestOld(MaterialTestOld),
    Barcode(BarcodeDialog),
    Nest(NestDialog),
    Trace(TraceDialog),
    Box(Box<crate::dialogs::BoxDialog>),
    ShapeEdit(crate::dialogs::ShapeEditDialog),
    CopyAlong(crate::dialogs::CopyAlongDialog),
    Sections(crate::dialogs::SectionsDialog),
    PlaceSlots(crate::dialogs::PlaceSlotsDialog),
    Check(crate::dialogs::CheckDialog),
    CutBox(crate::dialogs::CutBoxDialog),
    Tool(crate::tools::ToolDialog),
}

/// Current local date and time for `{date}` / `{time}` fields.
pub(crate) fn clock() -> er_doc::vars::Clock {
    let now = chrono::Local::now();
    er_doc::vars::Clock { date: now.format("%Y-%m-%d").to_string(), time: now.format("%H:%M").to_string() }
}

pub struct EtchRayApp {
    pub(crate) doc: Document,
    pub(crate) history: History,
    pub(crate) selection: BTreeSet<u64>,
    pub(crate) canvas: Canvas,
    /// Layer new shapes are drawn on.
    pub(crate) current_layer: usize,
    pub(crate) file: Option<PathBuf>,
    /// Bumped on every edit; compared with `saved_revision` for the unsaved-changes marker.
    pub(crate) revision: u64,
    /// The design revision the shown cut order was worked out for.
    cut_order_revision: Option<u64>,
    /// Outlines that won't close, worked out when the design changes (see [`er_doc::outline`]).
    pub(crate) issues: Vec<er_doc::outline::Issue>,
    /// The design revision `issues` is for.
    issues_revision: Option<u64>,
    /// The problem the last warning showed, so the canvas keeps marking it and the next
    /// double-click moves on to the one after it.
    issue_focus: Option<er_doc::outline::Issue>,
    pub(crate) saved_revision: u64,
    pub(crate) status: String,
    pub(crate) cursor: Option<Point>,
    pub(crate) laser: Laser,
    keep_awake: crate::keep_awake::KeepAwake,
    pub(crate) fonts: FontLibrary,
    pub(crate) library: Vec<Material>,
    /// Saved Cut and Engrave material tests, remembered between runs.
    pub(crate) material_tests: MaterialTestLibrary,
    pub(crate) camera: CameraUi,
    /// Material open in the Library's editor, if any.
    pub(crate) material_editor: Option<MaterialEditor>,
    /// The Add/Copy name prompt.
    pub(crate) material_name_prompt: Option<MaterialNameAction>,
    pub(crate) material_name_text: String,
    /// Material waiting for the user to confirm deleting it.
    pub(crate) material_delete: Option<usize>,
    pub(crate) lock_aspect: bool,
    pub(crate) dialog: Option<Dialog>,
    preview: Option<Preview>,
    pub(crate) last_text: (String, f64, bool, bool, TextStyle),
    pub(crate) clipboard: Vec<Shape>,
    pub(crate) prefs: ViewPrefs,
    pub(crate) cuts_tab: CutsTab,
    pub(crate) laser_tab: LaserTab,
    pub(crate) show_settings: bool,
    /// Which tab is open in the Settings window.
    settings_tab: SettingsTab,
    /// Result of the last settings export/import, shown in the Settings dialog.
    pub(crate) settings_message: Option<String>,
    /// The About EtchRay window is open.
    pub(crate) show_about: bool,
    pub(crate) show_devices: bool,
    pub(crate) show_rotary: bool,
    /// The Parameters & Constraints window is open.
    pub(crate) show_params: bool,
    /// Constraints that couldn't be met, from the last solve.
    pub(crate) constraint_errors: Vec<String>,
    pub(crate) art: crate::art::ArtBrowser,
    autosaver: crate::recovery::AutoSaver,
    /// Whether the startup check for a crash-recovery file has run.
    recovery_checked: bool,
    /// Set once the user has agreed to close, so the next close request goes through.
    closing: bool,
    remote_settings: crate::remote::RemoteSettings,
    /// Model Context Protocol server (AI assistant access), its settings and pending approvals.
    pub(crate) mcp_settings: crate::mcp::McpSettings,
    pub(crate) mcp: Option<crate::mcp::McpServer>,
    pub(crate) mcp_error: Option<String>,
    pub(crate) mcp_queue: std::collections::VecDeque<crate::mcp::McpRequest>,
    pub(crate) mcp_confirm: Option<crate::mcp::PendingConfirmation>,
    pub(crate) mcp_log: Vec<crate::mcp::Activity>,
    /// Send to Farm: the window, its settings and the worker that talks to the server.
    pub(crate) farm: FarmDialog,
    remote: Option<crate::remote::RemoteServer>,
    /// Share to Device: the saved project being offered on the network, while its window is open.
    device_share: Option<crate::share::DeviceShare>,
    /// Share to Device: a project just saved, to start sharing on the next frame.
    share_request: Option<PathBuf>,
    remote_error: Option<String>,
    /// When status and camera were last published (egui time, s).
    remote_published: f64,
    remote_camera: f64,
    /// Layer open in the Cut Settings Editor.
    pub(crate) cut_editor: Option<usize>,
    /// A layer with shapes on it being removed: (layer, where its shapes go, or None to delete them).
    pub(crate) removing_layer: Option<(usize, Option<usize>)>,
    /// LaserPecker 2 frame following the design: the (revision, selection) last framed, and when
    /// it changed (s), to frame again once it settles.
    lp2_frame_follow: Option<(FrameKey, Option<f64>)>,
    /// Shape Builder: the areas of the selected shapes, for (revision, selection) it was made from.
    builder: Option<(u64, BTreeSet<u64>, Option<er_geom::curveops::Builder>)>,
    /// Radius used by the Round Corners tool (mm).
    pub(crate) corner_radius: f64,
    /// Corner tool: round or chamfer.
    pub(crate) corner_style: er_geom::CornerStyle,
    /// Rotation typed into the edit bar, applied on Enter.
    pub(crate) rotate_field: f64,
    /// Logs continuous redrawing while idle (see diagnostics.rs).
    frame_watch: crate::diagnostics::FrameWatch,
    /// The window title last set.
    window_title: String,
    /// Background startup check for a newer GitHub release.
    update_rx: Option<std::sync::mpsc::Receiver<crate::update::LatestRelease>>,
    /// A manual "Check for updates" request from the Help menu.
    manual_update_rx: Option<std::sync::mpsc::Receiver<Result<crate::update::UpdateCheck, String>>>,
    /// The result popup from a startup or manual update check.
    update_dialog: Option<UpdateDialog>,
    /// Galvo start input (foot pedal): the next press marks instead of framing.
    pedal_mark: bool,
    /// A pedal mark job was sent and we are waiting to see it start/finish.
    pedal_waiting_start: bool,
    /// A pedal mark job was seen running; when it stops, the next press frames again.
    pedal_mark_running: bool,
    /// `jobs_completed` when the last pedal mark was sent.
    pedal_jobs_baseline: u64,
    /// Background download and installation of an update.
    install_rx: Option<std::sync::mpsc::Receiver<crate::update::InstallEvent>>,
    /// How this copy was installed, worked out the first time an update is offered.
    install_method: Option<crate::update::InstallMethod>,
    /// An update already installed or staged, waiting for a restart.
    pending_update: Option<PendingUpdate>,
    /// Set when the user chose "Restart now" in the update dialog.
    restart_after_update: bool,
    /// Production queue (Laser menu).
    pub(crate) queue: crate::queue::ProductionQueue,
    /// PixScan window (Tools menu).
    pub(crate) pixscan: crate::pixscan::PixScan,
    /// Print and Cut window (Laser menu).
    pub(crate) printcut: crate::printcut::PrintCut,
    /// Pictures being imported, waiting for "how will you use it?" (the first is shown).
    uploads: Vec<crate::upload::Upload>,
    /// A file named on the command line ("Open with EtchRay"), opened on the first frame.
    startup_file: Option<PathBuf>,
}

/// The EtchRay palette, taken from the app icon: deep navy `#0a1128` with cyan `#2fc4ff` and
/// magenta `#e75fd8` accents. The app opens in dark mode because the identity is dark; the light
/// theme stays available and readable if it is selected later.
/// Resets both egui themes to their stock appearances, so switching schemes never leaves
/// colours from a previous scheme behind.
fn reset_theme(ctx: &egui::Context) {
    ctx.style_mut_of(egui::Theme::Dark, |s| s.visuals = egui::Visuals::dark());
    ctx.style_mut_of(egui::Theme::Light, |s| s.visuals = egui::Visuals::light());
}

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

fn shade(c: Color32, factor: f32) -> Color32 {
    let f = |v: u8| ((v as f32 * factor).clamp(0.0, 255.0)) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

fn luma(c: [u8; 3]) -> f32 {
    0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32
}

fn dark_palette(ctx: &egui::Context, bg: Color32, panel: Color32, accent: Color32) {
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        let v = &mut s.visuals;
        v.panel_fill = bg;
        v.window_fill = panel;
        v.extreme_bg_color = shade(bg, 0.75);
        v.faint_bg_color = shade(panel, 1.15);
        v.code.bg_color = shade(bg, 0.8);
        v.hyperlink_color = accent;
        v.selection.bg_fill = alpha(accent, 80);
        v.selection.stroke.color = accent;
        v.widgets.noninteractive.bg_fill = panel;
        v.widgets.inactive.bg_fill = shade(panel, 1.25);
        v.widgets.hovered.bg_fill = shade(panel, 1.45);
        v.widgets.active.bg_fill = alpha(accent, 90);
    });
}

fn light_palette(ctx: &egui::Context, bg: Color32, panel: Color32, accent: Color32) {
    ctx.style_mut_of(egui::Theme::Light, |s| {
        let v = &mut s.visuals;
        v.panel_fill = bg;
        v.window_fill = panel;
        v.extreme_bg_color = Color32::WHITE;
        v.faint_bg_color = shade(bg, 0.96);
        v.code.bg_color = shade(bg, 0.98);
        v.hyperlink_color = shade(accent, 0.62);
        v.selection.bg_fill = alpha(accent, 90);
        v.selection.stroke.color = Color32::from_rgb(0x04, 0x10, 0x1f);
        v.widgets.noninteractive.bg_fill = shade(bg, 0.97);
        v.widgets.inactive.bg_fill = shade(bg, 0.92);
        v.widgets.hovered.bg_fill = shade(bg, 0.86);
        v.widgets.active.bg_fill = alpha(accent, 60);
    });
}

/// Applies the selected colour scheme to both egui themes, then restores the readable text
/// weights. `Original` leaves egui's stock palettes alone and respects the theme preference.
fn apply_color_scheme(ctx: &egui::Context, prefs: &ViewPrefs) {
    reset_theme(ctx);
    match prefs.scheme {
        ColorScheme::Original => {}
        ColorScheme::EtchRayDark => {
            dark_palette(ctx, rgb([0x0a, 0x11, 0x28]), rgb([0x0e, 0x17, 0x31]), rgb([0x2f, 0xc4, 0xff]));
            ctx.set_theme(egui::ThemePreference::Dark);
        }
        ColorScheme::EtchRayLight => {
            light_palette(ctx, rgb([0xf4, 0xf6, 0xfb]), rgb([0xff, 0xff, 0xff]), rgb([0x2f, 0xc4, 0xff]));
            ctx.set_theme(egui::ThemePreference::Light);
        }
        ColorScheme::Custom => {
            let (bg, panel, accent) = (prefs.custom_bg, prefs.custom_panel, prefs.custom_accent);
            if luma(bg) < 128.0 {
                dark_palette(ctx, rgb(bg), rgb(panel), rgb(accent));
                ctx.set_theme(egui::ThemePreference::Dark);
            } else {
                light_palette(ctx, rgb(bg), rgb(panel), rgb(accent));
                ctx.set_theme(egui::ThemePreference::Light);
            }
        }
    }
    readable_text(ctx);
    ctx.request_repaint();
}

/// Clearer text than egui's defaults in both themes: labels and hints nearly as strong as the
/// widgets they describe, as in other desktop design programs. Backgrounds are unchanged.
fn readable_text(ctx: &egui::Context) {
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        let w = &mut s.visuals.widgets;
        w.noninteractive.fg_stroke.color = Color32::from_gray(218);
        w.inactive.fg_stroke.color = Color32::from_gray(228);
        w.hovered.fg_stroke.color = Color32::from_gray(245);
        s.visuals.weak_text_color = Some(Color32::from_gray(160));
        s.visuals.disabled_alpha = 0.6;
    });
    ctx.style_mut_of(egui::Theme::Light, |s| {
        let w = &mut s.visuals.widgets;
        w.noninteractive.fg_stroke.color = Color32::from_gray(25);
        w.inactive.fg_stroke.color = Color32::from_gray(15);
        w.hovered.fg_stroke.color = Color32::BLACK;
        s.visuals.weak_text_color = Some(Color32::from_gray(90));
        s.visuals.disabled_alpha = 0.6;
        // A deeper selection blue, so white text on it (panel headers) and selected items read well.
        s.visuals.selection.bg_fill = Color32::from_rgb(120, 180, 235);
        s.visuals.selection.stroke.color = Color32::from_rgb(0, 40, 85);
    });
}

impl EtchRayApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut prefs: ViewPrefs = cc.storage.and_then(|s| eframe::get_value(s, VIEW_KEY)).unwrap_or_default();
        prefs.migrate();
        apply_color_scheme(&cc.egui_ctx, &prefs);
        crate::diagnostics::log_renderer(cc);
        let settings: Option<LaserSettings> = cc.storage.and_then(|s| eframe::get_value(s, LASER_KEY));
        let devices: Option<DeviceStore> = cc.storage.and_then(|s| eframe::get_value(s, DEVICES_KEY));
        let laser = Laser::new(devices, settings, Device::spawn(cc.egui_ctx.clone()));
        let laser_has_machine = laser.has_machine();
        let mut doc = Document::default();
        doc.bed_size = laser.settings.bed;
        let library: Vec<Material> = match cc.storage.and_then(|s| eframe::get_value(s, MATERIAL_LIBRARY_KEY)) {
            Some(library) => library,
            None => {
                // First run after the material library was introduced: keep the older formats.
                let old = cc.storage.and_then(|s| eframe::get_value(s, MATERIAL_LIBRARY_OLD_KEY));
                let migrated = old.map(migrate_operations).unwrap_or_default();
                if migrated.is_empty() {
                    let presets: Vec<OldPreset> = cc.storage.and_then(|s| eframe::get_value(s, LIBRARY_KEY)).unwrap_or_default();
                    migrate_presets(presets)
                } else {
                    migrated
                }
            }
        };
        let library = normalize_library(library);
        if prefs.layer_material >= library.len() {
            prefs.layer_material = 0;
        }
        let mut material_tests: MaterialTestLibrary = cc.storage.and_then(|s| eframe::get_value(s, MATERIAL_TEST_LIBRARY_KEY)).unwrap_or_default();
        material_tests.normalize();
        let fonts = FontLibrary::load_system();
        let default_font = fonts.default_family();
        let check_updates = prefs.check_for_updates;
        Self {
            doc,
            history: History::default(),
            selection: BTreeSet::new(),
            canvas: Canvas::default(),
            current_layer: 0,
            file: None,
            revision: 0,
            lp2_frame_follow: None,
            cut_order_revision: None,
            issues: Vec::new(),
            issues_revision: None,
            issue_focus: None,
            saved_revision: 0,
            status: "Ready".into(),
            cursor: None,
            laser,
            keep_awake: Default::default(),
            fonts,
            library,
            material_tests,
            camera: CameraUi::new(cc.storage.and_then(|s| eframe::get_value::<CameraSettings>(s, CAMERA_KEY)).unwrap_or_default()),
            material_editor: None,
            material_name_prompt: None,
            material_name_text: String::new(),
            material_delete: None,
            lock_aspect: true,
            dialog: None,
            preview: None,
            last_text: (default_font, 10.0, false, false, TextStyle::default()),
            clipboard: Vec::new(),
            prefs,
            cuts_tab: CutsTab::Layers,
            laser_tab: LaserTab::Laser,
            show_settings: false,
            settings_tab: SettingsTab::default(),
            settings_message: None,
            show_about: false,
            // A first run has no machine yet: open Devices so the user can add theirs.
            show_devices: !laser_has_machine,
            show_rotary: false,
            show_params: false,
            constraint_errors: Vec::new(),
            art: Default::default(),
            autosaver: crate::recovery::AutoSaver::new(),
            recovery_checked: false,
            closing: false,
            remote_settings: cc.storage.and_then(|s| eframe::get_value(s, REMOTE_KEY)).unwrap_or_default(),
            mcp_settings: cc.storage.and_then(|s| eframe::get_value(s, MCP_KEY)).unwrap_or_default(),
            mcp: None,
            mcp_error: None,
            mcp_queue: Default::default(),
            mcp_confirm: None,
            mcp_log: Vec::new(),
            farm: FarmDialog::new(cc.storage.and_then(|s| eframe::get_value(s, FARM_SETTINGS_KEY)).unwrap_or_default()),
            remote: None,
            device_share: None,
            share_request: None,
            remote_error: None,
            remote_published: f64::NEG_INFINITY,
            remote_camera: f64::NEG_INFINITY,
            cut_editor: None,
            removing_layer: None,
            builder: None,
            corner_radius: 5.0,
            corner_style: er_geom::CornerStyle::Round,
            rotate_field: 0.0,
            frame_watch: Default::default(),
            window_title: String::new(),
            update_rx: if check_updates {
                let (tx, rx) = std::sync::mpsc::channel();
                let repaint = cc.egui_ctx.clone();
                std::thread::Builder::new()
                    .name("update-check".into())
                    .spawn(move || {
                        if let Some(latest) = crate::update::check() {
                            let _ = tx.send(latest);
                            repaint.request_repaint();
                        }
                    })
                    .ok();
                Some(rx)
            } else {
                None
            },
            manual_update_rx: None,
            update_dialog: None,
            pedal_mark: false,
            pedal_waiting_start: false,
            pedal_mark_running: false,
            pedal_jobs_baseline: 0,
            install_rx: None,
            install_method: None,
            pending_update: None,
            restart_after_update: false,
            queue: Default::default(),
            pixscan: Default::default(),
            printcut: Default::default(),
            uploads: Vec::new(),
            startup_file: std::env::args_os().nth(1).map(PathBuf::from).filter(|p| p.is_file()),
        }
    }

    fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    fn title(&self) -> String {
        let name = self.file.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Untitled".into());
        format!("{}{name} - EtchRay", if self.is_dirty() { "*" } else { "" })
    }

    // --- Edits. Every change to the document goes through a checkpoint first.

    pub(crate) fn checkpoint_named(&mut self, label: &str) {
        self.history.checkpoint_named(&self.doc, label);
        self.revision += 1;
    }

    /// Records one merged undo step for repeated edits (slider drags) under `key`.
    pub(crate) fn checkpoint_merged(&mut self, key: &str, now: f64) {
        self.history.checkpoint_merged(&self.doc, key, now);
        self.revision += 1;
    }

    pub(crate) fn assign_layer(&mut self, layer: usize) {
        self.current_layer = layer;
        if self.selection.is_empty() {
            return;
        }
        self.edit_named(&format!("Move to layer {}", er_doc::layer_label(layer)), |doc, sel| {
            for s in doc.shapes.iter_mut().filter(|s| sel.contains(&s.id)) {
                s.layer = layer;
            }
        });
    }

    /// The layer all the selected shapes are on, when they share one.
    fn selection_layer(&self) -> Option<usize> {
        let mut layers = self.selection.iter().filter_map(|id| self.doc.shape(*id)).map(|s| s.layer);
        let first = layers.next()?;
        layers.all(|layer| layer == first).then_some(first)
    }

    /// The right-click menu's "Move to Layer": puts the selection on another palette layer.
    fn move_to_layer_menu(&mut self, ui: &mut egui::Ui) {
        if self.selection.is_empty() {
            return;
        }
        let on = self.selection_layer();
        let mut layers = self.doc.palette_layers();
        if self.current_layer < CUT_LAYER_COUNT && !layers.contains(&self.current_layer) {
            layers.push(self.current_layer);
        }
        let order = self.doc.layer_order();
        layers.sort_by_key(|i| order.iter().position(|j| j == i).unwrap_or(usize::MAX));
        ui.menu_button("Move to Layer", |ui| {
            for &i in &layers {
                let here = on == Some(i);
                let name = self.doc.layers[i].name.clone();
                let [r, g, b] = self.doc.layers[i].rgb(i);
                ui.horizontal(|ui| {
                    let (swatch, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                    ui.painter().rect_filled(swatch, 2.0, Color32::from_rgb(r, g, b));
                    if ui.selectable_label(here, name).clicked() && !here {
                        self.assign_layer(i);
                        ui.close();
                    }
                });
            }
            ui.separator();
            let can_add = self.doc.next_free_layer().is_some();
            if ui
                .add_enabled(can_add, egui::Button::new("New layer"))
                .disabled_tip(format!("All {} layers are in use", CUT_LAYER_COUNT))
                .clicked()
            {
                self.move_selection_to_new_layer();
                ui.close();
            }
        });
    }

    fn set_selection(&mut self, sel: BTreeSet<u64>) {
        self.selection = self.doc.expand_groups(&sel);
    }

    pub(crate) fn undo(&mut self) {
        if self.history.undo(&mut self.doc) {
            self.revision += 1;
            self.prune_selection();
        }
    }

    pub(crate) fn redo(&mut self) {
        if self.history.redo(&mut self.doc) {
            self.revision += 1;
            self.prune_selection();
        }
    }

    pub(crate) fn prune_selection(&mut self) {
        let doc = &self.doc;
        self.selection.retain(|id| doc.shape(*id).is_some());
    }

    // --- Files.

    fn confirm_discard(&self) -> bool {
        !self.is_dirty()
            || rfd::MessageDialog::new()
                .set_title("EtchRay")
                .set_description("Discard unsaved changes?")
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                == rfd::MessageDialogResult::Yes
    }

    pub(crate) fn new_project(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        let bed = self.doc.bed_size;
        self.doc = Document::default();
        self.doc.bed_size = bed;
        self.after_load(None);
    }

    pub(crate) fn open(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Projects", &[PROJECT_EXTENSION, "lbrn2", "lbrn", "rld", "lp2"])
            .add_filter("EtchRay project", &[PROJECT_EXTENSION])
            .add_filter("LightBurn project", &er_io::lightburn::EXTENSIONS)
            .add_filter("RDWorks project", &er_io::rld::EXTENSIONS)
            .add_filter("LaserPecker project", &er_io::lp2::EXTENSIONS)
            .pick_file()
        else {
            return;
        };
        self.open_path(path);
    }

    /// Opens a project from File > Open Recent.
    pub(crate) fn open_recent(&mut self, path: PathBuf) {
        if !self.confirm_discard() {
            return;
        }
        if !path.exists() {
            self.prefs.recent.retain(|p| p != &path);
            return self.error(format!("{} no longer exists", path.display()));
        }
        self.open_path(path);
    }

    fn open_path(&mut self, path: PathBuf) {
        crate::recovery::remember(&mut self.prefs.recent, &path);
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if is_other_project(&ext) {
            return self.open_other_project(&path);
        }
        match Document::load(&path) {
            Ok(doc) => {
                let problems = self.fonts.add_embedded(&doc.embedded_fonts);
                if let Some(rotary) = &doc.rotary {
                    self.laser.apply_project_rotary(rotary);
                }
                self.doc = doc;
                self.after_load(Some(path));
                if !problems.is_empty() {
                    self.status += &format!(" ({})", problems.join("; "));
                }
            }
            Err(e) => self.error(format!("Could not open {}: {e}", path.display())),
        }
    }

    /// Reads another program's project (LightBurn or RDWorks), chosen by the file's extension.
    fn read_other_project(&self, ext: &str, bytes: &[u8]) -> Result<er_io::lightburn::LbProject, String> {
        er_io::read_other_project(ext, bytes, self.doc.bed_size.1, &self.fonts)
    }

    /// Opens a LightBurn or RDWorks project as a new, unsaved EtchRay document with its layer
    /// settings.
    fn open_other_project(&mut self, path: &Path) {
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let project = match std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| self.read_other_project(&ext, &b)) {
            Ok(p) => p,
            Err(e) => return self.error(format!("Could not open {}: {e}", path.display())),
        };
        let bed = self.doc.bed_size;
        self.doc = Document::default();
        self.doc.bed_size = bed;
        let mut warnings = project.warnings.clone();
        let ids = self.add_lightburn(project, true);
        // Positions are measured from the bottom of the other program's work area; if that was taller
        // than ours, slide the design on.
        if let Some(b) = self.doc.bounds_of(ids.iter().copied()) {
            let (w, h) = bed;
            let shift = |lo: f64, hi: f64, max: f64| if hi - lo > max { 0.0 } else if lo < 0.0 { -lo } else if hi > max { max - hi } else { 0.0 };
            let (dx, dy) = (shift(b.x0, b.x1, w), shift(b.y0, b.y1, h));
            if dx != 0.0 || dy != 0.0 {
                edit::move_to(&mut self.doc, &ids, Point::new(b.x0 + dx, b.y0 + dy));
                warnings.push(format!("moved {:.1} mm to fit the work area", dx.hypot(dy)));
            } else if b.width() > w || b.height() > h {
                warnings.push("the design is larger than the work area".into());
            }
        }
        // Not a EtchRay file, so Save asks where to save it, and it counts as unsaved.
        self.after_load(None);
        self.revision += 1;
        self.status = format!("Opened {}", path.display());
        if !warnings.is_empty() {
            self.status += &format!(" ({})", warnings.join("; "));
        }
    }

    /// Adds a LightBurn project's shapes. Layer settings are applied to all its layers
    /// (`all_layers`) or only to layers not yet used in this design.
    fn add_lightburn(&mut self, project: er_io::lightburn::LbProject, all_layers: bool) -> BTreeSet<u64> {
        for (index, layer) in project.layers {
            if all_layers || !self.doc.shapes.iter().any(|s| s.layer == index) {
                self.doc.layers[index] = layer;
            }
        }
        self.doc.tool_layers_off();
        let mut ids = BTreeSet::new();
        let mut groups: std::collections::BTreeMap<usize, BTreeSet<u64>> = Default::default();
        for s in project.shapes {
            let id = self.doc.add_shape(s.kind, s.transform, s.layer);
            ids.insert(id);
            if let Some(g) = s.group {
                groups.entry(g).or_default().insert(id);
            }
        }
        for members in groups.values() {
            self.doc.group(members);
        }
        ids
    }

    fn after_load(&mut self, path: Option<PathBuf>) {
        self.history.clear();
        self.selection.clear();
        self.revision += 1;
        self.saved_revision = self.revision;
        self.status = match &path {
            Some(p) => format!("Opened {}", p.display()),
            None => "New project".into(),
        };
        self.file = path;
        self.canvas.request_fit();
    }

    /// The font files needed by the document's text shapes, for embedding in a project.
    fn fonts_to_embed(&self) -> (Vec<er_doc::EmbeddedFont>, Vec<String>) {
        let mut wanted: BTreeSet<(String, bool, bool)> = BTreeSet::new();
        for s in &self.doc.shapes {
            if let ShapeKind::Text { font, bold, italic, .. } = &s.kind
                && font != er_io::single_line::FAMILY
            {
                wanted.insert((font.clone(), *bold, *italic));
            }
        }
        let mut raw: Vec<(String, Vec<u8>)> = Vec::new();
        let mut warnings = Vec::new();
        for (family, bold, italic) in wanted {
            let Some(bytes) = self.fonts.font_data(&family, bold, italic) else {
                warnings.push(format!("font \"{family}\" was not found and could not be embedded"));
                continue;
            };
            if !raw.iter().any(|(_, b)| *b == bytes) {
                raw.push((family, bytes));
            }
        }
        let fonts = raw.into_iter().map(|(family, bytes)| er_doc::EmbeddedFont::from_bytes(family, &bytes)).collect();
        (fonts, warnings)
    }

    pub(crate) fn save(&mut self, save_as: bool) {
        let path = match (&self.file, save_as) {
            (Some(p), false) => p.clone(),
            _ => {
                let Some(p) = rfd::FileDialog::new().add_filter("EtchRay project", &[PROJECT_EXTENSION]).set_file_name(format!("design.{PROJECT_EXTENSION}")).save_file() else { return };
                p
            }
        };
        match self.save_to_path(&path) {
            Ok((embedded, warnings)) => {
                self.status = format!("Saved {}", path.display());
                if embedded > 0 {
                    self.status += &format!(" ({} font file{} embedded)", embedded, if embedded == 1 { "" } else { "s" });
                }
                if !warnings.is_empty() {
                    self.status += &format!(" ({})", warnings.join("; "));
                }
            }
            Err(e) => self.error(e),
        }
    }

    /// Saves the document to `path` without a file dialog. Returns the number of embedded fonts
    /// and any font warnings. Used by Save and by the MCP server.
    pub(crate) fn save_to_path(&mut self, path: &Path) -> Result<(usize, Vec<String>), String> {
        let (mut embedded, mut warnings) = (0usize, Vec::new());
        if self.prefs.embed_fonts {
            let (fonts, problems) = self.fonts_to_embed();
            embedded = fonts.len();
            warnings = problems;
            self.doc.embedded_fonts = fonts;
        }
        self.doc.rotary = Some(self.laser.project_rotary());
        self.doc.save(path).map_err(|e| format!("Could not save {}: {e}", path.display()))?;
        self.saved_revision = self.revision;
        crate::recovery::remember(&mut self.prefs.recent, path);
        self.file = Some(path.to_path_buf());
        Ok((embedded, warnings))
    }

    /// Saves the project (asking where, the first time), then offers the saved file to a phone or tablet on
    /// the same network: the window shows a QR code to scan.
    pub(crate) fn share_to_device(&mut self) {
        self.device_share = None;
        self.save(false);
        // Cancelled, or the save failed (which has already said why).
        self.share_request = self.file.clone().filter(|_| !self.is_dirty());
    }

    /// The Share to Device window: the QR code and address, until it's closed or the time is up.
    fn share_window(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.share_request.take() {
            let started = std::fs::read(&path).map_err(|e| format!("Couldn't read {}: {e}", path.display())).and_then(|bytes| {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                crate::share::DeviceShare::start(&name, bytes, ctx.clone())
            });
            match started {
                Ok(share) => self.device_share = Some(share),
                Err(e) => self.error(e),
            }
        }
        let Some(share) = &self.device_share else { return };
        let Some(left) = share.time_left() else {
            self.device_share = None;
            self.status = "Share to Device: the file is no longer shared".into();
            return;
        };
        let mut open = true;
        let mut stop = false;
        crate::dialogs::centered(ctx, "Share to Device").open(&mut open).resizable(false).collapsible(false).show(ctx, |ui| {
            ui.set_width(300.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new(&share.name).strong());
                ui.add_space(4.0);
                share.qr_ui(ui, 260.0);
                ui.add_space(4.0);
                ui.label("Scan with a phone or tablet camera to download the project.");
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(egui::RichText::new(&share.url).small().monospace()).wrap());
            });
            ui.horizontal(|ui| {
                if ui.small_button("Copy link").clicked() {
                    ui.ctx().copy_text(share.url.clone());
                }
                let n = share.downloads();
                ui.weak(match n {
                    0 => "Not downloaded yet".to_string(),
                    1 => "Downloaded once".to_string(),
                    n => format!("Downloaded {n} times"),
                });
            });
            ui.add_space(4.0);
            ui.weak(format!(
                "The phone or tablet must be on the same network as this PC. The file stays available for {} more minute(s), or until this window is closed. If it doesn't load, allow EtchRay through the firewall on private networks.",
                left.as_secs().div_ceil(60)
            ));
            ui.add_space(4.0);
            stop = ui.button("Stop sharing").clicked();
        });
        // Repaint now and then for the countdown.
        ctx.request_repaint_after(std::time::Duration::from_secs(5));
        if !open || stop {
            self.device_share = None;
        }
    }

    pub(crate) fn import(&mut self) {
        let mut all: Vec<&str> = vec![PROJECT_EXTENSION];
        all.extend(er_io::VECTOR_EXTENSIONS);
        all.extend(er_io::TOOLPATH_EXTENSIONS);
        all.extend(er_io::lightburn::EXTENSIONS);
        all.extend(er_io::rld::EXTENSIONS);
        all.extend(er_io::lp2::EXTENSIONS);
        all.extend(er_io::IMAGE_EXTENSIONS);
        let Some(paths) = rfd::FileDialog::new()
            .add_filter("All supported", &all)
            .add_filter("EtchRay project", &[PROJECT_EXTENSION])
            .add_filter("Vector (SVG, DXF, PDF, AI, EPS, EMF, WMF)", &er_io::VECTOR_EXTENSIONS)
            .add_filter("G-code, HPGL, Ruida job", &er_io::TOOLPATH_EXTENSIONS)
            .add_filter("LightBurn project", &er_io::lightburn::EXTENSIONS)
            .add_filter("RDWorks project", &er_io::rld::EXTENSIONS)
            .add_filter("LaserPecker project", &er_io::lp2::EXTENSIONS)
            .add_filter("Images", &er_io::IMAGE_EXTENSIONS)
            .pick_files()
        else {
            return;
        };
        for path in paths {
            if let Err(e) = self.import_file(&path) {
                self.error(format!("Could not import {}: {e}", path.display()));
            }
        }
    }

    pub(crate) fn import_file(&mut self, path: &Path) -> Result<(), String> {
        let mut bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if er_io::psd::EXTENSIONS.contains(&ext.as_str()) {
            // A Photoshop file comes in as its merged picture.
            bytes = er_io::psd::to_png(&bytes)?;
        }
        if er_io::IMAGE_EXTENSIONS.contains(&ext.as_str()) {
            // Asks how the picture will be used first (see `upload.rs`).
            let size = self.picture_size(&bytes)?;
            self.uploads.push(crate::upload::Upload::new(name, bytes, size));
            return Ok(());
        }
        if ext == PROJECT_EXTENSION {
            let text = std::str::from_utf8(&bytes).map_err(|_| "not a EtchRay project".to_string())?;
            let other = Document::from_json(text).map_err(|e| e.to_string())?;
            if other.shapes.is_empty() {
                return Err("the project is empty".into());
            }
            let font_problems = self.fonts.add_embedded(&other.embedded_fonts);
            self.checkpoint_named(&format!("Import {name}"));
            let ids = edit::merge_project(&mut self.doc, &other);
            self.place_on_bed(&ids);
            self.status = format!("Imported {} shape(s) from {name}", ids.len());
            if !font_problems.is_empty() {
                self.status += &format!(" ({})", font_problems.join("; "));
            }
            self.selection = ids;
            return Ok(());
        }
        if is_other_project(&ext) {
            let project = self.read_other_project(&ext, &bytes)?;
            if project.shapes.is_empty() {
                return Err("no shapes found".into());
            }
            self.checkpoint_named(&format!("Import {name}"));
            let warnings = project.warnings.clone();
            let ids = self.add_lightburn(project, false);
            self.place_on_bed(&ids);
            self.selection = ids;
            self.status = format!("Imported {name}");
            if !warnings.is_empty() {
                self.status += &format!(" ({})", warnings.join("; "));
            }
            return Ok(());
        }
        let result = match ext.as_str() {
            "svg" => er_io::svg::import(&bytes, self.fonts.database())?,
            "dxf" => er_io::dxf_import::import(&bytes)?,
            // An .ai is PDF inside (Illustrator 9 on), or PostScript (the legacy format).
            "pdf" | "ai" => match er_io::pdf_import::import(&bytes) {
                Err(_) if bytes.starts_with(b"%!") => er_io::eps::import(&bytes)?,
                r => r?,
            },
            "eps" | "ps" => er_io::eps::import(&bytes)?,
            "emf" | "wmf" => er_io::metafile::import(&bytes)?,
            "gcode" | "nc" | "gc" => er_io::gcode_import::import(&bytes)?,
            "hpgl" | "plt" => er_io::hpgl_import::import(&bytes)?,
            "rd" => self.import_ruida_file(&bytes)?,
            _ => return Err(format!("unsupported file type .{ext}")),
        };
        if result.shapes.is_empty() {
            return Err("no shapes found".into());
        }
        // Formats whose colours (or pens / power levels / layers) say which layer a line is on.
        let use_colors = matches!(ext.as_str(), "svg" | "pdf" | "ai" | "eps" | "ps" | "emf" | "wmf" | "gcode" | "nc" | "gc" | "hpgl" | "plt" | "rd");
        self.checkpoint_named(&format!("Import {name}"));
        let mut ids = BTreeSet::new();
        for s in result.shapes {
            let layer = if use_colors { s.color.map(er_io::nearest_layer).unwrap_or(self.current_layer) } else { self.current_layer };
            ids.insert(self.doc.add_shape(ShapeKind::Path(s.path), Affine::IDENTITY, layer));
        }
        self.doc.group(&ids);
        self.place_on_bed(&ids);
        self.selection = ids;
        self.status = format!("Imported {name}");
        if !result.warnings.is_empty() {
            self.status += &format!(" ({})", result.warnings.join("; "));
        }
        Ok(())
    }

    /// Keeps imported shapes where they are if they fit on the bed; otherwise centres them.
    /// A Ruida job file as vectors: machine positions are turned back into bed positions with this
    /// machine's origin corner, so a file made for it lands where it would burn.
    fn import_ruida_file(&self, bytes: &[u8]) -> Result<er_io::ImportResult, String> {
        let layers = er_ruida::rd_file::read(bytes)?;
        let cfg = self.laser.machine(self.doc.bed_size);
        let mut result = er_io::ImportResult::default();
        for l in layers {
            for path in l.paths {
                let pts: Vec<Point> = path.iter().map(|&(x, y)| cfg.to_design((x as f64 / 1000.0, y as f64 / 1000.0))).collect();
                let closed = pts.len() > 2 && pts.first().zip(pts.last()).is_some_and(|(a, b)| a.distance(*b) < 1e-6);
                let pts = if closed { &pts[..pts.len() - 1] } else { &pts[..] };
                result.shapes.push(er_io::Imported { path: er_geom::polyline_path(pts, closed), color: l.color });
            }
        }
        Ok(result)
    }

    pub(crate) fn place_on_bed(&mut self, ids: &BTreeSet<u64>) {
        let Some(b) = self.doc.bounds_of(ids.iter().copied()) else { return };
        let (w, h) = self.doc.bed_size;
        if b.x0 < 0.0 || b.y0 < 0.0 || b.x1 > w || b.y1 > h {
            let to = Point::new((w - b.width()) / 2.0, (h - b.height()) / 2.0);
            edit::move_to(&mut self.doc, ids, to);
        }
        // Show what was just imported: the Preview fits the job, and so should the canvas, or a
        // large import can look partly missing at the edge of the current view.
        if let Some(imported) = self.doc.bounds_of(ids.iter().copied()) {
            self.canvas.zoom_to(imported.inflate(10.0, 10.0));
        }
    }

    /// The size (mm) a picture is placed at: 150 DPI, at most 200 mm on its long side, and
    /// shrunk to fit 90 % of the bed if needed.
    fn picture_size(&self, bytes: &[u8]) -> Result<(f64, f64), String> {
        let (pw, ph) = er_io::image_dimensions(bytes).ok_or("not a readable image")?;
        let (bw, bh) = self.doc.bed_size;
        let (w, h) = (pw as f64 * 25.4 / 150.0, ph as f64 * 25.4 / 150.0);
        let fit = (200.0 / w.max(h)).min(bw * 0.9 / w).min(bh * 0.9 / h).min(1.0);
        Ok((w * fit, h * fit))
    }

    /// The layer a picture goes on: the current one if it engraves images, else one that already
    /// does, else the first unused layer (set up for images).
    fn image_layer(&mut self) -> usize {
        let used = self.doc.used_layers();
        let layer = if self.doc.layers[self.current_layer].mode == LayerMode::Image {
            self.current_layer
        } else {
            (0..CUT_LAYER_COUNT).find(|i| self.doc.layers[*i].mode == LayerMode::Image && used.contains(i)).or_else(|| self.doc.spare_layer()).unwrap_or(self.current_layer)
        };
        if self.doc.layers[layer].mode != LayerMode::Image {
            let l = &mut self.doc.layers[layer];
            l.mode = LayerMode::Image;
            l.interval = 0.1;
            l.speed = 200.0;
        }
        layer
    }

    /// Adds an imported picture as chosen in the import window, in the middle of the bed: the
    /// picture, the picture with a cut line round it (grouped), or just the cut line.
    fn place_upload(&mut self, u: crate::upload::Upload) {
        use crate::upload::UseAs;
        let (w, h) = u.size;
        // Top-left 10 mm in from the bed's top-left corner.
        let corner = er_geom::Vec2::new(10.0, 10.0);
        self.checkpoint_named(&format!("Import {}", u.name));
        let mut ids = BTreeSet::new();
        let mut layers = Vec::new();
        if u.use_as == UseAs::Engrave || u.use_as == UseAs::EngraveAndCut || (u.use_as == UseAs::Trace && u.keep_picture) {
            let layer = self.image_layer();
            ids.insert(self.doc.add_shape(ShapeKind::image(&u.png, w, h), Affine::translate(corner + er_geom::Vec2::new(w / 2.0, h / 2.0)), layer));
            layers.push(layer);
        }
        if u.use_as != UseAs::Engrave && !u.outline.elements().is_empty() {
            let layer = if self.doc.layers[self.current_layer].mode == LayerMode::Line { self.current_layer } else { self.spare_layer(LayerMode::Line, "Cut") };
            let at = Affine::translate(corner);
            ids.insert(self.doc.add_shape(ShapeKind::Path(at * u.outline), Affine::IDENTITY, layer));
            layers.push(layer);
        }
        if ids.len() > 1 {
            self.doc.group(&ids);
        }
        let on: Vec<String> = layers.iter().map(|l| er_doc::layer_label(*l)).collect();
        self.status = match u.use_as {
            UseAs::Engrave => format!("Imported {} ({w:.1} × {h:.1} mm) on layer {}", u.name, on.join("")),
            UseAs::EngraveAndCut => format!("Imported {}: the picture on layer {}, the cut line round it on layer {}", u.name, on[0], on.get(1).cloned().unwrap_or_default()),
            UseAs::Cut => format!("Imported the outline of {} on layer {}", u.name, on.join("")),
            UseAs::Trace => format!("Traced {} into cut lines on layer {}", u.name, on.last().cloned().unwrap_or_default()),
        };
        self.selection = ids;
    }

    pub(crate) fn export_svg(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("SVG", &["svg"]).set_file_name("design.svg").save_file() else { return };
        match std::fs::write(&path, er_io::svg::export(&self.doc)) {
            Ok(()) => self.status = format!("Exported {}", path.display()),
            Err(e) => self.error(format!("Could not write {}: {e}", path.display())),
        }
    }

    /// Writes the current job as G-code for the selected dialect.
    pub(crate) fn save_gcode(&mut self) {
        let text = match self.design_job().and_then(|job| self.laser.gcode(&job, self.doc.bed_size)) {
            Ok(t) => t,
            Err(e) => return self.error(e),
        };
        let Some(path) = rfd::FileDialog::new().add_filter("G-code", &["gcode", "nc", "gc"]).set_file_name("job.gcode").save_file() else { return };
        match std::fs::write(&path, text) {
            Ok(()) => self.status = format!("Saved {}", path.display()),
            Err(e) => self.error(format!("Could not write {}: {e}", path.display())),
        }
    }

    /// A dimension from `a` to `b` on tool layer Tool1 (never cut): the line with arrowheads and end
    /// ticks, and the length as text beside it, grouped.
    fn add_dimension(&mut self, a: Point, b: Point) {
        let d = b - a;
        let len = d.hypot();
        if len < 1e-6 {
            return;
        }
        let dir = d / len;
        let n = Vec2::new(-dir.y, dir.x);
        let mut path = er_geom::BezPath::new();
        path.move_to(a);
        path.line_to(b);
        let arrow = 2.0f64.min(len / 4.0);
        for (tip, back) in [(a, dir), (b, -dir)] {
            path.move_to(tip + back * arrow + n * arrow * 0.4);
            path.line_to(tip);
            path.line_to(tip + back * arrow - n * arrow * 0.4);
            path.move_to(tip + n * 2.0);
            path.line_to(tip - n * 2.0);
        }
        let layer = er_doc::CUT_LAYER_COUNT; // Tool1
        self.checkpoint_named("Dimension");
        let mut ids = BTreeSet::from([self.doc.add_shape(ShapeKind::Path(path), Affine::IDENTITY, layer)]);
        let label = self.prefs.units.format(len);
        let font = self.last_text.0.clone();
        let style = TextStyle::default();
        if let Some(outline) = self.fonts.outline(&label, &font, 3.0, false, false, &style) {
            // Beside the middle of the line, upright as far as possible.
            let mut angle = dir.atan2();
            if angle > std::f64::consts::FRAC_PI_2 || angle <= -std::f64::consts::FRAC_PI_2 {
                angle += std::f64::consts::PI;
            }
            let side = Vec2::new(angle.sin(), -angle.cos()); // "up" for the text
            let at = a.midpoint(b) + side * 3.5;
            let kind = ShapeKind::Text { text: label.clone(), font, height: 3.0, bold: false, italic: false, style, outline };
            ids.insert(self.doc.add_shape(kind, Affine::translate(at.to_vec2()) * Affine::rotate(angle), layer));
        }
        self.doc.group(&ids);
        self.selection = ids;
        self.status = format!("Dimension {label} (on tool layer Tool1, never cut)");
    }
    /// Closes EtchRay so a staged update helper can finish installing it; false if the user
    /// cancelled the unsaved-changes prompt.
    fn close_for_update_restart(&mut self, ctx: &egui::Context) -> bool {
        if !self.confirm_close() {
            return false;
        }
        self.restart_after_update = true;
        self.closing = true;
        self.autosaver.clear();
        self.update_dialog = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        true
    }

    /// Asks about unsaved work before closing or restarting; true when it is safe to go.
    fn confirm_close(&mut self) -> bool {
        if !self.is_dirty() {
            return true;
        }
        let name = self.file.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "this design".into());
        let answer = rfd::MessageDialog::new()
            .set_title("EtchRay")
            .set_description(format!("Save changes to {name} before closing?"))
            .set_buttons(rfd::MessageButtons::YesNoCancel)
            .show();
        match answer {
            rfd::MessageDialogResult::Yes => {
                self.save(false);
                !self.is_dirty()
            }
            rfd::MessageDialogResult::No => true,
            _ => false,
        }
    }

    /// Offers to restore a backup left by a crash (once, at startup), backs up unsaved changes
    /// every minute, and asks about unsaved changes when the window is closed.
    fn crash_safety(&mut self, ctx: &egui::Context) {
        if !self.recovery_checked {
            self.recovery_checked = true;
            if let Some((backup, info)) = self.autosaver.pending() {
                let from = info.file.as_ref().and_then(|f| f.file_name()).map(|n| format!(" (\"{}\")", n.to_string_lossy())).unwrap_or_default();
                let restore = rfd::MessageDialog::new()
                    .set_title("Restore your work?")
                    .set_description(format!("EtchRay didn't close properly last time. Restore the design you were working on{from}, backed up {}?", info.age()))
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show()
                    == rfd::MessageDialogResult::Yes;
                match restore.then(|| Document::load(&backup)) {
                    Some(Ok(doc)) => {
                        let font_problems = self.fonts.add_embedded(&doc.embedded_fonts);
                        if let Some(rotary) = &doc.rotary {
                            self.laser.apply_project_rotary(rotary);
                        }
                        self.doc = doc;
                        self.after_load(info.file.clone());
                        // Restored changes aren't saved yet.
                        self.revision += 1;
                        self.status = format!("Restored your design from {}. Save it to keep it.", info.age());
                        if !font_problems.is_empty() {
                            self.status += &format!(" ({})", font_problems.join("; "));
                        }
                    }
                    Some(Err(e)) => {
                        self.error(format!("The backup couldn't be read: {e}"));
                        self.autosaver.clear();
                    }
                    None => self.autosaver.clear(),
                }
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            if self.is_dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                if self.confirm_close() {
                    self.closing = true;
                    self.autosaver.clear();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            } else {
                self.closing = true;
                self.autosaver.clear();
            }
        }
        self.doc.rotary = Some(self.laser.project_rotary());
        // Once the window is closing, never start another backup: clear() may just have removed
        // the recovery file, and ticking a dirty document here would write a fresh one, making
        // the next start wrongly report that EtchRay didn't close properly.
        if !self.closing {
            self.autosaver.tick(&self.doc, self.revision, self.is_dirty(), self.file.as_deref());
        }
    }
    /// Opens a live warp or simplify on the selected vector shapes (one undo step).
    pub(crate) fn open_shape_edit(&mut self, edit: crate::dialogs::ShapeEdit) {
        let originals: Vec<er_doc::Shape> = self
            .doc
            .shapes
            .iter()
            .filter(|s| self.selection.contains(&s.id) && !s.locked && !matches!(s.kind, ShapeKind::Image { .. }))
            .cloned()
            .collect();
        if originals.is_empty() {
            return self.status = "Select shapes to change (images can't be warped)".into();
        }
        self.checkpoint_named(match edit {
            crate::dialogs::ShapeEdit::Warp { .. } => "Warp",
            crate::dialogs::ShapeEdit::Simplify { .. } => "Simplify",
        });
        self.dialog = Some(Dialog::ShapeEdit(crate::dialogs::ShapeEditDialog::new(edit, originals)));
    }

    /// With exactly one text and one vector shape selected: (text id, guide shape id).
    pub(crate) fn text_and_guide(&self) -> Option<(u64, u64)> {
        if self.selection.len() != 2 {
            return None;
        }
        let shapes: Vec<&er_doc::Shape> = self.selection.iter().filter_map(|id| self.doc.shape(*id)).collect();
        let text = shapes.iter().find(|s| matches!(s.kind, ShapeKind::Text { .. }))?;
        let guide = shapes.iter().find(|s| s.id != text.id && matches!(s.kind, ShapeKind::Rect { .. } | ShapeKind::Ellipse { .. } | ShapeKind::Polygon { .. } | ShapeKind::Star { .. } | ShapeKind::Path(_)))?;
        Some((text.id, guide.id))
    }

    /// Lays the selected text along the selected shape. The shape stays (move it to a tool layer to
    /// keep it as a guide only); the text keeps its own copy of the path.
    pub(crate) fn text_on_path(&mut self) {
        let Some((text_id, guide_id)) = self.text_and_guide() else { return };
        let (Some(text), Some(guide)) = (self.doc.shape(text_id).cloned(), self.doc.shape(guide_id)) else { return };
        let ShapeKind::Text { text: content, font, height, bold, italic, style, .. } = &text.kind else { return };
        // The guide in the text's own coordinates, so moving the text later moves both together.
        let local = text.transform.inverse() * guide.world_path();
        let length: f64 = er_geom::flatten(&local, 0.05).first().map(|l| l.points.windows(2).map(|w| w[0].distance(w[1])).sum()).unwrap_or(0.0);
        let closed = guide.is_closed();
        // Centred text sits in the middle of an open path, or at the start of a closed one.
        let offset = if closed || style.align != er_doc::TextAlign::Center { 0.0 } else { length / 2.0 };
        let style = er_doc::TextStyle { curve: Some(er_doc::TextCurve::Path { path: local, offset, flip: false }), ..style.clone() };
        let Some(outline) = self.fonts.outline(content, font, *height, *bold, *italic, &style) else {
            return self.error(format!("Font \"{font}\" can't render this text"));
        };
        self.checkpoint_named("Text on path");
        if let Some(s) = self.doc.shape_mut(text_id) {
            s.kind = ShapeKind::Text { text: content.clone(), font: font.clone(), height: *height, bold: *bold, italic: *italic, style, outline };
        }
        self.selection = BTreeSet::from([text_id]);
        self.status = "Text placed on the path. Double-click it to change the position or flip it.".into();
    }
    /// Writes the visible vector shapes as a DXF (mm, one DXF layer per EtchRay layer).
    pub(crate) fn export_dxf(&mut self) {
        let (bytes, notes) = match er_io::dxf_export::export(&self.doc) {
            Ok(r) => r,
            Err(e) => return self.error(format!("Could not make the DXF: {e}")),
        };
        let Some(path) = rfd::FileDialog::new().add_filter("DXF", &["dxf"]).set_file_name("design.dxf").save_file() else { return };
        match std::fs::write(&path, bytes) {
            Ok(()) => {
                self.status = format!("Exported {}", path.display());
                if !notes.is_empty() {
                    self.status += &format!(" ({})", notes.join("; "));
                }
            }
            Err(e) => self.error(format!("Could not write {}: {e}", path.display())),
        }
    }

    /// Opens the Send to Farm window with a snapshot of the current design.
    fn open_farm(&mut self) {
        let doc = match self.evaluated_doc() {
            Ok(doc) => doc,
            Err(error) => {
                self.error(format!("Cannot send to the farm: {error}"));
                return;
            }
        };
        let name = self
            .file
            .as_ref()
            .and_then(|path| path.file_stem())
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Design".into());
        match doc.to_json() {
            Ok(json) => self.farm.open(name, json),
            Err(error) => self.error(format!("Cannot send to the farm: {error}")),
        }
    }

    pub(crate) fn error(&mut self, message: String) {
        rfd::MessageDialog::new().set_title("EtchRay").set_level(rfd::MessageLevel::Error).set_description(&message).show();
        self.status = message;
    }

    // --- Text and barcodes.

    /// Opens the text dialog (or the barcode dialog, for a barcode shape).
    pub(crate) fn open_text_dialog(&mut self, target: Option<u64>, at: Point) {
        let d = match target.and_then(|id| self.doc.shape(id)).map(|s| &s.kind) {
            Some(ShapeKind::Text { text, font, height, bold, italic, style, .. }) => TextDialog::new(target, at, text.clone(), font.clone(), *height, *bold, *italic, style.clone()),
            Some(ShapeKind::Barcode { symbology, content, size, .. }) => {
                self.dialog = Some(Dialog::Barcode(BarcodeDialog { target, at, symbology: *symbology, content: content.clone(), size: *size }));
                return;
            }
            _ => {
                let (font, height, bold, italic, style) = self.last_text.clone();
                TextDialog::new(None, at, String::new(), font, height, bold, italic, style)
            }
        };
        self.dialog = Some(Dialog::Text(d));
    }

    fn apply_barcode(&mut self, d: &BarcodeDialog) {
        let outline = match er_io::barcode::outline(d.symbology, &d.content, d.size) {
            Ok(o) => o,
            Err(e) => return self.error(e),
        };
        let kind = ShapeKind::Barcode { symbology: d.symbology, content: d.content.clone(), size: d.size, outline };
        self.checkpoint_named(if d.target.is_some() { "Edit barcode" } else { "Add barcode" });
        match d.target.and_then(|id| self.doc.shape_mut(id)) {
            Some(shape) => shape.kind = kind,
            None => {
                // Barcodes need to be filled to be readable: use a Fill layer if the current one isn't.
                let layer = self.current_layer;
                if self.doc.layers[layer].mode == LayerMode::Line && !self.doc.used_layers().contains(&layer) {
                    self.doc.layers[layer].mode = LayerMode::Fill;
                }
                let id = self.doc.add_shape(kind, Affine::translate(d.at.to_vec2()), layer);
                self.selection = BTreeSet::from([id]);
            }
        }
    }

    /// A copy of the document with variable-text fields filled in (text and barcodes regenerated).
    fn evaluated_doc(&self) -> Result<Document, String> {
        self.evaluate(&self.doc)
    }

    /// `doc` with its variable text and barcodes filled in (serial numbers, CSV rows, dates).
    pub(crate) fn evaluate(&self, doc: &Document) -> Result<Document, String> {
        let clock = clock();
        let vars = &doc.variables;
        let mut doc = doc.clone();
        for s in &mut doc.shapes {
            match &mut s.kind {
                ShapeKind::Text { text, font, height, bold, italic, style, outline } if er_doc::vars::has_fields(text) => {
                    let value = vars.evaluate(text, &clock);
                    *outline = self.fonts.outline(&value, font, *height, *bold, *italic, style).ok_or_else(|| format!("Could not render \"{value}\" with font \"{font}\""))?;
                }
                ShapeKind::Barcode { symbology, content, size, outline } if er_doc::vars::has_fields(content) => {
                    *outline = er_io::barcode::outline(*symbology, &vars.evaluate(content, &clock), *size)?;
                }
                _ => {}
            }
        }
        Ok(doc)
    }

    fn apply_text(&mut self, d: &TextDialog) {
        let Some(outline) = self.fonts.outline(&d.text, &d.font, d.height, d.bold, d.italic, &d.style) else {
            self.error(format!("Could not render the text with font \"{}\"", d.font));
            return;
        };
        self.last_text = (d.font.clone(), d.height, d.bold, d.italic, er_doc::TextStyle { curve: None, ..d.style.clone() });
        // New straight text goes with its alignment point (e.g. top-left) where it was clicked.
        let placed = match (&d.style.curve, er_geom::bounds(&outline)) {
            (None, Some(b)) => d.at - d.style.anchor(b).to_vec2(),
            _ => d.at,
        };
        let kind = ShapeKind::Text { text: d.text.clone(), font: d.font.clone(), height: d.height, bold: d.bold, italic: d.italic, style: d.style.clone(), outline };
        self.checkpoint_named(if d.target.is_some() { "Edit text" } else { "Add text" });
        match d.target.filter(|id| self.doc.shape(*id).is_some()) {
            // Edited text keeps its alignment point where it was.
            Some(id) => {
                edit::replace_text(&mut self.doc, id, kind);
            }
            None => {
                let id = self.doc.add_shape(kind, Affine::translate(placed.to_vec2()), self.current_layer);
                self.selection = BTreeSet::from([id]);
            }
        }
    }

    // --- Jobs.

    pub(crate) fn design_job(&self) -> Result<er_job::Job, String> {
        let only = self.laser.settings.cut_selected.then_some(&self.selection);
        if only.is_some_and(|s| s.is_empty()) {
            return Err("\"Cut selected only\" is on, but nothing is selected.".into());
        }
        let mut job = er_job::build(&self.evaluated_doc()?, only, self.laser.build_options());
        self.cap_job_speed(&mut job);
        // Anything outside the work area (including overscan) is ignored: clip the paths to the
        // area so only what actually lands on the machine is simulated and sent.
        let (w, h) = self.laser.rotary_workarea().unwrap_or_else(|| self.laser.machine(self.doc.bed_size).bed);
        job = job.clipped_to(er_geom::Rect::new(0.0, 0.0, w, h));
        Ok(job)
    }

    /// Keeps every layer at or below the fastest speed the machine reports.
    /// TODO(ux): say so (and let the user choose) instead of quietly lowering a layer's speed;
    /// the controls already stop speeds being set higher, this covers values set before connecting.
    fn cap_job_speed(&self, job: &mut er_job::Job) {
        let Some(max) = self.laser.max_speed() else { return };
        for layer in &mut job.layers {
            layer.settings.speed = layer.settings.speed.min(max);
        }
    }

    /// Outlines items found by the camera as rectangles on tool layer Tool1 (jig slots), selected.
    fn add_slots(&mut self, items: &[er_geom::fit::OrientedRect]) {
        if items.is_empty() {
            self.status = "No items found. Try a lower contrast setting, or a background that differs more from the items.".into();
            return;
        }
        self.checkpoint_named("Detect items");
        let t1 = er_doc::CUT_LAYER_COUNT;
        self.doc.layers[t1].visible = true;
        self.selection = items
            .iter()
            .map(|r| self.doc.add_shape(ShapeKind::Rect { width: r.width, height: r.height, corner_radius: 0.0 }, r.placement(), t1))
            .collect();
        self.status = format!("Found {} item(s), outlined on Tool1. Add your design to the selection, then Arrange > Place on Each Slot.", items.len());
    }

    /// Eraser tool: rubs out the brushed parts of images (the selected images, or else any visible,
    /// unlocked image the brush touches).
    fn erase_images(&mut self, points: &[Point], radius: f64) {
        let Some(reach) = points.iter().map(|p| er_geom::Rect::from_center_size(*p, (2.0 * radius, 2.0 * radius))).reduce(|a, b| a.union(b)) else { return };
        let selected_images: Vec<u64> = self.selection.iter().copied().filter(|id| matches!(self.doc.shape(*id).map(|s| &s.kind), Some(ShapeKind::Image { .. }))).collect();
        let targets: Vec<u64> = self
            .doc
            .shapes
            .iter()
            .filter(|s| matches!(s.kind, ShapeKind::Image { .. }) && !s.locked && self.doc.layers[s.layer].visible)
            .filter(|s| selected_images.is_empty() || selected_images.contains(&s.id))
            .filter(|s| s.bounds().is_some_and(|b| b.intersect(reach).area() > 0.0))
            .map(|s| s.id)
            .collect();
        let mut first = true;
        for id in targets {
            let Some(shape) = self.doc.shape(id) else { continue };
            let ShapeKind::Image { width, height, .. } = shape.kind else { continue };
            let Some(bytes) = shape.image_bytes() else { continue };
            // Brush points in the picture's own millimetres from its top-left corner.
            let inverse = shape.transform.inverse();
            let local: Vec<(f64, f64)> = points.iter().map(|p| inverse * *p).map(|q| (q.x + width / 2.0, q.y + height / 2.0)).collect();
            let scale = shape.transform.determinant().abs().sqrt().max(1e-9);
            if let Ok(png) = er_raster::erase(&bytes, &local, radius / scale, width, height) {
                if first {
                    self.checkpoint_named("Erase");
                    first = false;
                }
                let fresh = ShapeKind::image(&png, width, height);
                if let (Some(s), ShapeKind::Image { data, .. }) = (self.doc.shape_mut(id), fresh)
                    && let ShapeKind::Image { data: old, .. } = &mut s.kind
                {
                    *old = data;
                }
            }
        }
    }

    /// Eraser tool by colour: clears the area of colour clicked in the topmost image under the
    /// pointer (a selected one if any is there).
    fn erase_colour(&mut self, at: Point) {
        let selected = |id: u64| self.selection.contains(&id);
        let mut under: Vec<&er_doc::Shape> = self
            .doc
            .shapes
            .iter()
            .filter(|s| matches!(s.kind, ShapeKind::Image { .. }) && !s.locked && self.doc.layers[s.layer].visible && s.bounds().is_some_and(|b| b.contains(at)))
            .collect();
        // Topmost last; a selected image wins.
        under.sort_by_key(|s| selected(s.id));
        let Some(shape) = under.last() else {
            self.status = "Click on a picture to clear a colour from it".into();
            return;
        };
        let ShapeKind::Image { width, height, .. } = shape.kind else { return };
        let Some(bytes) = shape.image_bytes() else { return };
        let local = shape.transform.inverse() * at;
        let (id, c) = (shape.id, &self.canvas);
        match er_raster::erase_colour(&bytes, (local.x + width / 2.0, local.y + height / 2.0), width, height, c.eraser_tolerance, c.eraser_everywhere) {
            Ok(png) => {
                self.checkpoint_named("Erase colour");
                if let (Some(s), ShapeKind::Image { data, .. }) = (self.doc.shape_mut(id), ShapeKind::image(&png, width, height))
                    && let ShapeKind::Image { data: old, .. } = &mut s.kind
                {
                    *old = data;
                }
                self.status = "Cleared".into();
            }
            Err(e) => self.status = format!("Nothing cleared: {e}"),
        }
    }

    pub(crate) fn open_sections(&mut self) {
        match self.design_job() {
            Ok(job) if job.is_empty() => self.error("There is nothing to burn.".to_string()),
            Ok(job) => self.dialog = Some(Dialog::Sections(crate::dialogs::SectionsDialog::new(job, self.doc.bed_size.1))),
            Err(e) => self.error(e),
        }
    }

    /// The production queue: follows the running piece, and handles the window's buttons.
    fn queue_tick(&mut self, ctx: &egui::Context) {
        let device = &self.laser.device;
        self.queue.track(device.jobs_completed, device.job_running());
        let Some(action) = self.queue.ui(ctx, device.connected) else { return };
        use crate::queue::QueueAction;
        match action {
            QueueAction::AddCurrent => {
                let name = self.file.as_ref().and_then(|p| p.file_stem()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| format!("Design {}", self.queue.items.len() + 1));
                self.queue.add(name, self.doc.clone());
            }
            QueueAction::AddFiles => {
                let Some(paths) = rfd::FileDialog::new().add_filter("EtchRay project", &[PROJECT_EXTENSION]).pick_files() else { return };
                for path in paths {
                    match Document::load(&path) {
                        Ok(doc) => self.queue.add(path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), doc),
                        Err(e) => self.error(format!("Could not add {}: {e}", path.display())),
                    }
                }
            }
            QueueAction::Run(i) | QueueAction::Frame(i) => {
                let bed = self.doc.bed_size;
                let item = &self.queue.items[i];
                let base_title = format!("Burn {} (copy {} of {})?\n\nLoad the material first.", item.name, item.done + 1, item.copies);
                let title = if let QueueAction::Run(_) = &action {
                    match Self::outline_warning_summary(&er_doc::outline::issues(&item.doc)) {
                        Some(warnings) => format!("{warnings}\n\nDo you want to continue?\n\n{base_title}"),
                        None => base_title,
                    }
                } else {
                    base_title
                };
                let job = match self.evaluate(&item.doc) {
                    Ok(doc) => {
                        let mut job = er_job::build(&doc, None, self.laser.build_options());
                        self.cap_job_speed(&mut job);
                        job
                    }
                    Err(e) => return self.error(e),
                };
                if job.is_empty() {
                    return self.error(format!("There is nothing to burn in {}.", item.name));
                }
                let result = if let QueueAction::Frame(_) = action {
                    self.laser.frame(&job, bed).map(|()| self.status = "Framing (laser off)".into())
                } else {
                    let completed = self.laser.device.jobs_completed;
                    self.laser.start(&job, bed, &title).map(|sent| {
                        if sent {
                            self.queue.started(i, completed);
                            // Serial numbers and CSV rows move on for each piece.
                            let doc = &mut self.queue.items[i].doc;
                            if doc.variables.auto_advance {
                                doc.variables.advance();
                            }
                        }
                    })
                };
                if let Err(e) = result {
                    self.error(e);
                }
            }
        }
    }

    /// Adds a PixScan photo at true size, top-left 10 mm in from the bed's corner, on an image
    /// layer that isn't burned: it's for placing designs on, or tracing.
    fn add_pixscan(&mut self, p: crate::pixscan::Placed) {
        self.checkpoint_named("PixScan photo");
        let layer = self.spare_layer(LayerMode::Image, "PixScan photo");
        self.doc.layers[layer].output = false;
        let at = Affine::translate((10.0 + p.width / 2.0, 10.0 + p.height / 2.0));
        let id = self.doc.add_shape(ShapeKind::image(&p.png, p.width, p.height), at, layer);
        self.selection = BTreeSet::from([id]);
        self.status = format!("Photo placed at true size ({:.0} × {:.0} mm) on layer {}, which isn't burned. Place your design on it, or trace it.", p.width, p.height, er_doc::layer_label(layer));
    }

    /// Applies an action from the Print and Cut window to the document or the head.
    fn printcut_action(&mut self, action: crate::printcut::PrintCutAction) {
        use crate::printcut::PrintCutAction;
        match action {
            PrintCutAction::PlaceMarks { places, size } => {
                if self.doc.shapes.iter().any(|s| s.registration.is_some())
                    && rfd::MessageDialog::new()
                        .set_title("Replace registration marks?")
                        .set_description("The existing registration marks will be replaced.")
                        .set_buttons(rfd::MessageButtons::OkCancel)
                        .show() != rfd::MessageDialogResult::Ok
                {
                    return;
                }
                self.checkpoint_named("Place registration marks");
                self.doc.shapes.retain(|s| s.registration.is_none());
                // Tool layers are printed/exported but never sent to the laser; the mark flag also
                // keeps them out of the job if they are ever moved to a cutting layer.
                let layer = CUT_LAYER_COUNT + 1;
                self.doc.layers[layer].visible = true;
                let mut ids = BTreeSet::new();
                for (i, p) in places.into_iter().enumerate() {
                    let id = self.doc.add_shape(ShapeKind::Path(er_geom::printcut::mark_path(size)), Affine::translate(p.to_vec2()), layer);
                    if let Some(s) = self.doc.shape_mut(id) {
                        s.registration = Some(i as u32 + 1);
                    }
                    ids.insert(id);
                }
                self.selection = ids;
                self.revision += 1;
                self.status = "Placed 3 registration marks on Tool2. Print/export the design at 100%, then measure the marks in Print and Cut.".into();
            }
            PrintCutAction::RemoveMarks => {
                self.checkpoint_named("Remove registration marks");
                let marks: Vec<u64> = self.doc.shapes.iter().filter(|s| s.registration.is_some()).map(|s| s.id).collect();
                self.doc.remove_where(|id| marks.contains(&id));
                self.prune_selection();
                self.revision += 1;
                self.status = "Removed registration marks".into();
            }
            PrintCutAction::MoveTo(p) => {
                if !self.laser.device.connected {
                    self.error("Connect the controller to move the head to a registration mark.".into());
                    return;
                }
                let bed = self.doc.bed_size;
                let inside = self.laser.absolute(|l| l.move_to_design(bed, p));
                self.status = if inside {
                    format!("Moving head to X {:.2}  Y {:.2} mm", p.x, p.y)
                } else {
                    format!("X {:.2}  Y {:.2} mm is outside the work area; the head moved to its edge.", p.x, p.y)
                };
            }
            PrintCutAction::ApplyFit { transform, absolute } => {
                self.checkpoint_named("Align to registration marks");
                for s in &mut self.doc.shapes {
                    s.transform = transform * s.transform;
                }
                self.revision += 1;
                if absolute {
                    self.laser.settings.start_from = crate::laser::StartFrom::Absolute;
                }
                self.status = "Aligned the design to the measured registration marks. Frame or preview before starting.".into();
            }
        }
    }

    /// Splits the selected text into one text per letter, each exactly where it was, so letters can
    /// be nudged or turned one at a time. Text along a curve becomes outlines (each letter keeps
    /// its own angle).
    pub(crate) fn split_text(&mut self) {
        let texts: Vec<er_doc::Shape> = self.doc.shapes.iter().filter(|s| self.selection.contains(&s.id) && !s.locked && matches!(s.kind, ShapeKind::Text { .. })).cloned().collect();
        let mut made = BTreeSet::new();
        let mut split = BTreeSet::new();
        let mut pieces: Vec<(ShapeKind, Affine, usize)> = Vec::new();
        for shape in &texts {
            let ShapeKind::Text { text, font, height, bold, italic, style, .. } = &shape.kind else { continue };
            let Some(letters) = self.fonts.letters(text, font, *height, *bold, *italic, style) else { continue };
            if letters.len() < 2 {
                continue;
            }
            for (c, glyph) in letters {
                let Some(b) = er_geom::bounds(&glyph) else { continue };
                if style.curve.is_some() {
                    pieces.push((ShapeKind::Path(shape.transform * glyph), Affine::IDENTITY, shape.layer));
                    continue;
                }
                let letter_style = er_doc::TextStyle { upper_case: false, weld: false, curve: None, kerning: Vec::new(), ..style.clone() };
                let Some(outline) = self.fonts.outline(&c.to_string(), font, *height, *bold, *italic, &letter_style) else { continue };
                let kind = ShapeKind::Text { text: c.to_string(), font: font.clone(), height: *height, bold: *bold, italic: *italic, style: letter_style, outline };
                // A one-letter outline is centred on itself: put that centre where the letter was.
                pieces.push((kind, shape.transform * Affine::translate(b.center().to_vec2()), shape.layer));
            }
            split.insert(shape.id);
        }
        if split.is_empty() {
            self.status = "Select text with at least two letters".into();
            return;
        }
        self.checkpoint_named("Split text into letters");
        self.doc.remove_where(|id| split.contains(&id));
        for (kind, transform, layer) in pieces {
            made.insert(self.doc.add_shape(kind, transform, layer));
        }
        self.status = format!("Split into {} letters", made.len());
        self.selection = made;
    }

    /// After a job is sent: move variable text on to the next serial number / CSV row.
    pub(crate) fn after_job_sent(&mut self) {
        let uses_vars = self.doc.shapes.iter().any(|s| match &s.kind {
            ShapeKind::Text { text, .. } => er_doc::vars::has_fields(text),
            ShapeKind::Barcode { content, .. } => er_doc::vars::has_fields(content),
            _ => false,
        });
        if uses_vars && self.doc.variables.auto_advance {
            self.checkpoint_named("Advance serial");
            self.doc.variables.advance();
        }
    }

    /// While the LaserPecker 2's frame is lit, frames the design again when it's moved or the
    /// selection changes, once it has been still for half a second (as the LP2 app does).
    fn follow_lp2_frame(&mut self, ctx: &egui::Context) {
        let lit = self.laser.lp2_frame_until.get().is_some_and(|t| std::time::Instant::now() < t) && self.laser.device.connected && !self.laser.device.job_running();
        if !lit {
            self.laser.lp2_frame_until.set(None);
            self.lp2_frame_follow = None;
            return;
        }
        let Some((framed, changed)) = &mut self.lp2_frame_follow else { return };
        let now = ctx.input(|i| i.time);
        let key = (self.revision, self.selection.clone());
        if key != *framed {
            *framed = key;
            *changed = Some(now);
        }
        let Some(at) = *changed else { return };
        if now - at < 0.5 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(0.5 - (now - at)));
            return;
        }
        *changed = None;
        let bed = self.doc.bed_size;
        // A design moved off the work area just isn't framed again until it's back.
        if let Ok(job) = self.design_job() {
            let _ = self.laser.frame(&job, bed);
        }
    }

    pub(crate) fn laser_action(&mut self, action: LaserAction) {
        // Sending to the farm needs the design, not a built local job.
        if matches!(action, LaserAction::SendToFarm) {
            self.open_farm();
            return;
        }
        let bed = self.doc.bed_size;
        let start_title = if matches!(action, LaserAction::Start | LaserAction::FluidStart) {
            self.start_title_with_outline_warnings("Start this job on the laser?")
        } else {
            String::new()
        };
        let result = self.design_job().and_then(|job| match action {
            LaserAction::Preview => {
                let shown = self.laser.preview_job(&job, bed);
                let start = self.laser.preview_start(bed);
                let mut preview = Preview::new(shown, "design".into(), self.laser.settings.rapid_speed, self.prefs.preview_show_travel);
                preview.set_start(start);
                preview.set_rotary(self.laser.rotary_preview());
                self.preview = Some(preview);
                Ok(())
            }
            LaserAction::Frame | LaserAction::Lp2Frame(_) => {
                let how = if let LaserAction::Lp2Frame(how) = action { how } else { crate::laser::Lp2Frame::Outline };
                self.laser.lp2_frame.set(how);
                self.laser.frame(&job, bed).map(|()| {
                    self.status = match how {
                        crate::laser::Lp2Frame::Outline => "Framing (laser off)",
                        crate::laser::Lp2Frame::Centre => "Showing the job's centre",
                        crate::laser::Lp2Frame::Rolling => "Rolling the frame along the job",
                        crate::laser::Lp2Frame::Held => "Roller held",
                    }
                    .into();
                    self.lp2_frame_follow = Some(((self.revision, self.selection.clone()), None));
                })
            }
            LaserAction::FrameOutline => self.laser.frame_with_laser(&job, bed).map(|_| ()),
            LaserAction::SendToFarm => Ok(()),
            LaserAction::Start => self.laser.start(&job, bed, &start_title).map(|sent| {
                if sent {
                    self.laser.lp2_frame_until.set(None);
                    self.status = "Sending job…".into();
                    self.after_job_sent();
                }
            }),
            LaserAction::FluidStart => self.laser.start_fluidnc(&job, bed, &start_title).map(|sent| {
                if sent {
                    self.laser.lp2_frame_until.set(None);
                    self.status = "Uploading job to FluidNC…".into();
                    self.after_job_sent();
                }
            }),
        });
        if let Err(e) = result {
            self.error(e);
        }
    }

    // --- UI.

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        for cmd in Command::with_shortcuts() {
            if (typing || self.dialog.is_some()) && cmd.needs_canvas_focus() {
                continue;
            }
            let shortcut = cmd.shortcut().expect("listed commands have shortcuts");
            if ctx.input_mut(|i| i.consume_shortcut(&shortcut)) {
                self.run(cmd);
            }
        }
        // Plain keys only when no text field has focus and no dialog is open.
        if typing || self.dialog.is_some() {
            return;
        }
        let (del, esc, tools) = ctx.input(|i| {
            let plain = i.modifiers.is_none();
            let tool_key = Tool::ALL.into_iter().chain([Tool::ShapeBuilder]).find(|t| t.key().is_some_and(|k| plain && i.key_pressed(k)));
            (i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace), i.key_pressed(Key::Escape), tool_key)
        });
        // With a node selected, Delete removes the node (handled by the canvas), not the shape.
        if del && !self.canvas.node_selected() {
            self.run(Command::Delete);
        }
        if esc && !self.canvas.cancel() {
            if self.canvas.tool == Tool::Select {
                self.selection.clear();
            }
            self.canvas.set_tool(Tool::Select);
        }
        if let Some(tool) = tools {
            self.canvas.set_tool(tool);
        }

        // Arrow keys nudge the selection: 1 mm, Shift = 10 mm, Ctrl = 0.1 mm.
        let nudge = ctx.input(|i| {
            let step = if i.modifiers.shift { 10.0 } else if i.modifiers.command { 0.1 } else { 1.0 };
            let mut d = Vec2::ZERO;
            if i.key_pressed(Key::ArrowLeft) { d.x -= step; }
            if i.key_pressed(Key::ArrowRight) { d.x += step; }
            if i.key_pressed(Key::ArrowUp) { d.y -= step; }
            if i.key_pressed(Key::ArrowDown) { d.y += step; }
            d
        });
        if nudge != Vec2::ZERO && !self.selection.is_empty() {
            let now = ctx.input(|i| i.time);
            self.checkpoint_merged("Nudge", now);
            edit::translate(&mut self.doc, &self.selection, nudge);
        }
    }

    /// A menu entry for `cmd`, greyed out when it can't run.
    pub(crate) fn command_item(&mut self, ui: &mut egui::Ui, cmd: Command) {
        let mut button = egui::Button::new(cmd.label());
        if let Some(s) = cmd.shortcut() {
            button = button.shortcut_text(ui.ctx().format_shortcut(&s));
        }
        if ui.add_enabled(self.can_run(cmd), button).clicked() {
            self.run(cmd);
            ui.close();
        }
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        use Command::*;
        egui::MenuBar::new().ui(ui, |ui| {
            let mut bar = Vec::new();
            bar.push(ui.menu_button("File", |ui| {
                for c in [New, Open, Save, SaveAs, ShareToDevice] {
                    self.command_item(ui, c);
                }
                ui.separator();
                self.command_item(ui, Import);
                self.command_item(ui, ExportSvg);
                self.command_item(ui, ExportDxf);
                self.command_item(ui, SaveGcode);
                ui.separator();
                ui.menu_button("Open Recent", |ui| {
                    if self.prefs.recent.is_empty() {
                        ui.weak("No recent files");
                    }
                    let mut chosen = None;
                    for p in &self.prefs.recent {
                        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        if ui.button(name).tip(p.display().to_string()).clicked() {
                            chosen = Some(p.clone());
                            ui.close();
                        }
                    }
                    if let Some(p) = chosen {
                        self.open_recent(p);
                    }
                    if !self.prefs.recent.is_empty() {
                        ui.separator();
                        if ui.button("Clear list").clicked() {
                            self.prefs.recent.clear();
                            ui.close();
                        }
                    }
                });
                ui.separator();
                if ui.button("Settings…").clicked() {
                    self.show_settings = true;
                    ui.close();
                }
                ui.separator();
                if ui.button("Exit").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }).response);
            bar.push(ui.menu_button("Farm", |ui| {
                if ui.button("Send to Farm…").clicked() {
                    self.open_farm();
                    ui.close();
                }
            }).response);
            bar.push(ui.menu_button("Edit", |ui| {
                for c in [Undo, Redo] {
                    self.command_item(ui, c);
                }
                ui.separator();
                for c in [Cut, Copy, Paste, PasteInPlace, Duplicate, Delete] {
                    self.command_item(ui, c);
                }
                ui.separator();
                for c in [SelectAll, InvertSelection, SelectCurrentLayer, SelectOpenShapes] {
                    self.command_item(ui, c);
                }
                ui.separator();
                for c in [Group, Ungroup, Lock, Unlock, ConvertToPath, SplitText, DeleteDuplicates] {
                    self.command_item(ui, c);
                }
            }).response);
            bar.push(ui.menu_button("Arrange", |ui| {
                ui.menu_button("Align", |ui| {
                    for a in [edit::Align::Left, edit::Align::HCenter, edit::Align::Right, edit::Align::Top, edit::Align::VCenter, edit::Align::Bottom, edit::Align::Centers] {
                        self.command_item(ui, Command::Align(a));
                    }
                });
                ui.menu_button("Distribute", |ui| {
                    self.command_item(ui, Distribute(true));
                    self.command_item(ui, Distribute(false));
                });
                ui.menu_button("Dock", |ui| {
                    for s in [Side::Left, Side::Right, Side::Up, Side::Down] {
                        self.command_item(ui, Dock(s));
                    }
                });
                self.command_item(ui, MakeSameWidth);
                self.command_item(ui, MakeSameHeight);
                ui.separator();
                ui.menu_button("Order", |ui| {
                    for o in [edit::Order::ToFront, edit::Order::Forward, edit::Order::Backward, edit::Order::ToBack] {
                        self.command_item(ui, Command::Order(o));
                    }
                });
                for c in [Mirror(true), Mirror(false), Rotate(90.0), Rotate(-90.0), MoveToBedCenter] {
                    self.command_item(ui, c);
                }
                ui.separator();
                for c in [GridArray, CircularArray, Nest, MarkSlots, PlaceOnSlots, FitIntoBox, SplitTiles, Parameters] {
                    self.command_item(ui, c);
                }
            }).response);
            bar.push(ui.menu_button("Tools", |ui| {
                self.command_item(ui, Offset);
                self.command_item(ui, CutBox);
                ui.menu_button("Boolean", |ui| {
                    for op in [BooleanOp::Union, BooleanOp::Subtract, BooleanOp::Intersect] {
                        self.command_item(ui, Boolean(op));
                    }
                });
                ui.separator();
                for c in [BreakApart, CloseShape, AutoJoin, ClosePaths, ReversePath, ReverseCutDirection, ResetCutStart, RoundCorners, TextOnPath, CopyAlongPath, Warp, Simplify, Blend, ClipToShape] {
                    self.command_item(ui, c);
                }
                ui.separator();
                for c in [Stencil, ContourCut, Inlay, RubberStamp] {
                    self.command_item(ui, c);
                }
                ui.separator();
                for c in [Rhinestones, Lattice, Knockout, Hatch, PiercePoints, Depth] {
                    self.command_item(ui, c);
                }
                ui.separator();
                for c in [TraceImage, PixScan, PhotoLines, ShadowBox, ClipImage, UnclipImage] {
                    self.command_item(ui, c);
                }
                ui.separator();
                for c in [Barcode, Monogram, MaterialTest, MaterialTestOld, BoxGenerator] {
                    self.command_item(ui, c);
                }
            }).response);
            bar.push(ui.menu_button("External Tools", |ui| self.external_menu(ui)).response);
            bar.push(ui.menu_button("Laser", |ui| {
                for c in [CheckDesign, Preview, Frame, Start, RunInSections, PrintCut, ProductionQueue, GoToOrigin, RotarySetup, MachineSettings] {
                    self.command_item(ui, c);
                }
            }).response);
            bar.push(ui.menu_button("View", |ui| {
                self.command_item(ui, ZoomToBed);
                self.command_item(ui, ZoomToSelection);
                ui.separator();
                ui.checkbox(&mut self.prefs.show_rulers, "Rulers");
                ui.checkbox(&mut self.prefs.snap_to_objects, "Snap to Objects");
                ui.checkbox(&mut self.prefs.snap_to_grid, "Snap to Grid");
                let pictures = self.doc.shapes.iter().any(|s| matches!(s.kind, ShapeKind::Image { .. }));
                ui.add_enabled(pictures, egui::Checkbox::new(&mut self.prefs.burn_preview, "Burn Preview (pictures)"))
                    .disabled_tip("Shows pictures dithered as the laser will burn them. There are no pictures in this design.")
                    .tip("Show images dithered at their layer's line interval, as the laser will burn them");
                ui.checkbox(&mut self.prefs.smart_guides, "Smart Guides").tip("While moving, line shapes up with other shapes, the bed and guides");
                ui.checkbox(&mut self.canvas.show_cut_order, "Show Cut Order").tip("Number each cut in the order it runs, with an arrow the way it goes and dashed lines for the moves between (cutting layers)");
                ui.checkbox(&mut self.canvas.show_constraints, "Show Constraints").tip("Draw locked sizes and distances (Arrange > Parameters & Constraints) as blue dimensions");
                ui.menu_button("Symmetry", |ui| {
                    use crate::canvas::SymmetryMode;
                    let sym = &mut self.canvas.symmetry;
                    ui.weak("Shapes you draw are repeated as you draw them.");
                    for m in SymmetryMode::ALL {
                        if ui.radio_value(&mut sym.mode, m, m.label()).clicked() && sym.center == Point::ORIGIN {
                            let (w, h) = self.doc.bed_size;
                            sym.center = Point::new(w / 2.0, h / 2.0);
                        }
                    }
                    if sym.mode == SymmetryMode::Radial {
                        ui.horizontal(|ui| {
                            ui.label("Copies");
                            ui.add(egui::DragValue::new(&mut sym.count).range(2..=64));
                        });
                        ui.checkbox(&mut sym.mirror, "Mirror alternate slices");
                    }
                    ui.separator();
                    if ui.button("Centre on the bed").clicked() {
                        let (w, h) = self.doc.bed_size;
                        sym.center = Point::new(w / 2.0, h / 2.0);
                    }
                    let sel_centre = self.doc.bounds_of(self.selection.iter().copied()).map(|b| b.center());
                    if ui.add_enabled(sel_centre.is_some(), egui::Button::new("Centre on the selection")).clicked()
                        && let Some(c) = sel_centre
                    {
                        sym.center = c;
                    }
                });
                if ui.add_enabled(!self.doc.guides.is_empty(), egui::Button::new("Clear Guides")).tip("Remove all ruler guides (drag from a ruler to add one)").clicked() {
                    self.checkpoint_named("Clear guides");
                    self.doc.guides.clear();
                    ui.close();
                }
                ui.horizontal(|ui| {
                    ui.label("Grid spacing");
                    let u = self.prefs.units;
                    u.drag(ui, &mut self.prefs.grid_mm, 0.5..=100.0);
                });
                ui.horizontal(|ui| {
                    ui.label("Units");
                    for u in [Units::Millimetres, Units::Inches] {
                        ui.radio_value(&mut self.prefs.units, u, u.label());
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Work area");
                    let (mut w, mut h) = self.doc.bed_size;
                    let u = self.prefs.units;
                    let changed = u.drag(ui, &mut w, 10.0..=5000.0) | u.drag(ui, &mut h, 10.0..=5000.0);
                    if changed {
                        let now = ui.input(|i| i.time);
                        self.checkpoint_merged("Work area", now);
                        self.doc.bed_size = (w, h);
                    }
                });
            }).response);
            bar.push(ui.menu_button("Help", |ui| {
                if ui.button("Help guide").tip("Open the online EtchRay user manual").clicked() {
                    crate::external::open_url(crate::build_info::MANUAL_URL);
                    ui.close();
                }
                if ui.button("Check for updates").tip("Check GitHub for the latest EtchRay release now").clicked() {
                    self.check_for_updates(ui.ctx());
                    ui.close();
                }
                if ui.button("About").clicked() {
                    self.show_about = true;
                    ui.close();
                }
            }).response);
            // The version, at the far right of the menu bar. Clicking it opens About.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Label::new(egui::RichText::new(crate::build_info::version_label()).weak()).sense(egui::Sense::click()))
                    .tip("About this build: which fork and revision it came from")
                    .clicked()
                {
                    self.show_about = true;
                }
            });
            switch_menu_on_hover(ui, &bar);
        });
    }

    /// The External Tools menu: one entry, opening the public boxes.py site.
    fn external_menu(&mut self, ui: &mut egui::Ui) {
        let tip = "Opens the public boxes.py box generator in your browser.\n\nboxes.py is a separate project by Florian Festi and contributors (GPL-3.0-or-later). EtchRay is not affiliated with it; we just love what they made and take no credit for their work.";
        if ui.button("boxes.py").tip(tip).clicked() {
            crate::external::open_url(crate::external::BOXES_SITE);
            ui.close();
        }
    }

    /// The canvas right-click menu.
    fn context_menu(&mut self, ui: &mut egui::Ui) {
        use Command::*;
        for c in [Cut, Copy, Paste, Duplicate, Delete] {
            self.command_item(ui, c);
        }
        self.move_to_layer_menu(ui);
        ui.separator();
        // The one repair that matters for a line that won't fill or cut as an outline.
        self.command_item(ui, CloseShape);
        for c in [BreakApart, Offset] {
            self.command_item(ui, c);
        }
        ui.separator();
        for c in [Group, Ungroup, Lock, Unlock] {
            self.command_item(ui, c);
        }
        ui.separator();
        ui.menu_button("Arrange", |ui| {
            for c in [Order(edit::Order::ToFront), Order(edit::Order::ToBack), Mirror(true), Mirror(false), Rotate(90.0), Rotate(-90.0)] {
                self.command_item(ui, c);
            }
            ui.separator();
            for a in [edit::Align::Left, edit::Align::HCenter, edit::Align::Right, edit::Align::Top, edit::Align::VCenter, edit::Align::Bottom, edit::Align::Centers] {
                self.command_item(ui, Command::Align(a));
            }
        });
        ui.menu_button("Shape", |ui| {
            for c in [Boolean(BooleanOp::Union), Boolean(BooleanOp::Subtract), Boolean(BooleanOp::Intersect), Offset, ConvertToPath, BreakApart, CloseShape, AutoJoin, ClosePaths, ReversePath] {
                self.command_item(ui, c);
            }
        });
        if self.can_run(PlaceOnSlots) {
            self.command_item(ui, PlaceOnSlots);
        }
        if self.can_run(TraceImage) {
            self.command_item(ui, TraceImage);
        }
        ui.separator();
        self.command_item(ui, ZoomToSelection);
    }

    /// Starts a manual update check from the About window.
    fn check_for_updates(&mut self, ctx: &egui::Context) {
        if let Some(pending) = &self.pending_update {
            self.update_dialog = Some(UpdateDialog::Installed { version: pending.version.clone(), staged: pending.restart.is_none() });
            return;
        }
        if self.manual_update_rx.is_some() || self.install_rx.is_some() {
            return;
        }
        self.update_dialog = None;
        self.status = "Checking GitHub for the latest release…".into();
        let (tx, rx) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        std::thread::Builder::new()
            .name("update-check".into())
            .spawn(move || {
                let _ = tx.send(crate::update::check_result());
                repaint.request_repaint();
            })
            .ok();
        self.manual_update_rx = Some(rx);
    }

    /// Which fork and revision this binary was built from, and where the original code lives.
    fn about_window(&mut self, ctx: &egui::Context) {
        use crate::build_info;
        let mut open = self.show_about;
        crate::dialogs::centered(ctx, "About")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.heading("EtchRay");
                ui.label(format!("Version {}", build_info::VERSION));
                if build_info::UNOFFICIAL {
                    ui.colored_label(ui.visuals().warn_fg_color, "Unofficial build");
                }
                ui.add_space(6.0);
                ui.label("Built from the EtchRay repository:");
                if ui.link("github.com/waltersenekal/EtchRay").clicked() {
                    crate::external::open_url(build_info::FORK_URL);
                }
                if build_info::BRANCH == "unknown" || build_info::COMMIT == "unknown" {
                    ui.label("Branch and commit unavailable in this build.");
                } else {
                    ui.horizontal(|ui| {
                        ui.label("Branch:");
                        ui.monospace(build_info::BRANCH);
                        ui.separator();
                        ui.label("Commit:");
                        ui.monospace(build_info::COMMIT);
                    });
                }
                ui.separator();
                ui.label("Original project and code:");
                if ui.link("github.com/DnG-Crafts/BurnCraft").clicked() {
                    crate::external::open_url(build_info::ORIGINAL_URL);
                }
                ui.add_space(6.0);
                ui.label("EtchRay is free software under the GNU GPL v3.0 or later, with no warranty.");
                ui.label("EtchRay is an independent fork of BurnCraft; the link above has the original source.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Development assisted by");
                    if ui.link("DeepSeek").clicked() {
                        crate::external::open_url("https://www.deepseek.com/");
                    }
                    ui.label("(AI coding assistant/helper).");
                });
            });
        self.show_about = open;
    }

    fn fail_install(&mut self, version: String, page: String, error: String) {
        self.status = format!("Couldn't install the update: {error}");
        self.update_dialog = Some(UpdateDialog::InstallFailed { version, page, error });
    }

    /// Starts downloading and installing `release` in the background.
    fn start_install(&mut self, ctx: &egui::Context, release: crate::update::LatestRelease, method: crate::update::InstallMethod) {
        if self.install_rx.is_some() {
            return;
        }
        self.update_dialog = Some(UpdateDialog::Installing { release: release.clone(), stage: "Fetching checksums…".into() });
        self.status = format!("Downloading EtchRay {}…", release.version);
        let (tx, rx) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        let progress_tx = tx.clone();
        let progress_repaint = ctx.clone();
        let thread_release = release.clone();
        let spawned = std::thread::Builder::new().name("update-install".into()).spawn(move || {
            let progress = |stage: &str| {
                let _ = progress_tx.send(crate::update::InstallEvent::Progress(stage.to_string()));
                progress_repaint.request_repaint();
            };
            let result = crate::update::install(&thread_release, &method, &progress);
            let _ = tx.send(crate::update::InstallEvent::Finished(result));
            repaint.request_repaint();
        });
        match spawned {
            Ok(_) => self.install_rx = Some(rx),
            Err(e) => self.fail_install(release.version, release.page, format!("Couldn't start the update download: {e}")),
        }
    }

    /// Shows the result of the startup or manual update check in a popup. A newer release can be
    /// installed the same way this copy was installed, or opened on its GitHub release page.
    fn update_window(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.update_dialog.clone() else { return };
        let mut open = true;
        let mut go = false;
        let mut dismiss = false;
        let mut restart = false;
        let mut request_install: Option<(crate::update::LatestRelease, crate::update::InstallMethod)> = None;
        match &dialog {
            UpdateDialog::Available(latest) => {
                let method = self.install_method.get_or_insert_with(crate::update::detect_install_method).clone();
                let asset_present = method.asset_name(&latest.version).is_some_and(|name| latest.assets.iter().any(|asset| asset.name == name));
                let can_install = method.auto_update_supported() && asset_present;
                let reason = if !method.auto_update_supported() {
                    method.unsupported_reason()
                } else if !asset_present {
                    format!("Release {} doesn't include a package for this installation.", latest.version)
                } else {
                    String::new()
                };
                crate::dialogs::centered(ctx, "Update available")
                    .open(&mut open)
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.heading("A newer version of EtchRay is available");
                        ui.label(format!("You are running {}. The latest release is {}.", crate::build_info::VERSION, latest.version));
                        ui.add_space(4.0);
                        ui.label(format!("Installed as: {}", method.label()));
                        ui.add_space(4.0);
                        if can_install {
                            let tip = match &method {
                                crate::update::InstallMethod::LinuxDeb { .. } => {
                                    "Download the new Debian package and install it with apt. Your administrator password may be requested."
                                }
                                crate::update::InstallMethod::LinuxAppImage { .. } => {
                                    "Download the new versioned AppImage into the same folder, then choose whether to update links and remove the old file."
                                }
                                crate::update::InstallMethod::LinuxPortable { .. } => "Download the new portable archive and replace this executable.",
                                crate::update::InstallMethod::WindowsPortable { .. } => {
                                    "Download the new Windows zip, verify it, close EtchRay, replace its files and restart."
                                }
                                crate::update::InstallMethod::WindowsInstaller { .. } => {
                                    "Download the new Windows setup program, verify it, close EtchRay and run the installer silently."
                                }
                                _ => "",
                            };
                            if ui.button(egui::RichText::new("Download and install").strong()).tip(tip).clicked() {
                                request_install = Some((latest.clone(), method.clone()));
                            }
                        } else {
                            ui.label(reason);
                        }
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                dismiss = true;
                            }
                            if can_install {
                                if ui.button("Release page").clicked() {
                                    go = true;
                                }
                            } else if ui.button(egui::RichText::new("Go to update").strong()).clicked() {
                                go = true;
                            }
                        });
                    });
            }
            UpdateDialog::Installing { release, stage } => {
                crate::dialogs::centered(ctx, "Installing update")
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.heading(format!("Updating EtchRay to {}", release.version));
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(stage);
                        });
                        ui.add_space(4.0);
                        ui.weak("The download is checked against the release's SHA-256 checksums before it is installed.");
                    });
            }
            UpdateDialog::Installed { version, staged } => {
                crate::dialogs::centered(ctx, "Update ready")
                    .open(&mut open)
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        if *staged {
                            ui.heading(format!("EtchRay {version} is ready to install"));
                            ui.label("EtchRay will close, replace the old files with the new version and restart.");
                        } else {
                            ui.heading(format!("EtchRay {version} has been installed"));
                            ui.label("Restart EtchRay to start using the new version.");
                        }
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button("Later").clicked() {
                                dismiss = true;
                            }
                            if ui.button(egui::RichText::new("Restart now").strong()).clicked() {
                                restart = true;
                            }
                        });
                    });
            }
            UpdateDialog::AppImageReady { version, old_path, new_path, links, remove_old, update_links, error } => {
                let mut remove_old_choice = *remove_old;
                let mut update_links_choice = *update_links;
                let mut apply = false;
                let mut later = false;
                let old_name = old_path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                let new_name = new_path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                crate::dialogs::centered(ctx, "Update downloaded")
                    .open(&mut open)
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.heading(format!("EtchRay {version} is ready"));
                        ui.label(format!("The new AppImage was saved as {new_name} in the same folder."));
                        ui.weak(new_path.display().to_string());
                        ui.add_space(6.0);
                        if old_path != new_path {
                            if !links.is_empty() {
                                ui.checkbox(&mut update_links_choice, format!("Update {} link(s) to the new filename", links.len()));
                                for link in links.iter().take(5) {
                                    ui.weak(format!("  {}", link.path.display()));
                                }
                                if links.len() > 5 {
                                    ui.weak(format!("  …and {} more", links.len() - 5));
                                }
                            }
                            ui.checkbox(&mut remove_old_choice, format!("Remove old AppImage ({old_name})"));
                            if remove_old_choice && !links.is_empty() && !update_links_choice {
                                ui.colored_label(ui.visuals().warn_fg_color, "Links will stop working if the old AppImage is removed.");
                            }
                        }
                        if let Some(error) = error {
                            ui.add_space(4.0);
                            ui.colored_label(ui.visuals().error_fg_color, error);
                        }
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button("Later").clicked() {
                                later = true;
                            }
                            if ui.button(egui::RichText::new("Apply and restart").strong()).clicked() {
                                apply = true;
                            }
                        });
                    });
                if apply {
                    match crate::update::apply_appimage_changes(old_path, new_path, links, update_links_choice, remove_old_choice) {
                        Ok(()) => {
                            self.status = format!("EtchRay {version} installed at {}.", new_path.display());
                            self.pending_update = Some(PendingUpdate { version: version.clone(), restart: Some(new_path.clone()) });
                            self.update_dialog = Some(UpdateDialog::Installed { version: version.clone(), staged: false });
                            self.close_for_update_restart(ctx);
                        }
                        Err(e) => {
                            self.update_dialog = Some(UpdateDialog::AppImageReady {
                                version: version.clone(),
                                old_path: old_path.clone(),
                                new_path: new_path.clone(),
                                links: links.clone(),
                                remove_old: remove_old_choice,
                                update_links: update_links_choice,
                                error: Some(e),
                            });
                        }
                    }
                    return;
                }
                if later {
                    self.status = format!("EtchRay {version} downloaded to {}.", new_path.display());
                    self.pending_update = Some(PendingUpdate { version: version.clone(), restart: Some(new_path.clone()) });
                    self.update_dialog = None;
                    return;
                }
                if remove_old_choice != *remove_old || update_links_choice != *update_links {
                    self.update_dialog = Some(UpdateDialog::AppImageReady {
                        version: version.clone(),
                        old_path: old_path.clone(),
                        new_path: new_path.clone(),
                        links: links.clone(),
                        remove_old: remove_old_choice,
                        update_links: update_links_choice,
                        error: error.clone(),
                    });
                }
            }
            UpdateDialog::InstallFailed { version, error, .. } => {
                crate::dialogs::centered(ctx, "Update failed")
                    .open(&mut open)
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.heading("Couldn't install the update");
                        ui.label(format!("EtchRay {} is still installed.", crate::build_info::VERSION));
                        if !version.is_empty() {
                            ui.label(format!("The update to {} wasn't installed.", version));
                        }
                        if !error.is_empty() {
                            ui.add_space(4.0);
                            ui.weak(error);
                        }
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button("Close").clicked() {
                                dismiss = true;
                            }
                            if ui.button(egui::RichText::new("Release page").strong()).clicked() {
                                go = true;
                            }
                        });
                    });
            }
            UpdateDialog::UpToDate => {
                crate::dialogs::centered(ctx, "Check for updates")
                    .open(&mut open)
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.heading("EtchRay is up to date");
                        ui.label(format!("You are running the latest version ({}).", crate::build_info::VERSION));
                        ui.add_space(8.0);
                        if ui.button("OK").clicked() {
                            dismiss = true;
                        }
                    });
            }
            UpdateDialog::Ahead { latest } => {
                crate::dialogs::centered(ctx, "Check for updates")
                    .open(&mut open)
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.heading("You are running a newer build");
                        ui.label(format!(
                            "You are running {}, which is newer than the latest published release ({}).",
                            crate::build_info::VERSION,
                            latest
                        ));
                        ui.add_space(8.0);
                        if ui.button("OK").clicked() {
                            dismiss = true;
                        }
                    });
            }
            UpdateDialog::Failed(error) => {
                crate::dialogs::centered(ctx, "Check for updates")
                    .open(&mut open)
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.heading("Couldn't check for updates");
                        ui.label("EtchRay couldn't reach GitHub to check for the latest release.");
                        if !error.is_empty() {
                            ui.add_space(4.0);
                            ui.weak(error);
                        }
                        ui.add_space(8.0);
                        if ui.button("OK").clicked() {
                            dismiss = true;
                        }
                    });
            }
        }
        if let Some((release, method)) = request_install {
            self.start_install(ctx, release, method);
            return;
        }
        if restart {
            self.close_for_update_restart(ctx);
            return;
        }
        if go {
            match &dialog {
                UpdateDialog::Available(latest) => crate::external::open_url(&latest.page),
                UpdateDialog::InstallFailed { page, .. } => crate::external::open_url(page),
                _ => {}
            }
        }
        if go || dismiss || !open {
            self.update_dialog = None;
        }
    }

    /// The Settings window (view and editing preferences).
    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        let before = (self.prefs.scheme, self.prefs.custom_bg, self.prefs.custom_panel, self.prefs.custom_accent);
        let mcp_before = self.mcp_settings.clone();
        let mut do_export = false;
        let mut do_import = false;
        let screen = ctx.content_rect();
        let default_pos = egui::pos2(
            (screen.center().x - 280.0).max(screen.left() + 20.0),
            (screen.center().y - 180.0).max(screen.top() + 20.0),
        );
        egui::Window::new("Settings")
            .id(egui::Id::unique("settings-window"))
            .pivot(egui::Align2::LEFT_TOP)
            .default_pos(default_pos)
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
            ui.set_min_width(520.0);
            ui.horizontal(|ui| {
                for tab in SettingsTab::ALL {
                    if ui.selectable_label(self.settings_tab == tab, tab.label()).clicked() {
                        self.settings_tab = tab;
                    }
                }
            });
            ui.separator();
            if self.settings_tab == SettingsTab::General {
            egui::Grid::new("settings-general").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Units");
                ui.horizontal(|ui| {
                    for u in [Units::Millimetres, Units::Inches] {
                        ui.radio_value(&mut self.prefs.units, u, u.label());
                    }
                });
                ui.end_row();
                ui.label("Count X and Y from");
                ui.horizontal(|ui| {
                    let z = &mut self.prefs.zero_corner;
                    ui.radio_value(z, ZeroCorner::Machine, "Machine origin").tip("The Origin corner of the selected machine (Devices), so positions match the machine's own");
                    ui.radio_value(z, ZeroCorner::BottomLeft, "Bottom left");
                    ui.radio_value(z, ZeroCorner::TopLeft, "Top left");
                });
                ui.end_row();
                ui.label("Grid spacing");
                let u = self.prefs.units;
                u.drag(ui, &mut self.prefs.grid_mm, 0.5..=100.0);
                ui.end_row();
                ui.label("Snapping");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.prefs.snap_to_grid, "Snap to grid");
                    ui.checkbox(&mut self.prefs.snap_to_objects, "Snap to objects");
                });
                ui.end_row();
                ui.label("Rulers");
                ui.checkbox(&mut self.prefs.show_rulers, "Show rulers");
                ui.end_row();
                ui.label("Fonts");
                ui.checkbox(&mut self.prefs.embed_fonts, "Embed fonts used in saved projects")
                    .tip("Put the font files used by text inside the project file so it can be edited on another PC without installing them. Fonts stay in the project only. Only embed fonts you are allowed to share.");
                ui.end_row();
                ui.label("Updates");
                ui.checkbox(&mut self.prefs.check_for_updates, "Check for updates on startup")
                    .tip("Ask GitHub for the latest EtchRay release when EtchRay starts. If a newer version exists, a notice offers to install it the same way this copy was installed.");
                ui.end_row();
                ui.label("Sleep");
                ui.checkbox(&mut self.prefs.keep_awake, "Prevent sleep while a job or motion is active")
                    .tip("Keeps the computer awake only while a job is running or the machine is moving, so long USB serial jobs are not interrupted by automatic sleep or hibernation.");
                ui.end_row();
            });
            }
            if self.settings_tab == SettingsTab::Appearance {
            egui::Grid::new("settings-appearance").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Colour scheme");
                egui::ComboBox::from_id_salt("color-scheme")
                    .selected_text(self.prefs.scheme.label())
                    .show_ui(ui, |ui| {
                        for scheme in [ColorScheme::Original, ColorScheme::EtchRayDark, ColorScheme::EtchRayLight, ColorScheme::Custom] {
                            ui.selectable_value(&mut self.prefs.scheme, scheme, scheme.label());
                        }
                    });
                ui.end_row();
                if self.prefs.scheme == ColorScheme::Custom {
                    ui.label("Background");
                    egui::color_picker::color_edit_button_srgb(ui, &mut self.prefs.custom_bg);
                    ui.end_row();
                    ui.label("Panels");
                    egui::color_picker::color_edit_button_srgb(ui, &mut self.prefs.custom_panel);
                    ui.end_row();
                    ui.label("Accent");
                    egui::color_picker::color_edit_button_srgb(ui, &mut self.prefs.custom_accent);
                    ui.end_row();
                }
                ui.label("Theme");
                ui.add_enabled_ui(self.prefs.scheme == ColorScheme::Original, |ui| {
                    egui::widgets::global_theme_preference_buttons(ui);
                })
                .response
                .disabled_tip("EtchRay schemes choose their own light or dark base.");
                ui.end_row();
                ui.label("Design area");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.prefs.board, BoardTheme::MatchTheme, "Match theme");
                    ui.radio_value(&mut self.prefs.board, BoardTheme::Light, "☀ Light");
                    ui.radio_value(&mut self.prefs.board, BoardTheme::Dark, "🌙 Dark");
                });
                ui.end_row();
            });
            }
            if self.settings_tab == SettingsTab::Backup {
                ui.label("Export or import EtchRay's editor and view preferences (units, snapping, fonts, colour scheme, updates) and saved material tests.");
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Export settings…").clicked() {
                        do_export = true;
                    }
                    if ui.button("Import settings…").clicked() {
                        do_import = true;
                    }
                });
                if let Some(message) = &self.settings_message {
                    ui.weak(message);
                }
            }
            if self.settings_tab == SettingsTab::Remote {
            ui.strong("Remote monitoring");
            let r = &mut self.remote_settings;
            let before = (r.enabled, r.port, r.pin.clone(), r.pin_to_view);
            ui.checkbox(&mut r.enabled, "Show jobs on a web page for phones and other computers on this network");
            ui.add_enabled_ui(r.enabled, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Port");
                    ui.add(egui::DragValue::new(&mut r.port).range(1024..=65535));
                    ui.label("PIN");
                    ui.monospace(egui::RichText::new(&r.pin).strong());
                    if ui.small_button("New PIN").clicked() {
                        r.pin = crate::remote::new_pin();
                    }
                });
                ui.checkbox(&mut r.pin_to_view, "Require the PIN to view").tip("When off, anyone on your network can watch progress and the camera. Pause, Resume and Stop always need the PIN.");
            });
            if (r.enabled, r.port, r.pin.clone(), r.pin_to_view) != before {
                self.remote_error = None;
            }
            if let Some(e) = &self.remote_error {
                ui.colored_label(egui::Color32::from_rgb(220, 70, 70), e);
            } else if let Some(server) = &self.remote {
                let host = crate::remote::local_ip().map(|ip| ip.to_string()).unwrap_or_else(|| "this-pc".into());
                ui.horizontal(|ui| {
                    ui.label("On your phone, open");
                    ui.monospace(egui::RichText::new(format!("http://{host}:{}", server.port)).strong());
                });
            }
            if self.remote_settings.enabled {
                if !self.remote_settings.pin_to_view {
                    ui.weak("Anyone on your network can watch, without the PIN.");
                }
                ui.weak("Anyone on your network with the PIN can pause or stop the laser. Windows may ask you to allow EtchRay through the firewall: allow it on private networks only.");
            }
            }
            if self.settings_tab == SettingsTab::Farm {
            ui.strong("Farm server");
            ui.horizontal(|ui| {
                ui.label("Address");
                ui.add(egui::TextEdit::singleline(&mut self.farm.settings.url).desired_width(210.0).hint_text("http://192.168.1.20:8788"));
                ui.separator();
                ui.label("API token");
                ui.add(egui::TextEdit::singleline(&mut self.farm.settings.token).password(true).desired_width(210.0));
            });
            ui.checkbox(&mut self.farm.settings.allow_invalid_cert, "Accept the farm's self-signed certificate");
            ui.weak("Create a token under Account in the farm console. Send to Farm appears next to Start once both are set.");
            }
            if self.settings_tab == SettingsTab::Mcp {
                self.mcp_settings_section(ui);
            }
        });
        self.show_settings = open;
        if self.mcp_settings != mcp_before {
            self.mcp_error = None;
        }
        let after = (self.prefs.scheme, self.prefs.custom_bg, self.prefs.custom_panel, self.prefs.custom_accent);
        if after != before {
            apply_color_scheme(ctx, &self.prefs);
        }
        if do_export {
            self.export_settings();
        }
        if do_import {
            self.import_settings(ctx);
        }
    }

    /// Writes the current preferences to a JSON file the user picks.
    fn export_settings(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_file_name("etchray-settings.json")
            .add_filter("EtchRay settings", &["json"])
            .save_file()
        else {
            return;
        };
        let file = SettingsExport { version: 2, settings: &self.prefs, material_tests: &self.material_tests };
        let result = serde_json::to_string_pretty(&file)
            .map_err(|e| e.to_string())
            .and_then(|text| std::fs::write(&path, text).map_err(|e| e.to_string()));
        self.settings_message = Some(match result {
            Ok(()) => format!("Saved settings and material tests to {}", path.display()),
            Err(e) => format!("Could not save settings: {e}"),
        });
    }

    /// Reads preferences (and saved material tests) from a JSON file and applies them immediately.
    fn import_settings(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("EtchRay settings", &["json"])
            .pick_file()
        else {
            return;
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                self.settings_message = Some(format!("Could not import settings: {e}"));
                return;
            }
        };
        let mut imported_tests = None;
        let mut prefs = if let Ok(file) = serde_json::from_str::<SettingsImport>(&text) {
            imported_tests = file.material_tests;
            file.settings
        } else {
            match serde_json::from_str::<ViewPrefs>(&text) {
                Ok(prefs) => prefs,
                Err(e) => {
                    self.settings_message = Some(format!("Could not import settings: {e}"));
                    return;
                }
            }
        };
        prefs.migrate();
        if prefs.layer_material >= self.library.len() {
            prefs.layer_material = 0;
        }
        self.prefs = prefs;
        apply_color_scheme(ctx, &self.prefs);
        let mut extra = "";
        if let Some(mut tests) = imported_tests {
            tests.normalize();
            self.material_tests = tests;
            if let Some(Dialog::MaterialTest(t)) = &mut self.dialog {
                *t = MaterialTest::open(&self.material_tests);
            }
            extra = " and material tests";
        }
        self.settings_message = Some(format!("Imported settings{extra} from {}", path.display()));
    }

    /// Runs the remote-monitoring server to match the settings, applies its commands and publishes status.
    fn remote_tick(&mut self, ctx: &egui::Context) {
        let s = &self.remote_settings;
        let stale = self.remote.as_ref().is_some_and(|r| !s.enabled || r.port != s.port || r.pin != s.pin || r.pin_to_view != s.pin_to_view);
        if stale {
            self.remote = None;
        }
        if s.enabled && self.remote.is_none() && self.remote_error.is_none() {
            match crate::remote::RemoteServer::start(s.port, s.pin.clone(), s.pin_to_view, ctx.clone()) {
                Ok(server) => self.remote = Some(server),
                Err(e) => self.remote_error = Some(format!("Couldn't start remote monitoring on port {}: {e}", s.port)),
            }
        }
        let Some(server) = &self.remote else { return };
        let commands = server.commands();
        for cmd in commands {
            use crate::remote::RemoteCmd;
            let device = &mut self.laser.device;
            match cmd {
                RemoteCmd::Pause => device.set_paused(true),
                RemoteCmd::Resume => device.set_paused(false),
                RemoteCmd::Stop => device.stop(),
            }
            self.status = format!("{cmd:?} from the remote page");
        }
        let Some(server) = &self.remote else { return };
        let now = ctx.input(|i| i.time);
        if now - self.remote_published >= 0.5 {
            self.remote_published = now;
            let d = &self.laser.device;
            let frame = self.camera.latest_frame();
            let status = crate::remote::RemoteStatus {
                machine: self.laser.profile_name().to_string(),
                connected: d.connected,
                description: d.description.clone(),
                state: d.state.as_ref().map(|s| s.state.clone()).unwrap_or_default(),
                position: d.state.as_ref().map(|s| (s.x, s.y)),
                message: d.message.clone().unwrap_or_default(),
                job_running: d.job_running(),
                paused: d.paused,
                progress: d.progress.filter(|(done, total, _)| done < total).map(|(done, total, what)| (done as f64 / total.max(1) as f64, what.to_string())),
                elapsed_s: d.job_started.map(|start| d.job_finished.unwrap_or_else(std::time::Instant::now).duration_since(start).as_secs_f64()),
                estimate_s: self.laser.job_estimate.get(),
                end_not_reported: self.laser.settings.controller == crate::laser::ControllerKind::Ruida,
                camera: frame.is_some(),
            };
            server.publish(&status);
            if now - self.remote_camera >= 1.0 {
                self.remote_camera = now;
                server.publish_camera(frame.as_ref().and_then(crate::remote::encode_jpeg));
            }
        }
        // Keep publishing while the window is idle.
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }
    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else { return };
        let mut keep = true;
        match &mut dialog {
            Dialog::Barcode(d) => match d.ui(ctx) {
                Some(Outcome::Ok) => {
                    self.apply_barcode(d);
                    keep = false;
                }
                Some(Outcome::Cancel) => keep = false,
                None => {}
            },
            Dialog::Trace(d) => {
                let shape = self.doc.shape(d.target).cloned();
                match shape.map(|s| d.ui(ctx, &s)) {
                    Some(Some(Outcome::Ok)) => {
                        if let Some(path) = d.result.clone() {
                            self.checkpoint_named("Trace image");
                            // Traced outlines go on the current layer, unless that is an image layer.
                            let layer = if self.doc.layers[self.current_layer].mode == LayerMode::Image {
                                self.doc.spare_layer().unwrap_or(0)
                            } else {
                                self.current_layer
                            };
                            if d.delete_image {
                                self.doc.remove_where(|id| id == d.target);
                            }
                            let id = self.doc.add_shape(ShapeKind::Path(path), Affine::IDENTITY, layer);
                            self.selection = BTreeSet::from([id]);
                            self.status = format!("Traced the image onto layer {}", er_doc::layer_label(layer));
                        }
                        keep = false;
                    }
                    Some(Some(Outcome::Cancel)) | None => keep = false,
                    Some(None) => {}
                }
            }
            Dialog::Nest(d) => {
                if let Some(o) = d.ui(ctx) {
                    if matches!(o, Outcome::Ok) {
                        let (w, h) = self.doc.bed_size;
                        let m = d.margin;
                        let area = er_geom::Rect::new(m, m, (w - m).max(m), (h - m).max(m));
                        let (spacing, rotate) = (d.spacing, d.allow_rotate);
                        let total = edit::units(&self.doc, &self.selection).len();
                        self.checkpoint_named("Nest");
                        let placed = if d.true_shape {
                            edit::nest_true_shape(&mut self.doc, &self.selection, area, spacing, d.rotation_step, d.fine)
                        } else {
                            edit::nest(&mut self.doc, &self.selection, area, spacing, rotate)
                        };
                        self.status = if placed == total { format!("Nested {placed} item(s)") } else { format!("Nested {placed} of {total} items; the rest don't fit") };
                    }
                    keep = false;
                }
            }
            Dialog::Text(d) => match d.ui(ctx, &self.fonts) {
                Some(Outcome::Ok) => {
                    self.apply_text(d);
                    keep = false;
                }
                Some(Outcome::Cancel) => keep = false,
                None => {}
            },
            Dialog::GridArray(d) => {
                if let Some(o) = d.ui(ctx) {
                    if matches!(o, Outcome::Ok) {
                        let (c, r, gap) = (d.columns, d.rows, Vec2::new(d.gap_x, d.gap_y));
                        self.edit_named("Grid array", |doc, sel| {
                            let copies = edit::grid_array(doc, sel, c, r, gap);
                            sel.extend(copies);
                        });
                    }
                    keep = false;
                }
            }
            Dialog::CircularArray(d) => {
                if let Some(o) = d.ui(ctx) {
                    if matches!(o, Outcome::Ok) {
                        let (n, centre, rot) = (d.count, Point::new(d.center_x, d.center_y), d.rotate);
                        self.edit_named("Circular array", |doc, sel| {
                            let copies = edit::circular_array(doc, sel, n, centre, rot);
                            sel.extend(copies);
                        });
                    }
                    keep = false;
                }
            }
            Dialog::Check(d) => match d.ui(ctx, &self.doc, self.revision) {
                Some(crate::dialogs::CheckAction::Select(ids)) => {
                    self.selection = ids;
                    self.status = format!("Selected {} shape(s)", self.selection.len());
                }
                Some(crate::dialogs::CheckAction::Fix(problem, ids)) => self.fix_problem(problem, &ids),
                Some(crate::dialogs::CheckAction::IgnoreFinding(problem, ids)) => self.ignore_finding(problem, &ids),
                Some(crate::dialogs::CheckAction::ShowOutline(issue)) => {
                    self.show_issue(&issue);
                    // The window would sit over the spot it just framed.
                    keep = false;
                }
                Some(crate::dialogs::CheckAction::FixOutline(issue)) => self.fix_issue(&issue),
                Some(crate::dialogs::CheckAction::IgnoreOutline(issue)) => self.ignore_issue(&issue),
                Some(crate::dialogs::CheckAction::Close) => keep = false,
                None => {}
            },
            Dialog::CutBox(d) => {
                let layers: Vec<(usize, String)> = self.doc.palette_layers().into_iter().map(|i| (i, self.doc.layers[i].name.clone())).collect();
                if let Some(o) = d.ui(ctx, &layers, !self.selection.is_empty()) {
                    if matches!(o, Outcome::Ok) {
                        let (margin, radius, layer) = (d.margin, d.radius, d.layer);
                        self.add_cut_box(margin, radius, layer);
                    }
                    keep = false;
                }
            }
            Dialog::Offset(d) => {
                if let Some(o) = d.ui(ctx) {
                    if matches!(o, Outcome::Ok) {
                        let (dist, del, layer) = (d.distance, d.delete_originals, self.current_layer);
                        self.checkpoint_named("Offset");
                        match edit::offset(&mut self.doc, &self.selection, dist, layer, del) {
                            Some(id) => self.selection = BTreeSet::from([id]),
                            None => self.status = "Offset produced nothing (select closed shapes, or use a smaller inward distance)".into(),
                        }
                    }
                    keep = false;
                }
            }
            Dialog::Tool(d) => {
                if let Some(o) = d.ui(ctx, self.fonts.families()) {
                    if matches!(o, Outcome::Ok) {
                        self.apply_tool(d);
                    }
                    keep = false;
                }
            }
            Dialog::PlaceSlots(d) => {
                if let Some(o) = d.ui(ctx) {
                    if matches!(o, Outcome::Ok)
                        && let Some((slots, design)) = edit::slots_and_design(&self.doc, &self.selection)
                    {
                        self.checkpoint_named("Place on each slot");
                        let ids = edit::place_on_slots(&mut self.doc, &slots, &design, d.fit, d.margin, d.keep_original);
                        self.status = format!("Placed the design on {} slot(s). The slots are on a tool layer, so they won't burn.", slots.len());
                        if !ids.is_empty() {
                            self.selection = ids.into_iter().collect();
                        }
                    }
                    keep = false;
                }
            }
            Dialog::CopyAlong(d) => {
                if let Some(o) = d.ui(ctx) {
                    if matches!(o, Outcome::Ok)
                        && let Some((guide, items)) = edit::guide_and_items(&self.doc, &self.selection)
                    {
                        self.checkpoint_named("Copy along path");
                        let copies = edit::copy_along_path(&mut self.doc, &items, guide, d.count, d.rotate);
                        self.status = format!("Placed {} cop{} along the path", d.count, if d.count == 1 { "y" } else { "ies" });
                        self.selection = copies.into_iter().collect();
                    }
                    keep = false;
                }
            }
            Dialog::ShapeEdit(d) => {
                let outcome = d.ui(ctx);
                if d.applied != Some(d.edit) {
                    // Show the current settings in the document.
                    let results = d.results();
                    let count = |p: &er_geom::BezPath| p.elements().len();
                    let before: usize = d.originals.iter().map(|s| count(&s.world_path())).sum();
                    let after: usize = results.iter().map(|(_, p)| count(p)).sum();
                    d.info = format!("{} shape(s): {before} → {after} path points", results.len());
                    for (id, path) in results {
                        if let Some(s) = self.doc.shape_mut(id) {
                            s.kind = ShapeKind::Path(path);
                            s.transform = Affine::IDENTITY;
                        }
                    }
                    d.applied = Some(d.edit);
                }
                match outcome {
                    Some(Outcome::Ok) => keep = false,
                    Some(Outcome::Cancel) => {
                        for orig in &d.originals {
                            if let Some(s) = self.doc.shape_mut(orig.id) {
                                *s = orig.clone();
                            }
                        }
                        keep = false;
                    }
                    None => {}
                }
            }
            Dialog::Box(d) => {
                let (bed_w, bed_h) = self.doc.bed_size;
                if d.sign.font.is_empty() {
                    d.sign.font = self.fonts.default_family();
                }
                if let Some(o) = d.ui(ctx, bed_w - 20.0, self.fonts.families()) {
                    if matches!(o, Outcome::Ok)
                        && let Ok(parts) = d.parts(bed_w - 20.0)
                    {
                        let at = if d.tab == crate::dialogs::MakerTab::Puzzle { d.place_at } else { None };
                        self.add_generated(parts, (bed_w, bed_h), at);
                        if d.tab == crate::dialogs::MakerTab::Sign {
                            self.add_sign_engraving(&d.sign, Point::new(10.0, 10.0));
                        }
                        if d.tab == crate::dialogs::MakerTab::Packaging
                            && let Ok(dieline) = d.dieline()
                        {
                            self.add_score_lines(dieline.folds, Point::new(10.0, 10.0));
                        }
                    }
                    keep = false;
                }
            }
            Dialog::MaterialTest(t) => {
                let bed = self.doc.bed_size;
                t.speed = self.laser.speed(self.prefs.units);
                t.max_speed = self.laser.max_speed();
                match t.ui(ctx, self.laser.device.connected, &self.fonts, self.laser.settings.rapid_speed, &mut self.material_tests) {
                    Some(TestAction::Frame) => {
                        if let Err(e) = self.laser.frame(&t.job(&self.fonts), bed) {
                            self.error(e);
                        }
                    }
                    Some(TestAction::Start) => {
                        if let Err(e) = self.laser.start(&t.job(&self.fonts), bed, "Run the material test?") {
                            self.error(e);
                        }
                    }
                    Some(TestAction::Close) => keep = false,
                    Some(TestAction::Preview) | None => {}
                }
            }
            Dialog::MaterialTestOld(t) => {
                let bed = self.doc.bed_size;
                t.speed = self.laser.speed(self.prefs.units);
                t.max_speed = self.laser.max_speed();
                t.fill_interval = self.laser.settings.fill_interval();
                match t.ui(ctx, self.laser.device.connected) {
                    Some(TestAction::Preview) => {
                        let mut preview = Preview::new(t.job(&self.fonts), "material test (old)".into(), self.laser.settings.rapid_speed, self.prefs.preview_show_travel);
                        preview.set_start(self.laser.preview_start(bed));
                        self.preview = Some(preview);
                    }
                    Some(TestAction::Frame) => {
                        if let Err(e) = self.laser.frame(&t.job(&self.fonts), bed) {
                            self.error(e);
                        }
                    }
                    Some(TestAction::Start) => {
                        if let Err(e) = self.laser.start(&t.job(&self.fonts), bed, "Run the old material test?") {
                            self.error(e);
                        }
                    }
                    Some(TestAction::Close) => keep = false,
                    None => {}
                }
            }
            Dialog::Sections(d) => {
                use crate::dialogs::SectionAction;
                let bed = self.doc.bed_size;
                match d.ui(ctx, bed, self.laser.device.connected) {
                    Some(SectionAction::Preview(k)) => {
                        let mut preview = Preview::new(d.section(k), format!("section {}", k + 1), self.laser.settings.rapid_speed, self.prefs.preview_show_travel);
                        preview.set_start(self.laser.preview_start(bed));
                        self.preview = Some(preview);
                    }
                    Some(SectionAction::Frame(k)) => {
                        if let Err(e) = self.laser.absolute(|l| l.frame(&d.section(k), bed)) {
                            self.error(e);
                        }
                    }
                    Some(SectionAction::Start(k)) => {
                        let title = self.start_title_with_outline_warnings(&format!("Start section {}?", k + 1));
                        match self.laser.absolute(|l| l.start(&d.section(k), bed, &title)) {
                            Ok(true) => {
                                d.done.insert(k);
                                self.status = format!("Sending section {}…", k + 1);
                            }
                            Ok(false) => {}
                            Err(e) => self.error(e),
                        }
                    }
                    Some(SectionAction::Close) => keep = false,
                    None => {}
                }
            }
        }
        if keep && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
    }

    /// Adds (or refreshes) a test square with thirds grid and centre cross for galvo calibration.
    fn add_galvo_calibration_pattern(&mut self) {
        let lens = self.laser.settings.galvo.lens_size.max(10.0);
        let size = (lens - 10.0).max(10.0);
        let centre = Point::new(lens / 2.0, lens / 2.0);
        let layer = if let Some(i) = self.doc.layers.iter().position(|l| l.name == "Calibrate") {
            i
        } else if let Some(i) = self.doc.spare_layer() {
            let l = &mut self.doc.layers[i];
            l.mode = LayerMode::Line;
            l.name = "Calibrate".into();
            i
        } else {
            self.status = "No free layer for the calibration pattern; remove or clear a layer first.".into();
            return;
        };
        self.checkpoint_named("Add galvo calibration pattern");
        // Refresh only the calibration layer, so pressing the button again does not stack copies.
        self.doc.shapes.retain(|s| s.layer != layer);
        {
            let l = &mut self.doc.layers[layer];
            l.name = "Calibrate".into();
            l.mode = LayerMode::Line;
            l.output = true;
            l.visible = true;
            if l.max_power > 20.0 {
                l.min_power = 10.0;
                l.max_power = 20.0;
            }
        }
        let half = size / 2.0;
        let mut grid = er_geom::BezPath::new();
        for f in [1.0 / 3.0, 2.0 / 3.0] {
            let x = centre.x - half + size * f;
            grid.move_to(Point::new(x, centre.y - half));
            grid.line_to(Point::new(x, centre.y + half));
            let y = centre.y - half + size * f;
            grid.move_to(Point::new(centre.x - half, y));
            grid.line_to(Point::new(centre.x + half, y));
        }
        let mark = (size * 0.08).max(2.0);
        grid.move_to(Point::new(centre.x - mark, centre.y));
        grid.line_to(Point::new(centre.x + mark, centre.y));
        grid.move_to(Point::new(centre.x, centre.y - mark));
        grid.line_to(Point::new(centre.x, centre.y + mark));
        let outer = self.doc.add_shape(ShapeKind::Rect { width: size, height: size, corner_radius: 0.0 }, Affine::translate(centre.to_vec2()), layer);
        let inner = self.doc.add_shape(ShapeKind::Path(grid), Affine::IDENTITY, layer);
        let ids: BTreeSet<u64> = [outer, inner].into_iter().collect();
        self.doc.group(&ids);
        self.selection = ids;
        self.current_layer = layer;
        self.status = format!("Calibration pattern added on layer {} ({} mm square). Set low power, then frame and mark it.", er_doc::layer_label(layer), size);
    }

    /// Adds generated parts (box panels, hinge) as one group on a line layer, 10 mm in from the bed corner.
    fn add_generated(&mut self, parts: Vec<(&'static str, er_geom::BezPath)>, bed: (f64, f64), at: Option<Point>) {
        // Cut on the current layer if it cuts lines; otherwise on the first unused layer.
        let layer = if self.doc.layers[self.current_layer].mode == LayerMode::Line {
            self.current_layer
        } else {
            self.doc.spare_layer().unwrap_or(self.current_layer)
        };
        let names: Vec<&str> = parts.iter().map(|(n, _)| *n).collect();
        self.checkpoint_named(&format!("Create {}", if names.len() == 1 { names[0] } else { "box" }));
        let ids: BTreeSet<u64> = parts.into_iter().map(|(_, p)| self.doc.add_shape(ShapeKind::Path(Affine::translate(at.unwrap_or(Point::new(10.0, 10.0)).to_vec2()) * p), Affine::IDENTITY, layer)).collect();
        self.doc.group(&ids);
        if let Some(b) = self.doc.bounds_of(ids.iter().copied())
            && (b.x1 > bed.0 || b.y1 > bed.1)
        {
            self.status = format!("Created {} part(s) on layer {}; they're larger than the work area", ids.len(), er_doc::layer_label(layer));
        } else {
            self.status = format!("Created {} part(s) on layer {}", ids.len(), er_doc::layer_label(layer));
        }
        self.selection = ids;
    }

    /// Keeps the Shape Builder's areas in step with the selection while its tool is on.
    fn refresh_builder(&mut self) {
        if self.canvas.tool != crate::canvas::Tool::ShapeBuilder {
            if self.builder.take().is_some() {
                self.canvas.builder_regions.clear();
            }
            return;
        }
        if self.builder.as_ref().is_some_and(|(r, s, _)| *r == self.revision && *s == self.selection) {
            return;
        }
        let paths: Vec<er_geom::BezPath> = self.builder_ids().iter().filter_map(|id| self.doc.shape(*id)).map(|s| s.world_path()).collect();
        let built = er_geom::curveops::Builder::new(&paths);
        self.canvas.builder_regions = built.as_ref().map(|b| b.outlines().to_vec()).unwrap_or_default();
        if built.is_none() {
            self.status = "Shape Builder: needs two or more overlapping closed shapes".into();
        }
        self.builder = Some((self.revision, self.selection.clone(), built));
    }

    /// Keeps the cut order shown on the design up to date (only while it's shown).
    fn refresh_cut_order(&mut self) {
        if !self.canvas.show_cut_order && self.canvas.tool != crate::canvas::Tool::CutStart {
            self.cut_order_revision = None;
            self.canvas.cut_order.clear();
            return;
        }
        if self.cut_order_revision != Some(self.revision) {
            self.canvas.cut_order = er_job::cut_order(&self.doc);
            self.cut_order_revision = Some(self.revision);
        }
    }

    /// Check Design's fixes: delete copies and tiny shapes.
    fn fix_problem(&mut self, problem: er_doc::check::Problem, ids: &BTreeSet<u64>) {
        use er_doc::check::Problem;
        match problem {
            Problem::Duplicate | Problem::Tiny => {
                self.checkpoint_named(if problem == Problem::Duplicate { "Delete duplicates" } else { "Delete tiny shapes" });
                let n = self.doc.remove_where(|id| ids.contains(&id));
                self.prune_selection();
                self.status = format!("Deleted {n} shape(s)");
            }
            Problem::Overlap | Problem::Outside | Problem::Kerf => return,
        }
        self.revision += 1;
    }

    /// Keeps the list of outlines that won't close up to date. Worked out when the design changes
    /// rather than every frame, because it flattens every shape.
    fn refresh_issues(&mut self) {
        if self.issues_revision == Some(self.revision) {
            return;
        }
        self.issues = er_doc::outline::issues(&self.doc);
        self.issues_revision = Some(self.revision);
        // Follow the problem the interface is showing through edits, or drop the mark once it has
        // been repaired.
        let key = self.issue_focus.as_ref().map(|i| i.key.clone());
        self.issue_focus = key.and_then(|key| self.issues.iter().find(|i| i.key == key).cloned());
    }

    /// Whether the status bar should point out outline warnings. Open strokes are not warnings
    /// any more, so every remaining issue (near-closed gaps, unjoined outlines and fills that
    /// cannot fill) is worth showing where the eye already is.
    fn outlines_need_attention(&self) -> bool {
        !self.issues.is_empty()
    }

    /// Selects an outline and frames the exact spot that stops it closing.
    pub(crate) fn show_issue(&mut self, issue: &er_doc::outline::Issue) {
        let Some(index) = self.issues.iter().position(|i| i.key == issue.key) else {
            self.status = "That problem is no longer there".into();
            return;
        };
        let issue = &self.issues[index];
        // The exact spot, with a little room around it, so even a hairline gap shows.
        self.canvas.zoom_to(issue.focus.inflate(2.0, 2.0));
        self.selection = issue.shapes.clone();
        self.canvas.tool = Tool::Select;
        self.status = format!("Problem {} of {} ({}): {}", index + 1, self.issues.len(), issue.kind.label(), issue.hint);
        self.issue_focus = Some(issue.clone());
    }

    /// Steps to the problem after the one shown (round to the first at the end), for a
    /// double-click on the warning or the status bar.
    fn show_next_issue(&mut self) {
        if self.issues.is_empty() {
            self.issue_focus = None;
            self.status = "Nothing to show: every outline closes".into();
            return;
        }
        let current = self.issue_focus.as_ref().and_then(|f| self.issues.iter().position(|i| i.key == f.key));
        let next = current.map_or(0, |i| (i + 1) % self.issues.len());
        let issue = self.issues[next].clone();
        self.show_issue(&issue);
    }

    /// Hides an outline warning for this design (saved with the project and undoable).
    pub(crate) fn ignore_issue(&mut self, issue: &er_doc::outline::Issue) {
        if self.doc.is_issue_ignored(&issue.key) {
            return;
        }
        self.checkpoint_named("Ignore outline warning");
        self.doc.ignore_issue(&issue.key);
        if self.issue_focus.as_ref().is_some_and(|focused| focused.key == issue.key) {
            self.issue_focus = None;
        }
        self.refresh_issues();
        let left = self.issues.len();
        self.status = if left == 0 {
            format!("Ignored: {} (saved with the design)", issue.hint)
        } else {
            format!("Ignored: {}. {left} outline warning(s) left; Check Design shows them", issue.hint)
        };
    }

    /// Hides a Design Check finding (duplicates, overlaps, tiny or outside shapes) for this design.
    pub(crate) fn ignore_finding(&mut self, problem: er_doc::check::Problem, ids: &BTreeSet<u64>) {
        let key = er_doc::check::finding_key(problem, ids);
        if self.doc.is_issue_ignored(&key) {
            return;
        }
        self.checkpoint_named("Ignore design check warning");
        self.doc.ignore_issue(&key);
        self.status = format!("Ignored design check warning: {}", problem.describe());
    }

    /// Non-ignored outline warnings for the open design. With Burn selected shapes only on, only
    /// warnings touching the selection matter for the job about to run.
    pub(crate) fn current_outline_warnings(&mut self) -> Vec<er_doc::outline::Issue> {
        self.refresh_issues();
        if self.laser.settings.cut_selected {
            self.issues
                .iter()
                .filter(|issue| issue.shapes.iter().any(|id| self.selection.contains(id)))
                .cloned()
                .collect()
        } else {
            self.issues.clone()
        }
    }

    /// A short bulleted list of outline warnings for the confirmation dialogs, or None.
    pub(crate) fn outline_warning_summary(issues: &[er_doc::outline::Issue]) -> Option<String> {
        if issues.is_empty() {
            return None;
        }
        let count = issues.len();
        let mut text = format!("This design has {count} outline warning{}:\n", if count == 1 { "" } else { "s" });
        for issue in issues.iter().take(6) {
            text.push_str(&format!("\u{2022} Layer {}: {}\n", er_doc::layer_label(issue.layer), issue.hint));
        }
        if count > 6 {
            text.push_str(&format!("\u{2022} \u{2026} and {} more\n", count - 6));
        }
        text.push_str("You can review, fix or ignore them in Check Design (Laser menu).");
        Some(text)
    }

    /// A start confirmation title with pending outline warnings before the question.
    fn start_title_with_outline_warnings(&mut self, title: &str) -> String {
        match Self::outline_warning_summary(&self.current_outline_warnings()) {
            Some(warnings) => format!("{warnings}\n\nDo you want to continue?\n\n{title}"),
            None => title.to_string(),
        }
    }

    /// Applies the repair offered for a problem, then says what is left.
    pub(crate) fn fix_issue(&mut self, issue: &er_doc::outline::Issue) {
        let Some(fix) = issue.fix else {
            self.status = "This problem needs a manual fix".into();
            return;
        };
        let ids: BTreeSet<u64> = issue.shapes.iter().copied().filter(|id| self.doc.shape(*id).is_some()).collect();
        if ids.is_empty() {
            self.status = "The shapes for this problem are no longer there".into();
            self.issue_focus = None;
            return;
        }
        self.selection = ids.clone();
        let before = self.doc.shapes.len();
        let mut closed = 0;
        match fix {
            er_doc::outline::Fix::Join { .. } => {
                self.checkpoint_named("Join outline");
                self.selection = edit::auto_join(&mut self.doc, &ids, er_doc::outline::JOIN_TOL);
            }
            er_doc::outline::Fix::JoinClose => {
                self.checkpoint_named("Join and close outline");
                let (sel, _merged, n) = edit::close_shape(&mut self.doc, &ids, 1.0);
                self.selection = sel;
                closed = n;
            }
            er_doc::outline::Fix::Close => {
                self.checkpoint_named("Close outline");
                closed = edit::close_paths(&mut self.doc, &ids, er_doc::outline::JOIN_TOL);
            }
            er_doc::outline::Fix::CloseGap => {
                self.checkpoint_named("Close gap");
                closed = edit::close_paths(&mut self.doc, &ids, f64::INFINITY);
            }
        }
        self.issue_focus = None;
        self.refresh_issues();
        let what = fix.label().to_lowercase();
        if closed == 0 && self.doc.shapes.len() == before {
            self.status = format!("Could not {what} automatically: select the outline and repair it by hand");
            return;
        }
        let left = self.issues.len();
        self.status = if left == 0 {
            format!("Fixed - {what}. Every outline closes now")
        } else if self.outlines_need_attention() {
            format!("Fixed - {what}. {left} problem(s) left; double-click the warning for the next")
        } else {
            format!("Fixed - {what}. {left} problem(s) left; Check Design (Laser menu) shows them")
        };
    }

    /// Cut Box: a rectangle around the selection (or the whole design) on `layer`, or on a new
    /// layer after all the others so it's cut last.
    fn add_cut_box(&mut self, margin: f64, radius: f64, layer: Option<usize>) {
        let layer = layer.or_else(|| {
            let last = self.doc.shapes.iter().map(|s| s.layer).filter(|l| !er_doc::is_tool_layer(*l)).max();
            last.map(|l| l + 1).filter(|l| !er_doc::is_tool_layer(*l) && !self.doc.layers[*l].added).or_else(|| self.doc.spare_layer())
        });
        let Some(layer) = layer else {
            self.status = "All layers are in use: choose one of them for the cut box".into();
            return;
        };
        self.checkpoint_named("Cut box");
        let new_layer = !self.doc.layers[layer].added && !self.doc.shapes.iter().any(|s| s.layer == layer);
        if new_layer {
            let l = &mut self.doc.layers[layer];
            l.added = true;
            l.mode = er_doc::LayerMode::Line;
        }
        match edit::cut_box(&mut self.doc, &self.selection, margin, radius, layer) {
            Some(id) => {
                self.selection = BTreeSet::from([id]);
                self.current_layer = layer;
                self.status = format!("Added a cut box on layer {}", er_doc::layer_label(layer));
            }
            None => self.status = "Nothing to put a cut box around".into(),
        }
        self.revision += 1;
    }

    /// The shapes the Shape Builder works on, in document order: the selected ones, or with fewer
    /// than two selected, every shape that can be seen (not pictures, hidden layers or the tool
    /// layers).
    fn builder_ids(&self) -> Vec<u64> {
        let usable = |s: &&Shape| !matches!(s.kind, ShapeKind::Image { .. }) && !er_doc::is_tool_layer(s.layer) && self.doc.layers.get(s.layer).is_some_and(|l| l.visible);
        let selected: Vec<u64> = self.doc.shapes.iter().filter(|s| self.selection.contains(&s.id)).filter(usable).map(|s| s.id).collect();
        if selected.len() >= 2 {
            return selected;
        }
        self.doc.shapes.iter().filter(usable).map(|s| s.id).collect()
    }

    /// Shape Builder: merges the areas under `points` into one shape (or with `delete`, removes
    /// them). The selected shapes are replaced by the merged shape and what's left of each.
    fn shape_build(&mut self, points: &[Point], delete: bool) {
        let ids = self.builder_ids();
        let Some((_, _, Some(builder))) = &self.builder else { return };
        let mut picked: Vec<usize> = Vec::new();
        for p in points {
            if let Some(i) = builder.region_at(*p)
                && !picked.contains(&i)
            {
                picked.push(i);
            }
        }
        if picked.is_empty() {
            self.status = "Shape Builder: click inside an outlined area".into();
            return;
        }
        let built = builder.apply(&picked, delete);
        let layer_of = |i: usize| ids.get(i).and_then(|id| self.doc.shape(*id)).map(|s| s.layer).unwrap_or(self.current_layer);
        let mut added: Vec<(er_geom::BezPath, usize)> = built.rest.into_iter().map(|(i, p)| (p, layer_of(i))).collect();
        if let Some((p, owner)) = built.merged {
            added.push((p, layer_of(owner)));
        }
        self.checkpoint_named(if delete { "Shape Builder delete" } else { "Shape Builder merge" });
        self.doc.remove_where(|id| ids.contains(&id));
        self.selection = added.into_iter().map(|(p, layer)| self.doc.add_shape(ShapeKind::Path(p), Affine::IDENTITY, layer)).collect();
        self.status = if delete { format!("Deleted {} area(s)", picked.len()) } else { format!("Merged {} area(s) into one shape", picked.len()) };
    }

    /// The first layer nothing is on yet, set up for `mode` (or the current layer if all are used).
    pub(crate) fn spare_layer(&mut self, mode: LayerMode, name: &str) -> usize {
        match self.doc.spare_layer() {
            Some(i) => {
                let l = &mut self.doc.layers[i];
                l.mode = mode;
                if !name.is_empty() {
                    l.name = name.into();
                }
                i
            }
            None => self.current_layer,
        }
    }

    /// A generated sign's border band and fitted text, on an engrave layer, grouped with the sign
    /// just created (the selection). `at` is the sign's top-left corner.
    /// Fold lines for a dieline made by `add_generated` at `at`: on a Score layer (low power, so
    /// they mark the card without cutting through), grouped with the outline.
    fn add_score_lines(&mut self, folds: er_geom::BezPath, at: Point) {
        let fresh = !self.doc.layers.iter().any(|l| l.name == "Score");
        let layer = self.doc.layers.iter().position(|l| l.name == "Score").unwrap_or_else(|| self.spare_layer(LayerMode::Line, "Score"));
        if fresh {
            // A light pass: fast and low, to be tuned on the card in use.
            let l = &mut self.doc.layers[layer];
            l.min_power = l.min_power.min(5.0);
            l.max_power = 8.0;
            l.speed = l.speed.max(100.0);
        }
        let mut ids = self.selection.clone();
        ids.insert(self.doc.add_shape(ShapeKind::Path(Affine::translate(at.to_vec2()) * folds), Affine::IDENTITY, layer));
        self.doc.group(&ids);
        self.selection = ids;
        self.status = format!("{}; fold lines on layer {} (Score) to mark at low power", self.status, er_doc::layer_label(layer));
    }

    fn add_sign_engraving(&mut self, sign: &crate::dialogs::SignSettings, at: Point) {
        let centre = at + er_geom::Vec2::new(sign.width / 2.0, sign.height / 2.0);
        let layer = self.spare_layer(LayerMode::Fill, "Engrave");
        let mut ids = self.selection.clone();
        if let Some(band) = sign.border() {
            ids.insert(self.doc.add_shape(ShapeKind::Path(band), Affine::translate(centre.to_vec2()), layer));
        }
        let text = sign.text.trim();
        if !text.is_empty() {
            let style = er_doc::TextStyle::default();
            let (room_w, room_h) = sign.text_box();
            // Measure at the largest size, then shrink to fit.
            if let Some(outline) = self.fonts.outline(text, &sign.font, sign.text_height, false, false, &style)
                && let Some(b) = er_geom::bounds(&outline)
            {
                let k = (room_w / b.width().max(1e-9)).min(room_h / b.height().max(1e-9)).min(1.0);
                let height = sign.text_height * k;
                if let Some(outline) = self.fonts.outline(text, &sign.font, height, false, false, &style) {
                    let kind = ShapeKind::Text { text: text.to_string(), font: sign.font.clone(), height, bold: false, italic: false, style, outline };
                    ids.insert(self.doc.add_shape(kind, Affine::translate(centre.to_vec2()), layer));
                }
            }
        }
        if ids.len() > self.selection.len() {
            self.doc.group(&ids);
            self.selection = ids;
            self.status = format!("Created the sign: cut on its own layer, border and text engraved on layer {}", er_doc::layer_label(layer));
        }
    }

    fn preview_window(&mut self, ctx: &egui::Context) {
        let speed = self.laser.speed(self.prefs.units);
        let bed = self.doc.bed_size;
        let preview_bed = self.laser.machine(bed).bed;
        let connected = self.laser.device.connected;
        let action = match &mut self.preview {
            Some(preview) => preview.ui(ctx, preview_bed, connected, speed),
            None => return,
        };
        match action {
            Some(PreviewAction::Close) => self.preview = None,
            Some(PreviewAction::Frame) => {
                let r = match &self.preview {
                    Some(preview) => self.laser.frame(&preview.job, bed),
                    None => Ok(()),
                };
                if let Err(e) = r {
                    self.error(e);
                }
            }
            Some(PreviewAction::Start) => {
                let title = match &self.preview {
                    Some(preview) => format!("Start the {}?", preview.title),
                    None => return,
                };
                let title = self.start_title_with_outline_warnings(&title);
                let r = match &self.preview {
                    Some(preview) => self.laser.start(&preview.job, bed, &title),
                    None => Ok(false),
                };
                if let Err(e) = r {
                    self.error(e);
                }
            }
            None => {}
        }
        // Remember the preview's Show travel choice for the next preview.
        if let Some(p) = &self.preview {
            self.prefs.preview_show_travel = p.show_travel;
        }
    }

    fn apply_canvas_actions(&mut self, actions: Vec<CanvasAction>) {
        // Edits on the canvas (a drag, say) change the design after their undo checkpoint, so the
        // revision must move again for what follows it (cut order, Check Design) to see the change.
        let edits = actions.iter().any(|a| !matches!(a, CanvasAction::SetSelection(_) | CanvasAction::TextAt(_) | CanvasAction::EditText(_) | CanvasAction::Status(_) | CanvasAction::MoveLaser(_) | CanvasAction::Checkpoint(_)));
        if edits {
            self.revision += 1;
        }
        for action in actions {
            match action {
                CanvasAction::Checkpoint(label) => self.checkpoint_named(label),
                CanvasAction::AddShape { kind, transform } => {
                    let copies = self.canvas.symmetry.copies();
                    let mut ids = BTreeSet::from([self.doc.add_shape(kind.clone(), transform, self.current_layer)]);
                    for c in copies {
                        ids.insert(self.doc.add_shape(kind.clone(), c * transform, self.current_layer));
                    }
                    if ids.len() > 1 {
                        self.doc.group(&ids);
                    }
                    self.selection = ids;
                }
                CanvasAction::Erase(points, radius) => self.erase_images(&points, radius),
                CanvasAction::EraseColour(at) => self.erase_colour(at),
                CanvasAction::Transform(t) => edit::transform(&mut self.doc, &self.selection, t),
                CanvasAction::SetSelection(sel) => self.set_selection(sel),
                CanvasAction::SelectConnected { ids, count, add } => {
                    let mut sel = if add { self.selection.clone() } else { BTreeSet::new() };
                    sel.extend(ids);
                    self.set_selection(sel);
                    let total = self.selection.len();
                    let key = if cfg!(target_os = "macos") { "Cmd+G" } else { "Ctrl+G" };
                    self.status = if total > count {
                        // Shapes in a group come with the run, so say so: the group is selected too.
                        format!("{count} connected shapes selected, with their groups ({total} shapes) - Tools > Auto-Join makes them one outline")
                    } else {
                        format!("{count} connected shapes selected - press {key} to group them, or Tools > Auto-Join to make them one outline")
                    };
                }
                CanvasAction::SelectComponent { id, at, add } => {
                    self.checkpoint_named("Break Apart");
                    if let Some(picked) = edit::break_apart_component(&mut self.doc, id, at) {
                        let mut sel = if add { self.selection.clone() } else { BTreeSet::new() };
                        sel.extend(picked);
                        self.set_selection(sel);
                        self.status = "Component selected - the other parts of the compound path are now separate shapes (Undo restores it)".into();
                    }
                }
                CanvasAction::TextAt(p) => self.open_text_dialog(None, p),
                CanvasAction::EditText(id) => self.open_text_dialog(Some(id), Point::ORIGIN),
                CanvasAction::SetPath(id, path) => {
                    if let Some(s) = self.doc.shape_mut(id) {
                        s.kind = ShapeKind::Path(path);
                        s.transform = Affine::IDENTITY;
                    }
                }
                CanvasAction::Status(text) => self.status = text,
                CanvasAction::MoveLaser(p) => {
                    if self.laser.device.connected {
                        if !self.laser.move_to_design(self.doc.bed_size, p) {
                            self.status = "That's outside the work area: the head went to the nearest edge instead".into();
                        }
                    } else {
                        self.status = "Connect to the laser to position the head".into();
                    }
                }
                CanvasAction::SetGuides(guides) => self.doc.guides = guides,
                CanvasAction::Dimension(a, b) => self.add_dimension(a, b),
                CanvasAction::CutStart(p, tolerance, reverse) => match edit::outline_near(&self.doc, p, tolerance) {
                    Some(id) => {
                        self.checkpoint_named(if reverse { "Reverse cut direction" } else { "Set cut start" });
                        let s = self.doc.shape_mut(id).expect("found above");
                        let local = s.transform.inverse() * p;
                        let cut = s.cut.get_or_insert_default();
                        if reverse {
                            cut.reverse = !cut.reverse;
                        } else {
                            cut.point = Some(local);
                        }
                        self.revision += 1;
                        self.status = if reverse { "Cut direction reversed".into() } else { "Cut start set".into() };
                    }
                    None => self.status = "Click on a shape's outline".into(),
                },
                CanvasAction::Trim(p, tolerance) => {
                    let mut changed = self.doc.clone();
                    match edit::trim_at(&mut changed, p, tolerance) {
                        Some(id) => {
                            self.checkpoint_named("Trim");
                            let gone = changed.shape(id).is_none();
                            self.doc = changed;
                            self.selection.retain(|s| *s != id || !gone);
                            self.status = if gone { "Trimmed away the last piece".into() } else { "Trimmed".into() };
                        }
                        None => self.status = "Nothing to trim there: click a piece of outline between lines that cross it".into(),
                    }
                }
                CanvasAction::Extend(p, tolerance) => {
                    let mut changed = self.doc.clone();
                    match edit::extend_at(&mut changed, p, tolerance) {
                        Some(_) => {
                            self.checkpoint_named("Extend");
                            self.doc = changed;
                            self.status = "Extended".into();
                        }
                        None => self.status = "Nothing to extend there: click near the end of an open line with another outline ahead of it".into(),
                    }
                }
                CanvasAction::ShapeBuild { points, delete } => self.shape_build(&points, delete),
                CanvasAction::Knife(a, b) => {
                    let mut changed = self.doc.clone();
                    let pieces = edit::knife(&mut changed, a, b);
                    if pieces.is_empty() {
                        self.status = "The cut didn't go right across any shape".into();
                    } else {
                        self.checkpoint_named("Knife");
                        self.doc = changed;
                        self.status = format!("Cut into {} pieces", pieces.len());
                        self.selection = pieces.into_iter().collect();
                    }
                }
                CanvasAction::RoundCorner(id, vertex) => {
                    let radius = self.corner_radius;
                    let mut changed = self.doc.clone();
                    let style = self.corner_style;
                    if edit::set_corner(&mut changed, id, vertex, radius, style) {
                        self.checkpoint_named(match (radius > 0.0, style) {
                            (false, _) => "Sharpen corner",
                            (true, er_geom::CornerStyle::Round) => "Round corner",
                            (true, er_geom::CornerStyle::Chamfer) => "Chamfer corner",
                        });
                        self.doc = changed;
                        self.status = if radius > 0.0 { format!("Corner radius set to {}", self.prefs.units.format(radius)) } else { "Corner made sharp".into() };
                    } else {
                        self.status = "That corner already has this radius".into();
                    }
                }
            }
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let u = self.prefs.units;
            if let Some(p) = self.cursor {
                let k = u.mm_per_unit();
                let (x, y) = self.display_axes().to_machine(p);
                ui.monospace(format!("x: {:.2}, y: {:.2} {}", x / k, y / k, u.suffix().trim()));
            }
            ui.separator();
            // Outlines that won't close are reported where the eye already is, and repaired or
            // stepped through without opening a window. Before the status text, so a long message
            // never pushes the warning out of sight.
            if self.outlines_need_attention() {
                let n = self.issues.len();
                let text = egui::RichText::new(format!("\u{26a0} {n} outline warning{}", if n == 1 { "" } else { "s" })).color(Color32::from_rgb(250, 200, 70));
                let mut hover: Vec<String> = self.issues.iter().take(8).map(|i| format!("\u{2022} Layer {}: {}", er_doc::layer_label(i.layer), i.hint)).collect();
                if n > hover.len() {
                    hover.push(format!("\u{2026} and {} more", n - hover.len()));
                }
                hover.push(String::new());
                hover.push("Double-click to zoom in on the first warning; double-click again for the next.".into());
                hover.push("Check Design (Laser menu) lists them all, with Fix and Ignore.".into());
                let warning = ui.add(egui::Label::new(text).selectable(false).sense(egui::Sense::click())).tip(hover.join("\n"));
                if warning.double_clicked() {
                    self.show_next_issue();
                }
            }
            if let Some(issue) = self.issue_focus.clone() {
                if let Some(label) = issue.fix_label()
                    && ui.add(egui::Button::new(format!("Fix: {label}")).small()).tip("Repair the highlighted outline").clicked()
                {
                    self.fix_issue(&issue);
                }
                if ui
                    .add(egui::Button::new("Ignore").small())
                    .tip("Hide this outline warning for this design (saved with the project; Undo brings it back)")
                    .clicked()
                {
                    self.ignore_issue(&issue);
                }
            }
            if self.outlines_need_attention() || self.issue_focus.is_some() {
                ui.separator();
            }
            // With problems to look at, the message itself steps through them (as the warning
            // does), so a single open outline on a cutting layer can still be stepped to.
            if self.issues.is_empty() {
                ui.label(&self.status);
            } else {
                let status = ui
                    .add(egui::Label::new(&self.status).selectable(false).sense(egui::Sense::click()))
                    .tip("Double-click to step through the outline warnings");
                if status.double_clicked() {
                    self.show_next_issue();
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(format!("Zoom {:.0}%", self.canvas.view.zoom / 1.5 * 100.0));
                if let Some(b) = self.doc.bounds_of(self.selection.iter().copied()) {
                    ui.label(format!("{} × {}", u.format(b.width()), u.format(b.height())));
                }
            });
        });
    }
}

/// Whether `ext` is another program's project (LightBurn, RDWorks or LaserPecker).
fn is_other_project(ext: &str) -> bool {
    er_io::lightburn::EXTENSIONS.contains(&ext) || er_io::rld::EXTENSIONS.contains(&ext) || er_io::lp2::EXTENSIONS.contains(&ext)
}

/// What a frame was made from: the design revision and the selection.
type FrameKey = (u64, BTreeSet<u64>);

impl eframe::App for EtchRayApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        crate::startup::frame_shown();
        let ctx = ui.ctx().clone();
        if let Some(rx) = &self.update_rx {
            match rx.try_recv() {
                Ok(latest) => {
                    self.update_dialog = Some(UpdateDialog::Available(latest));
                    self.update_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.update_rx = None,
            }
        }
        if let Some(rx) = &self.manual_update_rx {
            match rx.try_recv() {
                Ok(result) => {
                    self.manual_update_rx = None;
                    if self.pending_update.is_some() {
                        // The user chose Later; don't offer the same update again.
                    } else {
                        match result {
                            Ok(crate::update::UpdateCheck::Newer(latest)) => {
                                self.status = format!("Update available: EtchRay {}.", latest.version);
                                self.update_dialog = Some(UpdateDialog::Available(latest));
                            }
                            Ok(crate::update::UpdateCheck::UpToDate { .. }) => {
                                self.status = format!("EtchRay {} is up to date.", crate::build_info::VERSION);
                                self.update_dialog = Some(UpdateDialog::UpToDate);
                            }
                            Ok(crate::update::UpdateCheck::Ahead { latest }) => {
                                self.status = format!("EtchRay {} is newer than the latest release ({}).", crate::build_info::VERSION, latest);
                                self.update_dialog = Some(UpdateDialog::Ahead { latest });
                            }
                            Err(e) => {
                                self.status = format!("Couldn't check for updates: {e}");
                                self.update_dialog = Some(UpdateDialog::Failed(e));
                            }
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.manual_update_rx = None;
                    let message = "The update check stopped unexpectedly.".to_string();
                    self.status = format!("Couldn't check for updates: {message}");
                    self.update_dialog = Some(UpdateDialog::Failed(message));
                }
            }
        }
        let install_event = self.install_rx.as_ref().map(|rx| rx.try_recv());
        match install_event {
            Some(Ok(crate::update::InstallEvent::Progress(stage))) => {
                if let Some(UpdateDialog::Installing { stage: current, .. }) = &mut self.update_dialog {
                    *current = stage;
                }
            }
            Some(Ok(crate::update::InstallEvent::Finished(result))) => {
                self.install_rx = None;
                match result {
                    Ok(crate::update::InstallOutcome::Installed { version, restart }) => {
                        self.status = format!("EtchRay {version} installed. Restart EtchRay to use it.");
                        self.pending_update = Some(PendingUpdate { version: version.clone(), restart: Some(restart) });
                        self.update_dialog = Some(UpdateDialog::Installed { version, staged: false });
                    }
                    Ok(crate::update::InstallOutcome::AppImage { version, old_path, new_path, links }) => {
                        self.status = format!("EtchRay {version} downloaded to {}.", new_path.display());
                        let update_links = !links.is_empty();
                        self.update_dialog = Some(UpdateDialog::AppImageReady {
                            version,
                            old_path,
                            new_path,
                            links,
                            remove_old: true,
                            update_links,
                            error: None,
                        });
                    }
                    Ok(crate::update::InstallOutcome::Staged { version }) => {
                        self.status = format!("EtchRay {version} is ready to install. Closing EtchRay to finish.");
                        self.pending_update = Some(PendingUpdate { version: version.clone(), restart: None });
                        self.update_dialog = Some(UpdateDialog::Installed { version: version.clone(), staged: true });
                        // The Windows helper is already waiting for this process to exit. Close now
                        // (asking about unsaved work first) so it replaces the old files and restarts.
                        if !self.close_for_update_restart(&ctx) {
                            self.status = format!("EtchRay {version} is ready to install. Restart EtchRay to finish.");
                        }
                    }
                    Err(error) => {
                        let (version, page) = match &self.update_dialog {
                            Some(UpdateDialog::Installing { release, .. }) => (release.version.clone(), release.page.clone()),
                            _ => (String::new(), crate::update::RELEASES_URL.to_string()),
                        };
                        self.fail_install(version, page, error);
                    }
                }
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.install_rx = None;
                let (version, page) = match &self.update_dialog {
                    Some(UpdateDialog::Installing { release, .. }) => (release.version.clone(), release.page.clone()),
                    _ => (String::new(), crate::update::RELEASES_URL.to_string()),
                };
                self.fail_install(version, page, "The update download stopped unexpectedly.".into());
            }
            _ => {}
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            self.show_settings = true;
        }
        if let Some(bed) = self.laser.poll()
            && bed != self.doc.bed_size {
                self.doc.bed_size = bed;
                self.canvas.request_fit();
                self.status = format!("Work area for {}: {:.0} × {:.0} mm", self.laser.profile_name(), bed.0, bed.1);
            }
        // Foot pedal / start input: first press frames the job, second press marks it, and after
        // the mark finishes the next press frames again.
        if !self.laser.device.connected {
            self.pedal_mark = false;
            self.pedal_waiting_start = false;
            self.pedal_mark_running = false;
        } else {
            if self.pedal_waiting_start {
                if self.laser.device.job_running() {
                    self.pedal_waiting_start = false;
                    self.pedal_mark_running = true;
                } else if self.laser.device.jobs_completed > self.pedal_jobs_baseline {
                    self.pedal_waiting_start = false;
                    self.pedal_mark = false;
                }
            }
            if self.pedal_mark_running && !self.laser.device.job_running() {
                self.pedal_mark_running = false;
                self.pedal_mark = false;
            }
        }
        if std::mem::take(&mut self.laser.device.start_requests) > 0
            && self.laser.device.connected
            && !self.laser.device.job_running()
        {
            let bed = self.doc.bed_size;
            if self.pedal_mark {
                match self.design_job().and_then(|job| self.laser.start_now(&job, bed, "Start this job from the start input?")) {
                    Ok(true) => {
                        self.laser.lp2_frame_until.set(None);
                        self.status = "Sending job…".into();
                        self.after_job_sent();
                        self.pedal_waiting_start = true;
                        self.pedal_jobs_baseline = self.laser.device.jobs_completed;
                    }
                    Ok(false) => {}
                    Err(e) => self.error(e),
                }
            } else {
                match self.design_job().and_then(|job| self.laser.frame(&job, bed)) {
                    Ok(()) => {
                        self.pedal_mark = true;
                        self.status = "Framing (start input); press again to mark".into();
                    }
                    Err(e) => self.error(e),
                }
            }
        }
        let machine_moving = self.laser.device.job_running()
            || self.laser.device.state.as_ref().is_some_and(|s| crate::keep_awake::state_is_moving(&s.state));
        self.keep_awake.update(self.prefs.keep_awake, machine_moving);
        self.follow_lp2_frame(&ctx);
        // Files dropped onto the window are imported.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for path in dropped {
            if let Err(e) = self.import_file(&path) {
                self.error(format!("Could not import {}: {e}", path.display()));
            }
        }
        self.shortcuts(&ctx);
        self.remote_tick(&ctx);
        self.mcp_tick(&ctx);
        self.crash_safety(&ctx);
        // Only when it changes: every window command makes egui draw another frame, so sending it
        // each frame kept the window redrawing non-stop (high processor use while idle).
        let title = self.title();
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
        self.canvas.snap_to_grid = self.prefs.snap_to_grid;
        self.canvas.snap_to_objects = self.prefs.snap_to_objects;
        self.canvas.grid_mm = self.prefs.grid_mm;
        self.canvas.dark_board = match self.prefs.board {
            BoardTheme::MatchTheme => match self.prefs.scheme {
                ColorScheme::EtchRayLight => false,
                ColorScheme::EtchRayDark => true,
                ColorScheme::Custom => luma(self.prefs.custom_bg) < 128.0,
                ColorScheme::Original => ctx.theme() == egui::Theme::Dark,
            },
            BoardTheme::Light => false,
            BoardTheme::Dark => true,
        };
        self.canvas.show_rulers = self.prefs.show_rulers;
        self.canvas.smart_guides = self.prefs.smart_guides;
        self.canvas.burn_preview = self.prefs.burn_preview;
        self.canvas.spot_mm = self.laser.settings.spot_size;
        self.canvas.fill_interval = self.laser.settings.fill_interval();
        self.canvas.units = self.prefs.units;
        let rotary_area = self.laser.rotary_workarea();
        if self.canvas.workarea != rotary_area {
            self.canvas.workarea = rotary_area;
            self.canvas.request_fit();
        }
        self.canvas.axes = self.display_axes();
        self.canvas.allow_move = self.prefs.allow_move;
        self.canvas.allow_size = self.prefs.allow_size;
        self.canvas.allow_rotate = self.prefs.allow_rotate;
        self.canvas.allow_shear = self.prefs.allow_shear;
        let shown_bed = self.canvas.workarea.unwrap_or(self.doc.bed_size);
        self.canvas.machine_origin = self.laser.has_machine().then(|| self.laser.machine(shown_bed).to_design((0.0, 0.0)));
        // While Trace Image is open, its result shows on the design as it'll be made.
        self.refresh_builder();
        self.refresh_cut_order();
        // Outlines that won't close are looked for once the design settles: the pass flattens every
        // shape, which would stutter a drag on a busy drawing.
        if !ctx.input(|i| i.pointer.any_down()) {
            self.refresh_issues();
        }
        self.canvas.issue = self.issue_focus.clone();
        self.canvas.highlight = match &self.dialog {
            Some(Dialog::Trace(d)) => d.result.clone(),
            _ => None,
        };

        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::top("toolbar").show(ui, |ui| self.top_toolbar(ui));
        egui::Panel::top("editbar").show(ui, |ui| {
            egui::ScrollArea::horizontal().show(ui, |ui| self.edit_bar(ui));
        });
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        // Drag the right edge to widen it; it remembers its width.
        // As many icon columns as the strip is wide; never narrower than the window height needs.
        // The panel's remembered width is keyed by that column count, so it snaps narrower or wider
        // when the window height changes how many columns are needed; manual widening sticks until then.
        let min_width = Self::left_toolbar_min_width(ui.available_height());
        let panel_id = egui::Id::unique(("tools", min_width as u32));
        egui::Panel::left(panel_id).resizable(true).default_size(min_width).size_range(min_width..=240.0).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.left_toolbar(ui));
        });
        let bed = self.doc.bed_size;
        self.camera.update(&ctx);
        let (laser_action, camera_action) = self.right_panels(ui, bed);
        if let Some(a) = laser_action {
            self.laser_action(a);
        }
        match camera_action {
            Some(CameraAction::MarkTarget(job)) => {
                if let Err(e) = self.laser.absolute(|l| l.start(&job, bed, "Mark the camera alignment target? Cover the bed with scrap material first.")) {
                    self.error(e);
                }
            }
            Some(CameraAction::Detected(items)) => self.add_slots(&items),
            None => {}
        }
        let head = self.laser.head_position(bed);
        let overlay = self.camera.overlay(bed);
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let (actions, cursor, response) = self.canvas.ui(ui, &self.doc, &self.selection, head, overlay.as_ref());
            self.cursor = cursor.or(self.cursor);
            self.apply_canvas_actions(actions);
            response.context_menu(|ui| self.context_menu(ui));
        });
        self.dialogs(&ctx);
        self.params_window(&ctx);
        self.enforce_constraints();
        self.preview_window(&ctx);
        self.camera.alignment_window(&ctx, bed);
        self.cut_editor_window(&ctx);
        self.material_name_window(&ctx);
        self.material_editor_window(&ctx);
        self.material_delete_window(&ctx);
        self.remove_layer_window(&ctx);
        self.settings_window(&ctx);
        self.mcp_confirm_window(&ctx);
        self.share_window(&ctx);
        self.about_window(&ctx);
        self.update_window(&ctx);
        self.laser.grbl_config_window(&ctx);
        if self.show_rotary {
            let mut open = true;
            self.laser.rotary_window(&ctx, &mut open);
            self.show_rotary = open;
        }
        if self.show_devices {
            let mut open = true;
            let mut bed = self.doc.bed_size;
            let u = self.prefs.units;
            if self.laser.devices_window(&ctx, &mut open, &mut bed, u) {
                let now = ctx.input(|i| i.time);
                self.checkpoint_merged("Work area", now);
                self.doc.bed_size = bed;
            }
            self.show_devices = open;
        }
        if std::mem::take(&mut self.laser.request_galvo_pattern) {
            self.add_galvo_calibration_pattern();
        }
        if let Some(path) = self.startup_file.take() {
            // A project opens; anything else (pictures, vectors) is imported.
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(PROJECT_EXTENSION)) {
                self.open_path(path);
            } else if let Err(e) = self.import_file(&path) {
                self.error(format!("Could not import {}: {e}", path.display()));
            }
        }
        self.farm.poll(&ctx);
        self.farm.ui(&ctx);
        self.queue_tick(&ctx);
        if let Some(p) = self.pixscan.ui(&ctx) {
            self.add_pixscan(p);
        }
        if self.printcut.open {
            let bed = self.doc.bed_size;
            let head = self.laser.absolute(|l| l.head_position(bed));
            let action = self.printcut.ui(&ctx, &self.doc, &self.selection, bed, head, self.laser.device.connected);
            if let Some(action) = action {
                self.printcut_action(action);
            }
        }
        if let Some(upload) = self.uploads.first_mut() {
            use crate::upload::UploadOutcome;
            match upload.ui(&ctx) {
                UploadOutcome::Open => {}
                UploadOutcome::Cancel => {
                    self.uploads.remove(0);
                }
                UploadOutcome::Add => {
                    let upload = self.uploads.remove(0);
                    self.place_upload(upload);
                }
            }
        }
        self.frame_watch.frame(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.restart_after_update
            && let Some(path) = self.pending_update.as_ref().and_then(|update| update.restart.as_ref())
        {
            let _ = std::process::Command::new(path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, DEVICES_KEY, &self.laser.store());
        eframe::set_value(storage, REMOTE_KEY, &self.remote_settings);
        eframe::set_value(storage, MCP_KEY, &self.mcp_settings);
        eframe::set_value(storage, FARM_SETTINGS_KEY, &self.farm.settings);
        eframe::set_value(storage, MATERIAL_LIBRARY_KEY, &self.library);
        eframe::set_value(storage, MATERIAL_TEST_LIBRARY_KEY, &self.material_tests);
        eframe::set_value(storage, CAMERA_KEY, &self.camera.settings);
        eframe::set_value(storage, VIEW_KEY, &self.prefs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::{CutTestSettings, EngraveTestSettings, TestPreset, TestTab};

    #[test]
    fn settings_export_includes_material_tests_and_imports_old_preferences() {
        let mut tests = MaterialTestLibrary::default();
        tests.cut.push(TestPreset { name: "Ply".into(), settings: CutTestSettings { cell: 16.0, ..CutTestSettings::default() } });
        tests.engrave.push(TestPreset { name: "Slate".into(), settings: EngraveTestSettings { outline: crate::dialogs::OutlineMode::Cut, ..EngraveTestSettings::default() } });
        tests.cut_selected = 1;
        tests.tab = TestTab::Engrave;
        let file = SettingsExport { version: 2, settings: &ViewPrefs::default(), material_tests: &tests };
        let text = serde_json::to_string(&file).expect("serializes");
        let imported: SettingsImport = serde_json::from_str(&text).expect("reads the new format");
        let imported_tests = imported.material_tests.expect("material tests are in the settings file");
        assert_eq!(imported_tests.cut[1].name, "Ply");
        assert_eq!(imported_tests.cut[1].settings.cell, 16.0);
        assert_eq!(imported_tests.engrave[1].name, "Slate");
        assert_eq!(imported_tests.cut_selected, 1);
        assert_eq!(imported_tests.tab, TestTab::Engrave);

        // An older settings file is plain ViewPrefs JSON and still imports.
        let old = serde_json::to_string(&ViewPrefs::default()).expect("serializes");
        assert!(serde_json::from_str::<SettingsImport>(&old).is_err());
        assert!(serde_json::from_str::<ViewPrefs>(&old).is_ok());
    }
}

/// Windows-style menu bar: while one menu is open, hovering another top-level menu opens it instead.
fn switch_menu_on_hover(ui: &egui::Ui, bar: &[egui::Response]) {
    let ctx = ui.ctx();
    let ids: Vec<egui::Id> = bar.iter().map(egui::Popup::default_response_id).collect();
    if !ids.iter().any(|id| egui::Popup::is_id_open(ctx, *id)) {
        return;
    }
    let Some(pointer) = ctx.pointer_hover_pos() else { return };
    if let Some((id, _)) = ids.iter().zip(bar).find(|(id, r)| r.rect.contains(pointer) && !egui::Popup::is_id_open(ctx, **id)) {
        egui::Popup::open_id(ctx, *id);
        ctx.request_repaint();
    }
}
