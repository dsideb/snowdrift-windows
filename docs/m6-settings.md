# Settings window and the rest of the GNOME settings (0.9.0)

Agreed with Nicolas on 2026-12-05: tabs; keep the Windows port's groups and
names (clearer than GNOME's); add the settings still missing; Spindrift on its
own tab; a number box beside each slider; light and dark themes; a Windows 10
look.

## The window

Six tabs: **Snow**, **Wind**, **Spindrift**, **Snow piles**, **Santa**,
**Application** (Behaviour before 0.12.0). "Reset to defaults" resets the tab shown. Ctrl+Tab and
Ctrl+Page Down / Page Up switch tabs; arrows move between tabs when one has the
focus.

Every row is a standard Win32 control, painted by custom draw
(`NM_CUSTOMDRAW`) so it looks like Windows 10 but keeps its keyboard and
screen-reader behaviour:

| Looks like | Is |
| --- | --- |
| Pivot tabs with an accent bar | Auto radio buttons (one tab stop, arrows move) |
| Toggle switch | Check box |
| Accent slider (thin track, 8 × 24 thumb: accent at rest, black/white hovered, grey dragged) | Trackbar, `TBS_FIXEDLENGTH` |
| Number box with unit | Borderless edit; the window paints its 1 px frame (accent when focused) |
| Drop-down list (white field, grey 2 px border, darker hovered, grey while open) | Owner-draw combo box (`CBS_OWNERDRAWFIXED`, `CBS_HASSTRINGS`), closed field painted by a subclass |
| Its open list: laid over the field with the chosen item on it, fades in, 32 px items, chosen item in the accent (as the slider thumb) with white text, hovered item grey, drop shadow | Our own popup (`src/dropdown.rs`), opened by a click, F4 or Alt+Down instead of the native list; never takes the focus, captures the mouse, gets the keys from the message loop |
| Grey button | Push button |

Focus outlines show only while the keyboard was the last input in the window
(Tab, arrows), never after a click. The combo box draws its own field and a
dotted focus box outside WM_PAINT on focus, selection and key messages; the
subclass repaints over it at once. Colours of the open list were sampled from Windows 10 Settings
(Nicolas's GIF of the taskbar page, 2026-12-06).

Shapes are drawn anti-aliased with GDI+ (`src/ui_draw.rs`); text with GDI.
Number boxes apply on Enter or when the focus leaves them (not while typing,
so typing "120" never applies "1" on the way); a value out of range is
clamped, anything else puts the old value back. Min/max pairs push each other
(flake sizes, pile depths, Santa sizes, spindrift heights).

Theme: "Settings theme" on the Application tab: Same as system (default,
"Choose your default app mode"), Light or Dark. The accent colour is the
user's (`HKCU\Software\Microsoft\Windows\DWM\AccentColor`, lighter on dark);
the title bar follows the theme (`DWMWA_USE_IMMERSIVE_DARK_MODE`). The window
rebuilds itself when the app mode, the accent or the monitors change.

Labels changed: "Snow falls" is "Behind windows" or "In front of windows";
"(default)" is no longer written in the lists.

## New settings (GNOME keys)

| Tab | Setting | Key |
| --- | --- | --- |
| Wind | Gust length, Randomness | `gust-seconds`, `wind-randomness` (were in settings.ini only) |
| Spindrift | Opacity, height in light wind, height in a gale, streak size, for the bright streams and the haze | `spindrift-streams-*`, `spindrift-haze-*` |
| Snow piles | Wind erosion on windows | `pile-window-erosion` (was in settings.ini only) |
| Snow | Snow on: all monitors, the main one, or one display | `enabled-on-monitors` |
| Application | Pause the snow while Windows animations are off | `pause-without-animations` |
| Application | Log frame statistics every 10 seconds | `debug-stats` |
| Application | Settings theme: Same as system, Light, Dark | `settings-theme` (Windows only) |

- `enabled-on-monitors` takes `all`, `primary`, display numbers or a mix
  (`primary, 3`). Numbers are the n of Windows' `\\.\DISPLAYn` device names,
  not GNOME's list order. The list offers each connected display alone; other
  mixes can be typed into settings.ini and show as "Displays …". If no
  connected monitor matches, the snow shows on all of them.
- Animations off is "Show animations in Windows" (Settings › Ease of Access ›
  Display; `SPI_GETCLIENTAREAANIMATION`), checked every 0.5 s with the other
  pauses.
- Frame statistics go to `%LOCALAPPDATA%\Snowdrift\snowdrift.log` (emptied
  when switched on), the same lines `--stats` prints to a terminal. Switching
  it on or off rebuilds the overlays (they turn GPU timing on when made).
- Frame rate choices show the result on the connected monitors, e.g. "Half
  the refresh rate (30 fps)".

## Windows defaults (Nicolas, 2026-12-05)

Different from GNOME's: wind strength 80 px/s, 3 gusts per minute, fast flake
quality, bottom pile 94 px deepest and 14 px shallowest, melting 2 px/min,
wind erosion 2, 26 px deepest on windows. They apply to settings that are not
in settings.ini yet; values already saved stay as they are (Reset to defaults
on each tab picks the new ones up).

## Not checked yet

Built and linted for Windows in the cloud only; nothing here has run. To look
at on the PC: both themes, the toggles and sliders (custom draw of check boxes
and trackbars), the dark drop-down lists, tab and keyboard use, Narrator on
each control, and a monitor choice with two screens.
