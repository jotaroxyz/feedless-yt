# logo assets

| original source | generated asset | use |
| --- | --- | --- |
| [logo_dark.svg](logo_dark.svg) | `header-logo.png` | light themes, 634×443 |
| [logo_light.svg](logo_light.svg) | `header-logo-dark.png` | dark themes, 634×443 |
| [logo.svg](logo.svg) | `icon.png`, `icon.ico` | hybrid window and executable artwork |

`icon.png` is a transparent 256×256 square. `icon.ico` contains png-compressed
16, 24, 32, 48, 64, 128 and 256 px frames; its 256 px frame matches `icon.png`.

## regeneration

regeneration requires python 3 with `Pillow` and `ffmpeg` with the `librsvg`
decoder on `PATH`.
from the repository root, run:

```sh
python assets/generate_logos.py
```

paths resolve from `generate_logos.py`, so invoking its absolute path also works
from another working directory.

all three sources render at 2536×1772, four times the header dimensions. resizing
uses premultiplied-alpha Lanczos before conversion to straight-alpha png to avoid
edge halos. the hybrid master is centered on a transparent 2536×2536 canvas;
every icon size is sampled independently from that master. supersampling keeps
curves and small details clean; runtime header mipmaps support stable minification.

normal builds use checked-in assets without python, converters or svg sources.
`icon.rc` adds icons and version info (`CompanyName=jotaroxyz`); it embeds no
manifest, leaving the toolchain's Windows manifest intact.
