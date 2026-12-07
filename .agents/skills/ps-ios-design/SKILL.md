---
name: ps-ios-design
description: PSRC iOS / iPadOS SwiftUI design system tailored to PlayStation 5 & DualSense aesthetics, layout hierarchy, single-loading governance, and UX contract. Use when creating, refining, or reviewing iOS/iPadOS views, themes, controls, loading/error states, or streaming/touchpad overlays in iosapp/PSRC.
version: 1.0.0
allowed-tools: [Read, Edit, Write, Glob, Grep]
---

# PSRC iOS / iPadOS Design System (XBXRC Series Aligned × PlayStation Edition)

A touch-first + DualSense-ready native SwiftUI / UIKit design system for the PSRC iOS & iPadOS PlayStation Remote Play client (`iosapp/PSRC`), combining sister product `xbxrc`'s continuous 3-layer aurora canvas, spacious layout rhythm, compact typography (`24/18/14/13/12pt`), single-line `24pt` root toolbar, and pure-icon floating frosted capsule bar with **PlayStation 5 / DualSense sculptural aesthetics** (`10/14/18/24pt` soft continuous curves, full `Capsule` primary/secondary/badge pills, whisper-thin `0.5pt` top specular hairlines instead of harsh `1pt` boxes, and soft sapphire volumetric hero spotlights).

**Stack:** SwiftUI + UIKit (native `UINavigationController` pop gesture, GameController / CoreHaptics, planned VideoToolbox + Metal rendering) + future UniFFI `crates/*` Rust domain bridge.

**Source of truth:**
- Tokens & Shell: `iosapp/PSRC/App/AppTheme.swift`, `iosapp/PSRC/App/AppRootView.swift` (`PSThemePalette`, `PSThemeBackground`, `PSNavigationShell`)
- Navigation, Surfaces & Settings Controls: `iosapp/PSRC/Shared/Components/AdaptiveSectionNavigation.swift`
- Information Pages, Filters & Metrics: `iosapp/PSRC/Shared/Components/AppInformationPage.swift`
- Single-Loading & Failure Recovery: `iosapp/PSRC/Shared/Components/AppSectionRequestState.swift` (`AppSectionRequestState`, `AppGroupedRequestState`)
- Geometry-Matched Skeletons: `iosapp/PSRC/Shared/Components/SkeletonPulse.swift`
- Automated Contract Gate: `iosapp/PSRCTests/UIDesignContractTests.swift`

---

## 1. CORE PRINCIPLES

1. **Single Token & WCAG 2.1 AA Truth.** Always consume `PSThemePalette.*`, `PSLayoutPolicy.*`, `PSControlMetrics.*`, and `psFont(_:weight:)`. Reserve `PSThemePalette.brand` (`#00439C`, PlayStation Brand Blue) strictly for solid primary CTA fills paired with `PSThemePalette.onBrand` (`#FFFFFF`, **9.20:1 AAA**). Use `PSThemePalette.brandAccent` (Dark `#4DA6FF` DualSense Ice-Blue LED / Light `#0050B8` Sapphire, **>= 6.21:1**) for text, icons, tab lightbars, checkmarks, and progress bars. Never scatter raw `.blue`, `.red`, `.orange`, `.green`, or Xbox green hexes.
2. **XBXRC Series Skeleton × PlayStation 5 Sculptural Curvature.** Share `xbxrc`'s architectural clarity and breathing room (`psCanvasBounds` 3-layer aurora canvas, single-line `24pt` toolbar, pure-icon `48pt` frosted capsule bar without decorative clutter, borderless overview headers, independent glass rows), while expressing authentic PlayStation 5 softness: `10/14/18/24pt` continuous radii, full `Capsule` buttons & pills, translucent frosted obsidian / ceramic porcelain surfaces with `0.5pt` whisper-thin top light reflections (zero double neon borders), and volumetric sapphire spotlight behind hardware artwork.
3. **Single Loading Owner & Zero Layout Shift (CLS).** Cold loads without snapshot render geometry-matched skeletons (`PSHostHeroSkeleton`, `PSListRowsSkeleton`, `PSMetricGridSkeleton`, `PSTextBlockSkeleton`) in the exact target slot with `silentLoading: true`. Incremental refreshes (`hasSnapshot == true`) **never** insert inline `"正在更新…"` rows into scroll flow — feedback lives in-place in native `.refreshable` or toolbar `PSRefreshButton` (`44×44pt`). Multi-source concurrent failures preserve independent per-source retry via `AppGroupedRequestState`.
4. **Real PlayStation Capability & Truthful Affordance.** Surface genuine PlayStation Remote Play states: PS5 vs PS4 firmware tier (`PS5`, `PS4 >= 8.0`, `PS4 7.0–7.9`, `PS4 < 7.0`), Rest Mode (`待机` in amber) vs Standby/Online (`在线` in mint) vs Unregistered (`未注册` in ice-blue), LAN DDP discovery source & confidence, PSN out-of-home readiness, registration phase progress & structured rejection advice, and real iOS hardware capabilities. Never expose fake cloud catalogs or unconsumed controls.
5. **Clear Action Hierarchy & Control Roles.**
   - Primary CTA (Connect / Wake & Connect / Register Console / Start Stream) uses filled `PSThemePalette.brand` (`#00439C`) + `PSThemePalette.onBrand` (`#FFFFFF`).
   - Navigation rows (`PSSettingsNavigationLink`) show a trailing chevron; external actions show `arrow.up.right`; destructive actions (Delete Console, Clear PSN Token, Disconnect & Sleep) use `PSThemePalette.danger` with confirmation dialogs.
   - Modal sheets (`presentation: .modal`) always display a close (`xmark`) button — never a leftward back chevron.
   - Destructive streaming actions (Disconnect / Sleep Console) are separated by a hairline divider and pinned reachable at the bottom of the streaming operation rail.
