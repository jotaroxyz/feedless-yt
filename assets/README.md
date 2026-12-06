# logo assets

sources: [`../logo_dark.svg`](../logo_dark.svg) for `header-logo.png` in light
themes; [`../logo_light.svg`](../logo_light.svg) for `header-logo-dark.png` in dark
themes; [`../logo.svg`](../logo.svg) for the window and taskbar icons. both header
images keep the 634:443 canvas; `icon.png` fits the hybrid logo inside a transparent
256×256 square. `icon.ico` contains 16, 24, 32, 48, 64, 128 and 256 px frames.

normal builds use the checked-in assets; no image converters are needed.
`icon.rc` adds only icons, leaving the toolchain's Windows manifest intact.

## regenerate

from the repository root in a shell with heredoc support; Sharp 0.35.4 and Pillow
12.3.0 (generated with Node 26.8.1, Python 3.12):

```sh
npm install --prefix ../feedless-asset-tools --no-save --no-package-lock sharp@0.35.4
python -m pip install Pillow==12.3.0
node <<'JS'
const sharp = require('../feedless-asset-tools/node_modules/sharp');
(async () => {
  await sharp('logo_dark.svg').resize(634, 443).png().toFile('assets/header-logo.png');
  await sharp('logo_light.svg').resize(634, 443).png().toFile('assets/header-logo-dark.png');
  await sharp('logo.svg').resize(256, 256, {
    fit: 'contain', background: '#00000000'
  }).png().toFile('assets/icon.png');
})().catch(error => { console.error(error); process.exitCode = 1; });
JS
python <<'PY'
from PIL import Image
Image.open('assets/icon.png').save(
    'assets/icon.ico', sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)]
)
PY
```
