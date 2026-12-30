# RustyEngine

| Crate | Purpose |
| --- | --- |
| `wallpaper-backend` | Attaches a window to the Windows desktop (see its README) |
| `wallpaper-pause` | `evaluate(Snapshot, PauseConfig)`, plus the Win32 snapshot adapter |
| `wallpaper-render` | Animated WGSL gradient through wgpu (DX12) |
| `wallpaper-host` | Binary: creates a window, attaches it, renders, pauses |
| `wallpaper-ui` / `rusty-wallpaper` | Windows tray, wallpaper library and settings app |

```
cargo test --workspace
cargo run -p wallpaper-host -- --run-for-seconds 10 --debug   # Windows only
cargo run -p wallpaper-host -- --no-wgpu                       # force GDI
cargo run -p rusty-wallpaper -- --settings                    # Windows UI
```

## Rendering

If wgpu cannot set up on the window, the host logs why and cycles a GDI color
instead. For swapchain failures the DX12 error is in the `wgpu_hal` ERROR line
just above the warning. After a lost device, or 60 failed frames in a row, the
host also drops to GDI. Once a DX12 swapchain has presented to a window, GDI
output there may not be visible.

"Configured" and "presented" in the log do not prove that pixels are visible on
the desktop. Check that by eye.

## Current limits

- One window on the primary display. Its pause state follows that display.
- Explorer restart recovery is not wired in: the host exits with an error.
- Configuration and pause rules are stored under `%APPDATA%\RustyWallpaper` as
  `config.toml` and `app_rules.toml`; media and scene packages live in its
  `wallpapers` and `scenes` subdirectories.
- Launching `rusty-wallpaper.exe` twice currently creates two tray icons.
- The Start on Boot checkbox is stored in config, but the Windows login registry
  entry is not written yet. Mute is also a placeholder because the renderer has
  no audio output.
- Pause config changes restart the wallpaper host so the new settings take
  effect. There is no named-pipe hot reload.
- Remote sessions are polled with `GetSystemMetrics(SM_REMOTESESSION)`. The spec
  says Lively tracks session transitions as events.
- `PauseConfig::default()` turns on `fullscreen_pause` only; the spec gives no
  defaults for the flags.
- The eligibility filter has no desktop-window exclusion beyond its style checks.
  `--debug` lists the windows on the display at each pause transition.
- Grid counts a partly covered tile as covered and measures the working area, so
  a window under 95% of the display can still pause.

Each binary embeds its own manifest (`build.rs` link arguments do not carry over
from a dependency). It is needed for layered child windows and DPI awareness.
