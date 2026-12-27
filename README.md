# Windows DesktopBackend

Lively-parity desktop attachment (lively-community/lively @ `bbffe033`).
`src/backend/windows.rs` plus the `windows/` directory. `src/lib.rs` is a two-line
crate root; drop it if you already have one.

**Status:** unit tests run on Linux against `MockWin32`; the Windows code passes
`clippy -D warnings` for `x86_64-pc-windows-msvc` (rustc 1.85.1). It has **not**
been linked or run on Windows.

## Attach modes

| Mode | Selected when | Calls |
| --- | --- | --- |
| Classic | Progman lacks `WS_EX_NOREDIRECTIONBITMAP` | `SetParent(WorkerW)` |
| RaisedChild | style present, Progman has a WorkerW child | add `WS_CHILD` -> add `WS_EX_LAYERED` if missing -> alpha 255 -> `SetParent(Progman)` -> order after DefView -> z-order check |
| RaisedWorkerWParent | style present, WorkerW is only a top-level sibling | `SetParent(WorkerW)` |

## Recovery

| Event | Action |
| --- | --- |
| Explorer PID changed | `ResetWallpaper`: Explorer's windows are gone, so scenes are recreated |
| WorkerW destroyed, raised child | `PreserveAndReposition`: surfaces are Progman children, not WorkerW children, so they are kept |
| WorkerW destroyed, otherwise | `ResetWallpaper`: surfaces were parented to the destroyed WorkerW |
| `WM_DISPLAYCHANGE` | `DelegateToCore` |
| TaskbarCreated, same PID | `Ignore` |

**The host must provide** a window procedure and message loop: register
`TaskbarCreated` (`RealWin32::taskbar_created_message`) and install the
`EVENT_OBJECT_DESTROY` hook (`SetWinEventHook`, which needs the
`Win32_UI_Accessibility` feature, not in your list). Core does snapshot, close and
recreate. On `AttachFailed`, note that Lively still runs its placement
`SetWindowPos`; that success does not mean parenting worked.

## Win32Ops and testing

All Win32 calls go through `Win32Ops`. `RealWin32` uses the `windows` crate;
`MockWin32` (`mock.rs`) is configured with a window tree and failure switches and
records mutations, child enumerations and sleeps, so tests compare exact sequences.

Changes from your suggested signatures: mutating and reading calls return
`bool`/`Option` so failures are visible, and `sleep` was added for the 500 ms retry.

## Source behavior vs. my choices