6. **Continuous Canvas & Responsive Navigation Geometry.** Status bar, navigation bar (`.containerBackground(for: .navigation)`), wide iPad sidebars (`>= 900pt`, `220pt` width), and scroll views share one continuous `PSThemeBackground` aligned to `psCanvasBounds`. Preserve root header alignment and floating capsule geometry (`24pt` inset, `460pt` max width, `48pt` pure-icon height, `88pt` scroll clearance).
7. **Accessibility & 100% Bilingual i18n.** Minimum hit target `44×44pt`. Respect Dynamic Type (`@ScaledMetric`, `minHeight` instead of rigid `height`), `accessibilityReduceMotion`, and `accessibilityReduceTransparency`. Every user-facing string has both `zh-Hans` and `en` entries in `Localizable.xcstrings`, guarded by `UIDesignContractTests`.

---

## 2. ANTI-PATTERNS (REJECT IN REVIEW)

- ❌ Using Xbox green (`#007738`, `#2BC24A`) on PlayStation brand tokens, or drifting into generic solid-panel iOS grouped lists / bloated pill buttons / text-stacked tab bars that break `xbxrc` series consistency
- ❌ Stacking 2+ `AppSectionRequestState` spinners vertically — aggregate via `AppGroupedRequestState`
- ❌ Inserting inline `"正在更新…"` banners above existing snapshots (causes vertical CLS)
- ❌ Hardcoding raw `.blue` / `.red` / `.orange` / `.green` / `.primary` / `.secondary` instead of `PSThemePalette.*`
- ❌ Rendering `.foregroundStyle(.white)` on `brand` instead of `PSThemePalette.onBrand`
- ❌ Putting a back chevron (`<`) on a `.sheet` / modal toolbar instead of `xmark`
- ❌ Hiding Disconnect / Sleep Console buttons inside a clipped scroll container in the streaming menu
- ❌ Mixing `chiaki-ng` Qt/QML dialog sprawl directly onto mobile without mobile-native grouping & sheets
- ❌ Hardcoding user-facing strings outside `Localizable.xcstrings`

---

## 3. WORKFLOW

1. Consult `references/tokens.md`, `references/components.md`, and `references/layout-loading-ux.md` before building or editing any view.
2. Verify single-loading ownership whenever a screen coordinates multiple state sources (e.g., discovery + PSN status + host repository).
3. Verify Light & Dark contrast (`>= 4.5:1`), compact width (`< 360pt`), iPad wide sidebar (`>= 900pt`), and Accessibility Dynamic Type.
4. Keep `Localizable.xcstrings` 100% paired (`zh-Hans` + `en`).
5. Run `UIDesignContractTests` and `PSRCStoreTests` on iOS Simulator after any UI/token change.

---

## 4. REFERENCE FILES

- **`references/tokens.md`** — Verified PlayStation iOS color palette, WCAG 2.1 AA/AAA matrix, sculptural radii, sapphire glass borders, and typography.
- **`references/components.md`** — Canonical SwiftUI components (`PSNavigationShell`, `AdaptiveSectionNavigation`, `AppGroupedRequestState`, `PSSettings*`, `PSPageToolbar`, `PSStreamingControlsOverlay`).
- **`references/layout-loading-ux.md`** — Single-loading rules, PlayStation 4-tab information hierarchy, `example/` capability mapping, and streaming/DualSense UX contracts.
