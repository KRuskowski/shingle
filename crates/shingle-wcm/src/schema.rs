//! Every setting WCM shows: its YAML key, label, description, page,
//! section and editor (docs/design/wcm.md, "Settings as data").
//!
//! A setting is addressed by its key in Shingle's YAML, such as
//! `tiling.gaps.inner`; [`crate::value`] reads and writes it through the
//! serialized config, so the table holds no code per setting, search
//! finds settings by label, key or description, and a unit test checks
//! that every key exists.

/// A page of the sidebar.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Page {
  /// Background, reload, windows, XWayland and activation.
  General,
  /// The outputs, dragged into place.
  Monitors,
  /// Tiles, gaps, snapping and window frames.
  Tiling,
  /// The workspace grid, its switch animation and swipes.
  Workspaces,
  /// Click to focus, directional focus and the focus highlight.
  Focus,
  /// The Expo workspace overview.
  Expo,
  /// Window animations, the overviews, switchers, zoom and opacity.
  Effects,
  /// Every key and pointer binding.
  Keys,
  /// Command bindings and autostart.
  Commands,
  /// Window rules.
  Rules,
  /// Wayfire's plugins, as switches.
  Plugins,
  /// Keyboard layout, repeat, mouse, touchpad and cursor.
  Input,
  /// Idle timeouts and session restore.
  Idle,
  /// The lock screen.
  Lock,
  /// shingle-launcher.
  Launcher,
  /// shingle-shot.
  Screenshots,
  /// The power menu.
  Power,
  /// shingle-clock.
  Clock,
  /// Shingle's config reload status and recent messages.
  Log,
}

impl Page {
  /// Every page in sidebar order.
  pub const ALL: [Self; 19] = [
    Self::General,
    Self::Monitors,
    Self::Tiling,
    Self::Workspaces,
    Self::Focus,
    Self::Expo,
    Self::Effects,
    Self::Keys,
    Self::Commands,
    Self::Rules,
    Self::Plugins,
    Self::Input,
    Self::Idle,
    Self::Lock,
    Self::Launcher,
    Self::Screenshots,
    Self::Power,
    Self::Clock,
    Self::Log,
  ];

  /// The sidebar's name of the page.
  pub fn title(self) -> &'static str {
    match self {
      Self::General => "General",
      Self::Monitors => "Monitors",
      Self::Tiling => "Tiling",
      Self::Workspaces => "Workspaces",
      Self::Focus => "Focus",
      Self::Expo => "Expo",
      Self::Effects => "Animations & effects",
      Self::Keys => "Keys",
      Self::Commands => "Commands",
      Self::Rules => "Window rules",
      Self::Plugins => "Plugins",
      Self::Input => "Keyboard & mouse",
      Self::Idle => "Idle & session",
      Self::Lock => "Lock screen",
      Self::Launcher => "Launcher",
      Self::Screenshots => "Screenshots",
      Self::Power => "Power menu",
      Self::Clock => "Clock",
      Self::Log => "Status & log",
    }
  }

  /// One line under the page's title.
  pub fn summary(self) -> &'static str {
    match self {
      Self::General => "Background, config reload, windows and XWayland.",
      Self::Monitors => {
        "Drag the outputs into place, then apply. Nothing changes until \
         you do."
      }
      Self::Tiling => "Tiles, gaps, snapping and window frames.",
      Self::Workspaces => "The workspace grid, its transition and swipes.",
      Self::Focus => "How windows take focus and how focus shows.",
      Self::Expo => "The overview of every workspace.",
      Self::Effects => "Window animations, overviews, switchers and zoom.",
      Self::Keys => {
        "Every binding by area. Click one and press the new keys; Esc \
         cancels, Backspace clears."
      }
      Self::Commands => "Keys that run commands, and what starts with you.",
      Self::Rules => "What happens to windows when they open or change.",
      Self::Plugins => {
        "Which of Wayfire's plugins are on. Off, a plugin's keys, effects \
         and protocols are gone; its options stay in the file."
      }
      Self::Input => "Keyboard layout, key repeat, mouse and touchpad.",
      Self::Idle => "Screen blanking, locking and session restore.",
      Self::Lock => "shingle-lock and its moving background.",
      Self::Launcher => "shingle-launcher; read when it starts.",
      Self::Screenshots => "shingle-shot; read when it starts.",
      Self::Power => "shingle-launcher --power; read when it opens.",
      Self::Clock => "shingle-clock, restarted when this changes.",
      Self::Log => {
        "Whether Shingle took the config file, and what it said lately."
      }
    }
  }

  /// The Lucide icon in data/icons/lucide.
  pub fn icon(self) -> &'static str {
    match self {
      Self::General => "settings",
      Self::Monitors => "monitor",
      Self::Tiling => "layout-grid",
      Self::Workspaces => "layers",
      Self::Focus => "crosshair",
      Self::Expo => "grid-3x3",
      Self::Effects => "sparkles",
      Self::Keys => "keyboard",
      Self::Commands => "terminal",
      Self::Rules => "app-window",
      Self::Plugins => "puzzle",
      Self::Input => "mouse",
      Self::Idle => "moon",
      Self::Lock => "lock",
      Self::Launcher => "rocket",
      Self::Screenshots => "camera",
      Self::Power => "power",
      Self::Clock => "clock",
      Self::Log => "scroll-text",
    }
  }

  /// The name `--page` takes; the old names keep working.
  pub fn name(self) -> &'static str {
    match self {
      Self::General => "general",
      Self::Monitors => "monitors",
      Self::Tiling => "tiling",
      Self::Workspaces => "workspaces",
      Self::Focus => "focus",
      Self::Expo => "expo",
      Self::Effects => "effects",
      Self::Keys => "keys",
      Self::Commands => "commands",
      Self::Rules => "rules",
      Self::Plugins => "plugins",
      Self::Input => "input",
      Self::Idle => "idle",
      Self::Lock => "lock",
      Self::Launcher => "launcher",
      Self::Screenshots => "screenshot",
      Self::Power => "power",
      Self::Clock => "clock",
      Self::Log => "log",
    }
  }

  /// The page `--page NAME` names.
  pub fn named(name: &str) -> Option<Self> {
    match name {
      "keybindings" => Some(Self::Keys),
      "screenshots" => Some(Self::Screenshots),
      "outputs" => Some(Self::Monitors),
      _ => Self::ALL.into_iter().find(|page| page.name() == name),
    }
  }
}

/// What a number means, for the suffix after it and its scale.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unit {
  /// A plain number.
  None,
  /// Milliseconds.
  Ms,
  /// Seconds.
  Seconds,
  /// Minutes.
  Minutes,
  /// Logical pixels.
  Px,
  /// Points of a font size.
  Pt,
  /// A fraction 0 to 1, shown as 0 to 100 %.
  Percent,
  /// A factor, shown with `×`.
  Factor,
  /// Degrees.
  Degrees,
  /// Keys a second.
  PerSecond,
  /// Fingers on a touchpad or screen.
  Fingers,
}

