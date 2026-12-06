# logo assets

`header-logo.png` uses the dark artwork for light themes; `header-logo-dark.png`
uses the light artwork for dark themes. both header images keep the 634:443 canvas.

`icon.png` uses the hybrid artwork inside a transparent 256×256 square for window
icons. `icon.ico` uses the same artwork for Windows executable and taskbar icons,
with 16, 24, 32, 48, 64, 128 and 256 px frames.

normal builds use the checked-in PNG and ICO assets; no image converters or SVG
files are needed. the SVG sources remain in git history. `icon.rc` adds only icons,
leaving the toolchain's Windows manifest intact.
