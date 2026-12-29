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
| RaisedChild | style present, Progman has a WorkerW child | add `WS_CHILD` -> `SetParent(Progman)` -> insert above WorkerW -> z-order check |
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
8. A failed child-style or placement call also gives `AttachFailed`.

**Spec silent**

9. `WS_CHILD` is OR-ed into the existing style. The raised-child path leaves
   the extended style unchanged.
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

These differences are deliberate, not oversights.

- **`SetParent` failure:** `attach()` returns `AttachFailed` at once, without the
  follow-up `SetWindowPos`. In Lively, `TryAttachToDesktop` returns false but the
  per-screen/span caller still runs `SetWindowPos` (`WinDesktopCore.cs:517-575`).
- **Raised-child ordering:** the CI snapshot showed that inserting after
  DefView left the wallpaper above DefView on the raised desktop. The host now
  inserts after WorkerW, expecting the visible order DefView → wallpaper →
  WorkerW. This intentionally diverges from Lively's DefView insert-after call.
  Confirmation from the updated CI smoke test is pending.
- **Raised child layering:** this host does not add `WS_EX_LAYERED` or set alpha
  on the raised-child window. Lively does so for its Godot rendering path; the
  wgpu host does not need layered-window composition. The earlier layering
  hypothesis did not explain the failing Z-order snapshot, so this remains a
  deliberate host-specific difference rather than the fix for the observed
  ordering failure.

The fail-fast rationale for the first two differences is to stop further
changes to a half-attached surface and avoid masking the failure. This does not
roll anything back. In the second case the surface is already parented to
Progman.

The first two differences are covered by `zero_set_parent_fails_every_mode_and_stops_there`
and `any_failed_mutation_in_raised_child_is_attach_failed`. The layering
behavior is covered by `raised_child_calls_are_in_exact_order` and
`raised_child_preserves_style_bits_and_does_not_change_extended_style`.

## Runtime verification

An earlier run on GitHub Actions `windows-latest` (Windows Server 2025, build
26100, image `windows-2025-vs2026`) observed a Raised layout and a successful
raised-child attach. The latest failing `host_keeps_icons_above_wallpaper`
snapshot showed wallpaper at index 0, DefView at index 1, and WorkerW at index
2. Workflow: `.github/workflows/windows-live.yml`.

The host smoke test `host_keeps_icons_above_wallpaper` runs after attach,
placement and `ShowWindow(SW_SHOWNA)`. It walks Progman's direct children with
`GetWindow(GW_CHILD)` / `GetWindow(GW_HWNDNEXT)`, logs each role, HWND, previous
and next sibling, then asserts the relative order DefView < wallpaper <
WorkerW. The diagnostic is emitted as `progman child z-order: ...` lines. The
updated CI result and a rerun on the affected Windows 11 24H2 machine are
pending; that machine's output remains the final compositor proof.

The backend's live test still reports the discovered shell tree and resulting
surface styles. On the current raised-child path, the host window's extended
style is left unchanged by the backend. Classic and `RaisedWorkerWParent`
attachment paths are unchanged.

Still unresolved:

- **GPU device loss** — out of scope for `DesktopBackend`; belongs to the
  scene/render layer.
- **Win10 / Win11 pre-24H2 classic path** — not exercised by `windows-latest`.
  Classic attachment remains unit-tested only.

## Out of scope

Window creation, placement, monitor enumeration, pause, config and CLI.