impl Unit {
  /// The suffix shown after a value.
  pub fn suffix(self) -> &'static str {
    match self {
      Self::None => "",
      Self::Ms => "ms",
      Self::Seconds => "s",
      Self::Minutes => "min",
      Self::Px => "px",
      Self::Pt => "pt",
      Self::Percent => "%",
      Self::Factor => "×",
      Self::Degrees => "°",
      Self::PerSecond => "/s",
      Self::Fingers => "fingers",
    }
  }

  /// How a stored value is shown: percentages times 100.
  pub fn shown(self, stored: f64) -> f64 {
    if self == Self::Percent {
      stored * 100.0
    } else {
      stored
    }
  }

  /// The stored value of a shown one.
  pub fn stored(self, shown: f64) -> f64 {
    if self == Self::Percent {
      shown / 100.0
    } else {
      shown
    }
  }
}

/// How a setting is edited.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Editor {
  /// A switch for a boolean.
  Switch,
  /// A slider over `min..=max` in steps of `step`, with the value typed
  /// beside it; `min`, `max` and `step` are in shown units.
  Slider {
    /// The slider's left end.
    min: f64,
    /// The slider's right end; typed values may go beyond it.
    max: f64,
    /// The slider's step.
    step: f64,
    /// The unit.
    unit: Unit,
  },
  /// A typed number without a slider, for wide ranges.
  Number {
    /// The unit.
    unit: Unit,
  },
  /// A colour: swatch, hex field and presets.
  Color,
  /// One of fixed values: a segmented control for a few, a list
  /// otherwise.
  Choice(&'static [&'static str]),
  /// Free text, with a placeholder.
  Text(&'static str),
  /// A view matcher such as `app_id is "foot"`.
  Matcher,
  /// A duration in milliseconds up to `max` with, when `easing` names
  /// the sibling key, its easing curve.
  Duration {
    /// The slider's right end.
    max: f64,
    /// The key of the easing curve the duration animates with.
    easing: Option<&'static str>,
  },
  /// A number that may be unset (`null`): a switch, and a slider with
  /// the value typed beside it while set.
  Optional {
    /// The slider's left end.
    min: f64,
    /// The slider's right end.
    max: f64,
    /// The slider's step.
    step: f64,
    /// The unit.
    unit: Unit,
    /// The value the switch sets.
    on: f64,
    /// Whether the value is a whole number.
    whole: bool,
    /// What the row says while unset.
    off: &'static str,
  },
  /// A path that may be unset (`null` when empty).
  Path(&'static str),
  /// A key or button binding, recorded or typed.
  Binding,
  /// Bindings separated by commas, such as mouse buttons.
  Bindings,
  /// Colours separated by `;`, shown as swatches.
  Colors,
}

/// One setting.
#[derive(Clone, Copy, Debug)]
pub struct Setting {
  /// The YAML key, dot-separated.
  pub key: &'static str,
  /// What the row says.
  pub label: &'static str,
  /// One line under it; may be empty.
  pub help: &'static str,
  /// How it is edited.
  pub editor: Editor,
}

/// A titled group of settings on a page; "Reset section" resets these.
#[derive(Clone, Copy, Debug)]
pub struct Section {
  /// The page it is on.
  pub page: Page,
  /// Its heading.
  pub title: &'static str,
  /// Its settings in order.
  pub settings: &'static [Setting],
}

const fn s(
  key: &'static str,
  label: &'static str,
  help: &'static str,
  editor: Editor,
) -> Setting {
  Setting {
    key,
    label,
    help,
    editor,
  }
}

const fn slider(min: f64, max: f64, step: f64, unit: Unit) -> Editor {
  Editor::Slider {
    min,
    max,
    step,
    unit,
  }
}

const fn px(max: f64) -> Editor {
  slider(0.0, max, 1.0, Unit::Px)
}

const fn percent() -> Editor {
  slider(0.0, 100.0, 1.0, Unit::Percent)
}

const fn ms(max: f64) -> Editor {
  Editor::Duration { max, easing: None }
}

const fn eased(max: f64, easing: &'static str) -> Editor {
  Editor::Duration {
    max,
    easing: Some(easing),
  }
}

const SWITCH: Editor = Editor::Switch;
const IDLE: Editor = Editor::Optional {
  min: 0.0,
  max: 3600.0,
  step: 10.0,
  unit: Unit::Seconds,
  on: 300.0,
  whole: true,
  off: "Never",
};
const COLOR: Editor = Editor::Color;
const MATCHER: Editor = Editor::Matcher;
const ANIMATIONS: &[&str] =
  &["none", "fade", "zoom", "fire", "zap", "spin", "squeezimize"];
const ACCEL: &[&str] = &["default", "none", "adaptive", "flat"];
const ANCHORS: &[&str] = &[
  "center",
  "top",
  "bottom",
  "left",
  "right",
  "top-left",
  "top-right",
  "bottom-left",
  "bottom-right",
];
const TRANSFORMS: &[&str] = &[
  "normal",
  "90",
  "180",
  "270",
  "flipped",
  "90_flipped",
  "180_flipped",
  "270_flipped",
];
const WEEKDAYS: &[&str] = &[
  "monday",
  "tuesday",
  "wednesday",
  "thursday",
  "friday",
  "saturday",
  "sunday",
];

/// The easing curves wf-config names; `cubic-bezier` is typed.
pub const EASINGS: &[&str] = &["linear", "circle", "sigmoid", "easeOutElastic"];

/// Every section, in page order.
pub const SECTIONS: &[Section] = &[
  // General.
  Section {
    page: Page::General,
    title: "Appearance",
    settings: &[s(
      "background_color",
      "Desktop background",
      "Shown where no window or wallpaper covers an output.",
      COLOR,
    )],
  },
  Section {
    page: Page::General,
    title: "Configuration",
    settings: &[
      s(
        "behavior.auto_reload",
        "Reload when this file changes",
        "Off: changes apply after the reload key or a restart.",
        SWITCH,
      ),
      s(
        "behavior.config_reload_delay",
        "Reload delay",
        "How long the file must stay unchanged before Shingle reads it.",
        ms(2000.0),
      ),
    ],
  },
  Section {
    page: Page::General,
    title: "Windows",
    settings: &[
      s(
        "placement.mode",
        "Place new floating windows",
        "Where a window that is not tiled first appears.",
        Editor::Choice(&[
          "center", "cascade", "maximize", "random", "pointer", "none",
        ]),
      ),
      s(
        "behavior.preferred_decoration_mode",
        "Preferred title bars",
        "Who draws title bars when a client lets Shingle choose.",
        Editor::Choice(&["client", "server"]),
      ),
      s(
        "behavior.force_preferred_decoration_mode",
        "Force the preferred title bars",
        "Even on clients that ask for the other kind.",
        SWITCH,
      ),
      s(
        "behavior.all_dialogs_modal",
        "Focus the topmost dialog",
        "Clicking a window with a dialog focuses the dialog.",
        SWITCH,
      ),
      s(
        "behavior.focus_main_surface_instead_of_popup",
        "Focus windows, not their popups",
        "",
        SWITCH,
      ),
      s(
        "behavior.keep_last_toplevel_activated",
        "Keep the last window active under panels",
        "When a panel or launcher takes the keyboard.",
        SWITCH,
      ),
      s(
        "behavior.discard_command_output",
        "Discard output of started programs",
        "Off: it goes to Shingle's own output.",
        SWITCH,
      ),
    ],
  },
  Section {
    page: Page::General,
    title: "Clipboard and protocols",
    settings: &[
      s(
        "behavior.disable_primary_selection",
        "Turn off middle-click paste",
        "Takes effect after a restart.",
        SWITCH,
      ),
      s(
        "behavior.host_clipboard",
        "Share the clipboard with the host",
        "Nested Shingle only.",
        SWITCH,
      ),
      s(
        "behavior.max_buffer_size",
        "Largest shared-memory buffer",
        "Width or height a client buffer may have.",
        Editor::Number { unit: Unit::Px },
      ),
      s(
        "behavior.remove_output_limits",
        "Let windows leave their output",
        "Windows of other outputs may be dragged across.",
        SWITCH,
      ),
      s(
        "security_context.privileged_protocols",
        "Protocols withheld from sandboxes",
        "Space-separated interface names, for Flatpak and similar.",
        Editor::Text("zwlr_screencopy_manager_v1 …"),
      ),
    ],
  },
  Section {
    page: Page::General,
    title: "XWayland",
    settings: &[
      s(
        "xwayland.mode",
        "Run X11 programs",
        "Lazy starts XWayland when an X11 program first connects. \
         Restart Shingle to change it.",
        Editor::Choice(&["true", "lazy", "false"]),
      ),
      s(
        "xwayland.startup_script",
        "Startup script",
        "Run once XWayland is ready, such as xrdb -merge.",
        Editor::Text("xrdb -merge ~/.Xresources"),
      ),
      s(
        "xwayland.zero_scaling",
        "Unscaled X11 programs",
        "Let X11 programs draw at the output's real resolution.",
        SWITCH,
      ),
    ],
  },
  Section {
    page: Page::General,
    title: "Window activation",
    settings: &[
      s(
        "activation.check_surface",
        "Require the requesting window",
        "Refuse activation tokens without a source window.",
        SWITCH,
      ),
      s(
        "activation.only_last_request",
        "Only the newest token",
        "",
        SWITCH,
      ),
      s(
        "activation.timeout_seconds",
        "Token lifetime",
        "",
        slider(0.0, 120.0, 1.0, Unit::Seconds),
      ),
    ],
  },
  // Monitors.
  Section {
    page: Page::Monitors,
    title: "When an output goes",
    settings: &[
      s(
        "output_layout.unplug",
        "Windows of an unplugged output",
        "Move: to the focused output. Park: hidden until it returns. \
         Return: moved, and back when it returns.",
        Editor::Choice(&["move", "park", "return"]),
      ),
      s(
        "output_layout.last_output_focus_timeout",
        "Refocus a returning output within",
        "",
        ms(60000.0),
      ),
    ],
  },
  Section {
    page: Page::Monitors,
    title: "Outputs without their own entry",
    settings: &[
      s(
        "output.mode",
        "Mode",
        "auto, highrr, highres, off or WIDTHxHEIGHT@HZ.",
        Editor::Text("auto"),
      ),
      s(
        "output.position",
        "Position",
        "auto, or X,Y in the layout.",
        Editor::Text("auto"),
      ),
      s(
        "output.scale",
        "Scale",
        "",
        slider(0.5, 3.0, 0.05, Unit::Factor),
      ),
      s(
        "output.transform",
        "Rotation",
        "Counter-clockwise, as Wayland turns outputs.",
        Editor::Choice(TRANSFORMS),
      ),
      s("output.vrr", "Variable refresh rate", "", SWITCH),
      s(
        "output.width",
        "Nested window width",
        "The nested window and the headless output, unless the mode \
         names a size.",
        Editor::Number { unit: Unit::Px },
      ),
      s(
        "output.height",
        "Nested window height",
        "",
        Editor::Number { unit: Unit::Px },
      ),
    ],
  },
  // Tiling.
  Section {
    page: Page::Tiling,
    title: "Layout",
    settings: &[
      s(
        "tiling.tile_by_default",
        "Tile new windows matching",
        "A view matcher; all tiles every window, none floats them.",
        MATCHER,
      ),
      s(
        "tiling.keep_fullscreen_on_adjacent",
        "Stay fullscreen when focus moves",
        "Focusing the next tile keeps a fullscreen window fullscreen.",
        SWITCH,
      ),
      s("tiling.minimum_extent", "Smallest tile", "", px(500.0)),
      s(
        "tiling.animation_duration",
        "Tile animation",
        "When tiles move and resize.",
        eased(1000.0, "tiling.animation_easing"),
      ),
    ],
  },
  Section {
    page: Page::Tiling,
    title: "Gaps",
    settings: &[
      s("tiling.gaps.inner", "Between tiles", "", px(100.0)),
      s("tiling.gaps.top", "Top edge", "", px(100.0)),
      s("tiling.gaps.right", "Right edge", "", px(100.0)),
      s("tiling.gaps.bottom", "Bottom edge", "", px(100.0)),
      s("tiling.gaps.left", "Left edge", "", px(100.0)),
    ],
  },
  Section {
    page: Page::Tiling,
    title: "Drop preview",
    settings: &[
      s(
        "tiling.preview_base_color",
        "Fill",
        "Where a dragged tile will land.",
        COLOR,
      ),
      s("tiling.preview_border_color", "Border", "", COLOR),
      s("tiling.preview_border_width", "Border width", "", px(20.0)),
    ],
  },
  Section {
    page: Page::Tiling,
    title: "Snapping",
    settings: &[
      s(
        "grid.enable_snap",
        "Snap dragged windows to edges",
        "",
        SWITCH,
      ),
      s("grid.snap_threshold", "Edge distance", "", px(100.0)),
      s(
        "grid.quarter_snap_threshold",
        "Corner distance",
        "",
        px(100.0),
      ),
      s(
        "grid.enable_snap_off",
        "Unsnap when dragged away",
        "",
        SWITCH,
      ),
      s("grid.snap_off_threshold", "Unsnap distance", "", px(100.0)),
      s(
        "grid.workspace_switch_after",
        "Switch workspace at the edge after",
        "-1 never switches.",
        Editor::Number { unit: Unit::Ms },
      ),
      s(
        "grid.join_views",
        "Move dialogs with their parent",
        "",
        SWITCH,
      ),
      s("grid.preview_base_color", "Snap preview fill", "", COLOR),
      s(
        "grid.preview_border_color",
        "Snap preview border",
        "",
        COLOR,
      ),
      s(
        "grid.preview_border_width",
        "Snap preview border width",
        "",
        px(20.0),
      ),
    ],
  },
  Section {
    page: Page::Tiling,
    title: "Dragging windows",
    settings: &[
      s(
        "grid.effects.enabled",
        "Lift dragged windows",
        "The window shrinks a little, casts a shadow and tilts with the \
         drag; the drop target glides. Off, a drag looks as in Wayfire.",
        SWITCH,
      ),
      s(
        "grid.effects.lift_scale",
        "Size while lifted",
        "Of the window's own size.",
        slider(0.5, 1.0, 0.01, Unit::Percent),
      ),
      s(
        "grid.effects.tilt",
        "Tilt",
        "The most the drag's speed tilts the window.",
        slider(0.0, 15.0, 0.5, Unit::Degrees),
      ),
      s(
        "grid.effects.shadow",
        "Shadow",
        "How far it reaches past the window.",
        px(64.0),
      ),
      s(
        "grid.effects.spring",
        "Settle",
        "The drop's flight, the target's glide and the tiles making \
         room; 0 jumps.",
        ms(2000.0),
      ),
    ],
  },
  Section {
    page: Page::Tiling,
    title: "Floating resize",
    settings: &[
      s("resize.min_width", "Narrowest window", "", px(500.0)),
      s("resize.min_height", "Lowest window", "", px(500.0)),
      s(
        "resize.corner_threshold",
        "Corner zone",
        "How much of each side resizes from the corner.",
        slider(0.0, 50.0, 1.0, Unit::Percent),
      ),
    ],
  },
  Section {
    page: Page::Tiling,
    title: "Window frames",
    settings: &[
      s("decoration.title_height", "Title bar height", "", px(64.0)),
      s("decoration.border_size", "Border", "", px(20.0)),
      s("decoration.active_color", "Focused frame", "", COLOR),
      s("decoration.inactive_color", "Other frames", "", COLOR),
      s(
        "decoration.font",
        "Title font",
        "",
        Editor::Text("sans-serif"),
      ),
      s("decoration.font_color", "Title colour", "", COLOR),
      s(
        "decoration.font_scale",
        "Title size",
        "",
        slider(0.5, 2.0, 0.05, Unit::Factor),
      ),
      s(
        "decoration.title_halign",
        "Title alignment",
        "",
        Editor::Choice(&["left", "center", "right"]),
      ),
      s(
        "decoration.title_valign",
        "Title vertical alignment",
        "",
        Editor::Choice(&["top", "center", "bottom"]),
      ),
      s(
        "decoration.button_order",
        "Buttons",
        "minimize, maximize and close in their order.",
        Editor::Text("minimize maximize close"),
      ),
      s(
        "decoration.button_scale",
        "Button size",
        "",
        slider(0.5, 2.0, 0.05, Unit::Factor),
      ),
      s("decoration.button_padding", "Button padding", "", px(20.0)),
      s(
        "decoration.ignore_views",
        "No frame for",
        "A view matcher.",
        MATCHER,
      ),
      s(
        "decoration.forced_views",
        "Always a frame for",
        "A view matcher.",
        MATCHER,
      ),
    ],
  },
  Section {
    page: Page::Tiling,
    title: "Touch gestures",
    settings: &[
      s(
        "extra_gestures.move_fingers",
        "Fingers to hold and move",
        "",
        slider(2.0, 5.0, 1.0, Unit::Fingers),
      ),
      s("extra_gestures.move_delay", "Hold for", "", ms(2000.0)),
      s(
        "extra_gestures.close_fingers",
        "Fingers to tap and close",
        "20 turns it off.",
        Editor::Number {
          unit: Unit::Fingers,
        },
      ),
    ],
  },
  // Workspaces.
  Section {
    page: Page::Workspaces,
    title: "Grid",
    settings: &[
      s(
        "workspaces.width",
        "Columns",
        "",
        slider(1.0, 10.0, 1.0, Unit::None),
      ),
      s(
        "workspaces.height",
        "Rows",
        "",
        slider(1.0, 10.0, 1.0, Unit::None),
      ),
      s(
        "workspaces.wraparound",
        "Wrap around the edges",
        "on_end wraps only from the last workspace to the first.",
        Editor::Choice(&["false", "true", "on_end"]),
      ),
      s(
        "wsets.label_duration",
        "Workspace set label",
        "How long the set's number shows after a switch.",
        ms(10000.0),
      ),
    ],
  },
  Section {
    page: Page::Workspaces,
    title: "Switching",
    settings: &[
      s(
        "vswitch.duration_ms",
        "Slide",
        "0 switches at once.",
        eased(2000.0, "vswitch.easing"),
      ),
      s("vswitch.gap", "Gap between workspaces", "", px(200.0)),
      s("vswitch.background", "Behind the slide", "", COLOR),
    ],
  },
  Section {
    page: Page::Workspaces,
    title: "Touchpad swipes",
    settings: &[
      s(
        "vswipe.enable_horizontal",
        "Swipe left and right",
        "",
        SWITCH,
      ),
      s("vswipe.enable_vertical", "Swipe up and down", "", SWITCH),
      s(
        "vswipe.enable_free_movement",
        "Swipe diagonally",
        "",
        SWITCH,
      ),
      s(
        "vswipe.enable_smooth_transition",
        "Smooth start",
        "",
        SWITCH,
      ),
      s(
        "vswipe.fingers",
        "Fingers",
        "",
        slider(3.0, 5.0, 1.0, Unit::Fingers),
      ),
      s(
        "vswipe.duration_ms",
        "Settle",
        "",
        eased(2000.0, "vswipe.easing"),
      ),
      s("vswipe.background", "Behind the workspaces", "", COLOR),
      s("vswipe.gap", "Gap", "", px(200.0)),
      s(
        "vswipe.threshold",
        "Distance to switch",
        "",
        slider(0.0, 1.0, 0.05, Unit::None),
      ),
      s(
        "vswipe.delta_threshold",
        "Speed to switch",
        "",
        slider(0.0, 100.0, 1.0, Unit::None),
      ),
      s(
        "vswipe.speed_factor",
        "Speed",
        "",
        slider(0.0, 1000.0, 10.0, Unit::None),
      ),
      s(
        "vswipe.speed_cap",
        "Top speed",
        "",
        slider(0.0, 1.0, 0.01, Unit::None),
      ),
    ],
  },
  // Focus.
  Section {
    page: Page::Focus,
    title: "Click to focus",
    settings: &[
      s(
        "focus.buttons",
        "Buttons that focus",
        "Comma-separated, such as btn_left, btn_right.",
        Editor::Bindings,
      ),
      s(
        "focus.button_with_modifiers",
        "Also with modifiers held",
        "",
        SWITCH,
      ),
      s(
        "focus.buttons_passthrough",
        "Pass the click on",
        "The window also gets the click that focused it.",
        SWITCH,
      ),
      s(
        "focus.across_outputs",
        "Focus across outputs",
        "Directional focus and moves continue on the next output.",
        SWITCH,
      ),
    ],
  },
  Section {
    page: Page::Focus,
    title: "Focus highlight",
    settings: &[
      s(
        "focus.highlight.enabled",
        "Show which window has focus",
        "",
        SWITCH,
      ),
      s(
        "focus.highlight.style",
        "Style",
        "Pop grows and tilts the window a little; outline draws a line.",
        Editor::Choice(&["pop", "outline"]),
      ),
      s("focus.highlight.color", "Colour", "", COLOR),
      s("focus.highlight.width", "Outline width", "", px(16.0)),
      s(
        "focus.highlight.rest_alpha",
        "Outline at rest",
        "",
        percent(),
      ),
      s(
        "focus.highlight.pulse_alpha",
        "Outline pulse",
        "",
        percent(),
      ),
      s("focus.highlight.pulse_ms", "Pulse", "", ms(2000.0)),
      s(
        "focus.highlight.pop_scale",
        "Pop growth",
        "",
        slider(0.0, 10.0, 0.5, Unit::Percent),
      ),
      s(
        "focus.highlight.pop_tilt",
        "Pop tilt",
        "",
        slider(0.0, 10.0, 0.5, Unit::Degrees),
      ),
      s("focus.highlight.glow", "Pop glow", "", px(32.0)),
      s("focus.highlight.duration", "Pop", "", ms(2000.0)),
    ],
  },
  Section {
    page: Page::Focus,
    title: "Shortcut inhibition",
    settings: &[
      s(
        "shortcuts.inhibit_by_default",
        "Let these windows take every key",
        "A view matcher, such as for virtual machines.",
        MATCHER,
      ),
      s(
        "shortcuts.ignore_views",
        "Never let these take the keys",
        "A view matcher.",
        MATCHER,
      ),
    ],
  },
  // Expo.
  Section {
    page: Page::Expo,
    title: "Overview",
    settings: &[
      s("expo.background", "Background", "", COLOR),
      s(
        "expo.duration_ms",
        "Zoom",
        "0 opens it at once.",
        eased(2000.0, "expo.easing"),
      ),
      s(
        "expo.transition_length_ms",
        "Brightness change",
        "",
        ms(2000.0),
      ),
      s("expo.offset", "Gap between workspaces", "", px(100.0)),
      s(
        "expo.inactive_brightness",
        "Other workspaces' brightness",
        "",
        percent(),
      ),
      s(
        "expo.keyboard_interaction",
        "Choose with the arrow keys",
        "",
        SWITCH,
      ),
      s(
        "expo.float.enabled",
        "Float the workspaces",
        "A slow tilt in 3D while it is open.",
        SWITCH,
      ),
      s(
        "expo.float.intensity",
        "Float",
        "1 is subtle.",
        slider(0.0, 4.0, 0.1, Unit::Factor),
      ),
    ],
  },
  // Animations and effects.
  Section {
    page: Page::Effects,
    title: "Window animations",
    settings: &[
      s(
        "animate.enabled_for",
        "Animate windows matching",
        "A view matcher.",
        MATCHER,
      ),
      s(
        "animate.open_animation",
        "Opening",
        "",
        Editor::Choice(ANIMATIONS),
      ),
      s(
        "animate.close_animation",
        "Closing",
        "",
        Editor::Choice(ANIMATIONS),
      ),
      s(
        "animate.minimize_animation",
        "Minimizing",
        "",
        Editor::Choice(ANIMATIONS),
      ),
      s(
        "animate.duration_ms",
        "Length",
        "Of animations without their own.",
        eased(2000.0, "animate.easing"),
      ),
      s(
        "animate.startup_duration_ms",
        "Fade in at start",
        "",
        eased(5000.0, "animate.startup_easing"),
      ),
      s(
        "animate.fade_duration_ms",
        "Fade",
        "",
        eased(2000.0, "animate.fade_easing"),
      ),
      s(
        "animate.fade_enabled_for",
        "Fade windows matching",
        "",
        MATCHER,
      ),
      s(
        "animate.zoom_duration_ms",
        "Zoom",
        "",
        eased(2000.0, "animate.zoom_easing"),
      ),
      s(
        "animate.zoom_enabled_for",
        "Zoom windows matching",
        "",
        MATCHER,
      ),
      s(
        "animate.fire_duration_ms",
        "Fire",
        "",
        eased(5000.0, "animate.fire_easing"),
      ),
      s(
        "animate.fire_enabled_for",
        "Burn windows matching",
        "",
        MATCHER,
      ),
      s(
        "animate.fire_particles",
        "Fire particles",
        "",
        slider(100.0, 10000.0, 100.0, Unit::None),
      ),
      s(
        "animate.fire_particle_size",
        "Fire particle size",
        "",
        slider(1.0, 64.0, 1.0, Unit::Px),
      ),
      s("animate.fire_color", "Fire colour", "", COLOR),
      s(
        "animate.random_fire_color",
        "Random fire colour",
        "",
        SWITCH,
      ),
      s(
        "animate.squeezimize_duration_ms",
        "Squeeze",
        "",
        eased(2000.0, "animate.squeezimize_easing"),
      ),
      s(
        "animate.zap_duration_ms",
        "Zap",
        "",
        eased(2000.0, "animate.zap_easing"),
      ),
      s(
        "animate.spin_duration_ms",
        "Spin",
        "",
        eased(2000.0, "animate.spin_easing"),
      ),
      s(
        "animate.spin_rotations",
        "Spin turns",
        "",
        slider(-5.0, 5.0, 1.0, Unit::None),
      ),
    ],
  },
  Section {
    page: Page::Effects,
    title: "Window overview",
    settings: &[
      s(
        "scale.duration_ms",
        "Open and close",
        "",
        eased(2000.0, "scale.easing"),
      ),
      s("scale.spacing", "Gap between windows", "", px(200.0)),
      s("scale.outer_margin", "Margin", "", px(200.0)),
      s("scale.inactive_alpha", "Other windows", "", percent()),
      s("scale.minimized_alpha", "Minimized windows", "", percent()),
      s(
        "scale.include_minimized",
        "Show minimized windows",
        "",
        SWITCH,
      ),
      s("scale.allow_zoom", "Zoom past full size", "", SWITCH),
      s(
        "scale.middle_click_close",
        "Middle click closes",
        "",
        SWITCH,
      ),
      s(
        "scale.close_on_new_view",
        "Close when a window opens",
        "",
        SWITCH,
      ),
      s(
        "scale.title_overlay",
        "Titles",
        "",
        Editor::Choice(&["never", "mouse", "all"]),
      ),
      s(
        "scale.title_position",
        "Title position",
        "",
        Editor::Choice(&["top", "center", "bottom"]),
      ),
      s(
        "scale.title_font_size",
        "Title size",
        "",
        slider(6.0, 48.0, 1.0, Unit::Pt),
      ),
      s("scale.title_bg_color", "Title background", "", COLOR),
      s("scale.title_text_color", "Title text", "", COLOR),
    ],
  },
  Section {
    page: Page::Effects,
    title: "Typing to filter the overview",
    settings: &[
      s(
        "scale_title_filter.case_sensitive",
        "Case sensitive",
        "",
        SWITCH,
      ),
      s(
        "scale_title_filter.share_filter",
        "One filter for every output",
        "",
        SWITCH,
      ),
      s(
        "scale_title_filter.overlay",
        "Show what was typed",
        "",
        SWITCH,
      ),
      s(
        "scale_title_filter.font_size",
        "Text size",
        "",
        slider(6.0, 64.0, 1.0, Unit::Pt),
      ),
      s("scale_title_filter.bg_color", "Background", "", COLOR),
      s("scale_title_filter.text_color", "Text", "", COLOR),
    ],
  },
  Section {
    page: Page::Effects,
    title: "Switchers",
    settings: &[
      s(
        "switcher.duration_ms",
        "Alt+Tab animation",
        "",
        eased(2000.0, "switcher.easing"),
      ),
      s(
        "switcher.view_thumbnail_scale",
        "Thumbnail size",
        "",
        slider(0.1, 1.0, 0.05, Unit::Factor),
      ),
      s(
        "switcher.view_thumbnail_rotation",
        "Thumbnail turn",
        "",
        slider(0.0, 90.0, 1.0, Unit::Degrees),
      ),
      s(
        "fast_switcher.inactive_alpha",
        "Alt+Esc: other windows",
        "",
        percent(),
      ),
    ],
  },
  Section {
    page: Page::Effects,
    title: "Zoom and opacity",
    settings: &[
      s(
        "zoom.modifier",
        "Zoom with scroll and",
        "Modifiers, such as super or super alt.",
        Editor::Text("super"),
      ),
      s(
        "zoom.speed",
        "Zoom speed",
        "",
        slider(0.0, 0.1, 0.001, Unit::None),
      ),
      s(
        "zoom.smoothing_ms",
        "Zoom smoothing",
        "0 turns it off.",
        eased(1000.0, "zoom.smoothing_easing"),
      ),
      s(
        "zoom.interpolation",
        "Zoomed pixels",
        "",
        Editor::Choice(&["linear", "nearest"]),
      ),
      s(
        "alpha.modifier",
        "Change opacity with scroll and",
        "",
        Editor::Text("super alt"),
      ),
      s("alpha.min_value", "Least opacity", "", percent()),
      s(
        "effects.invert_preserve_hue",
        "Keep hues when inverting colours",
        "",
        SWITCH,
      ),
      s(
        "effects.wrot_reset_radius",
        "Rotation reset radius",
        "Dragging inside this distance straightens a rotated window.",
        px(200.0),
      ),
    ],
  },
  // Keys: bindings come from crate::keys.
  Section {
    page: Page::Keys,
    title: "Modifier keys alone",
    settings: &[s(
      "input.modifier_binding_timeout",
      "Longest press of a modifier alone",
      "A longer press of super alone does not open the menu.",
      ms(2000.0),
    )],
  },
  // Input.
  Section {
    page: Page::Input,
    title: "Keyboard layout",
    settings: &[
      s(
        "input.layout",
        "Layouts",
        "Comma-separated XKB layouts, such as us,de.",
        Editor::Text("us"),
      ),
      s("input.variant", "Variants", "", Editor::Text("")),
      s("input.model", "Model", "", Editor::Text("pc105")),
      s("input.rules", "Rules", "", Editor::Text("evdev")),
      s(
        "input.options",
        "Options",
        "Such as compose:menu,caps:escape.",
        Editor::Text("caps:escape"),
      ),
      s(
        "input.xkb_file",
        "Keymap file",
        "A complete keymap; overrides the fields above.",
        Editor::Text(""),
      ),
      s("input.numlock_default", "Num Lock on at start", "", SWITCH),
      s(
        "input.capslock_default",
        "Caps Lock on at start",
        "",
        SWITCH,
      ),
    ],
  },
  Section {
    page: Page::Input,
    title: "Key repeat",
    settings: &[
      s(
        "input.repeat_rate",
        "Rate",
        "",
        slider(1.0, 100.0, 1.0, Unit::PerSecond),
      ),
      s(
        "input.repeat_delay",
        "Delay",
        "",
        slider(100.0, 1000.0, 10.0, Unit::Ms),
      ),
    ],
  },
  Section {
    page: Page::Input,
    title: "Mouse",
    settings: &[
      s(
        "input.mouse_cursor_speed",
        "Pointer speed",
        "",
        slider(-1.0, 1.0, 0.05, Unit::None),
      ),
      s(
        "input.mouse_accel_profile",
        "Acceleration",
        "",
        Editor::Choice(ACCEL),
      ),
      s(
        "input.mouse_scroll_speed",
        "Scroll speed",
        "",
        slider(0.0, 5.0, 0.1, Unit::Factor),
      ),
      s(
        "input.mouse_natural_scroll",
        "Natural scrolling",
        "",
        SWITCH,
      ),
      s(
        "input.left_handed_mode",
        "Left-handed",
        "Swap the left and right buttons.",
        SWITCH,
      ),
      s(
        "input.middle_emulation",
        "Middle click from left and right",
        "",
        SWITCH,
      ),
    ],
  },
  Section {
    page: Page::Input,
    title: "Touchpad",
    settings: &[
      s(
        "input.touchpad_cursor_speed",
        "Pointer speed",
        "",
        slider(-1.0, 1.0, 0.05, Unit::None),
      ),
      s(
        "input.touchpad_accel_profile",
        "Acceleration",
        "",
        Editor::Choice(ACCEL),
      ),
      s("input.tap_to_click", "Tap to click", "", SWITCH),
      s("input.natural_scroll", "Natural scrolling", "", SWITCH),
      s(
        "input.click_method",
        "Click",
        "",
        Editor::Choice(&["default", "none", "button-areas", "clickfinger"]),
      ),
      s(
        "input.scroll_method",
        "Scroll",
        "",
        Editor::Choice(&[
          "default",
          "none",
          "two-finger",
          "edge",
          "on-button-down",
        ]),
      ),
      s(
        "input.disable_touchpad_while_typing",
        "Off while typing",
        "",
        SWITCH,
      ),
      s(
        "input.disable_touchpad_while_mouse",
        "Off while a mouse is plugged in",
        "",
        SWITCH,
      ),
      s("input.tap_and_drag", "Tap and drag", "", SWITCH),
      s("input.drag_lock", "Drag lock", "", SWITCH),
    ],
  },
  Section {
    page: Page::Input,
    title: "Cursor and text input",
    settings: &[
      s(
        "input.cursor_theme",
        "Cursor theme",
        "Empty follows XCURSOR_THEME.",
        Editor::Text("Adwaita"),
      ),
      s(
        "input.cursor_size",
        "Cursor size",
        "",
        slider(8.0, 96.0, 1.0, Unit::Px),
      ),
      s(
        "input.enable_text_input_v3",
        "Input methods (text-input-v3)",
        "",
        SWITCH,
      ),
      s(
        "input.enable_text_input_v1",
        "Input methods for Chromium (text-input-v1)",
        "",
        SWITCH,
      ),
    ],
  },
  // Idle and session.
  Section {
    page: Page::Idle,
    title: "When idle",
    settings: &[
      s(
        "idle.idle_seconds",
        "Tell programs the session is idle",
        "",
        IDLE,
      ),
      s("idle.dpms_seconds", "Turn the screens off", "", IDLE),
      s("idle.lock_seconds", "Lock the session", "", IDLE),
      s(
        "idle.disable_on_fullscreen",
        "Not while a window is fullscreen",
        "",
        SWITCH,
      ),
      s(
        "idle.disable_initially",
        "Start with the timeouts off",
        "",
        SWITCH,
      ),
    ],
  },
  Section {
    page: Page::Idle,
    title: "Session",
    settings: &[
      s(
        "session.restore",
        "Restore windows at start",
        "Tiles, order, geometry and the programs themselves.",
        SWITCH,
      ),
      s(
        "session.path",
        "Session file",
        "Empty uses the default in Shingle's state directory.",
        Editor::Path("~/.local/state/shingle/session.json"),
      ),
    ],
  },
  // Lock screen.
  Section {
    page: Page::Lock,
    title: "Lock screen",
    settings: &[
      s(
        "lock.style",
        "Style",
        "",
        Editor::Choice(&["minimal", "swaylock"]),
      ),
      s(
        "lock.command",
        "Lock program",
        "Run by the lock key and the lock timeout.",
        Editor::Text("shingle-lock"),
      ),
      s(
        "lock.input_timeout",
        "Hide the password field after",
        "",
        slider(1.0, 60.0, 1.0, Unit::Seconds),
      ),
      s(
        "lock.unlock_fade",
        "Fade into the desktop",
        "0 turns it off.",
        slider(0.0, 2.0, 0.05, Unit::Seconds),
      ),
      s(
        "lock.read_swaylock_config",
        "Read swaylock's config first",
        "",
        SWITCH,
      ),
      s(
        "lock.swaylock_config",
        "swaylock config",
        "Empty reads swaylock's own.",
        Editor::Path("~/.config/swaylock/config"),
      ),
    ],
  },
  Section {
    page: Page::Lock,
    title: "Moving background",
    settings: &[
      s("lock.drift.enabled", "Move the background", "", SWITCH),
      s(
        "lock.drift.fps",
        "Frames a second",
        "",
        slider(1.0, 60.0, 1.0, Unit::None),
      ),
      s(
        "lock.drift.amplitude",
        "Movement",
        "",
        slider(0.0, 1.0, 0.01, Unit::None),
      ),
      s(
        "lock.drift.period",
        "Period",
        "",
        slider(1.0, 600.0, 1.0, Unit::Seconds),
      ),
      s(
        "lock.drift.intensity",
        "Intensity",
        "",
        slider(0.0, 2.0, 0.05, Unit::Factor),
      ),
      s(
        "lock.drift.speed",
        "Speed",
        "",
        slider(0.0, 4.0, 0.05, Unit::Factor),
      ),
    ],
  },
  // Launcher.
  Section {
    page: Page::Launcher,
    title: "Launcher",
    settings: &[
      s(
        "launcher.style",
        "Style",
        "Minimal: white outlines over the blurred desktop.",
        Editor::Choice(&["minimal", "classic"]),
      ),
      s("launcher.blur", "Blur behind it", "Minimal style.", SWITCH),
      s("launcher.width", "Width", "", px(2000.0)),
      s("launcher.height", "Height", "", px(1500.0)),
      s(
        "launcher.font_size",
        "Text size",
        "Icons and rows grow with it.",
        slider(8.0, 32.0, 0.5, Unit::Pt),
      ),
      s(
        "launcher.icon_theme",
        "Icon theme",
        "Empty follows KDE or GTK.",
        Editor::Text("Papirus"),
      ),
      s(
        "launcher.renderer",
        "Renderer",
        "",
        Editor::Choice(&["auto", "software", "hardware"]),
      ),
      s(
        "launcher.terminal",
        "Terminal",
        "For programs that need one; empty picks $TERMINAL or foot.",
        Editor::Text("foot"),
      ),
    ],
  },
  Section {
    page: Page::Launcher,
    title: "Classic style colours",
    settings: &[
      s("launcher.colors.backdrop", "Backdrop", "", COLOR),
      s("launcher.colors.panel", "Panel", "", COLOR),
      s(
        "launcher.colors.field",
        "Search field and hovered rows",
        "",
        COLOR,
      ),
      s("launcher.colors.text", "Text", "", COLOR),
      s("launcher.colors.dim_text", "Hints", "", COLOR),
      s("launcher.colors.accent", "Accent", "", COLOR),
      s("launcher.colors.selection", "Selection", "", COLOR),
    ],
  },
  // Screenshots.
  Section {
    page: Page::Screenshots,
    title: "Screenshots",
    settings: &[
      s(
        "screenshot.directory",
        "Save to",
        "Empty saves to Pictures/Screenshots.",
        Editor::Text("~/Pictures/Screenshots"),
      ),
      s(
        "screenshot.action",
        "Enter does",
        "",
        Editor::Choice(&["both", "copy", "save"]),
      ),
      s(
        "screenshot.tool",
        "First tool",
        "",
        Editor::Choice(&[
          "arrow",
          "box",
          "pen",
          "text",
          "highlighter",
          "pixelate",
          "move",
        ]),
      ),
      s(
        "screenshot.width",
        "Stroke",
        "",
        slider(1.0, 32.0, 1.0, Unit::Px),
      ),
      s("screenshot.dim", "Darken outside the region", "", percent()),
      s(
        "screenshot.colors",
        "Colours",
        "Keys 1 to 9, separated by ;.",
        Editor::Colors,
      ),
    ],
  },
  // Power.
  Section {
    page: Page::Power,
    title: "Confirmation",
    settings: &[s(
      "power.confirm_seconds",
      "Wait for the second press",
      "Of a destructive action such as shutting down.",
      slider(1.0, 30.0, 0.5, Unit::Seconds),
    )],
  },
  Section {
    page: Page::Power,
    title: "Lock",
    settings: &[
      s(
        "power.lock.label",
        "Label",
        "Empty: Lock.",
        Editor::Text(""),
      ),
      s(
        "power.lock.command",
        "Command",
        "Empty keeps its own.",
        Editor::Text(""),
      ),
      s("power.lock.hidden", "Hide it", "", SWITCH),
    ],
  },
  Section {
    page: Page::Power,
    title: "Log out",
    settings: &[
      s("power.logout.label", "Label", "", Editor::Text("")),
      s("power.logout.command", "Command", "", Editor::Text("")),
      s("power.logout.hidden", "Hide it", "", SWITCH),
    ],
  },
  Section {
    page: Page::Power,
    title: "Suspend",
    settings: &[
      s("power.suspend.label", "Label", "", Editor::Text("")),
      s("power.suspend.command", "Command", "", Editor::Text("")),
      s("power.suspend.hidden", "Hide it", "", SWITCH),
    ],
  },
  Section {
    page: Page::Power,
    title: "Restart",
    settings: &[
      s("power.restart.label", "Label", "", Editor::Text("")),
      s("power.restart.command", "Command", "", Editor::Text("")),
      s("power.restart.hidden", "Hide it", "", SWITCH),
    ],
  },
  Section {
    page: Page::Power,
    title: "Shut down",
    settings: &[
      s("power.shutdown.label", "Label", "", Editor::Text("")),
      s("power.shutdown.command", "Command", "", Editor::Text("")),
      s("power.shutdown.hidden", "Hide it", "", SWITCH),
    ],
  },
  // Clock.
  Section {
    page: Page::Clock,
    title: "Clock",
    settings: &[
      s(
        "clock_widget.enabled",
        "Start it with the session",
        "Restarted if it crashes.",
        SWITCH,
      ),
      s(
        "clock_widget.mode",
        "Show it",
        "Desktop: under the windows. Window: an ordinary tile.",
        Editor::Choice(&["desktop", "window"]),
      ),
      s(
        "clock_widget.output",
        "Output",
        "Empty uses the first.",
        Editor::Text("DP-1"),
      ),
      s("clock_widget.anchor", "Place", "", Editor::Choice(ANCHORS)),
      s("clock_widget.margins.top", "Top margin", "", px(500.0)),
      s("clock_widget.margins.right", "Right margin", "", px(500.0)),
      s(
        "clock_widget.margins.bottom",
        "Bottom margin",
        "",
        px(500.0),
      ),
      s("clock_widget.margins.left", "Left margin", "", px(500.0)),
      s(
        "clock_widget.panel",
        "Panel",
        "",
        Editor::Choice(&["none", "frosted"]),
      ),
      s(
        "clock_widget.background",
        "Window background",
        "Window mode.",
        COLOR,
      ),
      s(
        "clock_widget.padding",
        "Window padding",
        "Space around the clock and calendar, of the window's smaller \
         side. Window mode.",
        slider(0.0, 40.0, 1.0, Unit::Percent),
      ),
    ],
  },
  Section {
    page: Page::Clock,
    title: "Time and date",
    settings: &[
      s(
        "clock_widget.size",
        "Calendar height",
        "The digits match it unless the clock's size is set.",
        slider(24.0, 1000.0, 1.0, Unit::Px),
      ),
      s(
        "clock_widget.clock_scale",
        "Clock's size",
        "Of the calendar's height. Automatic is 1× on the desktop and \
         0.4× in a window.",
        Editor::Optional {
          min: 0.1,
          max: 2.0,
          step: 0.05,
          unit: Unit::Factor,
          on: 1.0,
          whole: false,
          off: "Automatic",
        },
      ),
      s(
        "clock_widget.show_date",
        "Show the date above the clock",
        "",
        SWITCH,
      ),
      s("clock_widget.font", "Font", "", Editor::Text("Fira Mono")),
      s(
        "clock_widget.weight",
        "Weight",
        "",
        slider(100.0, 900.0, 100.0, Unit::None),
      ),
      s("clock_widget.color", "Colour", "", COLOR),
      s(
        "clock_widget.clock_color",
        "Clock's colour",
        "Empty uses the colour above; the calendar keeps it.",
        COLOR,
      ),
      s("clock_widget.twelve_hour", "12-hour clock", "", SWITCH),
      s("clock_widget.seconds", "Seconds", "", SWITCH),
      s(
        "clock_widget.date_format",
        "Date",
        "strftime; empty hides it.",
        Editor::Text("%A, %d %B"),
      ),
    ],
  },
  Section {
    page: Page::Clock,
    title: "Calendar",
    settings: &[
      s(
        "clock_widget.week_start",
        "Weeks start on",
        "",
        Editor::Choice(WEEKDAYS),
      ),
      s("clock_widget.week_numbers", "Week numbers", "", SWITCH),
      s(
        "clock_widget.calendar_file",
        "Calendar file",
        "Empty uses calendar.ics in Shingle's data.",
        Editor::Path("~/calendar.ics"),
      ),
      s(
        "clock_widget.refresh_minutes",
        "Refresh subscriptions every",
        "Their URLs stay in calendars.yaml, not here.",
        slider(5.0, 1440.0, 5.0, Unit::Minutes),
      ),
    ],
  },
];

/// Parts of the config that pages of their own edit rather than rows:
/// the key, or the start of keys, and the page. Only the coverage test
/// reads it.
#[cfg(test)]
pub const OWN_PAGES: &[(&str, Page)] = &[
  ("keybindings", Page::Keys),
  ("pointer", Page::Keys),
  ("oswitch", Page::Keys),
  ("vswitch.workspace_bindings", Page::Keys),
  ("vswitch.workspace_bindings_win", Page::Keys),
  ("vswitch.bindings_win", Page::Keys),
  ("expo.workspace_bindings", Page::Keys),
  ("wsets.wsets_bindings", Page::Keys),
  ("wsets.send_window_bindings", Page::Keys),
  ("commands", Page::Commands),
  ("autostart", Page::Commands),
  ("window_rules", Page::Rules),
  ("outputs", Page::Monitors),
  ("plugins", Page::Plugins),
];

/// Options WCM deliberately has no row for, and why. A unit test fails
/// for any other option of Shingle's YAML that no row or page edits.
#[cfg(test)]
pub const HIDDEN: &[(&str, &str)] = &[
  (
    "input_devices",
    "Per-device sections keyed by device name or udev property; the \
     Keyboard & mouse page sets what every device gets.",
  ),
  (
    "lock.options",
    "swaylock's own options by name, a free map passed through to \
     shingle-lock.",
  ),
];

/// Colours that may be unset, and the setting whose colour they show
/// then.
pub const COLOR_FALLBACKS: &[(&str, &str)] =
  &[("clock_widget.clock_color", "clock_widget.color")];

/// The setting with `key` and its section.
pub fn find(key: &str) -> Option<(&'static Section, &'static Setting)> {
  SECTIONS.iter().find_map(|section| {
    section
      .settings
      .iter()
      .find(|setting| setting.key == key)
      .map(|setting| (section, setting))
  })
}

/// Every setting with its section, in page order.
pub fn all() -> impl Iterator<Item = (&'static Section, &'static Setting)> {
  SECTIONS.iter().flat_map(|section| {
    section
      .settings
      .iter()
      .map(move |setting| (section, setting))
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn keys_are_unique_and_pages_have_names() {
    let mut keys = all().map(|(_, setting)| setting.key).collect::<Vec<_>>();
    let count = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), count, "a key is listed twice");
    for page in Page::ALL {
      assert_eq!(Page::named(page.name()), Some(page));
      assert!(!page.title().is_empty() && !page.summary().is_empty());
    }
    assert_eq!(Page::named("keybindings"), Some(Page::Keys));
    assert_eq!(Page::named("nope"), None);
  }

  /// Every option of the YAML, by dot-separated key: lists and maps of
  /// entries are one option.
  fn options(node: &serde_yaml::Value, prefix: &str, out: &mut Vec<String>) {
    match node {
      serde_yaml::Value::Mapping(map) if !map.is_empty() => {
        for (key, value) in map {
          let key = key.as_str().expect("YAML keys are names");
          let next = if prefix.is_empty() {
            key.to_owned()
          } else {
            format!("{prefix}.{key}")
          };
          options(value, &next, out);
        }
      }
      _ => out.push(prefix.to_owned()),
    }
  }

  #[test]
  fn every_option_has_a_row_or_a_page_or_is_hidden_on_purpose() {
    // Optional sections the default leaves out.
    let config = shingle_config::ShingleConfig {
      plugins: Some(Vec::new()),
      ..shingle_config::ShingleConfig::default()
    };
    let tree = crate::value::tree(&config);
    let mut keys = Vec::new();
    options(&tree, "", &mut keys);
    let easings = all()
      .filter_map(|(_, setting)| match setting.editor {
        Editor::Duration { easing, .. } => easing,
        _ => None,
      })
      .collect::<Vec<_>>();
    let bindings = crate::keys::inventory(&config)
      .into_iter()
      .map(|entry| entry.id)
      .collect::<Vec<_>>();
    let under = |key: &str, start: &str| {
      key == start || key.starts_with(&format!("{start}."))
    };
    let mut missing = Vec::new();
    for key in &keys {
      let page = OWN_PAGES.iter().find(|(start, _)| under(key, start));
      let covered = find(key).is_some()
        || easings.contains(&key.as_str())
        || HIDDEN.iter().any(|(hidden, _)| under(key, hidden))
        || page.is_some();
      if !covered {
        missing.push(key.clone());
      }
      // The Keys page lists every single binding by its key.
      if let Some((_, Page::Keys)) = page
        && !crate::value::get(&tree, key).is_some_and(|value| {
          value.is_sequence() && value.as_sequence().is_some_and(Vec::is_empty)
        })
      {
        assert!(
          bindings.iter().any(|id| under(id, key)),
          "{key} is not on the Keys page"
        );
      }
    }
    assert!(
      missing.is_empty(),
      "options without a WCM row; add them to schema::SECTIONS, or to \
       HIDDEN with the reason: {missing:?}"
    );
    let listed = OWN_PAGES
      .iter()
      .map(|(key, _)| *key)
      .chain(HIDDEN.iter().map(|(key, _)| *key));
    for key in listed {
      assert!(
        keys.iter().any(|option| under(option, key)),
        "{key} is listed but is no option"
      );
    }
  }

  #[test]
  fn percentages_are_shown_times_a_hundred() {
    assert_eq!(Unit::Percent.shown(0.25), 25.0);
    assert_eq!(Unit::Percent.stored(25.0), 0.25);
    assert_eq!(Unit::Ms.shown(300.0), 300.0);
    assert_eq!(Unit::Px.suffix(), "px");
  }
}
