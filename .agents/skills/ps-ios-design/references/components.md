# PSRC iOS Design System — Components

Canonical reusable SwiftUI building blocks in `iosapp/PSRC/`. Always prefer these over ad-hoc native views.

---

## 1. REQUEST STATE & SINGLE-LOADING GOVERNANCE

### `AppGroupedRequestState` (`Shared/Components/AppSectionRequestState.swift`)
Use whenever a screen coordinates **2 or more** concurrent data/status sources (e.g., LAN DDP discovery + PSN remote host sync).
- Accepts `[AppRequestSourceItem]` (`id`, `title`, `status`, `identifier`, `silentLoading`, `showsAuthenticationFailure`, `action`).
- **Cold full-load rule:** When no snapshot exists yet, render a matching skeleton (`SkeletonPulse.swift`) in the target content slot and set `silentLoading: true` so no extra spinner stacks above it.
- **Incremental refresh rule (zero CLS):** When `status.hasSnapshot == true`, emits **zero** inline loading rows. Pull-to-refresh is owned by `.refreshable`, manual refresh by `PSRefreshButton` (`44×44pt`).
- **Partial failure rule:** Renders each failed source independently with its own tappable whole-row recovery control (`>= 44pt`) without hiding healthy content.
- **Healthy rule:** Collapses to `EmptyView`.

### Geometry-Matched Skeletons (`Shared/Components/SkeletonPulse.swift`)
- `PSHostHeroSkeleton`: Matches `22pt`-radius Console Overview Hero + CTA bar.
- `PSListRowsSkeleton`: Matches `12pt`-radius stacked setting/console rows.
- `PSMetricGridSkeleton`: Matches `16pt`-radius 2-column capability/telemetry tiles.
- `PSTextBlockSkeleton`: Matches description / log paragraph cards.

### `PSRefreshButton` (`Shared/Components/AppInformationPage.swift`)
Standard `44×44pt` toolbar refresh button. Coordinates with `psIsPullRefreshing` to prevent duplicate spinners and double-triggers.

---

## 2. TOOLBARS, NAVIGATION & MODALS

### `.psPageToolbar(...)` (`Shared/Components/AdaptiveSectionNavigation.swift`)
Unified transparent header sharing full-window `PSThemeBackground`:
- `showsBrand: true` — Root tabs (`28pt` PlayStation geometric emblem in `40pt` slot + `12pt` gap + page title).
- `showsBack: true, presentation: .navigation` — Pushed subpages (back chevron + native edge pop).
- `showsBack: true, presentation: .modal` — Sheets/modals (`xmark` close button with `"关闭"` accessibility label; never a back chevron).

### `AdaptiveSectionNavigation` (`Shared/Components/AdaptiveSectionNavigation.swift`)
Unified narrow-stack / wide-iPad-sidebar (`>= 900pt`) container used by **Controller** and **Settings**. Preserves a single `NavigationStack` and retains active selection across window resizes.

### `PSNavigationShell` (`App/AppRootView.swift`)
4-tab floating sapphire capsule shell (`hosts`, `remote`, `controller`, `settings`) with continuous canvas ownership (`psShellOwnsCanvas`), bottom clearance (`psFloatingNavigationClearance()`), `matchedGeometryEffect` selection pill, `20×3pt` DualSense ice-blue bottom lightbar, and physical controller connected indicator dot.

---

## 3. SETTINGS, FORMS & ACTIONS

Inside `PSSettingsForm`:
- **`PSSettingsPicker`**: Full-row `44pt` menu picker showing current selection + downward chevron.
- **`PSSettingsToggle`**: Full-row `44pt` switch styled in `PSThemePalette.brandAccent`.
- **`PSSettingsNavigationLink`**: Subpage push row with trailing chevron (`chevron.right`).
- **`PSSettingsExternalLink`**: External browser/share row with trailing `arrow.up.right`.
- **`PSSettingsActionButton`**: In-place action row; `.destructive` role automatically renders in `PSThemePalette.danger`.
- **`PSSettingsFact` / `PSFactGroup` / `PSMetricGrid`**: Read-only structured facts and tabular-digit metrics (`136pt` adaptive grid collapsing to 1 column under Accessibility Dynamic Type).
- **`PSPrimaryButtonStyle` / `PSSecondaryButtonStyle` / `PSDestructiveButtonStyle`**: Canonical CTA styles (`PSThemePalette.brand` + `onBrand`, glass secondary, and semantic danger).
- **`.psSettingsHint(_:identifier:)`**: Attaches `PSInlineHint` (`6pt` below row, `12pt` horizontal alignment).

---

## 4. SEARCH, FILTERS & PLAYSTATION GLYPHS

- **`PSContentSearch`**: Full-width capsule search bar (`44pt` minimum hit target, clear button) paired with `.scrollDismissesKeyboard(.interactively)`.
- **`PSSegmentedFilter`**: Cool-slate `filterTrack` capsule bar with `2pt` inset `filterSelection` pill and `44pt` hit target.
- **`PSPlayStationSymbolRow` / `PSConsoleGlyph` (`Shared/Components/PlayStationGlyphs.swift`)**: Custom crisp vector/SF-composed PlayStation geometry (`△ ○ × □` emblems, PS5 slim/curved silhouette, PS4 silhouette, DualSense lightbar badge) — zero copied third-party assets.

---

## 5. STREAMING & TOUCHPAD OVERLAYS

- **`PSStreamingControlsOverlay` (`Features/Streaming/StreamingControlsOverlay.swift`)**:
  - Left operation rail (`stream-operations-rail`) and right telemetry rail (`stream-diagnostics-rail`) styled with `psSurface(radius: 22, prominent: true, forceDark: true)`.
  - Adapts to safe-area height; separates routine controls (Touch mode, Mic, Picture/Audio quick settings, PS/Touchpad/Options buttons) from destructive **Disconnect** / **Sleep & Disconnect** actions with a hairline divider pinned reachable at the bottom.
- **`PSVirtualGamepadOverlay` (`Features/Streaming/VirtualGamepadOverlay.swift`)**:
  - Supports 3 authentic modes from `example/android/touchcontrols`: **Full DualSense Touch Controls** (`△ ○ × □`, D-Pad, L/R sticks, L1/R1/L2/R2, Create/Options/PS, Touchpad), **Touchpad Only** (for players using a physical controller lacking touchpad clicks or quick swipe/tap gestures), and **Hidden**.
