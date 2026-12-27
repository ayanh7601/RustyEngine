# RustyEngine

| Crate | Purpose |
| --- | --- |
| `wallpaper-backend` | Attaches a window to the Windows desktop (see its README) |
| `wallpaper-pause` | `evaluate(Snapshot, PauseConfig)`, plus the Win32 snapshot adapter |
| `wallpaper-host` | Binary: creates a window, attaches it, paints a cycling color, pauses |

```
cargo test --workspace
cargo run -p wallpaper-host -- --run-for-seconds 10 --debug   # Windows only
```

## Current limits

- One window on the primary display. Its pause state follows that display.
- Explorer restart recovery is not wired in: the host exits with an error.
- Config is hardcoded: defaults plus `battery_pause`.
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