**From your prompt and spec** (I did not re-check Lively's source): style-only
detection, `0x052C` discovery and raised override, the three sequences, the
last-descendant z-order check, nonzero `SetParent` as success, the two recovery
paths, PID comparison and the single 500 ms retry.

**My choices:** everything under "Ambiguities", plus the null-handle guards
(a null parent would detach the surface to the desktop), DEBUG tree logging and
`attach_to_current_shell` (keeps the name of the missing window).

## Ambiguities and conflicts

### Check these against Lively or a real machine first

1. **`IsWorkerWParent` is derived, and the rule is not verified Lively.** Neither
   source document defines it. Discovery sets `ShellTree::is_worker_w_parent` to
   false for a Progman-child WorkerW and true for a top-level sibling (always
   true, and ignored, on Classic). On a raised desktop with no Progman child, the
   top-level WorkerW is now used instead of failing. Windows can hold several
   top-level WorkerW windows, so confirm this fallback picks the right one.
2. **Windows 7 parent conflicts.** Your prompt's table says WorkerW; the spec
   (section 1, Q2) says Progman. I followed the prompt and added no version check.
   Current default Rust Windows targets require Windows 10 anyway.
3. **Last descendant includes grandchildren.** If WorkerW has any child window,
   the check never passes: every raised-child attach repairs and returns
   `AttachedButZOrderWrong`. Kept for parity, as your prompt requires, although
   the spec's "Rust implication" suggests a stricter child check. The DEBUG log
   shows whether this happens.

## Contract gaps

4. `decide_recovery` gets only `new_pid`, so it cannot detect an unchanged PID.
   `ExplorerPidTracker` does that and returns `Ignore`.
5. Display change: your table allows reset or delegation. The spec shows Lively
   reconciling displays without a general reset, so I delegate, using an added
   `DelegateToCore` variant rather than overloading `Ignore`.
6. The trait's z-order method returns `()`, so `attach` uses an internal `ZOrder`
   result. A successful repair maps to `AttachedButZOrderWrong`, a failed one to
   `AttachedButZOrderUnrepaired`.
7. After a failed `SetParent`, styles already applied are not rolled back.
8. A failed style or layering call also gives `AttachFailed`.

**Spec silent**

9. `WS_CHILD` is OR-ed into the existing style. Alpha is set even if the window
   was already layered.
10. `Layout::Unknown` means the extended style could not be read.
11. The retry repeats all of discovery, including `0x052C`.
12. Preserve path: no retry; z-order checked once after all surfaces; returns
    `LayoutChanged` (fall back to reset) if the desktop is no longer raised-child.
13. The WorkerW watch is one-shot; the host creates a new one after recovery.
14. Explorer PID comes from the `Shell_TrayWnd` owner; Progman from `FindWindowW`.
    An unreadable PID is ignored.

**Packaging**

15. Your prompt lists both `windows.rs` and `windows/mod.rs`, which cannot
    coexist. I used `windows.rs`. `Win32_System_Threading` is listed but unused.

## Divergences from Lively

These two are deliberate, not oversights.

- **`SetParent` failure:** `attach()` returns `AttachFailed` at once, without the
  follow-up `SetWindowPos`. In Lively, `TryAttachToDesktop` returns false but the
  per-screen/span caller still runs `SetWindowPos` (`WinDesktopCore.cs:517-575`).
- **DefView ordering failure:** if `place_after_def_view` fails, `attach()` returns
  `AttachFailed` without going on to z-order verification.

Rationale for both: fail fast, so no further changes are made to a half-attached
surface and the failure is not masked. This does not roll anything back. In the
second case the surface is already parented to Progman.

Tests encoding them: `zero_set_parent_fails_every_mode_and_stops_there` and
`any_failed_mutation_in_raised_child_is_attach_failed`.

## Runtime verification

Verified on GitHub Actions `windows-latest` (Windows Server 2025, build 26100,
image `windows-2025-vs2026`, runner 2.338.2) on 2026-12-27. Workflow:
`.github/workflows/windows-live.yaml`.

Result of `cargo test live_attach -- --ignored --nocapture`:

- `layout: Raised` — Progman has `WS_EX_NOREDIRECTIONBITMAP` (observed
  `ex_style = 0x200080`). Confirms layout detection is style-based.
- `is_worker_w_parent: false` — WorkerW (0x30158) found as a Progman child.
- `attach outcome: Attached` — the full raised-child sequence succeeded:
  `WS_CHILD` → `WS_EX_LAYERED` (was absent) → `SetLayeredWindowAttributes(255)`
  → `SetParent(Progman)` → `SetWindowPos` behind DefView → `EnsureWorkerWZOrder`
  found WorkerW already last (no repair needed).
- `surface ex-style: 0x80000` — `WS_EX_LAYERED` applied. Confirms the
  manifest is embedded and `SetLayeredWindowAttributes` succeeded on a
  `WS_CHILD` window.
- `surface style: 0xc4000000` — `WS_CHILD | WS_POPUP | WS_CLIPSIBLINGS`.
  `WS_POPUP` survived because `prepare_child` ORs `WS_CHILD` without clearing
  `WS_POPUP`. This combination is documented-against but was tolerated by
  the shell on this build.
- `progman_descendant` enumeration showed 4 descendants: DefView, two
  intermediate windows, and WorkerW last. The `EnumChildWindows`
  last-descendant check passed.

The three items previously listed as unresolved are now closed:

- **Runtime HWND trees** — observed. DefView at 0x100dc, WorkerW at 0x30158,
  two intermediate Progman children at 0x100de and 0x100e2.
- **Raised-desktop attach** — `Attached`, no repair needed.
- **Manifest for layered child windows** — confirmed working
  (`SetLayeredWindowAttributes` succeeded on a `WS_CHILD` window).

Still unresolved:

- **GPU device loss** — out of scope for `DesktopBackend`; belongs to the
  scene/render layer.
- **Win10 / Win11 pre-24H2 classic path** — not exercised by `windows-latest`
  (which is Win Server 2025). Classic path remains unit-tested only. A run
  on a Win10 machine would close this.

- **Runtime HWND trees on Win10 and Win11 24H2.** Source assumptions may not match
  runtime. `discovery.rs:log_tree` dumps handles, styles, ex-styles and Progman
  descendants at DEBUG (only after successful discovery). A future Windows
  integration test, gated `#[ignore]`, should create a window, call
  `detect_layout` / `discover_shell` / `attach`, and log the tree for comparison
  with Spy++. A commented placeholder is at the end of `tests.rs`.
- **GPU device loss.** Not applicable to `DesktopBackend`, which has no GPU
  surface. Recovery belongs to the scene/render layer. Lively's own behavior is
  unresolved from source.

## Out of scope

Window creation, placement, monitor enumeration, pause, config and CLI.
