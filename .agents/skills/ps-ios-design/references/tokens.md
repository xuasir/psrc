# PSRC iOS Design System — Tokens (XBXRC Series Aligned × PlayStation Edition)

Verified token specification implemented in `iosapp/PSRC/App/AppTheme.swift` and `iosapp/PSRC/Shared/Components/AdaptiveSectionNavigation.swift`, guarded by `iosapp/PSRCTests/UIDesignContractTests.swift`.

Design language stays 100% aligned with sister product `xbxrc` (3-layer continuous aurora canvas, diagonal translucent glass, dual-pole hero aurora, crisp `6/8/10pt` hardware radii, compact `24/18/14/13/12pt` typography, 48pt icon-only floating capsule bar), re-themed around PlayStation 5 / DualSense sapphire blue.

---

## 1. COLOR PALETTE (`PSThemePalette`)

| Token | Dark Hex | Light Hex | Role |
| :--- | :---: | :---: | :--- |
| `brand` | `#00439C` | `#00439C` | **Primary CTA fill only** (Connect / Wake & Connect / Register / Start Stream); pressed `#0052BD` |
| `onBrand` | `#FFFFFF` | `#FFFFFF` | Text & icons rendered on `brand` surfaces (**mandatory**, 9.20:1 AAA) |
| `brandAccent` | `#4DA6FF` | `#0050B8` | **DualSense Ice-Blue LED / Sapphire accent**: active highlights, tab lightbar, checkmarks, sliders & progress |
| `canvas` | `#060911` | `#F4F7FC` | Global app canvas base & `LaunchBackground` (PS5 midnight sapphire / ceramic ice-white) |
| `textPrimary` | `#FFFFFF` | `#161B26` | Primary headings, body copy, active metrics |
| `textSecondary` | `#B1BDD0` | `#4B5565` | Subtitles, host metadata, IP/title IDs, timestamps, hints |
| `icon` | `#D4DCE8` | `#4B5565` | Inactive navigation icons and leading row icons |
| `panel` | `#121928` | `#FFFFFF` | Solid fallback surface (`reduceTransparency`) & elevated matte panel |
| `filterTrack` | `#111826` | `#E6EDF7` | Neutral cool-slate segmented filter, chip, search, and badge track |
| `filterSelection` | `#22304A` | `#FFFFFF` | Solid fallback selection capsule (`reduceTransparency`) |
| `border` | `#90A8CC 17%` | `#0F2A56 9%` | Subtle hairline dividers and glass card borders |
| `surfaceEdge` | `#DCEAFF 9%` | `#FFFFFF 88%` | Top `1pt` specular glass rim |
| `lightbarStart` / `lightbarEnd` | `#0070D1` / `#4DA6FF` | `#00439C` / `#0070D1` | DualSense lightbar gradient accent for active tab indicator |
| `ambient` / `ambientAccent` / `ambientEdge` | `#1A3B7A` / `#0070D1` / `#38BDF8` | `#1A3B7A` / `#0070D1` / `#38BDF8` | 3-layer PlayStation sapphire zenith + cobalt/ice-cyan dual-pole ambient aurora |

### Semantic Status Tokens (WCAG 2.1 AA Verified)

| Token | Dark Hex | Light Hex | Role |
| :--- | :---: | :---: | :--- |
| `success` | `#5EEAD4` | `#046C4E` | Console online/ready, controller connected dot, registration completed |
| `warning` | `#FBBF24` | `#9A4D00` | PS5/PS4 Rest Mode (amber), weak Wi-Fi / packet loss notice, token expiring |
| `danger` | `#FF7082` | `#C81E3A` | Destructive actions, registration rejected, connection/network failure |
| `info` | `#60A5FA` | `#0050B8` | Unregistered console hint, discovery status, informational guidance |

---

## 2. PLAYSTATION 5 SCULPTURAL RADII & WHISPER-THIN GLASS (`PSLayoutPolicy`)

Sharing `xbxrc`'s spacious layout rhythm while replacing sharp `6/8/10pt` industrial boxes with PlayStation 5 soft continuous curves and borderless depth:

| Role | Token | Value | Shape Style |
| :--- | :--- | :---: | :--- |
| Compact Multi-line Notice / Tag | `PSLayoutPolicy.badgeRadius` | `10pt` | `.continuous` |
| Settings Row / Input / Action Row | `PSLayoutPolicy.rowRadius` | `14pt` | `.continuous` |
| Standard Card / Console Card / Navigation Row | `PSLayoutPolicy.cardRadius` | `18pt` | `.continuous` |
| Hero Stage / Stream Overlay Panel | `PSLayoutPolicy.heroRadius` | `24pt` | `.continuous` |
| Primary/Secondary/Destructive Buttons, Status Pills, Search, Floating Tab Bar | `Capsule(style: .continuous)` | Full | `.continuous` |

### Surface Recipes
- **3-Layer Continuous Aurora Canvas (`PSThemeBackground`):**
  - Aligned to global window `psCanvasBounds` across navigation bar, sidebar, and scroll content.
  - Top-center `#163570` (`36%` dark / `7.5%` light) + top-left `#0070D1` (`11%` dark / `4%` light) + top-right `#38BDF8` (`7.5%` dark / `3%` light).
- **Frosted Borderless Glass (`psSurface(radius:)`):**
  - Dark: Translucent frosted sapphire-obsidian `#182236 52%` → `#0D1321 36%`, whisper-thin `0.5pt` top-only specular hairline (`white 8.5%` → `clear`), soft ambient shadow (`black 16%, r:14, y:5`). Under `reduceTransparency`, solid `#121928`.
  - Light: Ceramic porcelain glass `white 92%` → `#F9FBFF 86%`, `0.5pt` `#0F2A56 4.5%` whisper edge, soft shadow `#0B1E42 4.5% (r:14, y:5)`.
- **PS5 Volumetric Spotlight Hero (`psBrandHeroSurface(radius: 24)`):**
  - Zero neon outer borders. Layers a soft radial sapphire spotlight (`#0070D1 22%` / `#38BDF8 6%` dark, `8%` / `2.5%` light) behind hardware artwork on top of `psSurface(radius: 24)`.
- **Neutral Selection Backdrop (`PSSelectionBackdrop`):**
  - Pure translucent glass (`white 10%` dark / `black 5.5%` light) with `0.5pt` hairline edge.
- **Floating Pure-Icon Capsule Navigation (`PSNavigationShell`):**
  - `24pt` horizontal inset, `460pt` max width, `48pt` pure-icon items without text or decorative underline bars, `88pt` bottom scroll clearance, frosted capsule with `0.5pt` top specular edge, neutral `PSSelectionBackdrop`, and `6pt` `success` dot on Controller tab.

---

## 3. TYPOGRAPHY & SPACING

- `PSTextStyle` (`24 / 24 / 18 / 16 / 14 / 13 / 12pt`; compact `< 360pt`: `22 / 22 / 16 / 15 / 13 / 12 / 11pt`) scaled via `@ScaledMetric` with `.monospacedDigit()` on numeric telemetry and addresses.
- Layout rhythm: `pageInset = 24pt`, `rowInset = 16pt`, `sectionSpacing = 32pt`, `groupSpacing = 12pt`, `itemSpacing = 10pt`, `settingsHintSpacing = 6pt`, `settingsHintRowSpacing = 16pt`, `secondarySidebarThreshold = 900pt`, `secondarySidebarWidth = 220pt`.
