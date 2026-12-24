<div align="center">

<img src="docs/images/icon.png" width="88" alt="">

# Snipi

**A snipping tool for Windows that lets you keep editing.**<br>
Take several snips, join them into one picture, mark it up, and change any of it later.

Windows 10 and 11 &nbsp;|&nbsp; One 9 MB file, nothing to install &nbsp;|&nbsp; Works offline &nbsp;|&nbsp; Written in Rust

**[Download snipi.exe](https://github.com/aIi-raza/Snipi/releases/latest/download/snipi.exe)**

<br>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/images/editor-light.png">
  <img src="docs/images/editor-dark.png" width="900" alt="The Snipi editor with two snips joined together, an email address hidden, and a red arrow with the note Should be $70.50.">
</picture>

<sub>Snipi follows your Windows theme. These pictures follow your GitHub theme.</sub>

</div>

## What it does

<table>
<tr>
<td width="50%" valign="top">
<img src="docs/images/select.png" alt="Selecting part of the screen, with the size shown and a magnifier beside the pointer.">
<h3>Snip exactly what you need</h3>
Press <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>S</kbd> and drag. A magnifier shows every pixel. You can also snip a window or the full screen.
</td>
<td width="50%" valign="top">
<img src="docs/images/stitch.png" alt="The Stitch menu with Top to bottom and Side by side.">
<h3>Join snips into one picture</h3>
Drag snips until they snap together, or let Stitch line them up. Your drawings move with them.
</td>
</tr>
<tr>
<td valign="top">
<img src="docs/images/hide.png" alt="An email address hidden by pixelation.">
<h3>Hide private details</h3>
Pixelate, blur or cover names, emails and links before you share.
</td>
<td valign="top">
<img src="docs/images/copy-text.png" alt="Text read from a snip, with a Copy text button.">
<h3>Copy the text in a picture</h3>
Press <kbd>Ctrl</kbd>+<kbd>T</kbd>. It uses the text recognition built into Windows, so nothing leaves your PC.
</td>
</tr>
<tr>
<td valign="top">
<img src="docs/images/scroll.png" alt="A long page being captured, with a bar showing how tall the picture is so far.">
<h3>Snip more than fits on the screen</h3>
Press <kbd>S</kbd> while snipping. Snipi scrolls to the end and joins it all into one picture.
</td>
<td valign="top">
<img src="docs/images/clip.png" alt="A screen clip being recorded, with a timer and a Stop button.">
<h3>Send a quick screen clip</h3>
Press <kbd>C</kbd> while snipping, drag, and stop when you're done. The video is copied, ready to paste into a chat.
</td>
</tr>
</table>

### Quick snips stay quick

<div align="center">
<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/images/popup-light.png">
  <img src="docs/images/popup-dark.png" width="440" alt="The popup after a snip: Snip copied, with Annotate, Save and Pin buttons.">
</picture>
</div>

Every snip is copied straight away. When Snipi is in the tray, this small popup appears instead of the
editor. Choose **Pin** to keep the snip on top of your other windows.

<details>
<summary><b>Everything it can do</b></summary>
<br>

| Area | What you get |
|---|---|
| **Capture** | Rectangle, Window and Full-screen modes; 0/3/5/10 s delay; frozen, dimmed overlay across all monitors with live size readout and a magnifier; global hotkeys **PrtScn** and **Alt+Shift+S** (you can change the second one in Settings) |
| **Scrolling snip** | Press **S** while snipping, or use the New snip or tray menu. Drag around the part that scrolls, or click a window. Snipi scrolls to the end; move the mouse or press Enter to finish early, Esc to cancel. Sticky headers and footers appear once. Up to 16,000 pixels tall |
| **Screen clip** | Press **C** while snipping, or use the New snip or tray menu. An MP4 of part of the screen at 30 fps, up to 5 minutes, saved in `Videos\Snipi` and copied as a file. Stop with the button or the snip shortcut. No sound and no editing: for that, use a full recorder such as OBS |
| **After a snip** | Copied automatically, ready to paste. If the editor is in the tray, a small popup offers Annotate, Save or Pin |
| **Look** | Dark and light themes. Follows Windows by default; choose one in Settings |
| **Hide and explain** | Pixelate, blur or cover private details; numbered step markers |
| **Copy text** | Reads the text in a snip (Ctrl+T) with the OCR built into Windows, offline |
| **Pin** | Keep a snip on top of other windows. Drag to move, scroll to resize, Esc or double-click to close |
| **Recent snips** | The last 50 snips are kept on this computer (Ctrl+R). Change the number, turn it off or delete them in Settings |
| **Remembered settings** | Theme, tool colours and sizes, snip mode, delay and export background survive a restart |
| **Background / tray** | Closing the window hides Snipi to the system tray so the hotkeys keep working; tray menu: Open, New snip, Scrolling snip, Screen clip, Start with Windows, Exit. "Start with Windows" launches it straight into the tray at sign-in. Only one copy runs; launching again brings it forward |
| **Text boxes** | Click to add, drag to move, double-click (or Enter) to edit again at any time. Font (Segoe UI, Arial, Times, Consolas, Comic Sans), size, bold, colour, optional background. Corner handle scales the text |
| **Annotations** | Pen, highlighter, rectangle, ellipse, arrow (Shift = square/circle/45°). All are layers: select, move, recolour, resize, delete |
| **Canvas / stitching** | New snips land below existing ones. Drag snips freely with **edge snapping** (Alt disables), or use **Stitch** (top to bottom or side by side, optional gap). Annotations sitting on a snip travel with it |
| **Non-destructive editing** | Crop keeps the original pixels (Reset crop restores them); scale snips; z-order; show/hide; rename; duplicate; full undo/redo |
| **Output** | Copy to clipboard (Ctrl+C), export PNG/JPEG/BMP (Ctrl+E), white or transparent background. With a selection, only the selected layers are exported |
| **Projects** | Save/open `.snipi` projects that keep every layer editable across sessions |
| **Input** | Paste images (Ctrl+V), drag-and-drop image files, open files from the command line |

</details>

## Getting started

1. [Download snipi.exe](https://github.com/aIi-raza/Snipi/releases/latest/download/snipi.exe) and put it
   somewhere permanent, such as `%LOCALAPPDATA%\Programs\Snipi\`.
2. Run it. Windows may warn about an unknown publisher, because the file isn't signed. Choose
   **More info**, then **Run anyway**. You can also [build it yourself](#building).

## Using it

**Make PrtScn open Snipi:** Windows Settings > Accessibility > Keyboard > turn **off**
"Use the Print screen key to open screen capture" (otherwise Windows keeps the key for itself;
Snipi's Settings show whether each hotkey is active). Then turn on **Start with Windows** in Settings
(or the tray menu entry) so Snipi is always waiting in the tray. Put the exe somewhere permanent
first, e.g. `%LOCALAPPDATA%\Programs\Snipi\`, since the startup entry points at its location.

1. **New snip** (or PrtScn / Ctrl+N / Alt+Shift+S). Drag a region, or press **W** to click a window, **F** for full screen, **S** for a scrolling snip, **C** for a screen clip, **Esc** to cancel.
2. The snip appears on the canvas. Take more snips; each goes below the previous one.
3. Arrange: drag snips (they snap edge-to-edge), or **Stitch** under the layer thumbnails.
4. Annotate with the toolbar tools. Shortcuts: **V** select, **T** text, **P** pen, **H** highlighter, **R** rectangle, **E** ellipse, **A** arrow, **C** crop, **S** step number, **B** blur. Press **F1** for the full list.
5. **Copy** or **Export**, or **Save project** (Ctrl+S) to keep everything editable.

Navigation: scroll to pan, Ctrl+scroll to zoom, Space+drag or middle-drag to pan, Ctrl+0 fit, Ctrl+1 actual pixels.
Editing: Delete, Ctrl+D duplicate, arrows nudge (Shift = 10 px), Ctrl+A select all, Ctrl+Z / Ctrl+Y undo/redo.

## Building

**Prerequisites:** Rust (via [rustup](https://rustup.rs)), plus *one* of the following:

* **MSVC route (standard):** Visual Studio Build Tools with the "Desktop development with C++" workload.
  Then just run `cargo build --release`.
* **GNU route (no Visual Studio, no admin rights; this is how it was developed):**
  ```powershell
  rustup default stable-x86_64-pc-windows-gnu
  winget install BrechtSanders.WinLibs.POSIX.MSVCRT   # MinGW-w64: provides dlltool + as
  ./build.ps1            # release build -> target\release\snipi.exe
  ./build.ps1 test       # run the test suite
  ./build.ps1 run        # debug build + launch
  ```
  `build.ps1` only locates MinGW and puts it on `PATH` for that session. It's needed because the
  `windows` crates link via `raw-dylib`, which on the GNU target requires binutils' `dlltool` and `as`.

The release exe is stripped and uses LTO. Its imports are Windows system DLLs only (verify with
`llvm-objdump -p target\release\snipi.exe | Select-String "DLL Name"`).

<details>
<summary><b>How the code is organised</b></summary>

```
src/
  main.rs         entry point: window options, icon, command-line files
  lib.rs          module list (library + thin binary, so core logic is testable)
  model.rs        Document = ordered Vec<Layer>; Image/Text/Stroke/Shape/Redact/Step layers, hit-testing,
                  z-order, duplicate, stitch. Crop is a rectangle over the untouched source image.
  history.rs      undo/redo as whole-document snapshots (pixels are Arc-shared, so snapshots are cheap)
  geom.rs         shared geometry (arrow heads, ellipses, distances) used by screen, hit-test and export
  text_render.rs  font loading (Windows fonts + bundled fallback), layout and rasterisation (ab_glyph)
  export.rs       flatten layers to an RGBA image with tiny-skia (PNG/JPEG/BMP/clipboard)
  project.rs      .snipi format: versioned JSON, images embedded as base64 PNG, atomic save
  capture.rs      GDI capture of the whole virtual screen; enumeration of snippable windows (DWM bounds)
  overlay.rs      native Win32 full-screen selection overlay with its own message loop
  snip.rs         snip workflow on a background thread: hide window, delay, capture, overlay, restore
  hotkey.rs       global PrtScn and the custom hotkey via RegisterHotKey on a message-loop thread
  tray.rs         system-tray icon + menu (hidden native window), single-instance hand-off (WM_COPYDATA)
  autostart.rs    "Start with Windows": HKCU\...\CurrentVersion\Run entry with --background
  settings.rs     preferences in %APPDATA%\Snipi\settings.json
  recent.rs       snip history in %LOCALAPPDATA%\Snipi\recent
  scroll.rs       scrolling snips: wheel, wait, find the shift, join
  record.rs       screen clips: H.264 in MP4 through Media Foundation, loaded on first use
  ocr.rs          text recognition (Windows.Media.Ocr)
  float.rs        native after-snip popup, pinned snips, and the capture bar and outline
  theme.rs        the dark and light palettes
  tools.rs        tool list with labels, shortcuts and hints; tool colours and sizes
  app.rs          egui application: state, commands, shortcuts
  chrome.rs       floating title strip, toolbars, options bar, layer thumbnails, menus
  dialogs.rs      Settings, Recent snips, Text in the image, Shortcuts, save prompt
  canvas.rs       canvas view (pan/zoom), tool gestures, snapping, handles, crop UI, in-place text editor
  icons.rs        vector toolbar icons and the window icon (the one in the .exe is assets/snipi.ico)
examples/demo_project.rs   builds a sample stitched + annotated project from image files
```

Key design decisions:

* **egui/eframe** for the UI: pure Rust, immediate mode (a good fit for a canvas editor), one static exe.
* **Native Win32 overlay** instead of an egui window. Capture and selection work in physical pixels
  across all monitors, so mixed-DPI setups stay pixel-exact and the UI thread never blocks.
* **One text rasteriser** for both canvas and export, so text looks the same on screen and in the
  exported image. While a text box is being edited, egui draws it using the same font file.
* **Everything is a layer, nothing is baked.** Pixels are only flattened at copy/export time.

</details>

## Testing

`./build.ps1 test` runs 60 unit tests covering the model (hit-testing, crop maths, z-order, stitching
with annotation carry-over, duplication), undo/redo, geometry, text measurement/rasterisation,
export (pixel-exact stitching, crop+scale, padding/background, hidden/selected layers, annotations),
project save/load round-trip and rejection of bad files, snapping, and a real GDI screen capture. It also covers redaction, theme contrast, settings, history and hotkeys.

Debug builds call themselves `Snipi-dev` and keep separate settings, so they can run beside an
installed copy.

Version 0.1.0 was also tested end to end with simulated mouse/keyboard input:
* rectangle snip with live overlay
* window snip
* global hotkey while minimised
* add, move and re-edit a text box
* pen and arrow
* select-all + copy (clipboard size matches export)
* crop and undo of crop
* opening a project
* tray: background start, tray Exit, ✕ hides to tray, hotkey snips while hidden (cancel stays hidden),
  second launch brings the running copy forward, Start with Windows toggle

## Known limitations

* The `.exe` file has the generic icon in Explorer (embedding an icon resource needs a resource
  compiler). The window and taskbar icon is set at runtime.
* Uses OpenGL (glow backend). On a VM without GPU drivers, switch eframe to the `wgpu` feature.
* No free-form (lasso) snip mode and no screen recording, unlike the Windows Snipping Tool.
* No scrolling capture yet.
* Reading text needs a Windows language pack with OCR for the language in the snip.
* Hotkeys only work while Snipi is running, which is why it lives in the tray and can start with Windows.
* Mixed-DPI multi-monitor capture is implemented in physical pixels but was only tested on a single monitor.

## Licence

[MIT](LICENSE)
